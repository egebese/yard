//! The Simulate tab: the document's motions, pulled by slider or in the 3D view and checked for what they run into, with the tests under them.
//! A pose is only looked at: leaving the tab puts everything back.

use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

use glam::Vec3;
use leptos::{prelude::*, task::spawn_local};
use yard_model::{Contact, Motion, MotionKind, Num, Op, Run, SimulateRequest, Simulation, Values};

use crate::{
    engine, icons, net,
    print::FOLD,
    store::{Mode, Store, fmt, store},
    widgets::{Choice, Key, NumField, Segmented, Switch, TextField, icon},
};

#[component]
pub fn Simulate() -> impl IntoView {
    let s = store();
    let put_back = move || {
        s.unpose();
        engine::with(|e| e.sim_leave());
    };
    let sketching = Memo::new(move |_| s.sketch.with(Option::is_some));
    Effect::new(move |_| {
        if sketching.get() {
            put_back();
        }
    });
    on_cleanup(put_back);
    // Another project starts the tab afresh, and so does coming back from a sketch.
    let path = Memo::new(move |_| s.watch(|st| st.path.clone()));
    // Many motions make a long list: the tests get the panel to themselves, and both keep what they hold while the other shows.
    let testing = RwSignal::new(false);
    // What the agent ran is shown among the tests.
    Effect::new(move |_| {
        if s.ran.with(Option::is_some) {
            testing.set(true);
        }
    });
    view! {
        {move || match (path.get(), sketching.get()) {
            (None, _) => ().into_any(),
            (_, true) => view! { <p class="pane-none">"Posing and testing wait while a sketch is drawn."</p> }.into_any(),
            _ => view! {
                <div class="sim-parts">
                    <Segmented label="Part" options=vec![(false, "Motion"), (true, "Tests")] value=testing on_change=move |on: bool| testing.set(on) />
                </div>
                <div class="sim-part" class:away=move || testing.get()><Motions /></div>
                <div class="sim-part" class:away=move || !testing.get()><crate::testing::Tests /></div>
            }
            .into_any(),
        }}
    }
}

/// What the server found for a pose.
struct Checked {
    rev: u64,
    values: Values,
    answer: Result<Simulation, String>,
}

/// One stretch of a played motion.
struct Leg {
    motion: String,
    from: f64,
    to: f64,
    millis: f64,
}

/// Motions being played: the stretches still to go, the first of them since `start`.
struct Playing {
    legs: Vec<Leg>,
    start: f64,
    /// Tells this play from the one before, whose last frame may still be on its way.
    turn: u32,
}

/// What the motions' cards share.
#[derive(Clone, Copy)]
struct Shared {
    rev: Memo<Option<u64>>,
    result: RwSignal<Option<Checked>>,
    play: RwSignal<Option<Playing>>,
    /// The motion whose fields are open.
    editing: RwSignal<Option<String>>,
    /// The answer at hand is for the document and the pose as they are.
    settled: Memo<bool>,
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// Whether two poses differ in nothing but `motion`: what a run of it found in one holds in the other.
fn same_but(a: &Values, b: &Values, motion: &str) -> bool {
    let at = |values: &Values, id: &str| values.get(id).copied().unwrap_or(0.0);
    a.keys().chain(b.keys()).filter(|id| *id != motion).all(|id| at(a, id) == at(b, id))
}

/// Whether a contact is on the way to the motion's `to`, or else to its `from`.
fn on_way(run: &Run, c: &Contact, out: bool) -> bool {
    if c.value == 0.0 { run.free[out as usize] == 0.0 } else { (c.value > 0.0) == out }
}

fn tenth(v: f64) -> String {
    fmt((v * 10.0).round() / 10.0)
}

/// A line for each way it goes, "Slides 189 of 230 mm. Hits Keyboard.", and whether something stops it there.
fn told(s: Store, run: &Run, turns: bool) -> Vec<(String, bool)> {
    let unit = if turns { "°" } else { " mm" };
    let mut lines = Vec::new();
    for (free, end) in [(run.free[1], run.to), (run.free[0], run.from)] {
        if end == 0.0 {
            continue;
        }
        let lead = if !lines.is_empty() {
            "The other way: "
        } else if turns {
            "Turns "
        } else {
            "Slides "
        };
        let blocked = (end - free).abs() >= 0.05;
        let how = if blocked {
            let hit = run.hits.iter().find(|c| on_way(run, c, end > 0.0));
            format!("{} of {}{unit}. Hits {}.", tenth(free.abs()), tenth(end.abs()), hit.map_or("something".to_owned(), |c| s.names(std::slice::from_ref(&c.with))))
        } else {
            format!("the full {}{unit}.", tenth(end.abs()))
        };
        lines.push((format!("{lead}{how}"), blocked));
    }
    lines
}

impl Shared {
    fn stop(self) {
        if self.play.with_untracked(Option::is_some) {
            self.play.set(None);
        }
    }

    /// Plays motions one after the other: out to where each stops, back to its other end, and to where it was.
    fn begin(self, which: &[String]) {
        let s = store();
        let legs: Vec<Leg> = self.result.with_untracked(|r| {
            let Some(Checked { answer: Ok(sim), .. }) = r else { return vec![] };
            let mut legs = Vec::new();
            for run in which.iter().filter_map(|id| sim.runs.iter().find(|r| r.motion == *id)) {
                let now = s.pose.with_untracked(|p| p.get(&run.motion).copied().unwrap_or(0.0));
                let span = (run.to - run.from).max(1e-9);
                for stretch in [now, run.free[1], run.free[0], now].windows(2).filter(|w| w[0] != w[1]) {
                    legs.push(Leg { motion: run.motion.clone(), from: stretch[0], to: stretch[1], millis: 300.0 + 900.0 * (stretch[1] - stretch[0]).abs() / span });
                }
            }
            legs
        });
        if legs.is_empty() {
            return;
        }
        let turn = self.play.with_untracked(|p| p.as_ref().map_or(0, |p| p.turn)) + 1;
        self.play.set(Some(Playing { legs, start: engine::now(), turn }));
        step(self.play, turn);
    }
}

/// Moves the play on by a frame, and asks for the next while there is more of it.
fn step(play: RwSignal<Option<Playing>>, turn: u32) {
    request_animation_frame(move || {
        let s = store();
        let now = engine::now();
        // Nothing when it was stopped, another began, or the tab is gone.
        let done = play.try_with_untracked(|p| {
            let p = p.as_ref().filter(|p| p.turn == turn)?;
            let leg = p.legs.first()?;
            let t = ((now - p.start) / leg.millis).clamp(0.0, 1.0);
            s.pull(&leg.motion, if t < 1.0 { leg.from + (leg.to - leg.from) * smooth(t) } else { leg.to });
            Some(t >= 1.0)
        });
        let Some(Some(done)) = done else { return };
        if done {
            play.update(|p| {
                if let Some(playing) = p {
                    playing.legs.remove(0);
                    playing.start = now;
                    if playing.legs.is_empty() {
                        *p = None;
                    }
                }
            });
        }
        step(play, turn);
    });
}

#[component]
fn Motions() -> impl IntoView {
    let s = store();
    let rev = Memo::new(move |_| s.watch(|st| st.rev));
    // The cards are made anew only when motions come or go, so a field keeps focus while it is edited.
    let ids = Memo::new(move |_| s.watch(|st| st.doc.motions.iter().map(|m| m.id.clone()).collect::<Vec<_>>()).unwrap_or_default());
    let ranges = Memo::new(move |_| s.watch(|st| s.env.with(|env| st.doc.motions.iter().filter_map(|m| Some((m.id.clone(), m.range(env).ok()?))).collect::<BTreeMap<_, _>>())).unwrap_or_default());
    let result = RwSignal::new(None::<Checked>);
    let play = RwSignal::new(None::<Playing>);
    let editing = RwSignal::new(None::<String>);
    // Whether the many pairs taken for joined are listed. Kept here: the list is made anew with every answer.
    let pairs_open = RwSignal::new(false);
    let settled = Memo::new(move |_| result.with(|r| r.as_ref().is_some_and(|c| Some(c.rev) == rev.get() && s.pose.with(|p| *p == c.values))));
    let shared = Shared { rev, result, play, editing, settled };
    // The pose that was asked about last, and the wait before the next is.
    let asked = StoredValue::new(None::<(u64, Values)>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    on_cleanup(move || {
        if let Some(timer) = timer.try_get_value().flatten() {
            timer.clear();
        }
    });
    // A change of the document ends a play: what it was going by no longer holds.
    Effect::new(move |_| {
        rev.track();
        shared.stop();
    });
    // The pose stays within the travel the document gives each motion.
    Effect::new(move |_| {
        let ranges = ranges.get();
        if s.pose.with_untracked(|p| p.iter().any(|(id, v)| ranges.get(id).is_none_or(|[lo, hi]| v < lo || v > hi))) {
            s.pose.update(|p| {
                p.retain(|id, v| {
                    ranges.get(id).is_some_and(|[lo, hi]| {
                        *v = v.clamp(*lo, *hi);
                        *v != 0.0
                    })
                })
            });
        }
    });
    // Once the pose has settled, asks what every motion runs into from there.
    Effect::new(move |_| {
        let (rev, pose) = (rev.get(), s.pose.get());
        let waits = play.with(Option::is_some) || ids.with(Vec::is_empty);
        if let Some(timer) = timer.get_value() {
            timer.clear();
        }
        let Some(rev) = rev.filter(|_| !waits) else { return };
        if asked.with_value(|a| a.as_ref().is_some_and(|(r, p)| *r == rev && *p == pose)) {
            return;
        }
        let ask = move || {
            asked.set_value(Some((rev, pose.clone())));
            spawn_local(async move {
                let answer = net::post::<Simulation>("/api/simulate", &SimulateRequest { values: pose.clone() }).await;
                // The tab is gone, or a newer pose has been asked about since.
                if asked.try_with_value(|a| a.as_ref().is_some_and(|(r, p)| *r == rev && *p == pose)) == Some(true) {
                    result.set(Some(Checked { rev, values: pose, answer }));
                }
            });
        };
        timer.set_value(set_timeout_with_handle(ask, Duration::from_millis(250)).ok());
    });
    Effect::new(move |_| {
        let clash: HashSet<String> = result.with(|r| match r {
            Some(Checked { answer: Ok(sim), .. }) if settled.get() => sim.overlaps.iter().flat_map(|c| [c.part.clone(), c.with.clone()]).collect(),
            _ => HashSet::new(),
        });
        engine::with(|e| e.sim_clash(clash));
    });
    Effect::new(move |_| {
        let motion = editing.get();
        engine::with(|e| e.sim_edit(motion));
    });
    let add = move || {
        let ids = s.sel.get_untracked();
        let Some([lo, hi]) = engine::with(|e| e.bounds(&ids)).flatten() else { return s.info("Select what moves, then add a motion for it") };
        let size = hi - lo;
        // Along the longer side on the bed; what runs front to back comes out to the front.
        let (axis, reach) = if size.x > size.y { ([1.0, 0.0, 0.0], size.x) } else { ([0.0, -1.0, 0.0], size.y) };
        let id = s.peek(|st| (1..).map(|i| format!("motion-{i}")).find(|id| st.doc.motion(id).is_none())).flatten().unwrap_or_else(|| "motion-1".into());
        let name = s.names(&ids[..1]);
        let motion = Motion { id: id.clone(), name: name.clone(), ids, kind: MotionKind::Slide, axis, at: [0.0; 3], from: Num::ZERO, to: Num::Val((reach as f64).round().max(1.0)), on: None, held: false };
        s.ops_then(format!("Add motion {name}"), vec![Op::Motion { motion }], move |_, _| {
            let _ = editing.try_set(Some(id));
        });
    };
    let nothing = move || s.sel.with(Vec::is_empty);
    let contact = move |c: &Contact, text: String| {
        let (part, with, at) = (c.part.clone(), c.with.clone(), c.at);
        view! {
            <li class="issue error">
                <button type="button" class="issue-go" data-tip="Show where" on:click=move |_| show(s, &with, at)>
                    <span class="issue-ic">{icon(icons::CIRCLE_ALERT)}</span>
                    <span class="issue-text"><strong>{s.names(std::slice::from_ref(&part))}</strong>{text}</span>
                </button>
            </li>
        }
    };
    // Pairs taken for joined are not followed. Said as a warning: a real hit between them goes unseen.
    let taken = move |pairs: &[[String; 2]]| {
        let n = pairs.len();
        if n == 0 {
            return None;
        }
        let label = |[a, b]: &[String; 2]| format!("{} and {}", s.names(std::slice::from_ref(a)), s.names(std::slice::from_ref(b)));
        let row = |pair: &[String; 2]| {
            let (pair, label) = (pair.clone(), label(pair));
            view! {
                <li class="issue warning">
                    <button type="button" class="issue-go" data-tip="Show the two" on:click=move |_| show_pair(s, &pair)>
                        <span class="issue-ic">{icon(icons::BLEND)}</span>
                        <span class="issue-text">{label}</span>
                    </button>
                </li>
            }
        };
        let said = if n == 1 {
            "1 pair overlaps as modelled, so hits between the two are not checked. Pull them apart in the model and they are.".to_owned()
        } else {
            format!("{n} pairs overlap as modelled, so hits between them are not checked. Pull them apart in the model and they are.")
        };
        // Many share a row that opens to each, as the issues of one kind do in Print.
        let list = if n > FOLD {
            let open = pairs_open.get();
            let who = pairs.iter().take(FOLD).map(&label).collect::<Vec<_>>().join(", ") + ", …";
            view! {
                <li class="fold warning pairs">
                    <button type="button" class="issue-go" aria-expanded=open.to_string() data-tip=if open { "Hide them" } else { "Show each" } on:click=move |_| pairs_open.update(|o| *o = !*o)>
                        <span class="issue-ic">{icon(icons::BLEND)}</span>
                        <span class="issue-text">
                            <strong>"Overlapping pairs"<span class="count">{n}</span></strong>
                            <span class="fold-who">{who}</span>
                        </span>
                        <span class="twist" class:open=open>{icon(icons::CHEVRON_RIGHT)}</span>
                    </button>
                    {open.then(|| view! { <ul class="issues">{pairs.iter().map(&row).collect_view()}</ul> })}
                </li>
            }
            .into_any()
        } else {
            pairs.iter().map(&row).collect_view().into_any()
        };
        Some(view! {
            <p class="caution">{icon(icons::TRIANGLE_ALERT)}<span>{said}</span></p>
            <ul class="issues">{list}</ul>
        })
    };
    // What overlaps as things stand, and what was taken for joined because it overlaps as modelled.
    let standing = move || {
        result.with(|r| match r {
            Some(Checked { answer: Err(e), .. }) => view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e.clone()}</span></p> }.into_any(),
            // What overlaps holds for the pose that was asked about. What is taken for joined is as modelled, wherever things are pulled to: it stays while they are.
            Some(Checked { rev: made_of, answer: Ok(sim), .. }) if Some(*made_of) == rev.get() => {
                let overlaps = settled.get().then(|| sim.overlaps.iter().map(|c| contact(c, format!("Runs into {} as it stands now.", s.names(std::slice::from_ref(&c.with))))).collect_view());
                view! {
                    <ul class="issues">{overlaps}</ul>
                    {taken(&sim.joined)}
                }
                .into_any()
            }
            _ => ().into_any(),
        })
    };
    view! {
        <section class="group">
            <h3>
                "Motion"
                <Show when=move || !ids.with(Vec::is_empty) && !settled.get() && play.with(Option::is_none)>
                    <span class="spin motion-busy" role="status" aria-label="Checking">{icon(icons::LOADER_CIRCLE)}</span>
                </Show>
                <Key icon=icons::PLUS class="add" label=Signal::derive(move || if nothing() { "Add motion: select what moves first".to_owned() } else { "Add motion".to_owned() }) disabled=Signal::derive(nothing) on_click=move |_| add() />
            </h3>
            <Show
                when=move || !ids.with(Vec::is_empty)
                fallback=move || view! {
                    <p class="pane-note">"Nothing moves yet. Select a drawer, a lid or an arm and add a motion to slide or turn it."</p>
                    <div class="acts">
                        <button type="button" class="btn small" disabled=nothing on:click=move |_| add()>{icon(icons::PLUS)}"Add motion"</button>
                    </div>
                }
            >
                <div class="acts">
                    <button type="button" class="btn small" disabled=move || !settled.get() && play.with(Option::is_none) on:click=move |_| if play.with_untracked(Option::is_some) { shared.stop() } else { shared.begin(&ids.get_untracked()) }>
                        {move || if play.with(Option::is_some) { view! { {icon(icons::SQUARE)}"Stop" }.into_any() } else { view! { {icon(icons::PLAY)}"Play all" }.into_any() }}
                    </button>
                    <button type="button" class="btn small" data-tip="Back to where everything was modelled" disabled=move || s.pose.with(Values::is_empty) on:click=move |_| {
                        shared.stop();
                        s.pose.set(Values::new());
                    }>{icon(icons::ROTATE_CCW)}"Reset"</button>
                </div>
                <ul class="motions">
                    <For each=move || ids.get() key=|id| id.clone() children=move |id| view! { <Card id shared /> } />
                </ul>
                {standing}
            </Show>
        </section>
    }
}

/// Selects an object and looks at where it is touched.
fn show(s: Store, id: &str, at: Option<[f64; 3]>) {
    s.select_in_tree(id, false);
    s.mode.set(Mode::Model);
    if let Some(at) = at {
        engine::with(|e| e.zoom_to(Vec3::from(at.map(|v| v as f32)), 30.0));
    }
}

/// Selects two objects and frames them.
fn show_pair(s: Store, pair: &[String; 2]) {
    s.select_in_tree(&pair[0], false);
    s.select(pair.to_vec());
    s.mode.set(Mode::Model);
    engine::with(|e| e.fit());
}

/// One motion: its slider with what stops it, and its fields when opened.
#[component]
fn Card(id: String, shared: Shared) -> impl IntoView {
    let s = store();
    let id = StoredValue::new(id);
    let motion = Memo::new(move |_| s.watch(|st| st.doc.motion(&id.get_value()).cloned()).flatten());
    let turns = Memo::new(move |_| motion.with(|m| m.as_ref().is_some_and(|m| m.kind == MotionKind::Turn)));
    let range = Memo::new(move |_| motion.with(|m| m.as_ref().and_then(|m| s.env.with(|env| m.range(env)).ok())).unwrap_or([0.0, 1.0]));
    let value = Memo::new(move |_| s.pose.with(|p| id.with_value(|id| p.get(id).copied().unwrap_or(0.0))));
    let run = Memo::new(move |_| shared.result.with(|r| r.as_ref()?.answer.as_ref().ok()?.runs.iter().find(|r| id.with_value(|id| r.motion == *id)).cloned()));
    // Its run holds while the others stand where they stood when it was asked for: its own value is not part of it.
    let fresh = Memo::new(move |_| shared.result.with(|r| r.as_ref().is_some_and(|c| Some(c.rev) == shared.rev.get() && s.pose.with(|p| id.with_value(|id| same_but(&c.values, p, id))))));
    let playing = Memo::new(move |_| shared.play.with(|p| p.as_ref().is_some_and(|p| p.legs.iter().any(|leg| id.with_value(|id| leg.motion == *id)))));
    let open = Memo::new(move |_| shared.editing.with(|e| id.with_value(|id| e.as_ref() == Some(id))));
    let folded = RwSignal::new(true);
    let set = move |v: f64| {
        shared.stop();
        let [lo, hi] = range.get_untracked();
        id.with_value(|id| s.pull(id, v.clamp(lo, hi)));
    };
    // Where a value is on the track, in percent.
    let share = move |v: f64| {
        let [lo, hi] = range.get();
        ((v - lo) / (hi - lo).max(1e-9) * 100.0).clamp(0.0, 100.0)
    };
    // The parts of the track beyond what stops it, each as where it starts and how wide it is.
    let beyond = move || {
        let [lo, hi] = range.get();
        run.with(|run| {
            let Some(run) = run else { return vec![] };
            let mut parts = Vec::new();
            if run.free[0] - lo > 0.05 {
                parts.push((0.0, share(run.free[0])));
            }
            if hi - run.free[1] > 0.05 {
                parts.push((share(run.free[1]), 100.0 - share(run.free[1])));
            }
            parts
        })
    };
    let go = move |c: &Contact| {
        set(c.value);
        show(s, &c.with, c.at);
    };
    let verdict = move || {
        run.with(|run| match run {
            Some(run) => {
                let lines = told(s, run, turns.get()).into_iter().map(|(text, blocked)| view! { <span class:blocked=blocked>{text}</span> }).collect_view();
                view! { <p class="motion-told" class:stale=move || !fresh.get()>{lines}</p> }.into_any()
            }
            None => view! { <p class="motion-told stale">"Checking…"</p> }.into_any(),
        })
    };
    // The hits after the first of each way, and what it passes closely.
    let rest = move || {
        run.with(|run| {
            let run = run.as_ref()?;
            let unit = if turns.get() { "°" } else { " mm" };
            let firsts = [true, false].map(|out| run.hits.iter().position(|c| on_way(run, c, out)));
            let hits: Vec<&Contact> = run.hits.iter().enumerate().filter(|(i, _)| !firsts.contains(&Some(*i))).map(|(_, c)| c).collect();
            if hits.is_empty() && run.near.is_empty() {
                return None;
            }
            let count = |n: usize, one: &str, many: &str| match n {
                0 => None,
                1 => Some(format!("1 {one}")),
                n => Some(format!("{n} {many}")),
            };
            let summary = [count(hits.len(), "more hit", "more hits"), count(run.near.len(), "close pass", "close passes")].into_iter().flatten().collect::<Vec<_>>().join(", ");
            // What it meets, and how far along or how closely.
            let row = |c: &Contact, tone: &'static str, d: &'static str, figure: String| {
                let (c, name) = (c.clone(), s.names(std::slice::from_ref(&c.with)));
                let tip = format!("{name}, with it at {}{unit}: show where", tenth(c.value));
                view! {
                    <li class=format!("issue {tone}")>
                        <button type="button" class="issue-go" data-tip=tip on:click=move |_| go(&c)>
                            <span class="issue-ic">{icon(d)}</span>
                            <span class="issue-text met"><span>{name}</span><em>{figure}</em></span>
                        </button>
                    </li>
                }
            };
            let rows = (!folded.get()).then(|| {
                hits.iter()
                    .map(|c| row(c, "error", icons::CIRCLE_ALERT, format!("at {}{unit}", tenth(c.value))))
                    .chain(run.near.iter().map(|c| row(c, "", icons::INFO, format!("{} mm clear", tenth(c.gap)))))
                    .collect_view()
            });
            Some(view! {
                <div class="fold" class:stale=move || !fresh.get()>
                    <button type="button" class="issue-go" aria-expanded=rows.is_some().to_string() on:click=move |_| folded.update(|f| *f = !*f)>
                        <span class="twist" class:open=rows.is_some()>{icon(icons::CHEVRON_RIGHT)}</span>
                        <span class="issue-text">{summary}</span>
                    </button>
                    {rows.map(|rows| view! { <ul class="issues">{rows}</ul> })}
                </div>
            })
        })
    };
    view! {
        <li class="motion">
            <header>
                <button
                    type="button"
                    class="motion-name"
                    aria-expanded=move || open.get().to_string()
                    data-tip=move || if open.get() { "Close its fields" } else { "Name, what moves, axis and travel" }
                    on:click=move |_| shared.editing.set(if open.get_untracked() { None } else { Some(id.get_value()) })
                >
                    <span class="twist" class:open=move || open.get()>{icon(icons::CHEVRON_RIGHT)}</span>
                    <strong>{move || motion.with(|m| m.as_ref().map(|m| m.name.clone()))}</strong>
                </button>
                {move || {
                    let on = playing.get();
                    view! {
                        <Key
                            icon=if on { icons::SQUARE } else { icons::PLAY }
                            label=if on { "Stop" } else { "Play: out to where it stops, and back" }
                            disabled=Signal::derive(move || !on && !shared.settled.get())
                            on_click=move |_| if on { shared.stop() } else { shared.begin(&[id.get_value()]) }
                        />
                    }
                }}
            </header>
            <div class="travel-row">
                <div class="travel" class:stale=move || !fresh.get()>
                    <div class="travel-rail">
                        {move || beyond().into_iter().map(|(left, width)| view! { <i class="travel-hit" style=format!("left:{left}%;width:{width}%")></i> }).collect_view()}
                        <i class="travel-zero" data-tip="As modelled" style:left=move || format!("{}%", share(0.0))></i>
                    </div>
                    <input
                        type="range"
                        step="any"
                        aria-label=move || motion.with(|m| m.as_ref().map(|m| m.name.clone()))
                        prop:min=move || range.get()[0]
                        prop:max=move || range.get()[1]
                        prop:value=move || value.get()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                set((v * 10.0).round() / 10.0);
                            }
                        }
                    />
                </div>
                {move || {
                    let unit = if turns.get() { "°" } else { "mm" };
                    view! {
                        <NumField label="" title="How far it is pulled" unit value=Signal::derive(move || Some(Num::Val(value.get()))) on_commit=move |(n, _): (Num, bool)| {
                            if let Ok(v) = s.env.with_untracked(|env| env.get(&n)) {
                                set(v);
                            }
                        } />
                    }
                }}
            </div>
            {verdict}
            {rest}
            {move || run.with(|run| run.as_ref().and_then(|run| run.error.clone())).map(|e| view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> })}
            <Show when=move || open.get()>
                <Editor motion turns shared />
            </Show>
        </li>
    }
}

/// Which axis a direction is along, and whether it points down it; none for one that slants.
fn along(axis: [f64; 3]) -> Option<(usize, bool)> {
    let i = (0..3).find(|i| axis[*i] != 0.0)?;
    (0..3).all(|k| k == i || axis[k] == 0.0).then_some((i, axis[i] < 0.0))
}

/// The fields of a motion. Every change is an edit of the document like any other, and can be undone.
#[component]
fn Editor(motion: Memo<Option<Motion>>, turns: Memo<bool>, shared: Shared) -> impl IntoView {
    let s = store();
    // Stores the motion with a change made to it: as a step of its own, or as part of a gesture while a field is scrubbed.
    let put = move |change: &dyn Fn(&mut Motion), live: bool| {
        let Some(mut m) = motion.get_untracked() else { return };
        change(&mut m);
        let label = format!("Change motion {}", m.name);
        if live {
            s.live(&format!("motion {}", m.id), label, vec![Op::Motion { motion: m }]);
        } else {
            s.ops(label, vec![Op::Motion { motion: m }]);
        }
    };
    let plain = move |n: &Num| s.env.with_untracked(|env| env.get(n)).ok();
    let axis = Memo::new(move |_| motion.with(|m| m.as_ref().map_or([0.0, 0.0, 1.0], |m| m.axis)));
    let moved = move || {
        motion.with(|m| {
            let ids = m.as_ref().map(|m| &m.ids[..]).unwrap_or_default();
            if ids.is_empty() { "Nothing itself".to_owned() } else { ids.iter().map(|id| s.names(std::slice::from_ref(id))).collect::<Vec<_>>().join(", ") }
        })
    };
    // The middle of the selection, or of what moves when nothing is selected.
    let middle = move || {
        let ids = Some(s.sel.get_untracked()).filter(|ids| !ids.is_empty()).or_else(|| motion.with_untracked(|m| m.as_ref().map(|m| m.ids.clone())))?;
        let [lo, hi] = engine::with(|e| e.bounds(&ids)).flatten()?;
        Some(((lo + hi) / 2.0).to_array().map(|v| (v as f64 * 10.0).round() / 10.0))
    };
    let set_kind = move |kind: MotionKind| {
        let Some(m) = motion.get_untracked().filter(|m| m.kind != kind) else { return };
        let bounds = engine::with(|e| e.bounds(&m.ids)).flatten();
        // Millimetres and degrees do not turn into each other: the travel starts over.
        put(
            &|m| {
                m.kind = kind;
                m.from = Num::ZERO;
                match kind {
                    MotionKind::Turn => {
                        m.to = Num::Val(90.0);
                        if let Some([lo, hi]) = bounds {
                            m.at = ((lo + hi) / 2.0).to_array().map(|v| (v as f64 * 10.0).round() / 10.0);
                        }
                    }
                    MotionKind::Slide => m.to = Num::Val(bounds.map_or(100.0, |[lo, hi]| ((hi - lo).dot(m.direction().as_vec3().abs()) as f64).round().max(1.0))),
                }
            },
            false,
        );
    };
    // One number of the axis or the pivot, as a field.
    let cell = move |label: &'static str, unit: &'static str, read: fn(&Motion) -> f64, write: fn(&mut Motion, f64)| {
        view! {
            <NumField label title=label unit value=Signal::derive(move || motion.with(|m| m.as_ref().map(|m| Num::Val(read(m))))) on_commit=move |(n, live): (Num, bool)| {
                if let Some(v) = plain(&n) {
                    put(&|m| write(m, v), live);
                }
            } />
        }
    };
    let set_axis = move |to: Option<usize>| {
        // The new axis points the way the old one did.
        let sign = if along(axis.get_untracked()).is_some_and(|a| a.1) { -1.0 } else { 1.0 };
        put(&|m| m.axis = std::array::from_fn(|i| if Some(i) == to { sign } else { 0.0 }), false);
    };
    let carriers = Signal::derive(move || {
        let Some(own) = motion.with(|m| m.as_ref().map(|m| m.id.clone())) else { return vec![] };
        let mut all = vec![(String::new(), "Nothing".to_owned())];
        s.watch(|st| all.extend(st.doc.motions.iter().filter(|m| !st.doc.is_carried(&m.id, &own)).map(|m| (m.id.clone(), m.name.clone()))));
        all
    });
    view! {
        <div class="motion-edit">
            <div class="row">
                <span class="row-l">"Name"</span>
                <TextField title="Name" value=Signal::derive(move || motion.with(|m| m.as_ref().map(|m| m.name.clone())).unwrap_or_default()) on_commit=move |name: String| {
                    if !name.trim().is_empty() {
                        put(&|m| m.name = name.trim().to_owned(), false);
                    }
                } />
            </div>
            <div class="row">
                <span class="row-l">"Moves"</span>
                <span class="fixed" data-tip=moved>{moved}</span>
            </div>
            <div class="acts">
                <button
                    type="button"
                    class="btn small"
                    disabled=move || s.sel.with(|ids| ids.is_empty() || motion.with(|m| m.as_ref().is_some_and(|m| m.ids == *ids)))
                    on:click=move |_| {
                        let ids = s.sel.get_untracked();
                        put(&|m| m.ids = ids.clone(), false);
                    }
                >"Take the selection"</button>
            </div>
            <div class="row">
                <span class="row-l">"Kind"</span>
                <Segmented label="Kind" options=vec![(false, "Slide"), (true, "Turn")] value=turns on_change=move |turn: bool| set_kind(if turn { MotionKind::Turn } else { MotionKind::Slide }) />
            </div>
            <div class="row">
                <span class="row-l">
                    {move || {
                        let way = match along(axis.get()) {
                            Some((i, down)) => format!("{}{}", if down { "−" } else { "+" }, ["X", "Y", "Z"][i]),
                            None => "a slant".to_owned(),
                        };
                        format!("{} {way}", if turns.get() { "About" } else { "Along" })
                    }}
                </span>
                <Segmented label="Axis" options=vec![(Some(0), "X"), (Some(1), "Y"), (Some(2), "Z")] value=Signal::derive(move || along(axis.get()).map(|a| a.0)) on_change=set_axis />
                <Key icon=icons::ARROW_LEFT_RIGHT label="The other way round" on_click=move |_| put(&|m| m.axis = m.axis.map(|v| if v == 0.0 { 0.0 } else { -v }), false) />
            </div>
            <Show when=move || along(axis.get()).is_none()>
                <div class="trio">
                    {cell("X", "", |m| m.axis[0], |m, v| m.axis[0] = v)}
                    {cell("Y", "", |m| m.axis[1], |m, v| m.axis[1] = v)}
                    {cell("Z", "", |m| m.axis[2], |m, v| m.axis[2] = v)}
                </div>
            </Show>
            {move || {
                let turn = turns.get();
                let unit = if turn { "°" } else { "mm" };
                view! {
                    {turn.then(|| view! {
                        <h3>"Pivot, mm"</h3>
                        <div class="trio">
                            {cell("X", "", |m| m.at[0], |m, v| m.at[0] = v)}
                            {cell("Y", "", |m| m.at[1], |m, v| m.at[1] = v)}
                            {cell("Z", "", |m| m.at[2], |m, v| m.at[2] = v)}
                        </div>
                        <div class="acts">
                            <button type="button" class="btn small" data-tip="Of what is selected, or else of what moves" on:click=move |_| {
                                if let Some(at) = middle() {
                                    put(&|m| m.at = at, false);
                                }
                            }>"To the selection's middle"</button>
                        </div>
                    })}
                    <h3>"Travel"</h3>
                    <div class="trio">
                        <NumField label="From" title="From" unit value=Signal::derive(move || motion.with(|m| m.as_ref().map(|m| m.from.clone()))) on_commit=move |(n, live): (Num, bool)| put(&|m| m.from = n.clone(), live) />
                        <NumField label="To" title="To" unit value=Signal::derive(move || motion.with(|m| m.as_ref().map(|m| m.to.clone()))) on_commit=move |(n, live): (Num, bool)| put(&|m| m.to = n.clone(), live) />
                    </div>
                }
            }}
            <div class="row">
                <span class="row-l">"Carried by"</span>
                <Choice title="Carried by" options=carriers value=Signal::derive(move || motion.with(|m| m.as_ref().and_then(|m| m.on.clone())).unwrap_or_default()) on_change=move |on: String| put(&|m| m.on = Some(on.clone()).filter(|on| !on.is_empty()), false) />
            </div>
            <div data-tip="By a knob or a tight fit: gravity and pushes do not move it in the fall test">
                <Switch label="Stays where it is put" on=Signal::derive(move || motion.with(|m| m.as_ref().is_some_and(|m| m.held))) on_change=move |on: bool| put(&|m| m.held = on, false) />
            </div>
            <div class="acts">
                <button type="button" class="btn small" on:click=move |_| {
                    let Some((id, name)) = motion.with_untracked(|m| m.as_ref().map(|m| (m.id.clone(), m.name.clone()))) else { return };
                    shared.stop();
                    shared.editing.set(None);
                    s.ops(format!("Delete motion {name}"), vec![Op::RemoveMotion { id }]);
                }>{icon(icons::TRASH_2)}"Delete motion"</button>
            </div>
        </div>
    }
}
