//! What the editor knows: the server's state, the selection and the view settings, as signals every panel reads.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use yard_model::{
    Doc, DrawingOptions, Env, Exported, Feature, Layer, LightenRequest, LoadRequest, LoadResult, Node, NodeEval, Num, OnlyAt, Op, OpResult, OpsRequest, PanelName, Preflight, Print, PrintRecord, Printers, Selection, Sender, ShakeRequest, ShakeResult, Show, SliceChoices,
    SlicePlan, SliceRequest, Sliced, Slicer, State, Values,
};

use crate::{engine, net};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Size,
    /// Picks edges and faces of one CAD object for fillets, chamfers and shells.
    Pick,
    Measure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Model,
    /// The design standing in a place: on a desk, at a wall, in a warehouse.
    Scene,
    Drawing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Inspect,
    Print,
    Create,
    Simulate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    Shaded,
    Smooth,
    Wire,
    Overhang,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Error,
    Info,
    Done,
}

#[derive(Clone)]
pub struct Toast {
    pub id: u32,
    pub kind: ToastKind,
    pub text: String,
    pub action: Option<(String, Callback<()>)>,
}

/// The readout by the pointer during a drag or while sketching. Its fields can be typed into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hud {
    pub x: f32,
    pub y: f32,
    pub fields: Vec<HudField>,
    pub active: usize,
    /// Keys go to the active field without clicking it first.
    pub typing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudField {
    pub label: &'static str,
    pub value: f64,
    pub unit: &'static str,
    pub typed: Option<String>,
}

/// Edges and faces picked on the first selected object: their ids in the mesh `hash`, and a point on each in the object's space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    pub hash: String,
    pub edges: Vec<(u32, [f64; 3])>,
    pub faces: Vec<(u32, [f64; 3])>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub a: [f64; 3],
    pub b: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchTool {
    Edit,
    Rect,
    Circle,
    Polygon,
    Slot,
    Line,
}

/// What the sketch bar shows of the sketch being drawn in the viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchUi {
    pub tool: SketchTool,
    pub revolve: bool,
    /// Height of the extrusion, or the angle of the revolution.
    pub amount: Num,
    /// An existing object's sketch rather than a new one.
    pub editing: bool,
    pub loops: usize,
    /// The next segment of the line is an arc.
    pub arc: bool,
    pub sides: u32,
    /// The picked outline (and point of it) as JSON, for its fields.
    pub picked: Option<(usize, Option<usize>, Value)>,
}

/// The sliced plate whose lines are on the GPU for the layer preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    /// `Sliced::id`.
    pub slice: String,
    pub index: usize,
    pub layers: Vec<Layer>,
    /// The kinds of line it has, for the legend.
    pub features: Vec<Feature>,
}

/// What a plan is asked about: the project's path, its revision, and the parts with the choices.
pub type PlanKey = (String, u64, SliceRequest);

/// What the server said about a slice, and what it was asked about. It holds only while that is what would be sliced now.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub key: PlanKey,
    /// The plan, or why there is none.
    pub answer: Result<SlicePlan, String>,
}

/// A lighter shape of a part being looked for. The 3D view shows the shape tried now in the part's place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    /// `LightenState::id`; empty until the server has answered.
    pub id: String,
    /// Grams of plastic in the part as it is, and in the shape tried now; 0 until it is weighed.
    pub grams: [f64; 2],
}

/// How a state comes to be the one that is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// As the server sent it: what the agent changed in it is flashed and named.
    Fresh,
    /// One step of how the agent built something: the 3D view shows what it brings, the pill names it.
    Step,
    /// What the steps came to, after they were shown: only named.
    Played,
}

/// The step of the agent's edits that is shown now.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    /// "Adding Upper screw"
    pub label: String,
    /// Its place among the steps of its batch, from 0, and how many there are.
    pub at: usize,
    pub of: usize,
    /// Counts the batches.
    pub batch: u32,
}

/// How the 3D view shows a way of swinging.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Swung {
    /// Newtons of the push it is shown under.
    pub push: f64,
    /// The top of the colours' scale: mm that a place goes at that push, or percent of the furthest place where it swings steadily.
    pub top: f64,
    /// How many times larger than true it is shown, 0 where nothing says how far it goes; and how many times slower.
    pub larger: f64,
    pub slower: f64,
}

/// What the shake test found that the 3D view shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Shaken {
    /// As tested.
    pub result: Arc<ShakeResult>,
    /// Of its `swings`, the one the push starts most, which is watched pushed and let go, and the one watched now: another swings steadily.
    pub main: usize,
    pub way: usize,
    pub seen: Swung,
}

/// What the agent ran that the Simulate tab shows as if the user had.
#[derive(Clone, Debug, PartialEq)]
pub enum Ran {
    Tested(Box<(LoadRequest, LoadResult)>),
    Shaken(Box<(ShakeRequest, ShakeResult)>),
    /// A search for a lighter part, and its `LightenState::id`.
    Lightening(Box<LightenRequest>, String),
}

#[derive(Clone, Copy)]
pub struct Store {
    pub state: RwSignal<Option<State>>,
    pub env: Memo<Env>,
    pub connected: RwSignal<bool>,
    pub sel: RwSignal<Vec<String>>,
    /// The groups being worked inside, outermost first.
    pub scope: RwSignal<Vec<String>>,
    pub hover: RwSignal<Option<String>>,
    pub tool: RwSignal<Tool>,
    /// Grid step in mm; 0 is off.
    pub snap: RwSignal<f64>,
    pub mode: RwSignal<Mode>,
    pub side: RwSignal<Side>,
    pub left_open: RwSignal<bool>,
    pub right_open: RwSignal<bool>,
    pub shade: RwSignal<Shade>,
    pub grid: RwSignal<bool>,
    pub ortho: RwSignal<bool>,
    /// Section plane: axis and position in mm.
    pub clip: RwSignal<Option<(usize, f32)>>,
    /// The 3D view leaves out what is never printed. Only looked at: the document does not know, and nothing of it is kept.
    pub only_printed: RwSignal<bool>,
    /// What the view leaves out for that: the top-level objects that are never printed, with everything inside them. Empty while everything is shown.
    pub unseen: Memo<HashSet<String>>,
    /// Of the top-level objects in view some are printed and some never: only then is there something to leave out, and something left.
    pub mixed: Memo<bool>,
    pub toasts: RwSignal<Vec<Toast>>,
    pub hud: RwSignal<Option<Hud>>,
    pub picks: RwSignal<Picks>,
    pub measure: RwSignal<Option<Measured>>,
    pub sketch: RwSignal<Option<SketchUi>>,
    /// "Agent · Add lid", with a number that tells notes apart.
    pub note: RwSignal<Option<(String, u32)>>,
    pub ask: RwSignal<bool>,
    /// What stands in the Ask field.
    pub ask_text: RwSignal<String>,
    /// Reference pictures chosen in the Create panel.
    pub refs: RwSignal<Vec<String>>,
    /// The picture to turn into a model.
    pub picture: RwSignal<Option<String>>,
    pub dropping: RwSignal<bool>,
    pub gpu_error: RwSignal<Option<String>>,
    pub renaming: RwSignal<Option<String>>,
    /// A shape being dragged from the shelf, and where the pointer is.
    pub carrying: RwSignal<Option<(&'static str, f64, f64)>>,
    pub drawing: RwSignal<DrawingOptions>,
    /// The file exported last.
    pub exported: RwSignal<Option<Exported>>,
    /// What Bambu Studio offers for the project's printer; `None` until asked.
    pub slicer: RwSignal<Option<Result<Slicer, String>>>,
    /// What the user decided about the next slice; the rest is Yard's to choose.
    pub slice_choices: RwSignal<SliceChoices>,
    /// What Yard would slice with and why, as the server said last; `None` while there is nothing to plan.
    pub slice_plan: RwSignal<Option<Planned>>,
    /// When the slice under way began, in milliseconds.
    pub slicing: RwSignal<Option<f64>>,
    pub slice_error: RwSignal<Option<String>>,
    /// The last slice, and the `State::rev` it was made of: a later revision makes it out of date.
    pub sliced: RwSignal<Option<(Sliced, u64)>>,
    /// The plate of the slice the panel and the preview are about.
    pub plate_index: RwSignal<usize>,
    pub plate: RwSignal<Option<Plate>>,
    pub plate_loading: RwSignal<bool>,
    /// How many layers the preview shows, from the bed.
    pub layer: RwSignal<usize>,
    /// The 3D view shows the plate's layers instead of the scene.
    pub previewing: RwSignal<bool>,
    /// The printers the server knows; `None` until it answered.
    pub printers: RwSignal<Option<Result<Printers, String>>>,
    /// The serial of the printer the Print panel is about. While it names none that is there, the first one is.
    pub printer: RwSignal<Option<String>>,
    /// Whether a slice can go to the printer: the slice that was asked about, and the answer.
    pub preflight: RwSignal<Option<(String, Result<Preflight, String>)>>,
    /// What the user looked at and ticked off before a print, and the slice that was for.
    pub looked: RwSignal<(String, BTreeSet<String>)>,
    /// The slice that was handed over last, and the program that took it.
    pub handed: RwSignal<Option<(String, Sender)>>,
    /// What the project had printed, latest first; `None` until asked.
    pub prints: RwSignal<Option<Result<Vec<PrintRecord>, String>>>,
    /// How far each motion is pulled while the Simulate tab is open. Looked at, never saved; one at 0 is not listed, so that poses compare.
    pub pose: RwSignal<Values>,
    /// The next click in the 3D view says where a test's weight goes.
    pub placing: RwSignal<bool>,
    /// Where that click landed, in the world.
    pub placed: RwSignal<Option<[f64; 3]>>,
    /// Seconds into the fall being played back in the 3D view, and whether it runs.
    pub clock: RwSignal<f64>,
    pub playing: RwSignal<bool>,
    /// What the load test found that the 3D view shows, at the weight it ran with.
    pub load: RwSignal<Option<Arc<LoadResult>>>,
    /// The weight of the load test in kg: what the next test asks for, and what a result is shown under.
    pub load_kg: RwSignal<f64>,
    /// That result under that weight. No weight shows nothing new: the last one stays.
    pub load_now: Memo<Option<Arc<LoadResult>>>,
    /// What the colours of a loaded shape stand for; stays from test to test.
    pub load_map: RwSignal<engine::Map>,
    /// What the shake test found that the 3D view shows.
    pub shake: RwSignal<Option<Shaken>>,
    /// The push of the shake test in newtons: what the next test asks for, and what a result is shown under.
    pub shake_push: RwSignal<f64>,
    /// The search for a lighter shape that is under way.
    pub lighter: RwSignal<Option<Search>>,
    /// A test of the user's own is running.
    pub test_busy: RwSignal<bool>,
    /// The step of the agent's edits that is being played; `None` when the state shown is the server's.
    pub building: RwSignal<Option<Playing>>,
    /// What the agent is at that takes a moment: "Testing what it carries".
    pub doing: RwSignal<Option<String>>,
    /// What the agent ran while the user was in the middle of something, in a few words: shown when he asks for it.
    pub offer: RwSignal<Option<(String, Ran)>>,
    /// What the agent ran, for the Simulate tab to take and show.
    pub ran: RwSignal<Option<Ran>>,
}

thread_local! {
    static STORE: std::cell::Cell<Option<Store>> = const { std::cell::Cell::new(None) };
    /// Coalesced requests by key: present while one is on its way, holding the newest that waits behind it.
    static LIVE: RefCell<HashMap<String, Option<OpsRequest>>> = RefCell::new(HashMap::new());
    static SERIAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The selection the server was told last.
    static POSTED: RefCell<Option<Selection>> = const { RefCell::new(None) };
}

/// The top-level objects that are never printed, with everything inside them.
fn scenery(doc: &Doc) -> HashSet<String> {
    let mut out: HashSet<String> = doc.children(None).filter(|n| n.print == Print::Never).map(|n| n.id.clone()).collect();
    // A group may come after what is inside it: again until a pass finds nothing more.
    loop {
        let before = out.len();
        for n in &doc.nodes {
            if n.parent.as_ref().is_some_and(|p| out.contains(p)) && !out.contains(&n.id) {
                out.insert(n.id.clone());
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

pub fn store() -> Store {
    STORE.get().expect("the store is made before anything renders")
}

fn serial() -> u32 {
    SERIAL.set(SERIAL.get() + 1);
    SERIAL.get()
}

/// A number to three figures, as a readout has room for: 0.214, 3.9, 12.3, 204.
pub fn three(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let place = v.abs().log10().floor() as i32 - 2;
    let figure = 10_f64.powi(place);
    let text = format!("{:.*}", (-place).clamp(0, 9) as usize, (v / figure).round() * figure);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

/// Whether edits of a gesture are still on their way to the server.
pub fn sending() -> bool {
    LIVE.with_borrow(|live| !live.is_empty())
}

/// A number as the editor shows it: at most three decimals, none when whole.
pub fn fmt(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { "0".into() } else { format!("{r}") }
}

impl Store {
    pub fn install(wide: u8) -> Store {
        let state = RwSignal::new(None::<State>);
        let env = Memo::new(move |_| state.with(|s| s.as_ref().and_then(|s| Env::new(&s.doc.params).ok()).unwrap_or_default()));
        let only_printed = RwSignal::new(false);
        let unseen = Memo::new(move |_| if only_printed.get() { state.with(|s| s.as_ref().map(|s| scenery(&s.doc)).unwrap_or_default()) } else { HashSet::new() });
        let mixed = Memo::new(move |_| {
            state.with(|s| {
                s.as_ref().is_some_and(|s| {
                    let seen = || s.doc.children(None).filter(|n| !n.hidden);
                    seen().any(|n| n.print == Print::Never) && seen().any(|n| n.print != Print::Never)
                })
            })
        });
        let (load, load_kg) = (RwSignal::new(None::<Arc<LoadResult>>), RwSignal::new(10.0));
        let load_now = Memo::new(move |shown: Option<&Option<Arc<LoadResult>>>| {
            let kg = load_kg.get();
            load.with(|tested| {
                let tested = tested.as_ref()?;
                if kg > 0.0 { Some(Arc::new(tested.with_weight(kg))) } else { shown.cloned().flatten().or_else(|| Some(tested.clone())) }
            })
        });
        let s = Store {
            state,
            env,
            connected: RwSignal::new(false),
            sel: RwSignal::new(vec![]),
            scope: RwSignal::new(vec![]),
            hover: RwSignal::new(None),
            tool: RwSignal::new(Tool::Select),
            snap: RwSignal::new(1.0),
            mode: RwSignal::new(Mode::Model),
            side: RwSignal::new(Side::Inspect),
            left_open: RwSignal::new(wide >= 2),
            right_open: RwSignal::new(wide >= 1),
            shade: RwSignal::new(Shade::Shaded),
            grid: RwSignal::new(true),
            ortho: RwSignal::new(false),
            clip: RwSignal::new(None),
            only_printed,
            unseen,
            mixed,
            toasts: RwSignal::new(vec![]),
            hud: RwSignal::new(None),
            picks: RwSignal::new(Picks::default()),
            measure: RwSignal::new(None),
            sketch: RwSignal::new(None),
            note: RwSignal::new(None),
            ask: RwSignal::new(false),
            ask_text: RwSignal::new(String::new()),
            refs: RwSignal::new(vec![]),
            picture: RwSignal::new(None),
            dropping: RwSignal::new(false),
            gpu_error: RwSignal::new(None),
            renaming: RwSignal::new(None),
            carrying: RwSignal::new(None),
            drawing: RwSignal::new(DrawingOptions::default()),
            exported: RwSignal::new(None),
            slicer: RwSignal::new(None),
            slice_choices: RwSignal::new(SliceChoices::default()),
            slice_plan: RwSignal::new(None),
            slicing: RwSignal::new(None),
            slice_error: RwSignal::new(None),
            sliced: RwSignal::new(None),
            plate_index: RwSignal::new(0),
            plate: RwSignal::new(None),
            plate_loading: RwSignal::new(false),
            layer: RwSignal::new(0),
            previewing: RwSignal::new(false),
            printers: RwSignal::new(None),
            printer: RwSignal::new(None),
            preflight: RwSignal::new(None),
            looked: RwSignal::new(Default::default()),
            handed: RwSignal::new(None),
            prints: RwSignal::new(None),
            pose: RwSignal::new(Values::new()),
            placing: RwSignal::new(false),
            placed: RwSignal::new(None),
            clock: RwSignal::new(0.0),
            playing: RwSignal::new(false),
            load,
            load_kg,
            load_now,
            load_map: RwSignal::new(engine::Map::default()),
            shake: RwSignal::new(None),
            shake_push: RwSignal::new(2.0),
            lighter: RwSignal::new(None),
            test_busy: RwSignal::new(false),
            building: RwSignal::new(None),
            doing: RwSignal::new(None),
            offer: RwSignal::new(None),
            ran: RwSignal::new(None),
        };
        STORE.set(Some(s));
        s
    }

    /// Takes a state from the server. What the agent changed is flashed and named; the user's selection and camera stay.
    pub fn receive(self, state: State) {
        self.take(state, Taken::Fresh);
    }

    /// Says something in the note at the top of the view, for a few seconds.
    pub fn tell(self, text: String) {
        let n = serial();
        self.note.set(Some((text, n)));
        set_timeout(
            move || {
                if self.note.with_untracked(|note| note.as_ref().is_some_and(|(_, i)| *i == n)) {
                    self.note.set(None);
                }
            },
            Duration::from_secs(5),
        );
    }

    /// Makes a state the one that is shown.
    pub fn take(self, state: State, how: Taken) {
        let before = self.state.with_untracked(|s| s.as_ref().map(|s| (s.rev, s.path.clone())));
        let same_project = before.as_ref().is_some_and(|(_, path)| *path == state.path);
        if !same_project {
            self.sel.set(state.selection.ids.iter().filter(|id| state.doc.node(id).is_some()).cloned().collect());
            self.scope.set(vec![]);
            self.picks.set(Picks::default());
            self.measure.set(None);
            self.only_printed.set(false);
            // A slice belongs to the project it was made in.
            self.previewing.set(false);
            self.sliced.set(None);
            self.plate.set(None);
            self.slicer.set(None);
            self.slice_error.set(None);
            self.slice_plan.set(None);
            // And so does what was asked and said about it, and the record of what was printed.
            self.preflight.set(None);
            self.looked.set(Default::default());
            self.handed.set(None);
            self.prints.set(None);
            // What the next print is for is decided for each project anew.
            self.slice_choices.set(SliceChoices::default());
            self.offer.set(None);
            self.ran.set(None);
            self.unpose();
            engine::with(|e| {
                e.set_plate(None);
                e.reset();
            });
        } else if let (Some((rev, _)), Some(last)) = (&before, &state.last)
            // After its steps were played, the state they came to has their revision: it is new all the same.
            && (how == Taken::Played || (how == Taken::Fresh && state.rev > *rev))
            && last.author != "you"
        {
            if how == Taken::Fresh {
                engine::with(|e| e.flash(&last.ids));
            }
            let mut who = last.author.clone();
            if let Some(c) = who.get_mut(..1) {
                c.make_ascii_uppercase();
            }
            self.tell(format!("{who} · {}", last.label));
        }
        let gone = |ids: &[String]| ids.iter().any(|id| state.doc.node(id).is_none());
        if self.sel.with_untracked(|ids| gone(ids)) {
            self.sel.update(|ids| ids.retain(|id| state.doc.node(id).is_some()));
        }
        if self.scope.with_untracked(|ids| ids.iter().any(|id| state.doc.node(id).is_none_or(|n| !n.is_group()))) {
            self.scope.update(|ids| {
                let keep = ids.iter().position(|id| state.doc.node(id).is_none_or(|n| !n.is_group())).unwrap_or(ids.len());
                ids.truncate(keep);
            });
        }
        self.state.set(Some(state));
    }

    /// Pulls a motion to `value`.
    pub fn pull(self, motion: &str, value: f64) {
        if self.pose.with_untracked(|p| p.get(motion).copied().unwrap_or(0.0) != value) {
            self.pose.update(|p| {
                if value == 0.0 {
                    p.remove(motion);
                } else {
                    p.insert(motion.to_owned(), value);
                }
            });
        }
    }

    /// Puts everything back where it was modelled, and lets go of what the tests were shown with.
    pub fn unpose(self) {
        if self.pose.with_untracked(|p| !p.is_empty()) {
            self.pose.set(Values::new());
        }
        self.placing.set(false);
        self.placed.set(None);
        self.playing.set(false);
        self.stop_lighter();
        self.load.set(None);
        self.shake.set(None);
    }

    /// Stops looking for a lighter shape, if one is looked for: the server is told, and the 3D view shows the load test it began from again.
    pub fn stop_lighter(self) {
        let Some(search) = self.lighter.get_untracked() else { return };
        self.lighter.set(None);
        engine::with(|e| e.sim_unshape());
        // One the server has not answered yet is stopped by whoever asked for it, once it has.
        if !search.id.is_empty() {
            spawn_local(async move {
                let _ = net::delete(&format!("/api/lighten/{}", net::encode(&search.id))).await;
            });
        }
    }

    /// Shows only what gets printed, or everything again, and frames what is there then: the printed parts are small against what stands around them.
    pub fn show_only_printed(self, on: bool) {
        if self.only_printed.get_untracked() == on {
            return;
        }
        self.only_printed.set(on);
        // Inside a group that is left out there is nothing to work on.
        if on && self.scope.with_untracked(|scope| scope.first().is_some_and(|id| self.unseen.with_untracked(|unseen| unseen.contains(id)))) {
            self.scope.set(vec![]);
        }
        engine::with(|e| e.fit_to(vec![]));
    }

    /// Goes to the 3D view, the Scene view or the drawing.
    pub fn view(self, mode: Mode) {
        if mode != Mode::Model {
            engine::with(|e| e.sketch_leave());
        }
        if mode == Mode::Scene {
            // A place shows the whole design as it is: not a group's inside, nor a sliced plate.
            self.scope.update(Vec::clear);
            self.previewing.set(false);
        }
        self.mode.set(mode);
    }

    /// Points the editor at what the agent means: every field that is given, in the order that lets the later ones build on the earlier. Nothing of it reaches the document.
    pub fn show(self, show: Show) {
        // These are about the model, which the layer preview stands in front of.
        if (show.select.is_some() || show.frame.is_some() || show.only_printed.is_some() || show.values.is_some() || show.drawing.is_some()) && self.previewing.get_untracked() {
            self.previewing.set(false);
        }
        // A pose is only shown under Simulate, so that opens for one unless another panel is asked for.
        let panel = show.panel.or(show.values.as_ref().map(|_| PanelName::Simulate));
        if let Some(panel) = panel {
            self.side.set(match panel {
                PanelName::Inspect => Side::Inspect,
                PanelName::Print => Side::Print,
                PanelName::Create => Side::Create,
                PanelName::Simulate => Side::Simulate,
            });
            self.right_open.set(true);
        }
        if let Some(drawing) = show.drawing {
            self.view(if drawing { Mode::Drawing } else { Mode::Model });
        } else if show.place.is_none() && self.mode.get_untracked() == Mode::Scene && (show.select.is_some() || show.frame.is_some() || show.only_printed.is_some()) {
            // Objects are pointed out in the 3D view.
            self.view(Mode::Model);
        }
        if let Some(on) = show.only_printed {
            self.show_only_printed(on);
        }
        if let Some(values) = show.values {
            self.pose.set(values);
        }
        if let Some(ids) = show.select {
            let ids: Vec<String> = self.peek(|st| ids.into_iter().filter(|id| st.doc.node(id).is_some()).collect()).unwrap_or_default();
            match ids.first() {
                // Steps into the group the first one is in, where it can be seen and moved; the others come along.
                Some(first) => {
                    self.select_in_tree(first, false);
                    self.select(ids);
                }
                None => self.select(vec![]),
            }
        }
        if let Some(place) = show.place {
            engine::place::controls().chosen.set(yard_render::Place::parse(&place));
            return self.view(Mode::Scene);
        }
        // The direction first: the framing is worked out for where the camera is heading.
        if let Some(view) = show.from {
            engine::with(|e| e.look(view));
        }
        if let Some(ids) = show.frame {
            engine::with(|e| e.fit_to(ids));
        }
    }

    /// Reads the state without subscribing to it.
    pub fn peek<R>(self, f: impl FnOnce(&State) -> R) -> Option<R> {
        self.state.with_untracked(|s| s.as_ref().map(f))
    }

    /// Reads the state and runs again when it changes.
    pub fn watch<R>(self, f: impl FnOnce(&State) -> R) -> Option<R> {
        self.state.with(|s| s.as_ref().map(f))
    }

    pub fn node(self, id: &str) -> Option<Node> {
        self.watch(|s| s.doc.node(id).cloned()).flatten()
    }

    pub fn eval(self, id: &str) -> Option<NodeEval> {
        self.watch(|s| s.eval.get(id).cloned()).flatten()
    }

    /// "Lid", or "3 objects".
    pub fn names(self, ids: &[String]) -> String {
        match ids {
            [id] => self.peek(|s| s.doc.node(id).map(|n| n.name.clone())).flatten().unwrap_or_else(|| id.clone()),
            _ => format!("{} objects", ids.len()),
        }
    }

    pub fn toast(self, kind: ToastKind, text: impl Into<String>, action: Option<(String, Callback<()>)>) {
        let id = serial();
        let text = text.into();
        self.toasts.update(|t| {
            t.retain(|old| old.text != text);
            t.push(Toast { id, kind, text, action });
            if t.len() > 4 {
                t.remove(0);
            }
        });
        let wait = if kind == ToastKind::Error || self.toasts.with_untracked(|t| t.last().is_some_and(|t| t.action.is_some())) { 9 } else { 4 };
        set_timeout(move || self.toasts.update(|t| t.retain(|t| t.id != id)), Duration::from_secs(wait));
    }

    pub fn error(self, text: impl Into<String>) {
        self.toast(ToastKind::Error, text, None);
    }

    pub fn info(self, text: impl Into<String>) {
        self.toast(ToastKind::Info, text, None);
    }

    /// Sends one undo step.
    pub fn ops(self, label: impl Into<String>, ops: Vec<Op>) {
        self.ops_then(label, ops, |_, _| {});
    }

    pub fn ops_then(self, label: impl Into<String>, ops: Vec<Op>, then: impl FnOnce(Store, OpResult) + 'static) {
        self.ops_told(label, ops, |s, result| {
            if let Some(result) = result {
                then(s, result);
            }
        });
    }

    /// Sends one undo step and tells what came of it: `None` when it failed, after the error is shown.
    pub fn ops_told(self, label: impl Into<String>, ops: Vec<Op>, told: impl FnOnce(Store, Option<OpResult>) + 'static) {
        self.ops_at(label, ops, None, told);
    }

    /// The same, for edits that were worked out for the project as it was at `only_at`: the server refuses them, with a sentence that is shown, when it is another one or has changed since.
    pub fn ops_at(self, label: impl Into<String>, ops: Vec<Op>, only_at: Option<OnlyAt>, told: impl FnOnce(Store, Option<OpResult>) + 'static) {
        if ops.is_empty() {
            return;
        }
        if self.half_built() {
            return told(self, None);
        }
        let request = OpsRequest { ops, author: "you".into(), label: label.into(), coalesce: None, only_at };
        spawn_local(async move {
            match net::post::<OpResult>("/api/ops", &request).await {
                Ok(result) => told(self, Some(result)),
                Err(e) => {
                    engine::with(|e| e.settle());
                    self.error(e);
                    told(self, None);
                }
            }
        });
    }

    /// Whether an edit was made from a step of the agent's that is still being played: half of what the server has. Such an edit is never sent.
    /// A press or a key ends a playing before anything is made of it, so this is only met by what acts without either; the playing ends here as well.
    fn half_built(self) -> bool {
        let half = crate::live::playing();
        if half {
            crate::live::skip();
            self.info("The agent was still building. Do that again now.");
        }
        half
    }

    /// Sends edits that belong to one gesture (a scrub, a slider): they merge into one undo step, and while a request is on its way only the newest waits.
    pub fn live(self, key: &str, label: impl Into<String>, ops: Vec<Op>) {
        if self.half_built() {
            return;
        }
        let request = OpsRequest { ops, author: "you".into(), label: label.into(), coalesce: Some(key.to_owned()), only_at: None };
        let waits = LIVE.with_borrow_mut(|live| match live.get_mut(key) {
            Some(slot) => {
                *slot = Some(request.clone());
                true
            }
            None => {
                live.insert(key.to_owned(), None);
                false
            }
        });
        if waits {
            return;
        }
        let key = key.to_owned();
        spawn_local(async move {
            let mut next = Some(request);
            while let Some(request) = next {
                if let Err(e) = net::post::<OpResult>("/api/ops", &request).await {
                    engine::with(|e| e.settle());
                    self.error(e);
                }
                next = LIVE.with_borrow_mut(|live| live.get_mut(&key).and_then(Option::take));
            }
            LIVE.with_borrow_mut(|live| live.remove(&key));
        });
    }

    /// Changes fields of one object.
    pub fn patch(self, id: &str, label: &str, patch: Value) {
        self.ops(format!("{label} {}", self.names(&[id.to_owned()])), vec![Op::Set { id: id.to_owned(), patch }]);
    }

    pub fn undo(self, redo: bool) {
        // It takes back what the server has, which is then what is shown.
        crate::live::skip();
        let url = if redo { "/api/redo" } else { "/api/undo" };
        spawn_local(async move {
            if let Err(e) = net::post_only(url, &json!({})).await {
                self.error(e);
            }
        });
    }

    pub fn select(self, ids: Vec<String>) {
        if self.sel.with_untracked(|old| *old != ids) {
            self.sel.set(ids);
        }
    }

    /// Selects from the outline: steps into the group the object is in, so it can be seen and moved.
    pub fn select_in_tree(self, id: &str, add: bool) {
        let path = self
            .peek(|s| {
                let mut path = vec![];
                let mut at = s.doc.node(id).and_then(|n| n.parent.clone());
                while let Some(p) = at {
                    at = s.doc.node(&p).and_then(|n| n.parent.clone());
                    path.insert(0, p);
                }
                path
            })
            .unwrap_or_default();
        // Picking an object is asking for the model back.
        if self.previewing.get_untracked() {
            self.previewing.set(false);
        }
        if add && self.scope.with_untracked(|s| *s == path) {
            self.sel.update(|ids| match ids.iter().position(|i| i == id) {
                Some(at) => {
                    ids.remove(at);
                }
                None => ids.push(id.to_owned()),
            });
        } else {
            self.scope.set(path);
            self.select(vec![id.to_owned()]);
        }
    }

    /// Tells the server what is selected, so the agent sees it.
    pub fn post_selection(self) {
        let picks = self.picks.get();
        let selection = Selection { ids: self.sel.get(), edges: picks.edges.iter().map(|e| e.1).collect(), faces: picks.faces.iter().map(|f| f.1).collect() };
        if self.state.with_untracked(Option::is_none) || POSTED.with_borrow(|last| last.as_ref() == Some(&selection)) {
            return;
        }
        POSTED.set(Some(selection.clone()));
        spawn_local(async move {
            let _ = net::post_only("/api/selection", &selection).await;
        });
    }
}
