//! The Print panel: the way from the model to a finished print, one step after another, and beside it a look inside, the printer's profile, and export.

use std::collections::BTreeSet;

use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use yard_model::{DrawingOptions, ExportRequest, Exported, Format, Issue, Level, Num, Op, Report};

use crate::{
    engine,
    fields::{Field, Fields, Kind, written},
    icons, net,
    printer::{self, Gate},
    store::{Mode, Shade, ToastKind, fmt, store},
    widgets::{Segmented, Switch, icon},
};

/// How a step on the way to a print stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Something before it is still open.
    Wait,
    /// Neither waiting nor next: it can be used, and nothing asks for it.
    Idle,
    /// The next thing to do.
    Now,
    Done,
}

impl Turn {
    /// The classes of the step's section.
    pub fn class(self) -> &'static str {
        match self {
            Turn::Wait => "group step wait",
            Turn::Idle => "group step",
            Turn::Now => "group step now",
            Turn::Done => "group step done",
        }
    }
}

/// A step's heading: its place on the way to a print, how it stands, and a few words at its end.
#[component]
pub fn Step(n: u8, title: &'static str, #[prop(into)] turn: Signal<Turn>, #[prop(optional, into)] tail: Option<Signal<String>>) -> impl IntoView {
    view! {
        <h3 aria-current=move || (turn.get() == Turn::Now).then_some("step")>
            <i class="step-n" aria-hidden="true">{move || if turn.get() == Turn::Done { icon(icons::CHECK).into_any() } else { n.to_string().into_any() }}</i>
            {title}
            {tail.map(|tail| view! { <span class="count tail">{move || tail.get()}</span> })}
        </h3>
    }
}

/// Writes a file into the project's exports and offers to show it in Finder.
pub fn export(format: Format, ids: Vec<String>, drawing: DrawingOptions) {
    let s = store();
    spawn_local(async move {
        match net::post::<Exported>("/api/export", &ExportRequest { format, ids, drawing }).await {
            Ok(file) => {
                let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_owned();
                let path = file.path.clone();
                let reveal = Callback::new(move |_| {
                    let path = path.clone();
                    spawn_local(async move {
                        if let Err(e) = net::post_only("/api/reveal", &json!({ "path": path })).await {
                            s.error(e);
                        }
                    });
                });
                s.exported.set(Some(file));
                s.toast(ToastKind::Done, format!("Saved {name}"), Some(("Reveal in Finder".into(), reveal)));
            }
            Err(e) => s.error(e),
        }
    });
}

fn bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{} KB", fmt((n as f64 / 102.4).round() / 10.0)),
        _ => format!("{} MB", fmt((n as f64 / 104_857.6).round() / 10.0)),
    }
}

/// More issues of one kind than this share a row that opens.
pub const FOLD: usize = 3;

/// A level's class, icon and name.
fn look(level: Level) -> (&'static str, &'static str, &'static str) {
    match level {
        Level::Error => ("error", icons::CIRCLE_ALERT, "Problem"),
        Level::Warning => ("warning", icons::TRIANGLE_ALERT, "Warning"),
        Level::Info => ("", icons::INFO, "Note"),
    }
}

/// What the issues of one kind say, for the row that stands for all of them.
fn kind_title(level: Level, code: &str) -> String {
    match (code, level) {
        ("broken", _) => "Could not be built",
        ("not_watertight", _) => "Not watertight",
        ("off_bed", _) => "Off the bed",
        ("too_big", _) => "Larger than the printer",
        ("floating", _) => "Floating above the bed",
        ("unjoined", _) => "Stacked, not joined",
        ("thin_wall", Level::Error) => "Walls too thin to print",
        ("thin_wall", _) => "Thin walls",
        ("overhang", _) => "Overhangs",
        ("small_contact", _) => "Barely touching the bed",
        ("overlap", _) => "Overlapping",
        ("loose_parts", Level::Error) => "Pieces in the air",
        ("loose_parts", _) => "Separate pieces",
        ("loose_hole", _) => "Holes that cut nothing",
        _ => {
            let mut title = code.replace('_', " ");
            if let Some(first) = title.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            return title;
        }
    }
    .to_owned()
}

/// Selects top-level objects, as clicks in the outline would.
fn pick(ids: &[String]) {
    let s = store();
    if let Some(first) = ids.first() {
        s.select_in_tree(first, false);
        s.select(ids.to_vec());
    }
}

#[component]
pub fn Print() -> impl IntoView {
    let s = store();
    let report = RwSignal::new(None::<Result<Report, String>>);
    // The kinds of issue whose rows are open. Kept here: the list is made anew after every edit.
    let folds = RwSignal::new(BTreeSet::<(Level, String)>::new());
    let unprinted = Memo::new(move |_| s.watch(|st| st.doc.children(None).filter(|n| !n.hidden && n.print == yard_model::Print::Never).map(|n| n.id.clone()).collect::<Vec<_>>()).unwrap_or_default());
    let left_out = move || {
        let ids = unprinted.get();
        let n = ids.len();
        (n > 0).then(|| {
            view! {
                <p class="pane-note left-out">
                    {move || {
                        let what = if n == 1 { "1 object is".to_owned() } else { format!("{n} objects are") };
                        if s.only_printed.get() { format!("{what} not printed, and left out of the view.") } else { format!("{what} not printed.") }
                    }}
                    " "
                    <button type="button" class="link" on:click=move |_| pick(&ids)>{if n == 1 { "Select it" } else { "Select them" }}</button>
                </p>
            }
        })
    };
    let rev = Memo::new(move |_| s.watch(|st| st.rev));
    Effect::new(move |_| {
        let Some(asked) = rev.get() else { return };
        spawn_local(async move {
            let answer = net::get::<Report>("/api/check").await;
            // A newer state has its own check on the way, and the panel may be gone.
            if rev.try_get_untracked() == Some(Some(asked)) {
                report.set(Some(answer));
            }
        });
    });
    // What is done of the way to a print: the model passes, a slice of it as it is, nothing in the way of that slice, and its hand-over.
    // Each is done by itself: a slice can be made of a model with problems.
    let done = Memo::new(move |_| {
        let passes = report.with(|r| matches!(r, Some(Ok(r)) if !r.parts.is_empty() && r.issues.iter().all(|i| i.level != Level::Error)));
        let slice = s.sliced.with(|r| r.as_ref().map(|r| r.0.id.clone()));
        let fresh = slice.is_some() && !crate::slice::stale();
        let clear = printer::gate() == Some(Gate::Clear);
        let handed = slice.is_some() && s.handed.with(|h| h.as_ref().map(|h| &h.0) == slice.as_ref());
        [passes, fresh, clear, handed]
    });
    // The step after the last that is done is the next thing to do.
    let next = Memo::new(move |_| done.get().iter().rposition(|d| *d).map_or(0, |last| last + 1));
    let turn = move |step: usize| {
        Signal::derive(move || match (done.get()[step], next.get()) {
            (true, _) => Turn::Done,
            (_, next) if next == step => Turn::Now,
            // Checking and slicing wait for nothing.
            (_, next) if next > step || step < 2 => Turn::Idle,
            _ => Turn::Wait,
        })
    };
    let issue = move |issue: Issue| {
        let (tone, d, word) = look(issue.level);
        let (node, at, fix, message) = (issue.node.clone(), issue.at, issue.fix.clone(), issue.message.clone());
        let name = node.as_ref().map(|id| s.names(std::slice::from_ref(id)));
        let go = move |_| {
            if let Some(id) = &node {
                s.select_in_tree(id, false);
            }
            s.mode.set(Mode::Model);
            engine::with(|e| match at {
                Some(p) => e.zoom_to(glam::Vec3::from(p.map(|v| v as f32)), 30.0),
                None => e.fit(),
            });
        };
        let label = format!("Fix: {message}");
        view! {
            <li class=format!("issue {tone}")>
                <button type="button" class="issue-go" data-tip="Show where" on:click=go>
                    <span class="issue-ic" role="img" aria-label=word>{icon(d)}</span>
                    <span class="issue-text">
                        {name.map(|n| view! { <strong>{n}</strong> })}
                        {message}
                    </span>
                </button>
                {(!fix.is_empty()).then(|| {
                    let fix = fix.clone();
                    view! { <button type="button" class="btn small" on:click=move |_| s.ops(label.clone(), fix.clone())>{icon(icons::WRENCH)}"Fix"</button> }
                })}
            </li>
        }
    };
    // One row for many issues of a kind. It opens to each of them.
    let fold = move |list: Vec<Issue>| {
        let (level, count) = (list[0].level, list.len());
        let (tone, d, word) = look(level);
        let title = kind_title(level, &list[0].code);
        let mut names: Vec<String> = Vec::new();
        for id in list.iter().filter_map(|i| i.node.as_ref()) {
            let name = s.names(std::slice::from_ref(id));
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let more = names.len() > FOLD;
        names.truncate(FOLD);
        let who = names.join(", ") + if more { ", …" } else { "" };
        let key = StoredValue::new((level, list[0].code.clone()));
        let list = StoredValue::new(list);
        let open = move || folds.with(|f| f.contains(&key.get_value()));
        let toggle = move |_| {
            folds.update(|f| {
                let key = key.get_value();
                if !f.remove(&key) {
                    f.insert(key);
                }
            })
        };
        view! {
            <li class=format!("fold {tone}")>
                <button type="button" class="issue-go" aria-expanded=move || open().to_string() data-tip=move || if open() { "Hide them" } else { "Show each" } on:click=toggle>
                    <span class="issue-ic" role="img" aria-label=word>{icon(d)}</span>
                    <span class="issue-text">
                        <strong>{title}<span class="count">{count}</span></strong>
                        <span class="fold-who">{who}</span>
                    </span>
                    <span class="twist" class:open=open>{icon(icons::CHEVRON_RIGHT)}</span>
                </button>
                <Show when=open>
                    <ul class="issues">{list.get_value().into_iter().map(issue).collect_view()}</ul>
                </Show>
            </li>
        }
    };
    let checks = move || match report.get() {
        None => view! { <p class="pane-note">"Checking…"</p> }.into_any(),
        Some(Err(e)) => view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> }.into_any(),
        Some(Ok(r)) => {
            let count = |level: Level| r.issues.iter().filter(|i| i.level == level).count();
            let (errors, warnings) = (count(Level::Error), count(Level::Warning));
            let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
            let (class, summary) = match (errors, warnings, r.parts.len()) {
                (0, 0, 0) => ("verdict", "Nothing to print yet".to_owned()),
                (0, 0, _) => ("verdict ok", "Ready to print".to_owned()),
                (0, w, _) => ("verdict warning", plural(w, "warning")),
                (e, 0, _) => ("verdict error", plural(e, "problem")),
                (e, w, _) => ("verdict error", format!("{}, {}", plural(e, "problem"), plural(w, "warning"))),
            };
            let mut issues = r.issues.clone();
            issues.sort_by_key(|i| i.level);
            // Issues of one kind stay together, so that many of them can share a row.
            let mut kinds: Vec<Vec<Issue>> = Vec::new();
            for issue in issues {
                match kinds.iter_mut().find(|kind| kind[0].level == issue.level && kind[0].code == issue.code) {
                    Some(kind) => kind.push(issue),
                    None => kinds.push(vec![issue]),
                }
            }
            // Parts that read the same share a row: name, size, weight, and who they are.
            let mut parts: Vec<(String, String, String, Vec<String>)> = Vec::new();
            for p in &r.parts {
                let (size, weight) = (p.size.map(|v| fmt((v * 10.0).round() / 10.0)).join(" × "), fmt((p.grams * 10.0).round() / 10.0));
                match parts.iter_mut().find(|row| row.0 == p.name && row.1 == size && row.2 == weight) {
                    Some(row) => row.3.push(p.id.clone()),
                    None => parts.push((p.name.clone(), size, weight, vec![p.id.clone()])),
                }
            }
            view! {
                <p class=class>{icon(if errors + warnings == 0 { icons::CHECK } else { icons::TRIANGLE_ALERT })}{summary}</p>
                <ul class="issues">
                    {kinds.into_iter().map(|kind| if kind.len() > FOLD { fold(kind).into_any() } else { kind.into_iter().map(issue).collect_view().into_any() }).collect_view()}
                </ul>
                {(!parts.is_empty()).then(|| view! {
                    <table class="parts">
                        <thead><tr><th>"Part"</th><th>"Size, mm"</th><th>"Weight"</th></tr></thead>
                        <tbody>
                            {parts
                                .into_iter()
                                .map(|(name, size, weight, ids)| {
                                    let n = ids.len();
                                    // The whole name, for one that two lines cut short.
                                    let tip = if n > 1 { format!("{name}: select all {n}") } else { name.clone() };
                                    view! {
                                        <tr>
                                            <td>
                                                <span class="part">
                                                    <button type="button" class="link" data-tip=tip on:click=move |_| pick(&ids)><span class="part-name">{name}</span></button>
                                                    {(n > 1).then(|| view! { <span class="count">"× "{n}</span> })}
                                                </span>
                                            </td>
                                            <td>{size}</td>
                                            <td>{weight}" g"</td>
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                })}
            }
            .into_any()
        }
    };
    // The section cut: an axis, and how far along the bed it stands.
    let axis = Signal::derive(move || s.clip.get().map(|c| c.0));
    let reach = move |axis: usize| s.peek(|st| st.doc.printer.bed[axis] as f32).unwrap_or(256.0);
    let range = move || match s.clip.get() {
        Some((2, _)) => (0.0, reach(2)),
        Some((a, _)) => (-reach(a) / 2.0, reach(a) / 2.0),
        None => (0.0, 1.0),
    };
    let choose = move |a: Option<usize>| {
        s.clip.set(a.map(|a| {
            // Starts in the middle of what is there.
            let mid = engine::with(|e| e.bounds(&s.peek(|st| st.doc.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>()).unwrap_or_default())).flatten().map_or(if a == 2 { 10.0 } else { 0.0 }, |[lo, hi]| (lo[a] + hi[a]) / 2.0);
            (a, mid)
        }));
    };
    let printer = Signal::derive(move || s.watch(|st| serde_json::to_value(&st.doc.printer).unwrap_or_default()).unwrap_or_default());
    let set_printer = move |(field, value, live): (Field, Value, bool)| {
        // The printer's numbers are plain: a formula is worked out before it is stored.
        let value = match serde_json::from_value::<Num>(value.clone()) {
            Ok(n @ Num::Expr(_)) if field.kind == Kind::Num => json!(s.env.with_untracked(|env| env.get(&n)).unwrap_or(0.0)),
            _ => value,
        };
        let ops = vec![Op::Printer { patch: json!({ field.key: written(&printer.get_untracked(), &field, value) }) }];
        if live { s.live(&format!("printer {}", field.key), "Change printer", ops) } else { s.ops("Change printer", ops) }
    };
    let plain = |key, label, unit, kind| Field { key, index: None, label, unit, kind };
    let bed = |index, label| Field { key: "bed", index: Some(index), label, unit: "mm", kind: Kind::Num };
    let fields = vec![
        plain("name", "Printer", "", Kind::Text),
        bed(0, "X"),
        bed(1, "Y"),
        bed(2, "Z"),
        plain("nozzle", "Nozzle", "mm", Kind::Num),
        plain("layer", "Layer height", "mm", Kind::Num),
        plain("overhang", "Overhang limit", "°", Kind::Num),
        plain("material", "Material", "", Kind::Text),
        plain("density", "Density", "g/cm³", Kind::Num),
    ];
    let save = move |format: Format, name: &'static str| {
        view! { <button type="button" class="btn small" on:click=move |_| export(format, s.sel.get_untracked(), DrawingOptions::default())>{name}</button> }
    };
    view! {
        <printer::Underway />
        <section class=move || turn(0).get().class()>
            <Step n=1 title="Check" turn=turn(0) />
            // Only where it would change the view and leave something in it.
            <Show when=move || s.mixed.get()>
                <Switch label="Only what prints" tip="Leave what is not printed out of the 3D view" shortcut="P" on=s.only_printed on_change=move |on: bool| s.show_only_printed(on) />
            </Show>
            {left_out}
            {checks}
        </section>
        <crate::slice::SliceSection turn=turn(1) />
        <printer::Ready turn=turn(2) />
        <printer::Handover turn=turn(3) />
        <printer::Machines after=Signal::derive(move || next.get() == 4) />
        <printer::Printed />
        <section class="group">
            <h3>"Look inside"</h3>
            <Switch label="Shade overhangs" on=Signal::derive(move || s.shade.get() == Shade::Overhang) on_change=move |on: bool| s.shade.set(if on { Shade::Overhang } else { Shade::Shaded }) />
            <div class="row">
                <span class="row-l">"Section"</span>
                <Segmented label="Section plane" options=vec![(None, "Off"), (Some(0), "X"), (Some(1), "Y"), (Some(2), "Z")] value=axis on_change=choose />
            </div>
            <Show when=move || s.clip.with(Option::is_some)>
                <label class="slider">
                    <input
                        type="range"
                        aria-label="Section position"
                        step="0.5"
                        prop:min=move || range().0
                        prop:max=move || range().1
                        prop:value=move || s.clip.get().map_or(0.0, |c| c.1)
                        on:input=move |ev| {
                            if let Ok(at) = event_target_value(&ev).parse::<f32>() {
                                s.clip.update(|c| {
                                    if let Some(c) = c {
                                        c.1 = at;
                                    }
                                });
                            }
                        }
                    />
                    <output>{move || s.clip.get().map(|c| format!("{} mm", fmt(c.1 as f64)))}</output>
                </label>
            </Show>
        </section>
        <section class="group">
            <h3>"Profile and material"</h3>
            <Fields fields json=printer on_set=set_printer />
        </section>
        <section class="group">
            <h3>"Export"</h3>
            <p class="pane-note">{move || match s.sel.with(Vec::len) { 0 => "Everything visible.".to_owned(), n => format!("Only the {n} selected.") }}</p>
            <div class="acts">{save(Format::Stl, "STL")}{save(Format::ThreeMf, "3MF")}{save(Format::Step, "STEP")}{save(Format::Glb, "GLB")}</div>
            {move || s.exported.get().map(|file| {
                let path = file.path.clone();
                view! {
                    <div class="saved">
                        <span data-tip=file.path.clone()>{file.path.rsplit('/').next().unwrap_or_default().to_owned()}" · "{bytes(file.bytes)}</span>
                        <button type="button" class="link" on:click=move |_| {
                            let path = path.clone();
                            spawn_local(async move {
                                if let Err(e) = net::post_only("/api/reveal", &json!({ "path": path })).await {
                                    s.error(e);
                                }
                            });
                        }>{icon(icons::FOLDER_SEARCH)}"Reveal in Finder"</button>
                    </div>
                }
            })}
        </section>
    }
}
