//! What the agent does, shown while it happens: its edits one after the other as they came together, what it is busy with, and the tests it ran.
//! Nothing here reaches the document, and the user comes first: whatever he begins ends a playing with the state the server is at.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::Duration,
};

use glam::Vec3;
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::value::RawValue;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{Element, KeyboardEvent};
use yard_model::{Doc, LightenRequest, LoadRequest, LoadResult, ShakeRequest, ShakeResult, State, Verdict};

use crate::{
    engine, icons,
    store::{Mode, Playing, Ran, Side, Taken, fmt, store},
    testing::{rating, swinging},
    widgets::icon,
};

/// Milliseconds a step stays when nothing presses, and the least it stays when steps pile up.
const STEP: f64 = 450.0;
const QUICK: f64 = 70.0;
/// A batch is through in this time; what piled up behind another is through this long after the newest of it came.
const BATCH: f64 = 6000.0;
const BEHIND: f64 = 3000.0;
/// How long a step waits for its meshes, and how long when more waits behind it.
const MESHES: f64 = 1000.0;
const MESHES_QUICK: f64 = 250.0;
/// Further behind the server than this, the rest is not played.
const LATE: f64 = 9000.0;
/// What the agent is at shows only when it takes this long, and then stays this long to be read.
const SOON: f64 = 250.0;
const READ: f64 = 700.0;
/// How long a test of the agent's is offered.
const OFFER: u64 = 20;

/// One step of a batch, and when it came.
struct Step {
    label: String,
    ids: Vec<String>,
    /// Its place in the batch, and how many the batch has.
    at: usize,
    of: usize,
    state: Stage,
    came: f64,
}

/// A state as it came, read only when it is its turn: reading many at once would hold the view up.
enum Stage {
    Text(Box<RawValue>),
    Read(Box<State>),
}

enum Item {
    Step(Step),
    /// A state of the server's, as it came, and when.
    Real(String, f64),
}

#[derive(Default)]
struct Player {
    on: bool,
    /// What waits to be shown, in the order it came.
    queue: VecDeque<Item>,
    /// Counts up when a playing ends, so that its timers do nothing more.
    turn: u32,
    /// Counts the batches, for what is said of each once.
    batch: u32,
    /// When the batch being shown came, and the `State::rev` its steps have.
    began: f64,
    rev: Option<u64>,
}

thread_local! {
    static PLAYER: RefCell<Player> = RefCell::new(Player::default());
    /// What the agent is at: a number that tells one from the next, and when the pill came up.
    static DOING: Cell<(u32, f64)> = const { Cell::new((0, 0.0)) };
    static OFFERED: Cell<u32> = const { Cell::new(0) };
}

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(borrow)]
    live: Heard<'a>,
}

/// `yard_model::Watch`, with the states of a build left as text.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Heard<'a> {
    Build(#[serde(borrow)] Vec<Told<'a>>),
    Doing(String),
    Done,
    Tested(Box<(LoadRequest, LoadResult)>),
    Shaken(Box<(ShakeRequest, ShakeResult)>),
    Lightening(Box<LightenRequest>, String),
}

#[derive(Deserialize)]
struct Told<'a> {
    label: String,
    ids: Vec<String>,
    #[serde(borrow)]
    state: &'a RawValue,
}

/// The project a state is of, without reading the rest of it.
#[derive(Deserialize)]
struct Head {
    path: String,
}

/// Whether the agent's edits are being played.
pub fn playing() -> bool {
    PLAYER.with_borrow(|p| p.on)
}

fn typing() -> bool {
    document().active_element().is_some_and(|el| matches!(el.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT") || el.has_attribute("contenteditable"))
}

/// The user has something in his hands that a state from half-way would spoil. A field that only has the focus is not that: the Ask field has it
/// right after he asked for what is built now, and a key in it ends the playing before anything is made of what he types.
fn busy() -> bool {
    let s = store();
    s.sketch.with_untracked(Option::is_some) || s.carrying.with_untracked(Option::is_some) || crate::store::sending() || engine::with(|e| e.holding()).unwrap_or(false)
}

/// Nothing of his own is in the view or under way that a test of the agent's would take the place of.
fn free() -> bool {
    let s = store();
    !busy() && !typing() && !s.placing.get_untracked() && !s.test_busy.get_untracked() && s.lighter.with_untracked(Option::is_none) && !s.previewing.get_untracked() && s.mode.get_untracked() == Mode::Model
}

/// Takes a `{"live": …}` message.
pub fn watch(text: &str) -> serde_json::Result<()> {
    match serde_json::from_str::<Message>(text)?.live {
        Heard::Build(steps) => build(steps)?,
        Heard::Doing(what) => doing(Some(what)),
        Heard::Done => doing(None),
        Heard::Tested(test) => {
            // In the words of the verdict the panel gives.
            let words = match (test.1.verdict(), test.1.rated) {
                (Verdict::Unrated, _) | (_, None) => "Tested: not rated".to_owned(),
                (Verdict::Enough, Some(kg)) => format!("Tested: rated for {} kg", rating(kg, test.1.kg)),
                (Verdict::IfItStays, Some(kg)) => format!("Tested: rated for {} kg only if the weight stays put", rating(kg, test.1.kg)),
                (_, Some(kg)) => format!("Tested: rated for {} kg, not {} kg", rating(kg, test.1.kg), fmt(test.1.kg)),
            };
            ran(words, Ran::Tested(test));
        }
        Heard::Shaken(test) => ran(format!("Shaken: {}", swinging(test.1.sway, test.1.still)), Ran::Shaken(test)),
        Heard::Lightening(request, id) => ran("Looking for a lighter shape".to_owned(), Ran::Lightening(request, id)),
    }
    Ok(())
}

/// Takes a state of the server's: at once, or after what is being played.
pub fn state(text: String) -> serde_json::Result<()> {
    let s = store();
    if !playing() {
        s.receive(serde_json::from_str(&text)?);
        return Ok(());
    }
    // Another project: nothing of the last one is played on.
    if s.peek(|st| st.path.clone()) != Some(serde_json::from_str::<Head>(&text)?.path) {
        stop();
        s.receive(serde_json::from_str(&text)?);
        return Ok(());
    }
    PLAYER.with_borrow_mut(|p| p.queue.push_back(Item::Real(text, engine::now())));
    Ok(())
}

fn build(steps: Vec<Told>) -> serde_json::Result<()> {
    let s = store();
    let Some(last) = steps.last() else { return Ok(()) };
    let on = playing();
    // What he holds is his: the state that follows shows it all at once, as it did before.
    if !on && busy() {
        return Ok(());
    }
    // The last step is what it comes to: it says where the finished thing will be.
    let end: State = serde_json::from_str(last.state.get())?;
    if s.peek(|st| st.path != end.path).unwrap_or(true) {
        return Ok(());
    }
    let (came, of) = (engine::now(), steps.len());
    let mut finished = None::<[Vec3; 2]>;
    for ev in steps.iter().flat_map(|step| &step.ids).filter_map(|id| end.eval.get(id)).filter(|ev| ev.mesh.is_some()) {
        let (lo, hi) = (Vec3::from(ev.min.map(|v| v as f32)), Vec3::from(ev.max.map(|v| v as f32)));
        finished = Some(finished.map_or([lo, hi], |[a, b]| [a.min(lo), b.max(hi)]));
    }
    let mut end = Some(Box::new(end));
    PLAYER.with_borrow_mut(|p| {
        p.on = true;
        for (at, step) in steps.into_iter().enumerate() {
            let state = end.take_if(|_| at + 1 == of).map_or_else(|| Stage::Text(step.state.to_owned()), Stage::Read);
            p.queue.push_back(Item::Step(Step { label: step.label, ids: step.ids, at, of, state, came }));
        }
    });
    if !on {
        // Once, to where it will be; from there on the view is the user's.
        if let Some(finished) = finished {
            engine::with(|e| e.look_toward(finished));
        }
        next();
    }
    Ok(())
}

/// Which objects of a step are new, and which were there and changed: a group made of what was there has changed, it does not arrive.
fn arrivals(before: &Doc, after: &Doc, ids: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut new, mut changed) = (Vec::new(), Vec::new());
    for n in after.nodes.iter().filter(|n| before.node(&n.id).is_none()) {
        let gathers = after.nodes.iter().any(|c| c.parent.as_ref() == Some(&n.id) && before.node(&c.id).is_some());
        if gathers { &mut changed } else { &mut new }.push(n.id.clone());
    }
    changed.extend(ids.iter().filter(|id| before.node(id).is_some()).cloned());
    (new, changed)
}

/// Shows what is next: a step for its time, a state of the server's at once.
fn next() {
    loop {
        let now = engine::now();
        let (item, late) = PLAYER.with_borrow_mut(|p| {
            let newest = p.queue.iter().map(|item| match item {
                Item::Step(step) => step.came,
                Item::Real(_, came) => *came,
            });
            let late = newest.fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))).is_some_and(|came| now - came > LATE);
            (p.queue.pop_front(), late)
        });
        let s = store();
        match item {
            None => return stop(),
            Some(item) if late => {
                PLAYER.with_borrow_mut(|p| p.queue.push_front(item));
                return skip();
            }
            Some(Item::Real(text, _)) => {
                let Ok(state) = serde_json::from_str::<State>(&text) else { continue };
                // The state a batch came to is what its last step showed: it only says what was done.
                let played = PLAYER.with_borrow(|p| p.rev == Some(state.rev));
                s.take(state, if played { Taken::Played } else { Taken::Fresh });
            }
            Some(Item::Step(step)) => {
                let state = match step.state {
                    Stage::Read(state) => *state,
                    Stage::Text(text) => match serde_json::from_str::<State>(text.get()) {
                        Ok(state) => state,
                        Err(_) => continue,
                    },
                };
                let (new, changed) = s.peek(|before| arrivals(&before.doc, &state.doc, &step.ids)).unwrap_or_default();
                let (turn, batch) = PLAYER.with_borrow_mut(|p| {
                    if step.at == 0 {
                        (p.batch, p.began) = (p.batch + 1, step.came);
                    }
                    p.rev = Some(state.rev);
                    (p.turn, p.batch)
                });
                s.building.set(Some(Playing { label: step.label, at: step.at, of: step.of, batch }));
                s.take(state, Taken::Step);
                engine::with(|e| {
                    e.sync();
                    e.arrive(new, &changed);
                });
                return wait(turn, now);
            }
        }
    }
}

/// How long the step that is shown stays, and how long it may wait for its meshes: less of both when more has piled up behind it.
fn pace(p: &Player, now: f64) -> (f64, f64) {
    let steps = 1 + p.queue.iter().filter(|item| matches!(item, Item::Step(_))).count();
    // Whatever came after the state this batch ends with: another batch, or a state by itself, like an undo.
    let behind = p.queue.iter().skip_while(|item| matches!(item, Item::Step(_))).skip(1).map(|item| match item {
        Item::Step(step) => step.came,
        Item::Real(_, came) => *came,
    });
    match behind.fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))) {
        Some(newest) => (((newest + BEHIND - now) / steps as f64).clamp(QUICK, STEP), MESHES_QUICK),
        None => (((p.began + BATCH - now) / steps as f64).clamp(QUICK, STEP), MESHES),
    }
}

/// Waits for the meshes of the step that is shown, then leaves it its time.
fn wait(turn: u32, since: f64) {
    let now = engine::now();
    let Some((stay, meshes)) = PLAYER.with_borrow(|p| (p.turn == turn && p.on).then(|| pace(p, now))) else { return };
    if now - since < meshes && !engine::with(|e| e.ready()).unwrap_or(true) {
        return set_timeout(move || wait(turn, since), Duration::from_millis(40));
    }
    set_timeout(
        move || {
            if PLAYER.with_borrow(|p| p.turn == turn && p.on) {
                next();
            }
        },
        Duration::from_millis(stay as u64),
    );
}

/// The playing is over: what is shown is what there is.
fn stop() {
    PLAYER.with_borrow_mut(|p| {
        p.on = false;
        p.turn += 1;
        p.queue.clear();
        p.rev = None;
    });
    let s = store();
    if s.building.with_untracked(Option::is_some) {
        s.building.set(None);
    }
    engine::with(|e| e.arrived());
}

/// Ends the playing at once with the state the server is at. What the user does next is done to that.
pub fn skip() {
    let Some(mut queue) = PLAYER.with_borrow_mut(|p| p.on.then(|| std::mem::take(&mut p.queue))) else { return };
    stop();
    // The newest that came is where the server is: a state of its own, or the last step of a batch, which is that state.
    let state = match queue.pop_back() {
        Some(Item::Real(text, _)) => serde_json::from_str::<State>(&text).ok(),
        Some(Item::Step(step)) => match step.state {
            Stage::Read(state) => Some(*state),
            Stage::Text(text) => serde_json::from_str::<State>(text.get()).ok(),
        },
        // Nothing waited: the step that is shown was the last.
        None => None,
    };
    if let Some(state) = state {
        store().take(state, Taken::Played);
    }
    engine::with(|e| e.sync());
}

/// What the agent is at, or `None` when it is done with it.
fn doing(what: Option<String>) {
    let s = store();
    let (turn, shown) = DOING.get();
    let turn = turn + 1;
    DOING.set((turn, shown));
    let mine = move || DOING.get().0 == turn;
    match what {
        // The pill is up from what it did just before: it only says something else.
        Some(what) if s.doing.with_untracked(Option::is_some) => s.doing.set(Some(what)),
        Some(what) => set_timeout(
            move || {
                if mine() {
                    DOING.set((turn, engine::now()));
                    s.doing.set(Some(what));
                }
            },
            Duration::from_millis(SOON as u64),
        ),
        None if s.doing.with_untracked(Option::is_none) => {}
        None => set_timeout(
            move || {
                if mine() {
                    s.doing.set(None);
                }
            },
            Duration::from_millis((shown + READ - engine::now()).max(0.0) as u64),
        ),
    }
}

/// A test or a search the agent ran: shown as if the user had run it, or only offered while he is in the middle of something.
fn ran(words: String, ran: Ran) {
    let s = store();
    if free() {
        s.tell(format!("Agent · {words}"));
        return show(ran);
    }
    let turn = OFFERED.get() + 1;
    OFFERED.set(turn);
    s.offer.set(Some((words, ran)));
    set_timeout(
        move || {
            if OFFERED.get() == turn {
                s.offer.set(None);
            }
        },
        Duration::from_secs(OFFER),
    );
}

/// Opens the Simulate tab on what the agent ran. The tab takes it from there.
fn show(ran: Ran) {
    let s = store();
    OFFERED.set(OFFERED.get() + 1);
    s.offer.set(None);
    s.placing.set(false);
    s.previewing.set(false);
    s.view(Mode::Model);
    s.side.set(Side::Simulate);
    s.right_open.set(true);
    s.ran.set(Some(ran));
}

/// Lets the user's hands come first: a press outside the 3D view or a key that is not for looking around ends a playing before anything is made of it.
/// The 3D view tells a press that takes hold of something from one that turns the camera by itself.
pub fn guard() {
    let press = Closure::<dyn FnMut(web_sys::Event)>::new(|ev: web_sys::Event| {
        if playing() && !ev.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|el| el.closest("canvas, .live").ok().flatten().is_some()) {
            skip();
        }
    });
    let key = Closure::<dyn FnMut(KeyboardEvent)>::new(|ev: KeyboardEvent| {
        if !playing() {
            return;
        }
        let key = ev.key();
        // W, A, S and D move the view, the space bar pans it with the pointer.
        let looks = !typing() && !ev.meta_key() && !ev.ctrl_key() && matches!(key.to_lowercase().as_str(), "w" | "a" | "s" | "d" | " ");
        if !looks && !matches!(key.as_str(), "Shift" | "Meta" | "Control" | "Alt" | "CapsLock") {
            skip();
        }
    });
    let window = window();
    let _ = window.add_event_listener_with_callback_and_bool("pointerdown", press.as_ref().unchecked_ref(), true);
    let _ = window.add_event_listener_with_callback_and_bool("keydown", key.as_ref().unchecked_ref(), true);
    press.forget();
    key.forget();
}

/// The agent's pill at the top of the view: the step it is at with a way past the rest, what it is busy with, or a test of its own on offer.
#[component]
pub fn Pill() -> impl IntoView {
    let s = store();
    let building = Memo::new(move |_| s.building.with(Option::is_some));
    let busy = Memo::new(move |_| s.doing.with(Option::is_some));
    move || {
        if building.get() {
            // The words change with every step: a screen reader is told of the batch once, beside this.
            view! {
                <span class="note agent live" aria-live="off">
                    {icon(icons::BOT)}
                    <span class="live-words">{move || s.building.with(|p| p.as_ref().map(|p| p.label.clone()))}</span>
                    <span class="live-count">{move || s.building.with(|p| p.as_ref().map(|p| format!("{} of {}", p.at + 1, p.of)))}</span>
                    <button type="button" class="link" data-tip="Show it finished" on:click=move |_| skip()>"Skip"</button>
                </span>
            }
            .into_any()
        } else if busy.get() {
            view! {
                <span class="note agent live">
                    <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>
                    <span class="live-words">{move || s.doing.get().map(|what| format!("{what}…"))}</span>
                </span>
            }
            .into_any()
        } else {
            s.offer
                .get()
                .map(|(words, ran)| {
                    view! {
                        <span class="note agent live">
                            {icon(icons::BOT)}
                            <span class="live-words">{words}</span>
                            <button type="button" class="link" data-tip="Opens it under Simulate" on:click=move |_| show(ran.clone())>"Show"</button>
                        </span>
                    }
                })
                .into_any()
        }
    }
}
