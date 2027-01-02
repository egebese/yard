//! The tests of the Simulate tab: a load that bends things, a push that sets them swinging, how firmly they stand, and letting them fall.
//! Each runs on the server and shows what it found in the 3D view; nothing changes in the document.

use std::{sync::Arc, time::Duration};

use leptos::{prelude::*, task::spawn_local};
use serde_json::json;
use yard_model::{
    Break, Contact, Ended, FallRequest, FallResult, Frames, Lasts, LightenRequest, LightenState, Lightened, LoadField, LoadRequest, LoadResult, MATERIALS, MotionKind, Num, OnlyAt, Op, Pick, Purpose, Push, ShakeRequest, ShakeResult, SliceChoices, Stakes,
    TipRequest, TipResult, Try, Verdict,
};

use crate::{
    engine, icons, net,
    slice::{PURPOSES, infill_words, listed, walls_words},
    store::{Mode, Ran, Search, Shaken, Store, ToastKind, fmt, store},
    widgets::{Choice, Key, NumField, Segmented, Switch, icon},
};

// Lucide, as in `icons.rs`.
const FEATHER: &str = r#"<path d="M12.67 19a2 2 0 0 0 1.416-.588l6.154-6.172a6 6 0 0 0-8.49-8.49L5.586 9.914A2 2 0 0 0 5 11.328V18a1 1 0 0 0 1 1z"/><path d="M16 8 2 22"/><path d="M17.5 15H9"/>"#;
const ACTIVITY: &str = r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#;

#[derive(Clone, Copy, PartialEq)]
enum Test {
    Load,
    Shake,
    Tip,
    Fall,
}

/// What the last test found. Each knows the `State::rev` it was made of.
#[derive(Clone)]
enum Outcome {
    /// What it was asked. What it found is in the store, for the 3D view to show too.
    Load(Box<LoadRequest>),
    /// The same for a shake.
    Shake(Box<ShakeRequest>),
    Tip(TipResult),
    Fall(FallResult),
}

/// What a test asks the server.
enum Ask {
    Load(LoadRequest),
    Shake(ShakeRequest),
    Tip(TipRequest),
    Fall(FallRequest),
}

/// A lighter shape of a part that was found. Its load test is in the store, like any other.
struct Lighter {
    /// The kg it was made for.
    kg: f64,
    /// Grams of plastic before and after.
    grams: [f64; 2],
    /// What the part as it is carries at the worst place tried.
    was_rated: f64,
    /// The edits that make it, and the project as it was looked at: they fit no other.
    fix: Vec<Op>,
    at: OnlyAt,
    notes: Vec<String>,
}

/// The server's answer, with what the 3D view needs of it.
enum Found {
    Load(Box<(LoadResult, LoadField, LoadRequest)>),
    /// With the shapes of the ways it swings, in their order.
    Shake(Box<(ShakeResult, Vec<LoadField>, ShakeRequest)>),
    Tip(TipResult),
    Fall(FallResult, Frames),
}

/// The shapes of the ways a shaken thing swings, in their order.
async fn shapes(result: &ShakeResult) -> Result<Vec<LoadField>, String> {
    let mut out = Vec::with_capacity(result.swings.len());
    for swing in &result.swings {
        let bytes = net::get_bytes(&format!("/api/test/shake/{}", net::encode(&swing.id))).await?;
        out.push(LoadField::decode(&bytes).ok_or("The swinging shape could not be read")?);
    }
    Ok(out)
}

impl Ask {
    async fn send(self) -> Result<Found, String> {
        Ok(match self {
            Ask::Load(request) => {
                let result: LoadResult = net::post("/api/test/load", &request).await?;
                let bytes = net::get_bytes(&format!("/api/test/load/{}", net::encode(&result.id))).await?;
                Found::Load(Box::new((result, LoadField::decode(&bytes).ok_or("The loaded shape could not be read")?, request)))
            }
            Ask::Shake(request) => {
                let result: ShakeResult = net::post("/api/test/shake", &request).await?;
                let shapes = shapes(&result).await?;
                Found::Shake(Box::new((result, shapes, request)))
            }
            Ask::Tip(request) => Found::Tip(net::post("/api/test/tip", &request).await?),
            Ask::Fall(request) => {
                let result: FallResult = net::post("/api/test/fall", &request).await?;
                let bytes = net::get_bytes(&format!("/api/test/fall/{}", net::encode(&result.id))).await?;
                Found::Fall(result, Frames::decode(&bytes).ok_or("The recording of the fall could not be read")?)
            }
        })
    }
}

/// The ways a load presses or a push goes, as the world's axes.
const WAYS: [(&str, &str, [f64; 3]); 6] = [("down", "Down", [0.0, 0.0, -1.0]), ("up", "Up", [0.0, 0.0, 1.0]), ("left", "Left", [-1.0, 0.0, 0.0]), ("right", "Right", [1.0, 0.0, 0.0]), ("front", "To the front", [0.0, -1.0, 0.0]), ("back", "To the back", [0.0, 1.0, 0.0])];
/// What a loaded thing can be held by.
const HOLDS: [(&str, &str); 7] = [("screws", "Screws"), ("bottom", "Bottom"), ("top", "Top"), ("left", "Left"), ("right", "Right"), ("front", "Front"), ("back", "Back")];
/// How long a load stays, and what is at stake if the thing breaks: each with what it means.
const LASTS: [(Lasts, &str, &str); 4] = [
    (Lasts::Moments, "Moments", "A push or a pull now and then."),
    (Lasts::Hours, "Hours", "Up to a day at a time, with rests as long."),
    (Lasts::Always, "Always", "For months and years."),
    (Lasts::Often, "Often", "On and off, many times a day."),
];
const STAKES: [(Stakes, &str, &str); 4] = [
    (Stakes::Little, "Little", "Nothing happens: it is printed again."),
    (Stakes::Normal, "Normal", "A mess: something cheap falls."),
    (Stakes::High, "High", "Something dear breaks, or it could bruise someone."),
    (Stakes::People, "People", "Someone could be hurt. A print is never rated for that."),
];
/// Where a thing is kept, by the warmest it gets there in °C.
const PLACES: [(f64, &str); 3] = [(25.0, "Room, 25 °C"), (40.0, "Sunny window, 40 °C"), (70.0, "Parked car, 70 °C")];

fn way(name: &str) -> [f64; 3] {
    WAYS.iter().find(|w| w.0 == name).map_or(WAYS[0].2, |w| w.2)
}

fn tenth(v: f64) -> String {
    fmt((v * 10.0).round() / 10.0)
}

/// Two figures of a number, rounded as `round` does.
fn figures(v: f64, round: fn(f64) -> f64) -> f64 {
    if v <= 0.0 || !v.is_finite() {
        return 0.0;
    }
    let figure = 10_f64.powf(v.log10().floor() - 1.0);
    round(v / figure) * figure
}

/// A number as "about" says it: two figures.
fn about(v: f64) -> String {
    fmt(figures(v, f64::round))
}

/// A rating beside the weight it is held against: one that falls short never reads as if it did not.
pub fn rating(v: f64, asked: f64) -> String {
    let near = figures(v, f64::round);
    fmt(if v < asked && near >= asked { figures(v, f64::floor) } else { near })
}

/// The plastic in a part: whole grams, and tenths of them under 10 g.
pub fn grams(v: f64) -> String {
    format!("{} g", if v < 10.0 { tenth(v) } else { fmt(v.round()) })
}

/// What a push does, in the words of the panel and of the agent's note: how far it swings and how soon it is still.
pub fn swinging(sway: f64, still: [f64; 2]) -> String {
    let [soonest, latest] = still.map(|seconds| if seconds < 0.01 { "under 0.01".to_owned() } else { about(seconds) });
    format!("swings {}, still after {}", swung(sway), if soonest == latest { format!("{soonest} s") } else { format!("{soonest} to {latest} s") })
}

/// How far something swings, in mm.
fn swung(mm: f64) -> String {
    if mm < 0.005 { "under 0.01 mm".to_owned() } else { format!("{} mm", about(mm)) }
}

/// The way something swings to and fro, by the axis it goes along most; `way` has length 1.
fn to_and_fro(way: [f64; 3]) -> String {
    let axis = (0..3).max_by(|a, b| way[*a].abs().total_cmp(&way[*b].abs())).unwrap_or(2);
    format!("{}{}", if way[axis].abs() < 0.9 { "mostly " } else { "" }, ["side to side", "front to back", "up and down"][axis])
}

/// A push, by what weighs as much.
fn as_heavy(newtons: f64) -> String {
    let grams = newtons / 9.81 * 1000.0;
    if grams < 1000.0 { format!("{} g", about(grams)) } else { format!("{} kg", about(grams / 1000.0)) }
}

/// What the server says of a search, as a sentence of the panel's own.
fn sentence(words: &str) -> String {
    let mut out = words.trim().to_owned();
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Lets `ms` milliseconds pass.
async fn pause(ms: i32) {
    let wait = js_sys::Promise::new(&mut |done, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(wait).await;
}

/// How far something bends, in mm.
fn bent(mm: f64) -> String {
    if mm < 0.005 { "under 0.01 mm".to_owned() } else { format!("{} mm", fmt((mm * 100.0).round() / 100.0)) }
}

/// What a rating is for, as the end of a sentence.
fn in_use(lasts: Lasts, warmth: f64, stakes: Stakes) -> String {
    let load = match lasts {
        Lasts::Moments => "a push or a pull of moments",
        Lasts::Hours => "a load of hours at a time",
        Lasts::Always => "a load that stays for years",
        Lasts::Often => "a load that comes and goes all day",
    };
    let stake = match stakes {
        Stakes::Little => "little at stake",
        Stakes::Normal => "normal stakes",
        Stakes::High => "high stakes",
        Stakes::People => "people at stake",
    };
    format!("{load}, up to {}\u{a0}°C, {stake}", fmt(warmth))
}

/// A row with a plain number: a formula is worked out before it is kept.
#[component]
fn Amount(label: &'static str, unit: &'static str, value: RwSignal<f64>, #[prop(default = 0.0)] min: f64, #[prop(default = 1.0)] step: f64) -> impl IntoView {
    view! {
        <div class="row">
            <span class="row-l">{label}</span>
            {amount("", label, unit, value, [min, f64::INFINITY], step)}
        </div>
    }
}

fn amount(label: &'static str, title: &'static str, unit: &'static str, value: RwSignal<f64>, [min, max]: [f64; 2], step: f64) -> impl IntoView {
    let s = store();
    view! {
        <NumField label title unit step value=Signal::derive(move || Some(Num::Val(value.get()))) on_commit=move |(n, _): (Num, bool)| {
            if let Ok(v) = s.env.with_untracked(|env| env.get(&n)) {
                value.set(v.clamp(min, max));
            }
        } />
    }
}

/// A row that chooses among named things, and says below what the chosen one means.
fn named<T: Copy + PartialEq + Send + Sync + 'static>(label: &'static str, names: &'static [(T, &'static str, &'static str)], value: RwSignal<T>) -> impl IntoView {
    let options: Vec<(String, String)> = names.iter().map(|n| (n.1.to_owned(), n.1.to_owned())).collect();
    let chosen = move || names.iter().find(|n| n.0 == value.get()).unwrap_or(&names[0]);
    view! {
        <div class="row">
            <span class="row-l">{label}</span>
            <Choice
                title=label
                options
                value=Signal::derive(move || chosen().1.to_owned())
                on_change=move |to: String| {
                    if let Some(n) = names.iter().find(|n| n.1 == to) {
                        value.set(n.0);
                    }
                }
            />
        </div>
        <p class="pane-note under">{move || chosen().2}</p>
    }
}

/// The button that waits for a click in the 3D view, and says where it landed; `unset` is what it says before.
fn spot(s: Store, unset: &'static str) -> impl IntoView {
    let toggle = move |_| {
        let on = !s.placing.get_untracked();
        s.placing.set(on);
        if on {
            s.mode.set(Mode::Model);
            // Where the panel floats over the view, it makes room for the click.
            if crate::breadth() == 0 {
                s.right_open.set(false);
            }
        }
    };
    view! {
        <div class="row">
            <span class="row-l">"Where"</span>
            <button type="button" class="btn small" aria-pressed=move || s.placing.get().to_string() on:click=toggle>
                {icon(icons::CROSSHAIR)}
                {move || match (s.placing.get(), s.placed.get()) {
                    (true, _) => "Click on the model…".to_owned(),
                    (_, Some(p)) => p.map(|v| fmt(v.round())).join(", "),
                    _ => unset.to_owned(),
                }}
            </button>
        </div>
    }
}

#[component]
pub fn Tests() -> impl IntoView {
    let s = store();
    let test = RwSignal::new(Test::Load);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let outcome = RwSignal::new(None::<Outcome>);
    let rev = Memo::new(move |_| s.watch(|st| st.rev));
    // The load: its weight, whether it sits on one point, how wide its foot is, the way it presses and what is held.
    let (kg, on_point, foot) = (s.load_kg, RwSignal::new(false), RwSignal::new(60.0));
    let (toward, hold) = (RwSignal::new("down".to_owned()), RwSignal::new("bottom".to_owned()));
    // How it is used: how long the load stays, the warmest it gets (typed, or one of the places), what is at stake, and what it is printed for.
    let (lasts, warmth, typed, stakes, purpose) = (RwSignal::new(Lasts::default()), RwSignal::new(25.0), RwSignal::new(false), RwSignal::new(Stakes::default()), RwSignal::new(Purpose::Strong));
    let (using, ways) = (RwSignal::new(false), RwSignal::new(false));
    // Another way to make it is being put in place.
    let applying = RwSignal::new(false);
    // Whether the bending is shown larger than true, and how many times larger it reads well under the weight shown.
    let (exaggerate, auto) = (RwSignal::new(true), RwSignal::new(1.0_f32));
    // Another weight is shown at once: everything a load does grows with it.
    Effect::new(move |_| {
        if let Some(now) = s.load_now.get()
            && let Some(by) = engine::with(|e| e.sim_weigh(&now))
        {
            auto.set(by);
        }
    });
    // The shake: what it carries, how far above where that stands its middle is, and the push. Where it stands and what is held are the load's.
    let (carries, above, push) = (RwSignal::new(0.0), RwSignal::new(0.0), s.shake_push);
    // Another push is shown at once: how far it swings grows with it.
    Effect::new(move |_| {
        let newtons = push.get();
        if newtons > 0.0
            && s.shake.with_untracked(|shown| shown.as_ref().is_some_and(|shown| shown.seen.push != newtons))
            && let Some(seen) = engine::with(|e| e.sim_push(newtons)).flatten()
        {
            s.shake.update(|shown| shown.iter_mut().for_each(|shown| shown.seen = seen));
        }
    });
    // Tipping: a weight put on it.
    let extra = RwSignal::new(0.0);
    // The fall: how it starts, the shove it gets and how long it is watched.
    let (joined, lift, lean_x, lean_y) = (RwSignal::new(true), RwSignal::new(0.0), RwSignal::new(0.0), RwSignal::new(0.0));
    let (shove, shove_to, seconds) = (RwSignal::new(0.0), RwSignal::new("right".to_owned()), RwSignal::new(3.0));
    // Making it lighter: whether its outline stays, the part that is meant where several were tested, the lighter shape once found, and why none was.
    let (outline, part) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let (lighter, spared) = (RwSignal::new(None::<Arc<Lighter>>), RwSignal::new(None::<String>));
    // The search under way: a number that tells it from the ones before, and the `State::rev` it looks at.
    let (search, sought) = (RwSignal::new(0_u32), RwSignal::new(None::<u64>));
    let searching = Memo::new(move |_| s.lighter.with(Option::is_some));
    // The search is the agent's and only watched here; and a number that tells what the agent ran from what it ran before.
    let (watched, shown_for) = (RwSignal::new(false), RwSignal::new(0_u32));
    // What the agent found is the agent's to use first: "Use it" waits a moment for it.
    let theirs_first = RwSignal::new(false);
    // The agent's tests wait while one of the user's own runs.
    Effect::new(move |_| s.test_busy.set(busy.get()));
    on_cleanup(move || s.test_busy.set(false));
    let clear = move || {
        s.stop_lighter();
        watched.set(false);
        lighter.set(None);
        spared.set(None);
        part.set(None);
        outcome.set(None);
        error.set(None);
        s.load.set(None);
        s.shake.set(None);
        s.playing.set(false);
        engine::with(|e| e.sim_clear());
    };
    // Whether the test as it is set takes a point of the model, for its weight or its push.
    let pointed = Memo::new(move |_| match test.get() {
        Test::Load | Test::Shake => on_point.get(),
        Test::Tip => extra.get() > 0.0,
        Test::Fall => shove.get() > 0.0,
    });
    // A point no test asks for is not shown or waited for.
    Effect::new(move |_| {
        if !pointed.get() {
            s.placing.set(false);
            s.placed.set(None);
        }
    });
    // What still has to be said before the test can run: a weight needs its place, a push has one of its own.
    let missing = move || {
        if test.get() == Test::Load && kg.get() <= 0.0 {
            Some("Say how heavy it is first.")
        } else if test.get() == Test::Shake && push.get() <= 0.0 {
            Some("Say how hard it is pushed first.")
        } else {
            // With nothing on it, the point is where it is pushed.
            let what = if test.get() == Test::Shake && carries.get() <= 0.0 { "Say where it is pushed first." } else { "Say where the weight goes first." };
            (pointed.get() && test.get() != Test::Fall && s.placed.with(Option::is_none)).then_some(what)
        }
    };
    // What a load test found goes to the 3D view and to the store, where the view's cards and this panel read it.
    let show_load = move |result: LoadResult, field: LoadField, request: LoadRequest| {
        auto.set(engine::with(|e| e.sim_load(field, &result, &request, s.load_map.get_untracked())).unwrap_or(1.0));
        exaggerate.set(true);
        // Other ways to make it are at hand where this one falls short.
        ways.set(matches!(result.verdict(), Verdict::Short | Verdict::IfItStays));
        s.load.set(Some(Arc::new(result)));
        outcome.set(Some(Outcome::Load(Box::new(request))));
    };
    // The same for a shake: the view plays the push and the letting go.
    let show_shake = move |result: ShakeResult, shapes: Vec<LoadField>, request: ShakeRequest| {
        // The way the push starts most is the one its numbers are of.
        let main = (0..result.swings.len()).max_by(|a, b| result.swings[*a].share.total_cmp(&result.swings[*b].share)).unwrap_or(0);
        let seen = engine::with(|e| e.sim_shake(shapes, &result, &request, main)).unwrap_or_default();
        exaggerate.set(true);
        s.shake.set(Some(Shaken { result: Arc::new(result), main, way: main, seen }));
        outcome.set(Some(Outcome::Shake(Box::new(request))));
    };
    let run = move || {
        let Some(path) = s.peek(|st| st.path.clone()) else { return };
        if busy.get_untracked() || (test.get_untracked() == Test::Load && kg.get_untracked() <= 0.0) || (test.get_untracked() == Test::Shake && push.get_untracked() <= 0.0) {
            return;
        }
        let (ids, values, at, which) = (s.sel.get_untracked(), s.pose.get_untracked(), s.placed.get_untracked(), test.get_untracked());
        let ask = match which {
            Test::Load => Ask::Load(LoadRequest {
                ids,
                kg: kg.get_untracked(),
                at: at.filter(|_| on_point.get_untracked()),
                foot: foot.get_untracked(),
                toward: way(&toward.get_untracked()),
                hold: Pick::Named(hold.get_untracked()),
                lasts: lasts.get_untracked(),
                warmth: warmth.get_untracked(),
                stakes: stakes.get_untracked(),
                // What the Print tab is set to, for what is chosen here.
                print: SliceChoices { purpose: purpose.get_untracked(), ..s.slice_choices.get_untracked() },
                compare: true,
            }),
            Test::Shake => {
                let (kg, at, up) = (carries.get_untracked(), at.filter(|_| on_point.get_untracked()), above.get_untracked());
                // Its middle is told only where it is not the point it stands on.
                let centre = at.filter(|_| kg > 0.0 && up != 0.0).map(|[x, y, z]| [x, y, z + up]);
                let print = SliceChoices { purpose: purpose.get_untracked(), ..s.slice_choices.get_untracked() };
                Ask::Shake(ShakeRequest { ids, kg, at, foot: foot.get_untracked(), centre, hold: Pick::Named(hold.get_untracked()), push: push.get_untracked(), print })
            }
            Test::Tip => Ask::Tip(TipRequest { ids, values, kg: extra.get_untracked(), at: at.filter(|_| extra.get_untracked() > 0.0) }),
            Test::Fall => {
                let push = Some(shove.get_untracked()).filter(|n| *n > 0.0).map(|newtons| Push { newtons, toward: way(&shove_to.get_untracked()), at, seconds: 0.5 });
                Ask::Fall(FallRequest { ids, joined: joined.get_untracked(), values, lift: lift.get_untracked(), lean: [lean_x.get_untracked(), lean_y.get_untracked()], push, seconds: seconds.get_untracked() })
            }
        };
        clear();
        busy.set(true);
        spawn_local(async move {
            let answer = ask.send().await;
            // The tab was left meanwhile, another project opened or another test chosen: nowhere to show it.
            if busy.try_set(false).is_some() || s.peek(|st| st.path != path).unwrap_or(true) || test.get_untracked() != which {
                return;
            }
            match answer {
                Ok(Found::Load(load)) => {
                    let (result, field, request) = *load;
                    show_load(result, field, request);
                }
                Ok(Found::Shake(shake)) => {
                    let (result, shapes, request) = *shake;
                    show_shake(result, shapes, request);
                }
                Ok(Found::Tip(result)) => {
                    engine::with(|e| e.sim_tip(result.clone()));
                    outcome.set(Some(Outcome::Tip(result)));
                }
                Ok(Found::Fall(result, frames)) => {
                    engine::with(|e| e.sim_fall(frames, result.bodies.iter().map(|b| b.id.clone()).collect()));
                    s.clock.set(0.0);
                    s.playing.set(true);
                    outcome.set(Some(Outcome::Fall(result)));
                }
                Err(e) => error.set(Some(e)),
            }
        });
    };
    let aged = move |made_of: u64| (rev.get() != Some(made_of)).then(|| view! { <p class="aged" role="status">{icon(icons::TRIANGLE_ALERT)}<span>"The model changed since this test. Run it again to test what you see."</span></p> });
    let name = move |id: &String| s.names(std::slice::from_ref(id));
    // Looks for a lighter shape of the one part `load` names, under its weight. The 3D view shows each shape tried in the part's place; what is found is shown as the load test it is.
    // `theirs` is a search the agent began, which is only watched: the part its shapes stand for, and its `LightenState::id`.
    let lighten = move |load: LoadRequest, theirs: Option<(String, String)>| {
        let (id, begun) = match theirs {
            Some((part, id)) => (part, Some(id)),
            None => {
                let [id] = &load.ids[..] else { return };
                if busy.get_untracked() || applying.get_untracked() || searching.get_untracked() {
                    return;
                }
                (id.clone(), None)
            }
        };
        let request = LightenRequest { load: load.clone(), strut: None, outline: outline.get_untracked() };
        let mine = search.get_untracked() + 1;
        search.set(mine);
        sought.set(None);
        spared.set(None);
        watched.set(begun.is_some());
        s.lighter.set(Some(Search { id: begun.clone().unwrap_or_default(), grams: [0.0; 2] }));
        spawn_local(async move {
            // Stopped, the tab left or another search begun: nobody waits for this one any more.
            let over = move || search.try_get_untracked() != Some(mine) || s.lighter.with_untracked(Option::is_none);
            let mut state = match &begun {
                Some(id) => net::get::<LightenState>(&format!("/api/lighten/{}", net::encode(id))).await,
                None => net::post("/api/lighten", &request).await,
            };
            let url = match &state {
                Ok(began) => {
                    let url = format!("/api/lighten/{}", net::encode(&began.id));
                    // It was stopped before the server said which search it is: it is told now.
                    if over() {
                        if begun.is_none() {
                            let _ = net::delete(&url).await;
                        }
                        return;
                    }
                    s.lighter.update(|search| search.iter_mut().for_each(|search| search.id.clone_from(&began.id)));
                    url
                }
                Err(_) => String::new(),
            };
            let mut shown = None::<String>;
            let found = loop {
                if over() {
                    return;
                }
                let now = match state {
                    Ok(now) => now,
                    Err(e) => break Err(e),
                };
                if sought.get_untracked() != Some(now.rev) {
                    sought.set(Some(now.rev));
                }
                if !now.running {
                    let at = OnlyAt { path: now.path, rev: now.rev };
                    break now.found.map(|found| (found, at)).ok_or_else(|| now.error.unwrap_or_else(|| "The search ended without an answer".to_owned()));
                }
                if let Some(shape) = now.shape.filter(|shape| shown.as_ref() != Some(shape)) {
                    // Only the last few shapes are kept: one that is gone by now was only missed.
                    if let Ok(bytes) = net::get_bytes(&format!("/api/test/load/{}", net::encode(&shape))).await
                        && let Some(field) = LoadField::decode(&bytes)
                    {
                        if over() {
                            return;
                        }
                        engine::with(|e| e.sim_shape(&id, field, load.kg));
                        s.lighter.update(|search| search.iter_mut().for_each(|search| search.grams = [now.before, now.grams]));
                    }
                    shown = Some(shape);
                }
                pause(300).await;
                state = net::get(&url).await;
            };
            let found = match found {
                Ok((found, at)) => {
                    let shape = net::get_bytes(&format!("/api/test/load/{}", net::encode(&found.load.id))).await;
                    if over() {
                        return;
                    }
                    shape.and_then(|bytes| LoadField::decode(&bytes).map(|field| (found, at, field)).ok_or_else(|| "The lighter shape could not be read".to_owned()))
                }
                Err(e) => Err(e),
            };
            match found {
                Ok((found, at, field)) => {
                    let Lightened { grams, was_rated, load: mut result, fix, notes } = found;
                    // What makes it is not in the model yet: the shape stands where the part is that it would be made of.
                    result.parts.iter_mut().for_each(|p| p.id.clone_from(&id));
                    lighter.set(Some(Arc::new(Lighter { kg: load.kg, grams, was_rated, fix, at, notes })));
                    if begun.is_some() {
                        theirs_first.set(true);
                        set_timeout(
                            move || {
                                theirs_first.try_set(false);
                            },
                            Duration::from_secs(3),
                        );
                    }
                    show_load(result, field, load);
                    s.lighter.set(None);
                }
                Err(e) => {
                    s.stop_lighter();
                    // Stopped by somebody else: that was asked for, like here.
                    if e != "stopped" {
                        spared.set(Some(sentence(&e)));
                    }
                }
            }
        });
    };
    // What the agent's search found is the agent's to use: once it has, the model it made is what is looked at.
    Effect::new(move |_| {
        if let Some(now) = rev.get()
            && watched.get_untracked()
            && lighter.with_untracked(|found| found.as_ref().is_some_and(|found| found.at.rev != now))
        {
            clear();
        }
    });
    // What the agent ran is shown as if it had been run here: the form says what it asked, and its answer is the result.
    Effect::new(move |_| {
        let Some(ran) = s.ran.get() else { return };
        s.ran.set(None);
        let which = if matches!(ran, Ran::Shaken(_)) { Test::Shake } else { Test::Load };
        if test.get_untracked() != which {
            test.set(which);
        }
        clear();
        let mine = shown_for.get_untracked() + 1;
        shown_for.set(mine);
        // What it stands on and is held by, which both tests ask. What the form has no word for stays as it was there; the result is told from the request itself.
        let stands = move |at: Option<[f64; 3]>, wide: f64, held: &Pick| {
            on_point.set(at.is_some());
            s.placed.set(at);
            foot.set(wide);
            if let Pick::Named(name) = held
                && HOLDS.iter().any(|h| h.0 == name)
            {
                hold.set(name.clone());
            }
        };
        // The objects it named are the selection.
        let chosen = move |ids: &[String]| {
            let ids: Vec<String> = s.peek(|st| ids.iter().filter(|id| st.doc.node(id).is_some()).cloned().collect()).unwrap_or_default();
            match ids.first() {
                Some(first) => {
                    s.select_in_tree(first, false);
                    s.select(ids.clone());
                }
                None => s.select(vec![]),
            }
            ids
        };
        let (load, id) = match ran {
            Ran::Tested(tested) => (tested.0, Err(tested.1)),
            Ran::Lightening(request, id) => {
                outline.set(request.outline);
                (request.load, Ok(id))
            }
            Ran::Shaken(shaken) => {
                let (asked, result) = *shaken;
                carries.set(asked.kg);
                stands(asked.at, asked.foot, &asked.hold);
                above.set(asked.at.zip(asked.centre).map_or(0.0, |(at, centre)| centre[2] - at[2]));
                push.set(asked.push);
                purpose.set(asked.print.purpose);
                chosen(&asked.ids);
                busy.set(true);
                return spawn_local(async move {
                    let shapes = shapes(&result).await;
                    // The tab was left meanwhile, or the agent ran another test, which counts.
                    if busy.try_set(false).is_some() || shown_for.get_untracked() != mine {
                        return;
                    }
                    match shapes {
                        Ok(shapes) => show_shake(result, shapes, asked),
                        Err(e) => error.set(Some(e)),
                    }
                });
            }
        };
        kg.set(load.kg);
        stands(load.at, load.foot, &load.hold);
        if let Some(way) = WAYS.iter().find(|w| w.2 == load.toward) {
            toward.set(way.0.to_owned());
        }
        lasts.set(load.lasts);
        stakes.set(load.stakes);
        purpose.set(load.print.purpose);
        warmth.set(load.warmth);
        typed.set(!PLACES.iter().any(|p| p.0 == load.warmth));
        let ids = chosen(&load.ids);
        match id {
            Ok(id) => {
                // Its shapes stand where the part is: the object at the top that it names, or the only one there is.
                let part = s
                    .peek(|st| match ids.first() {
                        Some(id) => std::iter::successors(Some(id.clone()), |id| st.doc.node(id).and_then(|n| n.parent.clone())).last(),
                        None => {
                            let mut tops = st.doc.children(None).filter(|n| !n.hidden && !n.locked);
                            tops.next().filter(|_| tops.next().is_none()).map(|n| n.id.clone())
                        }
                    })
                    .flatten()
                    .unwrap_or_default();
                lighten(load, Some((part, id)));
            }
            Err(result) => {
                busy.set(true);
                spawn_local(async move {
                    let field = net::get_bytes(&format!("/api/test/load/{}", net::encode(&result.id))).await.and_then(|bytes| LoadField::decode(&bytes).ok_or_else(|| "The loaded shape could not be read".to_owned()));
                    // The tab was left meanwhile, or the agent ran another test, which counts.
                    if busy.try_set(false).is_some() || shown_for.get_untracked() != mine {
                        return;
                    }
                    match field {
                        Ok(field) => show_load(result, field, load),
                        Err(e) => error.set(Some(e)),
                    }
                });
            }
        }
    });
    // Makes the model the lighter shape, as one undo step, and goes back to it.
    let use_it = move |found: Arc<Lighter>| {
        if applying.get_untracked() {
            return;
        }
        applying.set(true);
        s.ops_at("Make it lighter", found.fix.clone(), Some(found.at.clone()), move |s, done| {
            // The panel may be gone by now.
            let here = applying.try_set(false).is_none();
            if done.is_none() {
                return;
            }
            if here {
                clear();
            }
            // The part is the group of what it was and its openings now.
            if let Some(id) = found.fix.iter().find_map(|op| if let Op::Group { id: Some(id), .. } = op { Some(id) } else { None }) {
                s.select_in_tree(id, false);
            }
            let [was, now] = found.grams.map(grams);
            s.toast(ToastKind::Done, format!("Now {now}, not {was}. Undo takes it back."), Some(("Undo".into(), Callback::new(move |_| s.undo(false)))));
        });
    };
    // What the panel says while a lighter shape is looked for: the 3D view has the shapes.
    let looking = move || {
        view! {
            <div class="sliced">
                <p class="verdict">
                    <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>
                    <span>
                        "Looking for a lighter shape"
                        <small>
                            {move || match s.lighter.with(|search| search.as_ref().map(|search| search.grams)) {
                                Some([was, now]) if was > 0.0 => format!("{} → {} so far", grams(was), grams(now)),
                                _ => "Testing the part as it is".to_owned(),
                            }}
                        </small>
                    </span>
                </p>
                {move || {
                    sought.get().filter(|at| rev.get() != Some(*at)).map(|_| view! { <p class="aged" role="status">{icon(icons::TRIANGLE_ALERT)}<span>"The model changed since this search began. What it finds can't be used on what you see."</span></p> })
                }}
                <p class="pane-note">"The 3D view shows each shape it tries. Go on working if you like: leaving this tab or running another test stops it."</p>
                <button type="button" class="btn small block" on:click=move |_| s.stop_lighter()>{icon(icons::SQUARE)}"Stop"</button>
            </div>
        }
    };
    let pick = move |id: &String| {
        let id = id.clone();
        move |_: leptos::ev::MouseEvent| s.select_in_tree(&id, false)
    };
    // Motions that something kept from where they were pulled to, in their own unit: the test ran with them as far as they get.
    let halted = move |stopped: &[Contact]| {
        (!stopped.is_empty()).then(|| {
            let lines: Vec<String> = stopped
                .iter()
                .map(|c| {
                    let motion = s.peek(|st| st.doc.motion_of(&c.part).map(|m| (m.name.clone(), if m.kind == MotionKind::Turn { "°" } else { " mm" }))).flatten();
                    let (who, unit) = motion.unwrap_or_else(|| (name(&c.part), " mm"));
                    format!("{who} only gets to {}{unit}: {} is in the way.", tenth(c.value), name(&c.with))
                })
                .collect();
            view! { <p class="caution" role="status">{icon(icons::TRIANGLE_ALERT)}<span>{lines.join(" ")}" Tested there."</span></p> }
        })
    };
    let directions = move || WAYS.iter().map(|w| (w.0.to_owned(), w.1.to_owned())).collect::<Vec<_>>();
    let holds = move || HOLDS.iter().map(|h| (h.0.to_owned(), h.1.to_owned())).collect::<Vec<_>>();
    let laden = move || carries.get() > 0.0;
    let weighted = move || extra.get() > 0.0;
    let pushed = move || shove.get() > 0.0;
    // A filament chosen for the slice is what the parts are tested as: a material chosen here leaves that to Yard again.
    let free_material = move || {
        if s.slice_choices.with_untracked(|c| c.material.is_some()) {
            s.slice_choices.update(|c| c.material = None);
        }
    };
    // Walls and infill of what is tested: the purpose's, unless the slice is set otherwise. And whether it is.
    let inside = move || {
        let (infill, walls) = purpose.get().fill();
        s.slice_choices.with(|c| (listed(&[walls_words(c.walls.unwrap_or(walls)), infill_words(c.infill.unwrap_or(infill))]), c.walls.is_some() || c.infill.is_some()))
    };
    let purpose_name = move || PURPOSES.iter().find(|p| p.0 == purpose.get()).map_or("", |p| p.1);
    // What it is printed for, with the walls and infill that makes: the Print tab's, for what is chosen here.
    let printed_as = move || {
        let purposes: Vec<(String, String)> = PURPOSES.iter().map(|p| (p.1.to_owned(), p.1.to_owned())).collect();
        view! {
            <div class="row">
                <span class="row-l">"Printed as"</span>
                <Choice
                    title="What it is printed for"
                    options=purposes
                    value=Signal::derive(move || purpose_name().to_owned())
                    on_change=move |to: String| {
                        if let Some(p) = PURPOSES.iter().find(|p| p.1 == to) {
                            purpose.set(p.0);
                            // Walls and infill are what a purpose is: it chooses them anew.
                            if inside().1 {
                                s.slice_choices.update(|c| (c.walls, c.infill) = (None, None));
                            }
                        }
                    }
                />
            </div>
            <p class="pane-note under">
                {move || inside().0}
                {move || inside().1.then(|| view! { ", as set. "<button type="button" class="link" data-tip="Let the purpose decide again" on:click=move |_| s.slice_choices.update(|c| (c.walls, c.infill) = (None, None))>"Auto"</button> })}
            </p>
        }
    };
    // What is held still, for a load and for a shake.
    let held_at = move || {
        view! {
            <div class="row">
                <span class="row-l">"Held at"</span>
                <Choice title="What is held still" options=holds() value=hold on_change=move |v: String| hold.set(v) />
            </div>
            <Show when=move || hold.with(|h| h == "screws")>
                <p class="pane-note under">"Clamped at its screw holes, leaning on the wall behind."</p>
            </Show>
        }
    };
    let use_form = move || {
        let places: Vec<(String, String)> = PLACES.iter().map(|p| (fmt(p.0), p.1.to_owned())).chain([("other".to_owned(), "Other".to_owned())]).collect();
        view! {
            <button type="button" class="more" aria-expanded=move || using.get().to_string() on:click=move |_| using.update(|open| *open = !*open)>
                <span class="twist" class:open=move || using.get()>{icon(icons::CHEVRON_RIGHT)}</span>
                "In use"
            </button>
            <Show when=move || using.get() fallback=move || view! { <p class="pane-note">{move || format!("For {}. Printed as {}: {}.", in_use(lasts.get(), warmth.get(), stakes.get()), purpose_name(), inside().0)}</p> }>
                <div class="fine">
                    {named("How long", &LASTS, lasts)}
                    <div class="row">
                        <span class="row-l">"Warmth"</span>
                        <Choice
                            title="The warmest it gets"
                            options=places.clone()
                            value=Signal::derive(move || if typed.get() { "other".to_owned() } else { fmt(warmth.get()) })
                            on_change=move |to: String| {
                                // Only the places are numbers.
                                let place: Option<f64> = to.parse().ok();
                                typed.set(place.is_none());
                                if let Some(celsius) = place {
                                    warmth.set(celsius);
                                }
                            }
                        />
                        {move || typed.get().then(|| amount("", "The warmest it gets", "°C", warmth, [-60.0, 200.0], 5.0))}
                    </div>
                    {named("If it breaks", &STAKES, stakes)}
                    {printed_as()}
                </div>
            </Show>
        }
    };
    let form = move || match test.get() {
        Test::Load => view! {
            <Amount label="Weight" unit="kg" value=kg />
            <div class="row">
                <span class="row-l">"Pressing"</span>
                <Choice title="The way it presses" options=directions() value=toward on_change=move |v: String| toward.set(v) />
            </div>
            <div class="row">
                <span class="row-l">"On"</span>
                {move || view! { <Segmented label="Where it presses" options=vec![(false, if toward.with(|t| t == "down") { "Whole top" } else { "Whole side" }), (true, "A point")] value=on_point on_change=move |on: bool| on_point.set(on) /> }}
            </div>
            <Show when=move || on_point.get()>
                {spot(s, "Click in the view")}
                <Amount label="Foot width" unit="mm" value=foot min=1.0 />
            </Show>
            {held_at()}
            {use_form()}
        }
        .into_any(),
        Test::Shake => view! {
            <Amount label="Carries" unit="kg" value=carries step=0.1 />
            <p class="pane-note under">{move || if laden() { "What stands or hangs on it while it swings." } else { "Nothing but itself. Put in what it will hold: a camera, a screen, books." }}</p>
            // With nothing on it, the point is where it is pushed.
            <div class="row">
                <span class="row-l">{move || if laden() { "It stands" } else { "Pushed" }}</span>
                {move || {
                    let names = if laden() { ["Spread out", "On a point"] } else { ["Freest end", "A point"] };
                    view! { <Segmented label="Where that is" options=vec![(false, names[0]), (true, names[1])] value=on_point on_change=move |on: bool| on_point.set(on) /> }
                }}
            </div>
            <Show when=move || on_point.get()>
                {spot(s, "Click in the view")}
                <div class="row">
                    <span class="row-l">{move || if laden() { "Foot width" } else { "Hand width" }}</span>
                    {amount("", "How wide it stands or is pushed there", "mm", foot, [1.0, f64::INFINITY], 1.0)}
                </div>
                <Show when=laden>
                    <div class="row">
                        <span class="row-l">"Its middle"</span>
                        {amount("", "How far above that point its middle is", "mm", above, [f64::NEG_INFINITY, f64::INFINITY], 5.0)}
                        <span class="row-more">"above that"</span>
                    </div>
                    <p class="pane-note under">"A camera above its mount swings further: the height is a lever for the push."</p>
                </Show>
            </Show>
            {held_at()}
            <Amount label="Push" unit="N" value=push min=0.1 step=0.5 />
            <p class="pane-note under">{move || format!("{} {} weighs. It is pushed that hard, then let go.", if push.get() <= 2.5 { "A light touch: as hard as" } else { "As hard as" }, as_heavy(push.get()))}</p>
            {printed_as()}
        }
        .into_any(),
        Test::Tip => view! {
            <Amount label="Extra weight" unit="kg" value=extra />
            <Show when=weighted>{spot(s, "Click in the view")}</Show>
            <p class="pane-note">"Drawers and arms count where they are pulled to now."</p>
        }
        .into_any(),
        Test::Fall => view! {
            <div class="row">
                <span class="row-l">"Parts"</span>
                <Segmented label="How the parts hold" options=vec![(true, "Joined"), (false, "Loose")] value=joined on_change=move |on: bool| joined.set(on) />
            </div>
            <Amount label="Lifted" unit="mm" value=lift />
            <div class="row">
                <span class="row-l">"Leaning"</span>
                {amount("X", "Leaning about X", "°", lean_x, [-180.0, f64::INFINITY], 1.0)}
                {amount("Y", "Leaning about Y", "°", lean_y, [-180.0, f64::INFINITY], 1.0)}
            </div>
            <div class="row">
                <span class="row-l">"Push"</span>
                {amount("", "Push", "N", shove, [0.0, f64::INFINITY], 1.0)}
                <Choice title="The way it is pushed" options=directions() value=shove_to on_change=move |v: String| shove_to.set(v) />
            </div>
            <Show when=pushed>{spot(s, "At the top, or click")}</Show>
            <Amount label="Watch for" unit="s" value=seconds min=0.1 step=0.5 />
        }
        .into_any(),
    };
    let target = move || match s.sel.with(Vec::len) {
        0 => "On everything that is not locked.".to_owned(),
        1 => format!("On {}.", s.names(&s.sel.get())),
        n => format!("On the {n} selected."),
    };
    // Makes it another way and tests that: an edit of the model as one undo step, or walls and infill for this test and the slice.
    let make = move |way: Try| {
        if busy.get_untracked() || applying.get_untracked() {
            return;
        }
        if way.fix.is_empty() {
            s.slice_choices.update(|c| (c.walls, c.infill) = (way.walls.or(c.walls), way.infill.or(c.infill)));
            return run();
        }
        if way.fix.iter().any(|op| matches!(op, Op::Set { patch, .. } if patch.get("material").is_some())) {
            free_material();
        }
        applying.set(true);
        s.ops_told(format!("Make it another way: {}", way.what), way.fix, move |_, done| {
            // The panel may be gone by now.
            if applying.try_set(false).is_none() && done.is_some() {
                run();
            }
        });
    };
    let found = move || {
        // While a lighter shape is looked for, the 3D view shows the shapes and the panel only says so.
        if searching.get() {
            return Some(looking().into_any());
        }
        outcome.get().map(|outcome| match outcome {
            Outcome::Load(asked) => {
                // The result under the weight in the field: it follows the field without another test.
                let Some(r) = s.load_now.get() else { return ().into_any() };
                let (made_of, weight) = (r.rev, r.kg);
                let materials: Vec<(String, String)> = MATERIALS.iter().map(|m| (m.id.to_owned(), m.name.to_owned())).collect();
                let bend = move |on: bool| {
                    exaggerate.set(on);
                    engine::with(|e| e.sim_bend(on));
                };
                let percent = |share: f64| format!("{} %", (share * 100.0).round());
                let held = r.verdict();
                // A weight put on one point can slip, one that is spread can gather. Where that ends up has no name: only how far it is from where it was put.
                let put = if asked.at.is_some() { "where you put it" } else { "spread out" };
                let slip = r.slipped.as_ref().map(|slip| {
                    let moves = match asked.at {
                        Some(at) => {
                            let mm = (0..3).map(|i| (at[i] - slip.at[i]).powi(2)).sum::<f64>().sqrt();
                            format!("slips {} mm", if mm < 1.0 { "under 1".to_owned() } else { fmt(mm.round()) })
                        }
                        None => "sits all at the worst place tried".to_owned(),
                    };
                    (slip.rated, moves)
                });
                let verdict = match (held, r.rated, &slip) {
                    (Verdict::Enough, Some(kg), _) => {
                        // The other places are samples: the verdict says how many, not that they are all there are.
                        let places = match (r.tried.len(), asked.at.is_some()) {
                            (0, _) => String::new(),
                            (1, true) => ", here and at 1 other place tried".to_owned(),
                            (n, true) => format!(", here and at {n} other places tried"),
                            (1, false) => ", spread out and at 1 place tried".to_owned(),
                            (n, false) => format!(", spread out and at {n} places tried"),
                        };
                        view! { <p class="verdict ok">{icon(icons::CHECK)}<span>{format!("Rated for {} kg", about(kg))}<small>{format!("Enough for the {} kg asked{places}", fmt(weight))}</small></span></p> }.into_any()
                    }
                    (Verdict::IfItStays, Some(kg), Some((worst, moves))) => view! {
                        <p class="verdict warning">
                            {icon(icons::TRIANGLE_ALERT)}
                            <span>
                                {if asked.at.is_some() { "Only if the weight can't move" } else { "Only if the weight stays spread out" }}
                                <small>{format!("Rated for {} kg {put}, {} kg if it {moves}. You asked {} kg.", about(kg), rating(*worst, weight), fmt(weight))}</small>
                            </span>
                        </p>
                    }
                    .into_any(),
                    (Verdict::Unrated, ..) | (_, None, _) => view! { <p class="verdict error">{icon(icons::BAN)}<span>"Not rated"</span></p> }.into_any(),
                    (_, Some(kg), _) => view! { <p class="verdict error">{icon(icons::TRIANGLE_ALERT)}<span>{format!("Rated for {} kg, not {} kg", rating(kg, weight), fmt(weight))}</span></p> }.into_any(),
                };
                let caution = |words: String| view! { <p class="caution" role="status">{icon(icons::TRIANGLE_ALERT)}<span>{words}</span></p> };
                // A lighter shape that was found comes with what was not looked at.
                let found = lighter.get();
                let notes = found.iter().flat_map(|found| &found.notes).chain(&r.notes).cloned().map(caution).collect_view();
                // Under a rating that falls short, a slip is told apart only where it takes a good deal more off.
                let slips_short = slip.clone().filter(|slip| held == Verdict::Short && r.rated.is_some_and(|kg| slip.0 < 0.9 * kg));
                let slip_fact = slip.filter(|_| held != Verdict::IfItStays && slips_short.is_none());
                let to_worst = if asked.at.is_some() { ", to the worst place tried" } else { "" };
                let slips_short = slips_short.map(|(kg, moves)| caution(format!("If the weight {moves}{to_worst}: rated for {} kg.", rating(kg, weight))));
                let proof = r.proof.map(|p| {
                    let long = if p.hours < 1.0 { format!("{} minutes", fmt((p.hours * 60.0).round())) } else { format!("{} hours", fmt(p.hours)) };
                    view! { <p class="verdict">{icon(icons::ARROW_DOWN_TO_LINE)}<span>"Before use"<small>{format!("Load the real part with {} kg for {long}, in its place.", about(p.kg))}</small></span></p> }
                });
                // What it is, and what the rating was made of: a name, its value, and more of it for the tooltip.
                let mut facts: Vec<(String, String, Option<String>)> = Vec::new();
                if let Some(found) = &found {
                    let [was, now] = found.grams.map(grams);
                    facts.push(("Plastic".to_owned(), format!("{was} → {now}"), Some("As sliced, without supports: the part as it is, and the lighter shape.".to_owned())));
                }
                let breaks = r.breaks.map(about);
                facts.push((
                    "Breaks at".to_owned(),
                    format!("{} kg, short pull", if breaks[0] == breaks[1] { breaks[0].clone() } else { format!("{}–{}", breaks[0], breaks[1]) }),
                    Some("Loaded for a moment: a poor print of it, and a good one. In use it may carry only what it is rated for.".to_owned()),
                ));
                let gives = match r.how {
                    Break::Through => "The plastic itself",
                    Break::Layers => "The layers come apart",
                    Break::Infill => "The infill gives in",
                    Break::Bows => "Slender parts bow out",
                };
                facts.push(("What gives first".to_owned(), gives.to_owned(), None));
                let a = r.allowed;
                facts.push(("Yard counts on".to_owned(), format!("{} of the {} kg", percent(a.share()), breaks[0]), Some(format!("Of a poor print's strength, Yard's standard leaves {} for the time, {} for the warmth and {} for safety.", percent(a.time), percent(a.heat), percent(a.safety)))));
                if let Some((kg, moves)) = slip_fact {
                    facts.push(("If it slips".to_owned(), format!("rated for {} kg", rating(kg, weight)), Some(format!("If the weight {moves}{to_worst}."))));
                }
                // How far it bends now is among the numbers in the 3D view.
                if r.sag_later > r.sag * 1.005 {
                    facts.push(("Bend in the end".to_owned(), bent(r.sag_later), Some("Plastic under a load that stays goes on bending.".to_owned())));
                }
                for (i, screw) in r.screws.iter().enumerate() {
                    let which = if r.screws.len() == 1 { "Screw".to_owned() } else { format!("Screw {}", i + 1) };
                    let forces = listed(&[format!("{} N out", screw.pull.round()), format!("{} N across", screw.side.round())]);
                    facts.push((which, forces, Some(format!("At {}: what pulls it out of the wall, and what presses on it sideways.", screw.at.map(|v| fmt(v.round())).join(", ")))));
                }
                if let Some(p) = r.printing {
                    facts.push(("Printed with".to_owned(), listed(&[walls_words(p.walls), infill_words(p.infill)]), Some(format!("{} mm of solid plastic at its sides.", fmt((p.side * 100.0).round() / 100.0)))));
                }
                let change = move |id: String| {
                    move |to: String| {
                        free_material();
                        s.patch(&id, "Change material of", json!({ "material": to }));
                    }
                };
                // One part has its material in a row; several have a table, weakest first.
                let made = match r.parts.as_slice() {
                    [only] => view! {
                        <div class="row">
                            <span class="row-l">"Material"</span>
                            <Choice title="Material" options=materials.clone() value=Signal::stored(only.material.clone()) on_change=change(only.id.clone()) />
                        </div>
                    }
                    .into_any(),
                    parts => view! {
                        <table class="parts loads">
                            <thead><tr><th>"Part"</th><th>"Material"</th><th>"Used"</th></tr></thead>
                            <tbody>
                                {parts
                                    .iter()
                                    .map(|p| {
                                        view! {
                                            <tr>
                                                <td><button type="button" class="link" data-tip=name(&p.id) on:click=pick(&p.id)><span class="part-name">{name(&p.id)}</span></button></td>
                                                <td><Choice title="Material" options=materials.clone() value=Signal::stored(p.material.clone()) on_change=change(p.id.clone()) /></td>
                                                <td data-tip="Of what a poor print of it holds for a moment">{percent(p.used)}</td>
                                            </tr>
                                        }
                                    })
                                    .collect_view()}
                            </tbody>
                        </table>
                    }
                    .into_any(),
                };
                // Other ways to make it: those that carry more each with its button, the rest only told.
                // Each is rated where it carries least, so it is held against the least this one carries.
                let least = r.rated.map(|kg| r.slipped.as_ref().map_or(kg, |slip| slip.rated.min(kg)));
                let (more, less): (Vec<Try>, Vec<Try>) = r.tries.iter().cloned().partition(|way| least.is_none_or(|now| way.rated > now));
                let other_ways = (!r.tries.is_empty()).then(|| {
                    let list = move || {
                        ways.get().then(|| {
                            let rows = more
                                .iter()
                                .cloned()
                                .map(|way| {
                                    let holds = way.rated >= weight;
                                    let says = format!("Rated for {} kg{}", rating(way.rated, weight), if holds { "" } else { ", not enough" });
                                    view! {
                                        <li class="issue" class:ok=holds>
                                            <span class="issue-say">
                                                <span class="issue-ic">{icon(if holds { icons::CHECK } else { icons::X })}</span>
                                                <span class="issue-text"><strong>{way.what.clone()}</strong>{says}</span>
                                            </span>
                                            <button type="button" class="btn small" data-tip="Makes it so and tests again" disabled=move || busy.get() || applying.get() || rev.get() != Some(made_of) on:click=move |_| make(way.clone())>"Use"</button>
                                        </li>
                                    }
                                })
                                .collect_view();
                            let rest = (!less.is_empty()).then(|| format!("Would carry less: {}.", less.iter().map(|way| format!("{} {} kg", way.what, rating(way.rated, weight))).collect::<Vec<_>>().join(", ")));
                            view! {
                                <p class="pane-note">"Each rated at the worst place tried."</p>
                                <ul class="issues">{rows}</ul>
                                {rest.map(|rest| view! { <p class="pane-note">{rest}</p> })}
                            }
                        })
                    };
                    view! {
                        <button type="button" class="more" aria-expanded=move || ways.get().to_string() on:click=move |_| ways.update(|open| *open = !*open)>
                            <span class="twist" class:open=move || ways.get()>{icon(icons::CHEVRON_RIGHT)}</span>
                            "Other ways to make it"
                        </button>
                        {list}
                    }
                });
                // What is sliced is what was rated only once the Print tab is set to what was tested.
                let to_print = r.printing.is_some().then(|| {
                    let tested = asked.print.clone();
                    move || {
                        let tested = tested.clone();
                        let as_tested = move |c: &SliceChoices| SliceChoices { supports: c.supports, brim: c.brim, copies: c.copies, ..tested.clone() };
                        if s.slice_choices.with(|c| as_tested(c) == *c) {
                            view! { <p class="pane-note">"The Print tab is set as tested."</p> }.into_any()
                        } else {
                            view! { <button type="button" class="btn small block" data-tip="Sets the Print tab to what was tested here" on:click=move |_| s.slice_choices.update(|c| *c = as_tested(c))>{icon(icons::PRINTER)}"Print it as tested"</button> }.into_any()
                        }
                    }
                });
                let exaggerated = view! {
                    <div class="row">
                        <span class="row-l">"Exaggerate"</span>
                        <Segmented label="Exaggerate" options=vec![(false, "Off"), (true, "Auto")] value=exaggerate on_change=bend />
                        <Key icon=icons::PLAY label="Put the weight on again" on_click=move |_| bend(exaggerate.get_untracked()) />
                    </div>
                    <p class="pane-note">{move || if exaggerate.get() { format!("The bending is shown {} times larger than it is.", fmt(auto.get() as f64)) } else { "The bending is shown as large as it is.".to_owned() }}</p>
                };
                let facts = view! { <dl class="facts">{facts.into_iter().map(|(what, value, more)| view! { <dt>{what}</dt><dd data-tip=more>{value}</dd> }).collect_view()}</dl> };
                // The lighter shape: what was won, what it carries now, and whether the model becomes it.
                if let Some(found) = found {
                    let [was, now] = found.grams;
                    let won = format!("{} instead of {}. Rated for {} kg at the worst place tried, {} kg before: enough for the {} kg it was made for.", grams(now), grams(was), rating(r.least(), found.kg), about(found.was_rated), fmt(found.kg));
                    return view! {
                        <div class="sliced" class:stale=move || rev.get() != Some(made_of)>
                            {move || (rev.get() != Some(made_of)).then(|| view! { <p class="aged" role="status">{icon(icons::TRIANGLE_ALERT)}<span>"The model changed since this shape was found. Run the test again to make lighter what you see."</span></p> })}
                            <p class="verdict ok">{icon(FEATHER)}<span>{format!("{} % less plastic", fmt(((1.0 - now / was) * 100.0).round()))}<small>{won}</small></span></p>
                            // Another weight than it was made for may be too much for it.
                            {(held != Verdict::Enough).then_some(verdict)}
                            <p class="pane-note">{format!("For {}.", in_use(asked.lasts, asked.warmth, asked.stakes))}</p>
                            {notes}
                            {slips_short}
                            {proof}
                            {facts}
                            {to_print}
                            {exaggerated}
                            <div class="acts">
                                <button type="button" class="btn small primary" data-tip="Makes the model this shape, as one step that undo takes back" disabled=move || applying.get() || theirs_first.get() || rev.get() != Some(made_of) on:click=move |_| use_it(found.clone())>{icon(icons::CHECK)}"Use it"</button>
                                <button type="button" class="btn small" data-tip="Back to the model as it is" on:click=move |_| clear()>"Keep the old one"</button>
                            </div>
                            <p class="pane-note">"An estimate by Yard's standard: the trial on the real part decides."</p>
                        </div>
                    }
                    .into_any();
                }
                // What carries its weight with room to spare can give plastic away: one printed part at a time.
                let lighten_it = (held == Verdict::Enough && r.printing.is_some()).then(|| {
                    let ids: Vec<String> = r.parts.iter().map(|p| p.id.clone()).collect();
                    let several = ids.len() > 1;
                    let options: Vec<(String, String)> = [(String::new(), "Choose one".to_owned())].into_iter().chain(ids.iter().map(|id| (id.clone(), name(id)))).collect();
                    let load = LoadRequest { ids: Vec::new(), kg: weight, ..(*asked).clone() };
                    // The one part there is, or the one that was chosen.
                    let meant = move || if several { part.get().filter(|id| ids.contains(id)) } else { ids.first().cloned() };
                    let go = {
                        let meant = meant.clone();
                        move |_| {
                            if let Some(id) = meant() {
                                lighten(LoadRequest { ids: vec![id], ..load.clone() }, None);
                            }
                        }
                    };
                    view! {
                        {several.then(|| {
                            view! {
                                <div class="row">
                                    <span class="row-l">"Part"</span>
                                    <Choice title="The part to make lighter" options value=Signal::derive(move || part.get().unwrap_or_default()) on_change=move |id: String| part.set(Some(id).filter(|id| !id.is_empty())) />
                                </div>
                            }
                        })}
                        <button type="button" class="btn small block" disabled=move || busy.get() || applying.get() || rev.get() != Some(made_of) || meant().is_none() on:click=go>{icon(FEATHER)}"Make it lighter"</button>
                        {move || spared.get().map(caution)}
                        <p class="pane-note">
                            {format!("Takes away the plastic that {} kg does not need. The openings go straight through, so it prints without supports. About a minute.", fmt(weight))}
                            {several.then_some(" One part at a time: choose it first.")}
                        </p>
                        <Switch label="Keep its outline" tip="For a part that others touch: openings only inside it" on=outline on_change=move |on: bool| outline.set(on) />
                    }
                });
                view! {
                    <div class="sliced" class:stale=move || rev.get() != Some(made_of)>
                        {move || aged(made_of)}
                        {verdict}
                        <p class="pane-note">{format!("For {}.{}", in_use(asked.lasts, asked.warmth, asked.stakes), if held == Verdict::Enough { " Could the weight get elsewhere? Test that point too." } else { "" })}</p>
                        {notes}
                        {slips_short}
                        {proof}
                        {lighten_it}
                        {other_ways}
                        {facts}
                        {made}
                        {to_print}
                        {exaggerated}
                        <button type="button" class="btn small block" on:click=move |_| clear()>{icon(icons::SHAPE_BOX)}"Back to the model"</button>
                        <p class="pane-note">"An estimate by Yard's standard: the trial on the real part decides."</p>
                    </div>
                }
                .into_any()
            }
            Outcome::Shake(asked) => {
                // The result under the push in the field: it follows the field without another test.
                let Some(Shaken { result: r, main, way, seen }) = s.shake.get() else { return ().into_any() };
                let made_of = r.rev;
                let sway = r.sway * seen.push / r.push;
                let touch = if seen.push <= 2.5 { ", a light touch," } else { "" };
                // It is pushed where its load is, or where it gives most.
                let (place, carried) = match (asked.at, r.kg > 0.0) {
                    (Some(at), true) => {
                        let up = asked.centre.map_or(0.0, |centre| centre[2] - at[2]);
                        let middle = match up {
                            up if up > 0.0 => format!("Its middle {} mm above where it stands.", fmt(up.round())),
                            up if up < 0.0 => format!("Its middle {} mm below where it hangs.", fmt(-up.round())),
                            _ => "Its middle where it stands.".to_owned(),
                        };
                        ("at the middle of what it carries", Some(middle))
                    }
                    (None, true) => ("where it swings furthest", Some("Spread over everything that looks up.".to_owned())),
                    (Some(_), false) => ("at the point you chose", None),
                    (None, false) => ("where it swings furthest", None),
                };
                let mut facts: Vec<(&str, String, Option<String>)> = Vec::new();
                facts.push(("Pushed", format!("{} N, {}", fmt(seen.push), to_and_fro(r.toward)), Some(format!("As hard as {} weighs, {place}, the way it gives most.", as_heavy(seen.push)))));
                facts.push(("Carries", if r.kg > 0.0 { format!("{} kg", fmt(r.kg)) } else { "nothing".to_owned() }, carried));
                facts.push(("Itself", if r.own < 1.0 { grams(r.own * 1000.0) } else { format!("{} kg", about(r.own)) }, None));
                if let Some(p) = r.printing {
                    facts.push(("Printed with", listed(&[walls_words(p.walls), infill_words(p.infill)]), Some(format!("{} mm of solid plastic at its sides.", fmt((p.side * 100.0).round() / 100.0)))));
                }
                let notes = r.notes.iter().cloned().map(|words| view! { <p class="caution" role="status">{icon(icons::TRIANGLE_ALERT)}<span>{words}</span></p> }).collect_view();
                let show = move |seen: Option<crate::store::Swung>, to: usize| {
                    if let Some(seen) = seen {
                        s.shake.update(|shown| shown.iter_mut().for_each(|shown| (shown.way, shown.seen) = (to, seen)));
                    }
                };
                let bend = move |on: bool| {
                    exaggerate.set(on);
                    show(engine::with(|e| e.sim_larger(on)).flatten(), way);
                };
                // The ways it swings by itself, slowest first: each can be watched.
                let ways = (r.swings.len() > 1).then(|| {
                    let rows = r
                        .swings
                        .iter()
                        .enumerate()
                        .map(|(i, swing)| {
                            let percent = format!("{} %", (swing.share * 100.0).round());
                            let does = match swing.share {
                                _ if i == main => format!("What the push starts most: {percent} of it."),
                                share if share < 0.005 => "The push hardly starts it.".to_owned(),
                                _ => format!("{percent} of what the push does."),
                            };
                            view! {
                                <li class="issue">
                                    <button type="button" class="issue-go" aria-pressed=(i == way).to_string() on:click=move |_| show(engine::with(|e| e.sim_way(i)).flatten(), i)>
                                        <span class="issue-ic">{icon(if i == way { icons::EYE } else { ACTIVITY })}</span>
                                        <span class="issue-text"><strong>{format!("{} times a second, {}", about(swing.hz), to_and_fro(swing.way))}</strong>{does}</span>
                                    </button>
                                </li>
                            }
                        })
                        .collect_view();
                    view! {
                        <p class="pane-note">"The ways it swings by itself. Whatever shakes it at one of these paces makes it swing far. Pick one to watch it."</p>
                        <ul class="issues">{rows}</ul>
                    }
                });
                let slower = if seen.slower > 1.05 { format!("{} times slower", about(seen.slower)) } else { "at its own pace".to_owned() };
                // The push says how far it swings. How far another way goes depends on what shakes it: that one is only shown.
                let pushed = way == main;
                let shown = if !pushed {
                    format!("Shown {slower}, swinging steadily as when something shakes it at that pace. How far it goes then depends on how hard it is shaken.")
                } else if seen.larger > 1.0 {
                    format!("The swing is shown {} times larger than it is and {slower}. It dies down as it does at the soonest.", fmt(seen.larger))
                } else {
                    format!("The swing is shown as large as it is and {slower}. It dies down as it does at the soonest.")
                };
                view! {
                    <div class="sliced" class:stale=move || rev.get() != Some(made_of)>
                        {move || aged(made_of)}
                        <p class="verdict">{icon(ACTIVITY)}<span>{format!("It {}", swinging(sway, r.still))}<small>{format!("Pushed with {} N{touch} and let go. It swings {} times a second.", fmt(seen.push), about(r.hz))}</small></span></p>
                        {notes}
                        <dl class="facts">{facts.into_iter().map(|(what, value, more)| view! { <dt>{what}</dt><dd data-tip=more>{value}</dd> }).collect_view()}</dl>
                        {ways}
                        <div class="row">
                            <span class="row-l">{if pushed { "Exaggerate" } else { "Watch" }}</span>
                            {pushed.then(|| view! { <Segmented label="Exaggerate" options=vec![(false, "Off"), (true, "Auto")] value=exaggerate on_change=bend /> })}
                            {move || {
                                let on = s.playing.get();
                                let label = match (on, pushed) {
                                    (true, _) => "Hold it still",
                                    (_, true) => "Push it and let go again",
                                    _ => "Let it swing",
                                };
                                view! { <Key icon=if on { icons::PAUSE } else { icons::PLAY } label on_click=move |_| { engine::with(|e| e.sim_play(!on)); } /> }
                            }}
                        </div>
                        <p class="pane-note">{shown}</p>
                        <button type="button" class="btn small block" on:click=move |_| clear()>{icon(icons::SHAPE_BOX)}"Back to the model"</button>
                        <p class="pane-note">"An estimate. Three printed bars measured in a lab swung 3 to 25 % slower than worked out. How far prints sway was not measured: it may be about 1.8 times as far, or more. A wall or desk that gives adds to it."</p>
                    </div>
                }
                .into_any()
            }
            Outcome::Tip(r) => {
                let stands = r.margin >= 0.0;
                view! {
                    <div class="sliced" class:stale=move || rev.get() != Some(r.rev)>
                        {move || aged(r.rev)}
                        <p class=if stands { "verdict ok" } else { "verdict error" }>{icon(if stands { icons::CHECK } else { icons::TRIANGLE_ALERT })}{if stands { "Stands" } else { "Falls over by itself" }}</p>
                        {halted(&r.stopped)}
                        <dl class="facts">
                            <dt>"Weight"</dt>
                            <dd>{fmt((r.kg * 100.0).round() / 100.0)}" kg"</dd>
                            <dt>"Tips when leaned"</dt>
                            <dd>{tenth(r.angle)}"°"</dd>
                            <dt>"Tips when pushed"</dt>
                            <dd data-tip=format!("At the top, {} mm up", tenth(r.height))>{format!("{} N ({} kg)", tenth(r.push), fmt((r.push / 9.81 * 100.0).round() / 100.0))}</dd>
                            <dt>"Margin"</dt>
                            <dd>{tenth(r.margin)}" mm"</dd>
                        </dl>
                        <p class="pane-note">"The outline is what it stands on, the dot its centre of gravity, the arrow the push at the top that tips it most easily."</p>
                        <button type="button" class="btn small block" on:click=move |_| clear()>"Clear"</button>
                    </div>
                }
                .into_any()
            }
            Outcome::Fall(r) => {
                let end = r.seconds;
                let unsettled = r.bodies.iter().filter(|b| b.ended != Ended::Stayed).count();
                let toggle = move |_| {
                    // At the end, playing starts over.
                    if !s.playing.get_untracked() && s.clock.get_untracked() >= end - 0.02 {
                        s.clock.set(0.0);
                    }
                    s.playing.update(|on| *on = !*on);
                };
                // Only what did not stay is listed: a scene has many parts that do.
                let rows = r
                    .bodies
                    .iter()
                    .filter(|b| b.ended != Ended::Stayed)
                    .map(|b| {
                        let (tone, how) = match b.ended {
                            Ended::Stayed | Ended::Moved => ("", format!("Moved {} mm, still upright.", tenth(b.moved))),
                            Ended::Toppled => ("warning", format!("Toppled: {}° over, {} mm away.", b.turned.round(), tenth(b.moved))),
                            Ended::Fell => ("error", format!("Fell, {} mm from where it stood.", tenth(b.moved))),
                            Ended::Moving => ("warning", "Still moving when the time was up.".to_owned()),
                        };
                        let hit = (b.hit > 0.05).then(|| format!(" Hardest hit {} m/s{}.", fmt((b.hit * 100.0).round() / 100.0), b.hit_with.as_ref().map(|with| format!(" on {}", name(with))).unwrap_or_default()));
                        view! {
                            <li class=format!("issue {tone}")>
                                <button type="button" class="issue-go" on:click=pick(&b.id)>
                                    <span class="issue-ic">{icon(if tone.is_empty() { icons::INFO } else { icons::TRIANGLE_ALERT })}</span>
                                    <span class="issue-text"><strong>{name(&b.id)}</strong>{how}{hit}</span>
                                </button>
                            </li>
                        }
                    })
                    .collect_view();
                view! {
                    <div class="sliced" class:stale=move || rev.get() != Some(r.rev)>
                        {move || aged(r.rev)}
                        <div class="slider player">
                            {move || {
                                let on = s.playing.get();
                                view! { <Key icon=if on { icons::PAUSE } else { icons::PLAY } label=if on { "Pause" } else { "Play" } on_click=toggle /> }
                            }}
                            <input
                                type="range"
                                aria-label="Time"
                                min="0"
                                step="any"
                                max=end
                                prop:value=move || s.clock.get()
                                on:input=move |ev| {
                                    if let Ok(at) = event_target_value(&ev).parse::<f64>() {
                                        s.playing.set(false);
                                        s.clock.set(at);
                                    }
                                }
                            />
                            <output>{move || format!("{:.2} s", s.clock.get())}</output>
                            <Key icon=icons::ROTATE_CCW label="Play again from the start" on_click=move |_| {
                                s.clock.set(0.0);
                                s.playing.set(true);
                            } />
                        </div>
                        <p class=if unsettled == 0 { "verdict ok" } else { "verdict warning" }>
                            {icon(if unsettled == 0 { icons::CHECK } else { icons::TRIANGLE_ALERT })}
                            {match (unsettled, r.bodies.len()) {
                                (0, 1) => "It stayed where it was".to_owned(),
                                (0, _) => "Everything stayed where it was".to_owned(),
                                (1, 1) => "It did not stay where it was".to_owned(),
                                (k, n) => format!("{k} of {n} did not stay where they were"),
                            }}
                        </p>
                        {halted(&r.stopped)}
                        <ul class="issues">{rows}</ul>
                        {(unsettled > 0).then(|| match r.bodies.len() - unsettled {
                            0 => None,
                            1 => Some(view! { <p class="pane-note">"1 other stayed where it was."</p> }.into_any()),
                            n => Some(view! { <p class="pane-note">{n}" others stayed where they were."</p> }.into_any()),
                        })}
                        <button type="button" class="btn small block" on:click=move |_| clear()>{icon(icons::SQUARE)}"Stop"</button>
                    </div>
                }
                .into_any()
            }
        })
    };
    view! {
        <section class="group">
            <div class="row">
                <Segmented label="Test" options=vec![(Test::Load, "Load"), (Test::Shake, "Shake"), (Test::Tip, "Tip"), (Test::Fall, "Fall")] value=test on_change=move |to: Test| {
                    if test.get_untracked() != to {
                        test.set(to);
                        clear();
                    }
                } />
            </div>
            <p class="pane-note">{target}</p>
            {form}
            {move || missing().map(|why| view! { <p class="pane-note">{why}</p> })}
            <button type="button" class="btn primary block" disabled=move || busy.get() || applying.get() || missing().is_some() aria-busy=move || busy.get().to_string() on:click=move |_| run()>
                {move || match (busy.get(), test.get()) {
                    (true, _) => view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>"Testing…" }.into_any(),
                    (_, Test::Load) => view! { {icon(icons::ARROW_DOWN_TO_LINE)}"Test the load" }.into_any(),
                    (_, Test::Shake) => view! { {icon(ACTIVITY)}"Test how it swings" }.into_any(),
                    (_, Test::Tip) => view! { {icon(icons::ROTATE_3D)}"Test tipping" }.into_any(),
                    (_, Test::Fall) => view! { {icon(icons::PLAY)}"Let go" }.into_any(),
                }}
            </button>
            {move || error.get().map(|e| view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> })}
            {found}
            // Why a search of the agent's found nothing, where no test of the user's stands to say it under.
            {move || (outcome.with(Option::is_none) && !searching.get()).then(|| spared.get().map(|why| view! { <p class="caution" role="status">{icon(icons::TRIANGLE_ALERT)}<span>{why}</span></p> })).flatten()}
        </section>
    }
}
