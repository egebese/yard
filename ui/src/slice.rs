//! Slicing with Bambu Studio behind the server: the Print panel's Slice section, and the layer preview that takes over the 3D view.

use std::time::Duration;

use leptos::{html, prelude::*, task::spawn_local};
use serde_json::json;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent, PointerEvent};
use yard_model::{Advice, AdviceKind, Feature, Num, Op, Print, Purpose, SliceChoices, SlicePlan, SliceRequest, SliceSettings, Sliced, Slicer, State, Toolpaths};

use crate::{
    engine, icons, net,
    print::{Step, Turn},
    store::{Mode, Planned, Plate, ToastKind, fmt, store},
    widgets::{Choice, NumField, Segmented, Switch, icon},
};

/// Asks the server what Bambu Studio offers for the project's printer.
pub fn load_slicer() {
    let s = store();
    let printer = move || s.peek(|st| st.doc.printer.name.clone());
    let asked = printer();
    spawn_local(async move {
        let answer = net::get::<Slicer>("/api/slicer").await;
        // The printer changed meanwhile: its own answer is on the way.
        if printer() != asked {
            return;
        }
        if let Ok(slicer) = &answer {
            // A material or quality the printer does not have is Yard's to choose again.
            let gone = |chosen: &Option<String>, list: &[String]| chosen.as_ref().is_some_and(|c| !list.contains(c));
            if s.slice_choices.with_untracked(|c| gone(&c.material, &slicer.materials) || gone(&c.quality, &slicer.qualities)) {
                s.slice_choices.update(|c| {
                    if gone(&c.material, &slicer.materials) {
                        c.material = None;
                    }
                    if gone(&c.quality, &slicer.qualities) {
                        c.quality = None;
                    }
                });
            }
        }
        s.slicer.set(Some(answer));
    });
}

/// What a slice would take.
#[derive(Default)]
struct Aim {
    /// The selected objects that are printed; none stands for everything visible that is.
    ids: Vec<String>,
    /// How many of the selected are marked as not printed.
    never: usize,
    /// Whether that leaves anything to slice.
    any: bool,
}

fn aim(st: &State, selected: &[String]) -> Aim {
    if selected.is_empty() {
        return Aim { ids: vec![], never: 0, any: st.doc.children(None).any(|n| !n.hidden && !n.hole && n.print != Print::Never) };
    }
    let ids: Vec<String> = selected.iter().filter(|id| st.doc.node(id).is_some_and(|n| n.print != Print::Never)).cloned().collect();
    Aim { never: selected.len() - ids.len(), any: !ids.is_empty(), ids }
}

/// Slices what is selected and printed, or everything visible that is, and shows the first plate's layers when it is done.
pub fn slice() {
    let s = store();
    let selected = s.sel.get_untracked();
    let Some((rev, path, aim)) = s.peek(|st| (st.rev, st.path.clone(), aim(st, &selected))) else { return };
    if s.slicing.get_untracked().is_some() || !aim.any {
        return;
    }
    let request = SliceRequest { ids: aim.ids, choices: s.slice_choices.get_untracked() };
    s.slicing.set(Some(js_sys::Date::now()));
    s.slice_error.set(None);
    spawn_local(async move {
        let answer = net::post::<Sliced>("/api/slice", &request).await;
        s.slicing.set(None);
        // Another project was opened meanwhile: the slice is not of what is shown.
        if s.peek(|st| st.path != path).unwrap_or(true) {
            return;
        }
        match answer {
            Ok(sliced) => {
                s.sliced.set(Some((sliced, rev)));
                show_plate(0);
            }
            Err(e) => s.slice_error.set(Some(e)),
        }
    });
}

/// Whether the model changed after the slice was made. Reads the state: runs again when either changes.
pub fn stale() -> bool {
    let s = store();
    let made_of = s.sliced.with(|r| r.as_ref().map(|r| r.1));
    made_of.is_some() && made_of != s.watch(|st| st.rev)
}

/// Shows a plate's layers in the 3D view, fetching its lines unless they are already on the GPU.
pub fn show_plate(index: usize) {
    let s = store();
    let Some(id) = s.sliced.with_untracked(|r| r.as_ref().map(|r| r.0.id.clone())) else { return };
    s.plate_index.set(index);
    let enter = move || {
        s.mode.set(Mode::Model);
        // Already in the preview: another plate, framed anew. Otherwise the view frames it on the way in.
        if s.previewing.get_untracked() {
            engine::with(|e| e.fit());
        }
        s.previewing.set(true);
        // Where the panel floats over the view, it makes room for what was asked for.
        if crate::breadth() == 0 {
            s.right_open.set(false);
        }
        engine::with(|e| {
            if e.sketch.is_some() {
                e.sketch_leave();
            }
        });
    };
    if s.plate.with_untracked(|p| p.as_ref().is_some_and(|p| p.slice == id && p.index == index)) {
        return enter();
    }
    s.plate_loading.set(true);
    spawn_local(async move {
        let paths = net::get_bytes(&format!("/api/slices/{}/{index}", net::encode(&id))).await.and_then(|bytes| Toolpaths::decode(&bytes).ok_or_else(|| "The layers of this plate could not be read".to_owned()));
        s.plate_loading.set(false);
        // A newer slice or another plate was asked for meanwhile.
        if s.plate_index.get_untracked() != index || !s.sliced.with_untracked(|r| r.as_ref().is_some_and(|r| r.0.id == id)) {
            return;
        }
        match paths {
            Ok(paths) => {
                let mut has = [false; Feature::ALL.len()];
                for line in &paths.lines {
                    has[line.feature as usize] = true;
                }
                engine::with(|e| e.set_plate(Some(&paths)));
                s.layer.set(paths.layers.len());
                s.plate.set(Some(Plate { slice: id, index, layers: paths.layers, features: Feature::ALL.into_iter().filter(|f| has[*f as usize]).collect() }));
                enter();
            }
            Err(e) => s.error(e),
        }
    });
}

/// Back to the model.
pub fn leave() {
    store().previewing.set(false);
    crate::viewport::focus_view();
}

/// Shows the layers up to `layer`, counted from 1 at the bed.
pub fn set_layer(layer: i64) {
    let s = store();
    let count = s.plate.with_untracked(|p| p.as_ref().map_or(0, |p| p.layers.len())) as i64;
    let layer = layer.clamp(1.min(count), count) as usize;
    if s.layer.get_untracked() != layer {
        s.layer.set(layer);
    }
}

/// Keys of the layer preview: up and down through the layers, Escape back to the model. `true` when the key was used.
pub fn key(key: &str, shift: bool) -> bool {
    let s = store();
    let (now, big) = (s.layer.get_untracked() as i64, if shift { 10 } else { 1 });
    match key {
        "Escape" => leave(),
        "ArrowUp" => set_layer(now + big),
        "ArrowDown" => set_layer(now - big),
        "PageUp" => set_layer(now + 10),
        "PageDown" => set_layer(now - 10),
        "Home" => set_layer(1),
        "End" => set_layer(i64::MAX),
        _ => return false,
    }
    true
}

pub fn duration(seconds: u64) -> String {
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) => format!("{seconds} s"),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m:02} min"),
    }
}

/// What a print can be for, and in a few words what that gets.
pub const PURPOSES: [(Purpose, &str, &str); 4] = [
    (Purpose::Draft, "Draft", "To try a fit: less plastic, a bit quicker, weak"),
    (Purpose::Everyday, "Everyday", "For most things"),
    (Purpose::Strong, "Strong", "Carries weight, takes knocks"),
    (Purpose::Fine, "Fine", "Looks best, takes longer"),
];

pub fn infill_words(percent: u32) -> String {
    format!("{percent}% infill")
}

pub fn walls_words(walls: u32) -> String {
    if walls == 1 { "1 wall".to_owned() } else { format!("{walls} walls") }
}

/// Settings side by side; where the line breaks, each stays whole and the dot stays behind.
pub fn listed(words: &[String]) -> String {
    words.iter().map(|w| w.replace(' ', "\u{a0}")).collect::<Vec<_>>().join("\u{a0}· ")
}

/// What a slice was made with, in one line.
fn made_with(set: &SliceSettings) -> String {
    let mut words = vec![set.material.clone(), set.quality.clone(), infill_words(set.infill), walls_words(set.walls)];
    if set.supports {
        words.push("supports".to_owned());
    }
    if set.brim {
        words.push("a brim".to_owned());
    }
    listed(&words)
}

fn feature_name(feature: Feature) -> &'static str {
    match feature {
        Feature::OuterWall => "Outer wall",
        Feature::InnerWall => "Inner wall",
        Feature::Overhang => "Overhang",
        Feature::Infill => "Infill",
        Feature::Solid => "Solid infill",
        Feature::Top => "Top",
        Feature::Bottom => "Bottom",
        Feature::Bridge => "Bridge",
        Feature::Support => "Support",
        Feature::Skirt => "Skirt and brim",
        Feature::Other => "Other",
    }
}

/// The Print panel's second step: what the print is for, what Yard chose for that, the Slice button, and what came of it.
#[component]
pub fn SliceSection(#[prop(into)] turn: Signal<Turn>) -> impl IntoView {
    let s = store();
    let printer = Memo::new(move |_| s.watch(|st| st.doc.printer.name.clone()));
    Effect::new(move |before: Option<Option<String>>| {
        let now = printer.get();
        if now.is_some() {
            // What was known is about the printer before.
            if before.is_some_and(|b| b != now) {
                s.slicer.set(None);
            }
            load_slicer();
        }
        now
    });
    // Ticks while a slice runs, for its elapsed time.
    let now = RwSignal::new(js_sys::Date::now());
    if let Ok(tick) = set_interval_with_handle(
        move || {
            if s.slicing.with_untracked(Option::is_some) {
                now.set(js_sys::Date::now());
            }
        },
        std::time::Duration::from_secs(1),
    ) {
        on_cleanup(move || tick.clear());
    }
    // What a slice would be asked for now: the project, its revision, the parts and the choices. `None`: nothing to plan.
    let wanted = Memo::new(move |_| {
        // Only Bambu Studio with a profile for the printer has something to choose from.
        if !s.slicer.with(|r| matches!(r, Some(Ok(r)) if r.version.is_some() && r.known)) {
            return None;
        }
        let selected = s.sel.get();
        let (path, rev, aim) = s.watch(|st| (st.path.clone(), st.rev, aim(st, &selected)))?;
        aim.any.then(|| (path, rev, SliceRequest { ids: aim.ids, choices: s.slice_choices.get() }))
    });
    // Counts what was asked for: an answer counts only while no later question has been put.
    let asking = StoredValue::new(0_u32);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    // "Try again" after a plan that failed.
    let again = RwSignal::new(0_u32);
    // Once that has settled, asks what Yard would slice it with.
    Effect::new(move |before: Option<u32>| {
        let (wanted, again) = (wanted.get(), again.get());
        if let Some(timer) = timer.get_value() {
            timer.clear();
        }
        let mine = asking.get_value() + 1;
        asking.set_value(mine);
        let Some(key) = wanted else {
            if s.slice_plan.with_untracked(Option::is_some) {
                s.slice_plan.set(None);
            }
            return again;
        };
        let ask = move || {
            spawn_local(async move {
                let answer = net::post::<SlicePlan>("/api/slice/plan", &key.2).await;
                // The panel is gone, or something else has been asked for since: that has its own answer on the way.
                if asking.try_get_value() == Some(mine) {
                    s.slice_plan.set(Some(Planned { key, answer }));
                }
            });
        };
        // The first plan and one asked for again have nothing to wait for.
        let wait = if before.is_some_and(|b| b != again) || s.slice_plan.with_untracked(Option::is_none) { 0 } else { 250 };
        timer.set_value(set_timeout_with_handle(ask, Duration::from_millis(wait)).ok());
        again
    });
    on_cleanup(move || {
        if let Some(timer) = timer.try_get_value().flatten() {
            timer.clear();
        }
    });
    // The plan answers what would be sliced now. Until it does, nothing it says about the parts holds.
    let current = Memo::new(move |_| s.slice_plan.with(|p| wanted.with(|w| matches!((p, w), (Some(p), Some(w)) if p.key == *w))));
    let planned = Memo::new(move |_| s.slice_plan.with(|p| matches!(p, Some(Planned { answer: Ok(_), .. }))));
    // A plan is there, and a newer one is on its way.
    let waits = Memo::new(move |_| planned.get() && !current.get());
    // What is sliced with where the user has not decided: the plan's, and until there is one what the printer starts with.
    // After a plan that failed nothing is known: the material is left open, and the rest is not shown.
    let settled = Memo::new(move |_| {
        s.slice_plan.with(|p| match p {
            Some(Planned { answer: Ok(plan), .. }) => plan.settings.clone(),
            Some(_) => SliceSettings::default(),
            None => s.slicer.with(|r| r.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.defaults.clone())).unwrap_or_default(),
        })
    });
    let revision = Memo::new(move |_| s.watch(|st| (st.path.clone(), st.rev)));
    // A fix under way: the revision it was applied to, and whether the server has answered.
    // It is over when it failed, or once it is answered and the revision it made is here: until then the plan still shows the button.
    let fixing = RwSignal::new(None::<((String, u64), bool)>);
    Effect::new(move |_| {
        let here = revision.get();
        if fixing.with(|f| matches!(f, Some((at, true)) if Some(at) != here.as_ref())) {
            fixing.set(None);
        }
    });
    // One click, one application, and only of what the plan says about the parts as they are now.
    let apply = move |label: String, fix: Vec<Op>| {
        let Some(at) = revision.get_untracked().filter(|_| current.get_untracked() && fixing.with_untracked(Option::is_none)) else { return };
        fixing.set(Some((at.clone(), false)));
        s.ops_told(label, fix, move |_, done| {
            let _ = fixing.try_set(done.map(|_| (at, true)));
        });
    };
    let details = RwSignal::new(false);
    let pick_purpose = move |purpose: Purpose| {
        if s.slice_choices.with_untracked(|c| c.purpose != purpose) {
            // Layers, infill and walls are what a purpose is: it chooses them anew.
            s.slice_choices.update(|c| *c = SliceChoices { purpose, quality: None, infill: None, walls: None, ..c.clone() });
        }
    };
    let purposes = move || {
        // The arrow keys go through the purposes, as in any group of radio buttons.
        let keys = move |ev: KeyboardEvent| {
            let step = match ev.key().as_str() {
                "ArrowDown" | "ArrowRight" => 1,
                "ArrowUp" | "ArrowLeft" => PURPOSES.len() - 1,
                _ => return,
            };
            ev.prevent_default();
            let now = s.slice_choices.with_untracked(|c| c.purpose);
            let next = (PURPOSES.iter().position(|p| p.0 == now).unwrap_or(0) + step) % PURPOSES.len();
            pick_purpose(PURPOSES[next].0);
            let option = ev.current_target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|group| group.children().item(next as u32)).and_then(|o| o.dyn_into::<HtmlElement>().ok());
            if let Some(option) = option {
                let _ = option.focus();
            }
        };
        view! {
            <div class="aims" role="radiogroup" aria-label="What the print is for" on:keydown=keys>
                {PURPOSES
                    .into_iter()
                    .map(|(purpose, name, hint)| {
                        let on = move || s.slice_choices.with(|c| c.purpose == purpose);
                        view! {
                            <button type="button" role="radio" aria-checked=move || on().to_string() tabindex=move || if on() { "0" } else { "-1" } on:click=move |_| pick_purpose(purpose)>
                                <strong>{name}</strong>
                                <span>{hint}</span>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        }
    };
    // A setting's name, and beside it that Yard decides it, or the way back to that.
    let named = move |name: &'static str, mine: fn(&SliceChoices) -> bool, clear: fn(&mut SliceChoices)| {
        view! {
            <span class="row-l own">
                <span>{name}</span>
                {move || {
                    if s.slice_choices.with(mine) {
                        view! { <button type="button" class="link" aria-label=format!("{name}: back to automatic") data-tip="Let Yard decide again" on:click=move |_| s.slice_choices.update(clear)>{icon(icons::ROTATE_CCW)}"Auto"</button> }.into_any()
                    } else {
                        view! { <span class="count" data-tip="Yard decides">"auto"</span> }.into_any()
                    }
                }}
            </span>
        }
    };
    let number = move |read: fn(&SliceChoices, &SliceSettings) -> u32| Signal::derive(move || Some(Num::Val(s.slice_choices.with(|c| settled.with(|set| read(c, set))) as f64)));
    let whole = move |(n, _): (Num, bool), lo: u32, hi: u32, write: fn(&mut SliceChoices, u32)| {
        if let Ok(v) = s.env.with_untracked(|env| env.get(&n)) {
            s.slice_choices.update(|c| write(c, (v.round().max(0.0) as u32).clamp(lo, hi)));
        }
    };
    let switch = move |read: fn(&SliceChoices, &SliceSettings) -> bool| Signal::derive(move || s.slice_choices.with(|c| settled.with(|set| read(c, set))));
    // What Yard chose and why, and what the user set instead.
    let chose = move || {
        let planned = s.slice_plan.get()?;
        let plan = match &planned.answer {
            Ok(plan) => plan,
            Err(e) => {
                return Some(
                    view! {
                        <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>"Yard could not plan this slice. "{e.clone()}</span></p>
                        <button type="button" class="btn small" on:click=move |_| again.update(|n| *n += 1)>"Try again"</button>
                    }
                    .into_any(),
                );
            }
        };
        let c = s.slice_choices.get();
        let set = &plan.settings;
        // Advice is about the parts as they were asked about. With only the choices newer it still holds, and waits for its plan; of other parts or another revision it says nothing.
        let (now, busy) = (current.get(), fixing.with(Option::is_some));
        let same_parts = wanted.with(|w| w.as_ref().is_some_and(|w| w.0 == planned.key.0 && w.1 == planned.key.1 && w.2.ids == planned.key.2.ids));
        let advice: &[Advice] = if same_parts { &plan.advice } else { &[] };
        let (mut yard, mut you) = (Vec::new(), Vec::new());
        let mut say = |mine: bool, words: String| if mine { &mut you } else { &mut yard }.push(words);
        say(c.quality.is_some(), c.quality.clone().unwrap_or_else(|| set.quality.clone()));
        say(c.infill.is_some(), infill_words(c.infill.unwrap_or(set.infill)));
        say(c.walls.is_some(), walls_words(c.walls.unwrap_or(set.walls)));
        // Supports and a brim that have a reason are told with it. Whether Yard needs them is a matter of the parts too.
        for (about, mine, auto, yes, no) in [(AdviceKind::Supports, c.supports, set.supports, "supports", "no supports"), (AdviceKind::Brim, c.brim, set.brim, "a brim", "no brim")] {
            if (same_parts || mine.is_some()) && plan.advice.iter().all(|a| a.about != about) {
                say(mine.is_some(), if mine.unwrap_or(auto) { yes } else { no }.to_owned());
            }
        }
        let reasons = advice
            .iter()
            .filter(|a| a.about != AdviceKind::Material)
            .map(|a| {
                let (what, mine) = if a.about == AdviceKind::Supports { ("Supports", c.supports) } else { ("Brim", c.brim) };
                // Left off against the advice: that is the user's to know.
                let off = mine == Some(false);
                let lead = format!("{what} {}{}", if off { "off" } else { "on" }, if mine.is_some() { ", as you set" } else { "" });
                let fix = (!a.fix.is_empty()).then(|| {
                    let (fix, label) = (a.fix.clone(), format!("Fix: {}", a.message));
                    let turns = fix.iter().any(|op| match op {
                        Op::Rotate { .. } => true,
                        Op::Set { patch, .. } => patch.get("print").is_some(),
                        _ => false,
                    });
                    let (d, word) = match a.about {
                        _ if turns => (icons::ROTATE_3D, "Turn it"),
                        AdviceKind::Brim => (icons::WRENCH, "Flatten it"),
                        _ => (icons::WRENCH, "Fix"),
                    };
                    view! { <button type="button" class="btn small" disabled=!now || busy on:click=move |_| apply(label.clone(), fix.clone())>{icon(d)}{word}</button> }
                });
                view! {
                    <li class="issue" class:warning=off>
                        <span class="issue-say">
                            <span class="issue-ic">{icon(if off { icons::TRIANGLE_ALERT } else { icons::INFO })}</span>
                            <span class="issue-text"><strong>{lead}</strong>{a.message.clone()}</span>
                        </span>
                        {fix}
                    </li>
                }
            })
            .collect_view();
        let cautions = advice.iter().filter(|a| a.about == AdviceKind::Material).map(|a| view! { <p class="caution" role="status">{icon(icons::TRIANGLE_ALERT)}<span>{a.message.clone()}</span></p> }).collect_view();
        Some(
            view! {
                {(!yard.is_empty()).then(|| view! { <p class="pane-note">"Yard chose "<b>{listed(&yard)}</b></p> })}
                {(!you.is_empty()).then(|| view! { <p class="pane-note">"You set "<b>{listed(&you)}</b></p> })}
                <ul class="issues">{reasons}</ul>
                {cautions}
            }
            .into_any(),
        )
    };
    let names = |list: &[String]| list.iter().map(|n| (n.clone(), n.clone())).collect::<Vec<_>>();
    let material = move |slicer: &Slicer| {
        let materials = names(&slicer.materials);
        let value = Signal::derive(move || s.slice_choices.with(|c| c.material.clone()).unwrap_or_else(|| settled.with(|set| set.material.clone())));
        // Left open while nothing says which it will be.
        let options = Signal::derive(move || {
            let mut all = materials.clone();
            if value.with(String::is_empty) {
                all.insert(0, (String::new(), "Yard decides".to_owned()));
            }
            all
        });
        view! {
            <div class="row">
                {named("Material", |c| c.material.is_some(), |c| c.material = None)}
                <Choice
                    title="Material"
                    options
                    value
                    on_change=move |v: String| {
                        if !v.is_empty() {
                            s.slice_choices.update(|c| c.material = Some(v));
                        }
                    }
                />
            </div>
        }
    };
    // Everything a purpose decides, for those who want it otherwise.
    let fine_print = move |slicer: &Slicer| {
        let qualities = names(&slicer.qualities);
        view! {
            <button type="button" class="more" aria-expanded=move || details.get().to_string() on:click=move |_| details.update(|open| *open = !*open)>
                <span class="twist" class:open=move || details.get()>{icon(icons::CHEVRON_RIGHT)}</span>
                "Details"
            </button>
            <Show when=move || details.get()>
                <div class="fine" class:waits=move || waits.get()>
                    <div class="row">
                        {named("Quality", |c| c.quality.is_some(), |c| c.quality = None)}
                        <Choice
                            title="Quality"
                            options=qualities.clone()
                            value=Signal::derive(move || s.slice_choices.with(|c| c.quality.clone()).unwrap_or_else(|| settled.with(|set| set.quality.clone())))
                            on_change=move |v: String| s.slice_choices.update(|c| c.quality = Some(v))
                        />
                    </div>
                    <div class="row">
                        {named("Infill", |c| c.infill.is_some(), |c| c.infill = None)}
                        <NumField label="" title="Infill" unit="%" step=5.0 whole=true value=number(|c, set| c.infill.unwrap_or(set.infill)) on_commit=move |v| whole(v, 0, 100, |c, n| c.infill = Some(n)) />
                    </div>
                    <div class="row">
                        {named("Walls", |c| c.walls.is_some(), |c| c.walls = None)}
                        <NumField label="" title="Walls" whole=true value=number(|c, set| c.walls.unwrap_or(set.walls)) on_commit=move |v| whole(v, 1, 20, |c, n| c.walls = Some(n)) />
                    </div>
                    <div class="row">
                        {named("Supports", |c| c.supports.is_some(), |c| c.supports = None)}
                        <Segmented label="Supports" options=vec![(false, "Off"), (true, "On")] value=switch(|c, set| c.supports.unwrap_or(set.supports)) on_change=move |on: bool| s.slice_choices.update(|c| c.supports = Some(on)) />
                    </div>
                    <div class="row">
                        {named("Brim", |c| c.brim.is_some(), |c| c.brim = None)}
                        <Segmented label="Brim" options=vec![(false, "Off"), (true, "On")] value=switch(|c, set| c.brim.unwrap_or(set.brim)) on_change=move |on: bool| s.slice_choices.update(|c| c.brim = Some(on)) />
                    </div>
                    <Switch label="Turn parts to print best" on=Signal::derive(move || s.slice_choices.with(|c| c.orient)) on_change=move |on: bool| s.slice_choices.update(|c| c.orient = on) />
                </div>
            </Show>
        }
    };
    // The project's printer among Bambu Studio's, or marked as none of them.
    let picker = move |slicer: &Slicer| {
        let printers = slicer.printers.clone();
        let known = slicer.known;
        let options = Signal::derive({
            let printers = printers.clone();
            move || {
                let mut all: Vec<(String, String)> = printers.iter().map(|p| (p.name.clone(), p.name.clone())).collect();
                if let Some(name) = printer.get().filter(|n| !known && all.iter().all(|p| p.0 != *n)) {
                    all.insert(0, (name.clone(), format!("{name} (no profile)")));
                }
                all
            }
        });
        let choose = move |name: String| {
            if let Some(p) = printers.iter().find(|p| p.name == name) {
                s.ops("Change printer", vec![Op::Printer { patch: json!({ "name": p.name, "bed": p.bed }) }]);
            }
        };
        view! {
            <div class="row">
                <span class="row-l">"Printer"</span>
                <Choice title="Printer" options value=Signal::derive(move || printer.get().unwrap_or_default()) on_change=choose />
            </div>
        }
    };
    let button = move || {
        let busy = s.slicing.get();
        let selected = s.sel.get();
        let Aim { ids, never, any } = s.watch(|st| aim(st, &selected)).unwrap_or_default();
        let what = match (any, ids.len()) {
            (false, _) => "Nothing to slice".to_owned(),
            (true, 0) => "Slice everything".to_owned(),
            (true, 1) => format!("Slice {}", s.names(&ids)),
            (true, n) => format!("Slice {n} selected"),
        };
        // Why there is less to slice than is shown or selected.
        let why = match (selected.len(), never) {
            (0, _) => (!any && s.watch(|st| st.doc.children(None).any(|n| !n.hidden && !n.hole)).unwrap_or(false)).then(|| "Everything visible is marked as not printed.".to_owned()),
            (_, 0) => None,
            (1, _) => Some(format!("{} is marked as not printed.", s.names(&selected))),
            (n, k) if n == k => Some(format!("The {n} selected are marked as not printed.")),
            (_, 1) => Some("1 of the selected is marked as not printed and stays out.".to_owned()),
            (_, k) => Some(format!("{k} of the selected are marked as not printed and stay out.")),
        };
        view! {
            {why.map(|why| view! { <p class="pane-note">{why}</p> })}
            // Orange until there is a slice of the model as it is: after that the next step is the one that asks.
            <button type="button" class="btn block" class:primary=move || turn.get() != Turn::Done disabled=busy.is_some() || !any aria-busy=busy.is_some().to_string() on:click=move |_| slice()>
                {match busy {
                    Some(start) => {
                        let seconds = ((now.get() - start) / 1000.0).max(0.0) as u64;
                        view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>{format!("Slicing… {}:{:02}", seconds / 60, seconds % 60)} }.into_any()
                    }
                    None => view! { {icon(icons::LAYERS)}{what} }.into_any(),
                }}
            </button>
        }
    };
    // Asking Bambu Studio to open the slice, for what Yard does not offer. Nothing is recorded: this is no hand-over to a printer.
    let opening = RwSignal::new(false);
    let tune = move |id: String| {
        if opening.get_untracked() {
            return;
        }
        opening.set(true);
        spawn_local(async move {
            let answer = net::post_only(&format!("/api/slices/{}/open", net::encode(&id)), &json!({})).await;
            // The panel may be gone by now.
            let _ = opening.try_set(false);
            match answer {
                // Bambu Studio takes a while to come up: until it does, this is all there is to see.
                Ok(()) => s.toast(ToastKind::Done, "Opening the slice in Bambu Studio.", None),
                Err(e) => s.error(e),
            }
        });
    };
    let result = move || {
        s.sliced.get().map(|(sliced, _)| {
            let index = s.plate_index.get().min(sliced.plates.len().saturating_sub(1));
            let old = stale();
            let id = sliced.id.clone();
            let path = sliced.path.clone();
            let file = path.rsplit('/').next().unwrap_or_default().to_owned();
            let with = made_with(&sliced.plan.settings);
            let plate = sliced.plates.get(index).cloned();
            let plates = sliced.plates.len();
            let shown = move || s.previewing.get() && s.plate.with(|p| p.as_ref().is_some_and(|p| p.index == index));
            view! {
                <div class="sliced" class:stale=old>
                    {old.then(|| view! { <p class="aged" role="status">{icon(icons::TRIANGLE_ALERT)}<span>"The model changed since this slice. Slice again to print what you see."</span></p> })}
                    {(plates > 1).then(|| {
                        let at = Signal::derive(move || s.plate_index.get().min(plates - 1));
                        let pick = move |i: usize| if s.previewing.get_untracked() { show_plate(i) } else { s.plate_index.set(i) };
                        view! {
                            <div class="row">
                                <span class="row-l">{format!("{plates} plates")}</span>
                                {if plates <= PLATES.len() {
                                    view! { <Segmented label="Plate" options=(0..plates).map(|i| (i, PLATES[i])).collect() value=at on_change=pick /> }.into_any()
                                } else {
                                    let all: Vec<(String, String)> = (0..plates).map(|i| (i.to_string(), format!("Plate {}", i + 1))).collect();
                                    view! { <Choice title="Plate" options=all value=Signal::derive(move || at.get().to_string()) on_change=move |i: String| pick(i.parse().unwrap_or(0)) /> }.into_any()
                                }}
                            </div>
                        }
                    })}
                    {plate.map(|p| view! {
                        <dl class="facts">
                            <dt>"Time"</dt>
                            <dd>{duration(p.seconds)}</dd>
                            <dt>"Plastic"</dt>
                            <dd>{fmt((p.grams * 10.0).round() / 10.0)}" g · "{fmt((p.meters * 100.0).round() / 100.0)}" m"</dd>
                            <dt>"Layers"</dt>
                            <dd>{p.layers}</dd>
                            <dt>"Parts"</dt>
                            <dd>{p.objects.len()}</dd>
                        </dl>
                    })}
                    <p class="pane-note">{with}</p>
                    {(!sliced.warnings.is_empty()).then(|| view! {
                        <ul class="cautions">{sliced.warnings.iter().map(|w| view! { <li>{icon(icons::TRIANGLE_ALERT)}<span>{w.clone()}</span></li> }).collect_view()}</ul>
                    })}
                    <button type="button" class="btn small block" disabled=move || s.plate_loading.get() on:click=move |_| if shown() { leave() } else { show_plate(index) }>
                        {move || if s.plate_loading.get() {
                            view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>"Loading layers…" }.into_any()
                        } else if shown() {
                            view! { {icon(icons::SHAPE_BOX)}"Back to the model" }.into_any()
                        } else {
                            view! { {icon(icons::LAYERS)}"Preview layers" }.into_any()
                        }}
                    </button>
                    <div class="filed">
                        <span data-tip=path.clone()>{file}</span>
                        <button type="button" class="link" on:click=move |_| {
                            let path = path.clone();
                            spawn_local(async move {
                                if let Err(e) = net::post_only("/api/reveal", &json!({ "path": path })).await {
                                    s.error(e);
                                }
                            });
                        }>{icon(icons::FOLDER_SEARCH)}"Reveal in Finder"</button>
                    </div>
                    <div class="tune">
                        <button type="button" class="link" aria-describedby="tune-note" disabled=move || opening.get() aria-busy=move || opening.get().to_string() on:click=move |_| tune(id.clone())>
                            {move || if opening.get() { view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span> }.into_any() } else { icon(icons::EXTERNAL_LINK).into_any() }}
                            "Fine-tune in Bambu Studio"
                        </button>
                        <p class="pane-note" id="tune-note">
                            // What Bambu Studio gets is the file, not the model: of an old slice, the old parts.
                            {old.then_some("Opens the slice as it was made, before the model changed. ")}
                            "Changes made there stay there: Yard does not bring them back."
                        </p>
                    </div>
                </div>
            }
        })
    };
    let version = move || s.slicer.with(|r| r.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r.version.clone()));
    view! {
        <section class=move || turn.get().class()>
            <Step n=2 title="Slice" turn tail=Signal::derive(move || version().map(|v| format!("Bambu Studio {v}")).unwrap_or_default()) />
            {move || match s.slicer.get() {
                None => view! { <p class="pane-note">"Looking for Bambu Studio…"</p> }.into_any(),
                Some(Err(e)) => view! {
                    <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p>
                    <button type="button" class="btn small" on:click=move |_| load_slicer()>"Try again"</button>
                }
                .into_any(),
                Some(Ok(slicer)) if slicer.version.is_none() => view! {
                    <p class="pane-note">"Yard slices with Bambu Studio, which is not installed. Install it from bambulab.com, or in a terminal:"</p>
                    <code class="command">"brew install --cask bambu-studio"</code>
                    <button type="button" class="btn small" on:click=move |_| load_slicer()>"Check again"</button>
                }
                .into_any(),
                Some(Ok(slicer)) => {
                    let known = slicer.known;
                    view! {
                        {known.then(|| view! {
                            <p class="pane-note">"What is this print for?"</p>
                            {purposes}
                            {material(&slicer)}
                        })}
                        {picker(&slicer)}
                        {if known {
                            view! {
                                <div class="row">
                                    <span class="row-l">"Copies"</span>
                                    <NumField label="" title="Copies" whole=true value=number(|c, _| c.copies) on_commit=move |v| whole(v, 1, 99, |c, n| c.copies = n) />
                                </div>
                                <div class="chose" class:waits=move || waits.get()>{chose}</div>
                                // Without a plan nothing says what the purpose would get.
                                {move || planned.get().then(|| fine_print(&slicer))}
                            }
                            .into_any()
                        } else {
                            view! { <p class="aged" role="status">{icon(icons::TRIANGLE_ALERT)}<span>"Bambu Studio has no profile for this printer. Pick one of its printers to slice; other printers take the exported STL or 3MF."</span></p> }.into_any()
                        }}
                        {known.then(|| view! {
                            {button}
                            {move || s.slice_error.get().map(|e| view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> })}
                        })}
                    }
                    .into_any()
                }
            }}
            {result}
        </section>
    }
}

/// Plates few enough to pick side by side; more go in a list.
const PLATES: [&str; 6] = ["1", "2", "3", "4", "5", "6"];

/// What floats on the 3D view during the layer preview: the way back, the layer slider and the legend.
#[component]
pub fn Preview() -> impl IntoView {
    let s = store();
    let count = Memo::new(move |_| s.plate.with(|p| p.as_ref().map_or(0, |p| p.layers.len())));
    let height = move || s.plate.with(|p| p.as_ref().and_then(|p| p.layers.get(s.layer.get().wrapping_sub(1))).map_or(0.0, |l| l.z as f64));
    // How far up the track the current layer is, 0 to 1.
    let level = move || match count.get() {
        0 | 1 => 1.0,
        n => (s.layer.get().clamp(1, n) - 1) as f64 / (n - 1) as f64,
    };
    let track = NodeRef::<html::Div>::new();
    let slider = NodeRef::<html::Div>::new();
    let held = StoredValue::new(false);
    let aim = move |ev: &PointerEvent| {
        let Some(el) = track.get_untracked() else { return };
        let r = el.get_bounding_client_rect();
        let up = 1.0 - ((ev.client_y() as f64 - r.top()) / r.height().max(1.0)).clamp(0.0, 1.0);
        set_layer((up * (count.get_untracked().max(1) - 1) as f64).round() as i64 + 1);
    };
    // Arrow keys reach the slider as soon as the preview opens.
    Effect::new(move |_| {
        if let Some(el) = slider.get() {
            let _ = el.focus();
        }
    });
    let plates = move || s.sliced.with(|r| r.as_ref().map_or(0, |r| r.0.plates.len()));
    view! {
        <div class="preview-top">
            <button type="button" class="back glass" data-tip="Back to the model" data-key="Esc" on:click=move |_| leave()>{icon(icons::ARROW_LEFT)}"Model"</button>
            <span class="preview-name glass">
                {icon(icons::LAYERS)}
                {move || match (plates(), s.plate.with(|p| p.as_ref().map(|p| p.index))) {
                    (n, Some(i)) if n > 1 => format!("Layers · plate {} of {n}", i + 1),
                    _ => "Layers".to_owned(),
                }}
            </span>
            {move || stale().then(|| view! { <span class="preview-name glass aged-tag" role="status">{icon(icons::TRIANGLE_ALERT)}"Out of date"</span> })}
        </div>
        <div
            class="layers glass"
            node_ref=slider
            role="slider"
            tabindex="0"
            aria-label="Layer"
            aria-orientation="vertical"
            aria-valuemin="1"
            aria-valuemax=move || count.get().to_string()
            aria-valuenow=move || s.layer.get().to_string()
            aria-valuetext=move || format!("Layer {} of {}, {} mm", s.layer.get(), count.get(), fmt((height() * 100.0).round() / 100.0))
            on:keydown=move |ev: KeyboardEvent| {
                if key(&ev.key(), ev.shift_key()) {
                    ev.prevent_default();
                    ev.stop_propagation();
                }
            }
        >
            <button type="button" class="key" tabindex="-1" aria-label="One layer up" data-tip="One layer up" data-key="↑" on:click=move |_| set_layer(s.layer.get_untracked() as i64 + 1)>{icon(icons::ARROW_UP)}</button>
            <div
                class="layers-track"
                node_ref=track
                on:pointerdown=move |ev: PointerEvent| {
                    if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                        let _ = el.set_pointer_capture(ev.pointer_id());
                    }
                    held.set_value(true);
                    aim(&ev);
                }
                on:pointermove=move |ev: PointerEvent| {
                    if held.get_value() {
                        aim(&ev);
                    }
                }
                on:pointerup=move |_| held.set_value(false)
                on:pointercancel=move |_| held.set_value(false)
            >
                <i class="layers-fill" style:height=move || format!("{}%", level() * 100.0)></i>
                <span class="layers-thumb" style:bottom=move || format!("{}%", level() * 100.0)>
                    <output class="layers-label">
                        <b>{move || s.layer.get()}</b>
                        <span>{move || format!("{} mm", fmt((height() * 100.0).round() / 100.0))}</span>
                    </output>
                </span>
            </div>
            <button type="button" class="key" tabindex="-1" aria-label="One layer down" data-tip="One layer down" data-key="↓" on:click=move |_| set_layer(s.layer.get_untracked() as i64 - 1)>{icon(icons::ARROW_DOWN)}</button>
            <span class="layers-count" aria-hidden="true">{move || count.get()}</span>
        </div>
    }
}

/// The colours of the layer preview, for the kinds of line the plate has.
#[component]
pub fn Legend() -> impl IntoView {
    let s = store();
    view! {
        <ul class="legend glass" aria-label="Colours">
            {move || {
                s.plate
                    .with(|p| p.as_ref().map(|p| p.features.clone()))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|f| {
                        let [r, g, b] = yard_render::feature_color(f);
                        view! { <li><i style:background=format!("rgb({r} {g} {b})")></i>{feature_name(f)}</li> }
                    })
                    .collect_view()
            }}
        </ul>
    }
}
