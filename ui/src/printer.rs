//! From a slice to a finished print: whether everything is ready, the hand-over, the printer on the desk, and what was printed.
//! Yard reads the printer and hands prints over. It starts, stops and changes nothing there.

use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local};
use serde_json::json;
use yard_model::{AddPrinter, LinkedPrinter, Live, Outcome, Preflight, PreflightItem, PreflightLevel, PrintPhase, PrintRecord, PrintUpdate, PrinterLink, PrinterStatus, Printers, SendPrint, Sender, Tray};

use crate::{
    clock, icons, net,
    print::{Step, Turn},
    slice::duration,
    store::{Side, ToastKind, fmt, store},
    widgets::{Choice, Item, Menu, TextField, icon},
};

/// Asks the server for its printers. The socket brings every change after that.
pub fn load() {
    let s = store();
    spawn_local(async move {
        match net::get::<Printers>("/api/printers").await {
            Ok(printers) => take(printers),
            // What the socket brought meanwhile is worth more than a question that failed.
            Err(e) => {
                if s.printers.with_untracked(|p| !matches!(p, Some(Ok(_)))) {
                    s.printers.set(Some(Err(e)));
                }
            }
        }
    });
}

/// A print that is under way, which ends in a notice.
fn active(phase: PrintPhase) -> bool {
    matches!(phase, PrintPhase::Preparing | PrintPhase::Printing | PrintPhase::Paused)
}

/// What a printer is called: the name it was given, else what it is.
fn title(link: &PrinterLink) -> String {
    [&link.name, &link.model, &link.serial].into_iter().find(|t| !t.is_empty()).cloned().unwrap_or_default()
}

fn program(to: Sender) -> &'static str {
    match to {
        Sender::Connect => "Bambu Connect",
        Sender::Studio => "Bambu Studio",
    }
}

/// Takes the printers as the server tells them, and says so when a print ended or stopped while this page watched it.
pub fn take(now: Printers) {
    let s = store();
    let notices: Vec<(ToastKind, String)> = s.printers.with_untracked(|before| {
        let Some(Ok(before)) = before else { return vec![] };
        now.printers
            .iter()
            .filter_map(|p| {
                let PrinterStatus::Online(live) = &p.status else { return None };
                let PrinterStatus::Online(was) = &before.printers.iter().find(|b| b.link.serial == p.link.serial)?.status else { return None };
                if !active(was.phase) {
                    return None;
                }
                let name = title(&p.link);
                let job = if live.job.is_empty() { "the print" } else { &live.job };
                let said = live.errors.first().map(|e| &e.text);
                match live.phase {
                    PrintPhase::Finished => Some((ToastKind::Done, format!("{name} finished {job}"))),
                    PrintPhase::Failed => Some((ToastKind::Error, said.map_or_else(|| format!("{name}: {job} failed"), |said| format!("{name}: {job} failed. {said}")))),
                    // The error may come a moment after the pause: said once, when both are there.
                    PrintPhase::Paused if was.phase != PrintPhase::Paused || was.errors.is_empty() => said.map(|said| (ToastKind::Error, format!("{name} paused: {said}"))),
                    _ => None,
                }
            })
            .collect()
    });
    if s.printers.with_untracked(|p| !matches!(p, Some(Ok(p)) if *p == now)) {
        s.printers.set(Some(Ok(now)));
    }
    for (kind, text) in notices {
        s.toast(kind, text, Some(("Show".into(), Callback::new(|_| reveal()))));
    }
}

/// Opens the Print panel at the printer.
pub fn reveal() {
    let s = store();
    s.side.set(Side::Print);
    s.right_open.set(true);
    // The panel is drawn after this.
    request_animation_frame(|| {
        if let Some(el) = document().get_element_by_id("step-printer") {
            el.scroll_into_view();
        }
    });
}

/// Reads the printer the panel is about: the chosen one while it is there, else the first. Runs again when the printers or the choice change.
fn with_chosen<R>(f: impl FnOnce(&LinkedPrinter) -> R) -> Option<R> {
    let s = store();
    let serial = s.printer.get();
    s.printers.with(|p| {
        let all = &p.as_ref()?.as_ref().ok()?.printers;
        all.iter().find(|p| Some(&p.link.serial) == serial.as_ref()).or(all.first()).map(f)
    })
}

/// The printer without what changes all through a print, so that it stays equal while nothing a check looks at has changed.
fn settled(p: &LinkedPrinter) -> LinkedPrinter {
    let mut p = p.clone();
    if let PrinterStatus::Online(live) = &mut p.status {
        let Live { phase, nozzle_size, trays, errors, developer, .. } = std::mem::take(&mut **live);
        **live = Live { phase, nozzle_size, trays, errors, developer, ..Live::default() };
        for tray in &mut live.trays {
            tray.active = false;
        }
    }
    p
}

/// What stands between a slice and its hand-over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The answer is not there yet, or could not be had.
    Asking,
    Stopped,
    /// So many things are left to look at.
    Unlooked(usize),
    Clear,
}

/// What a ticked item is remembered by.
fn tick_key(item: &PreflightItem) -> String {
    format!("{}\n{}", item.what, item.text)
}

/// Whether the last slice may be handed over; `None` without a slice. Runs again when the slice, the answer about it or the ticks change.
pub fn gate() -> Option<Gate> {
    let s = store();
    let slice = s.sliced.with(|r| r.as_ref().map(|r| r.0.id.clone()))?;
    Some(s.preflight.with(|p| match p {
        Some((id, Ok(answer))) if *id == slice => {
            let open = s.looked.with(|(of, ticked)| answer.items.iter().filter(|i| i.level == PreflightLevel::Look && !(*of == slice && ticked.contains(&tick_key(i)))).count());
            if !answer.ready || answer.items.iter().any(|i| i.level == PreflightLevel::Stop) {
                Gate::Stopped
            } else if open > 0 {
                Gate::Unlooked(open)
            } else {
                Gate::Clear
            }
        }
        _ => Gate::Asking,
    }))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// The third step: what the server says about the slice and the chosen printer, and what only the user can see, to tick off.
#[component]
pub fn Ready(#[prop(into)] turn: Signal<Turn>) -> impl IntoView {
    let s = store();
    let slice = Memo::new(move |_| s.sliced.with(|r| r.as_ref().map(|r| r.0.id.clone())));
    // What the answer hangs on. It is asked for again when any of this changes, not with every degree and percent the printer reports.
    let about = Memo::new(move |_| slice.get().map(|id| (id, with_chosen(settled), s.printers.with(|p| matches!(p, Some(Ok(p)) if p.connect)))));
    let again = RwSignal::new(0_u32);
    Effect::new(move |_| {
        again.track();
        let Some(asked) = about.get() else { return };
        let mut url = format!("/api/slices/{}/preflight", net::encode(&asked.0));
        if let Some(p) = &asked.1 {
            url += &format!("?serial={}", net::encode(&p.link.serial));
        }
        spawn_local(async move {
            let answer = net::get::<Preflight>(&url).await;
            // Something else is asked about by now, or the panel is gone.
            if about.try_get_untracked().flatten().as_ref() == Some(&asked) {
                s.preflight.set(Some((asked.0, answer)));
            }
        });
    });
    let tick = move |key: String| {
        let Some(slice) = slice.get_untracked() else { return };
        s.looked.update(|(of, ticked)| {
            // The ticks of another slice say nothing about this one.
            if *of != slice {
                *of = slice;
                ticked.clear();
            }
            if !ticked.remove(&key) {
                ticked.insert(key);
            }
        });
    };
    let item = move |item: PreflightItem| match item.level {
        PreflightLevel::Look => {
            let key = tick_key(&item);
            let ticked = {
                let key = key.clone();
                move || s.looked.with(|(of, ticked)| slice.with(|slice| slice.as_ref() == Some(of)) && ticked.contains(&key))
            };
            view! {
                <li class="look">
                    <button type="button" role="checkbox" aria-checked=move || ticked().to_string() on:click=move |_| tick(key.clone())>
                        <span class="tick" aria-hidden="true">{icon(icons::CHECK)}</span>
                        <span>{item.text}</span>
                    </button>
                </li>
            }
            .into_any()
        }
        level => {
            let (class, d, word) = match level {
                PreflightLevel::Stop => ("stop", icons::BAN, "Stops the print"),
                PreflightLevel::Warn => ("warn", icons::TRIANGLE_ALERT, "Warning"),
                _ => ("ok", icons::CHECK, "Fine"),
            };
            view! { <li class=class><span class="ready-ic" role="img" aria-label=word>{icon(d)}</span><span>{item.text}</span></li> }.into_any()
        }
    };
    let answer = Memo::new(move |_| s.preflight.with(|p| p.as_ref().filter(|p| slice.with(|slice| slice.as_ref() == Some(&p.0))).map(|p| p.1.clone())));
    let verdict = move || {
        let count = |level| answer.with(|a| a.as_ref().and_then(|a| a.as_ref().ok()).map_or(0, |a| a.items.iter().filter(|i| i.level == level).count()));
        let (class, d, text) = match gate()? {
            Gate::Asking => return None,
            Gate::Stopped => match count(PreflightLevel::Stop) {
                0 => ("verdict error", icons::BAN, "Not ready to print".to_owned()),
                n => ("verdict error", icons::BAN, plural(n, "thing stops this print", "things stop this print")),
            },
            Gate::Unlooked(n) => ("verdict", icons::EYE, plural(n, "thing to look at", "things to look at")),
            Gate::Clear => match count(PreflightLevel::Warn) {
                0 => ("verdict ok", icons::CHECK, "Ready".to_owned()),
                n => ("verdict warning", icons::TRIANGLE_ALERT, format!("Ready, with {}", plural(n, "warning", "warnings"))),
            },
        };
        Some(view! { <p class=class>{icon(d)}{text}</p> })
    };
    let list = move || match (slice.get(), answer.get()) {
        (None, _) => view! { <p class="pane-note">"Slice first. Then Yard checks the slice against the printer."</p> }.into_any(),
        (_, None) => view! { <p class="pane-note">"Checking…"</p> }.into_any(),
        (_, Some(Err(e))) => view! {
            <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p>
            <button type="button" class="btn small" on:click=move |_| again.update(|n| *n += 1)>"Try again"</button>
        }
        .into_any(),
        (_, Some(Ok(answer))) => {
            let mut items = answer.items;
            // What stops comes first, then what is to be done, and what is fine last.
            items.sort_by_key(|i| match i.level {
                PreflightLevel::Stop => 0,
                PreflightLevel::Look => 1,
                PreflightLevel::Warn => 2,
                PreflightLevel::Ok => 3,
            });
            let alone = about.with(|a| a.as_ref().is_some_and(|a| a.1.is_none()));
            view! {
                <ul class="ready">{items.into_iter().map(item).collect_view()}</ul>
                <p class="pane-note left-out">
                    {alone.then_some("No printer is added, so this is about the slice alone. ")}
                    <button type="button" class="link" on:click=move |_| again.update(|n| *n += 1)>"Check again"</button>
                </p>
            }
            .into_any()
        }
    };
    view! {
        <section class=move || turn.get().class()>
            <Step n=3 title="Ready?" turn tail=Signal::derive(move || with_chosen(|p| title(&p.link)).unwrap_or_default()) />
            {verdict}
            {list}
        </section>
    }
}

/// The fourth step: hands the slice to the program that prints it. Print is pressed there, not here.
#[component]
pub fn Handover(#[prop(into)] turn: Signal<Turn>) -> impl IntoView {
    let s = store();
    let busy = RwSignal::new(false);
    let connect = Memo::new(move |_| s.printers.with(|p| matches!(p, Some(Ok(p)) if p.connect)));
    let send = move |to: Sender| {
        let Some(id) = s.sliced.with_untracked(|r| r.as_ref().map(|r| r.0.id.clone())) else { return };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let serial = s.printer.with_untracked(|chosen| {
            s.printers.with_untracked(|p| {
                let all = &p.as_ref()?.as_ref().ok()?.printers;
                all.iter().find(|p| Some(&p.link.serial) == chosen.as_ref()).or(all.first()).map(|p| p.link.serial.clone())
            })
        });
        spawn_local(async move {
            let answer = net::post::<PrintRecord>(&format!("/api/slices/{}/send", net::encode(&id)), &SendPrint { to, serial }).await;
            busy.set(false);
            match answer {
                Ok(record) => {
                    s.handed.set(Some((id, to)));
                    // The plate is looked at again before the next one.
                    s.looked.update(|l| l.1.clear());
                    s.prints.update(|prints| {
                        if let Some(Ok(list)) = prints {
                            list.retain(|r| r.id != record.id);
                            list.insert(0, record);
                        }
                    });
                    s.toast(ToastKind::Done, format!("Handed to {}. Press Print there.", program(to)), None);
                }
                Err(e) => s.error(e),
            }
        });
    };
    let handed = move || {
        let slice = s.sliced.with(|r| r.as_ref().map(|r| r.0.id.clone()))?;
        s.handed.with(|h| h.as_ref().filter(|h| h.0 == slice).map(|h| h.1))
    };
    let body = move || {
        let wait = |why: &'static str| view! { <p class="pane-note">{why}</p> }.into_any();
        match gate() {
            None => wait("Comes after the slice and its check."),
            Some(Gate::Asking) => wait("Waits for the check above."),
            Some(Gate::Stopped) => wait("Waits until nothing above stops it."),
            Some(Gate::Unlooked(_)) => wait(if handed().is_some() { "To hand it over once more, tick again what you looked at." } else { "Tick what you looked at above, then hand it over." }),
            Some(Gate::Clear) => {
                let to = if connect.get() { Sender::Connect } else { Sender::Studio };
                let next = turn.get() == Turn::Now;
                view! {
                    <button type="button" class="btn block" class:primary=next disabled=move || busy.get() aria-busy=move || busy.get().to_string() on:click=move |_| send(to)>
                        {move || if busy.get() { view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span> }.into_any() } else { icon(icons::PRINTER).into_any() }}
                        {match to {
                            Sender::Connect => "Send to Bambu Connect",
                            Sender::Studio => "Open in Bambu Studio",
                        }}
                    </button>
                    <p class="pane-note">
                        "Yard hands the file over and starts nothing. You press Print in "{program(to)}"."
                        // Bambu Studio is there whenever there is a slice: it made it.
                        {(to == Sender::Connect).then(|| view! { " "<button type="button" class="link" disabled=move || busy.get() on:click=move |_| send(Sender::Studio)>"Open in Bambu Studio instead"</button> })}
                    </p>
                }
                .into_any()
            }
        }
    };
    view! {
        <section class=move || turn.get().class()>
            <Step n=4 title="Print" turn />
            {move || handed().map(|to| view! { <p class="verdict ok">{icon(icons::CHECK)}<span>"Handed to "{program(to)}". Press Print there."</span></p> })}
            {body}
        </section>
    }
}

/// How a phase looks and what it is called.
fn phase_look(phase: PrintPhase) -> (&'static str, &'static str) {
    match phase {
        PrintPhase::Unknown => ("", "Connected"),
        PrintPhase::Idle => ("", "Idle"),
        PrintPhase::Preparing => ("", "Preparing"),
        PrintPhase::Printing => ("", "Printing"),
        PrintPhase::Paused => ("paused", "Paused"),
        PrintPhase::Finished => ("finished", "Finished"),
        PrintPhase::Failed => ("failed", "Failed"),
    }
}

fn time_left(minutes: u32) -> String {
    if minutes == 0 { "under a minute".to_owned() } else { duration(minutes as u64 * 60) }
}

/// While a print runs: how far it is, in reach wherever the panel is scrolled to.
#[component]
pub fn Underway() -> impl IntoView {
    let live = Memo::new(move |_| with_chosen(|p| match &p.status {
        PrinterStatus::Online(live) if active(live.phase) => Some((live.phase, live.percent.min(100), live.minutes_left)),
        _ => None,
    })
    .flatten());
    move || {
        live.get().map(|(phase, percent, left)| {
            let (class, name) = phase_look(phase);
            view! {
                <button type="button" class=format!("underway {class}") data-tip="Show the printer" on:click=move |_| reveal()>
                    <strong>{name}</strong>
                    <span>{percent}" %"{left.map(|m| format!(" · {} left", time_left(m)))}</span>
                    <i style:width=format!("{percent}%")></i>
                </button>
            }
        })
    }
}

/// The form in place of the printer's card: adds one, or changes this one.
#[derive(Clone, Debug, PartialEq)]
enum Form {
    Add,
    Change(PrinterLink),
}

/// The fifth step: the printer on the desk as it reports itself, and the way to add, change and forget one. `after`: everything before is done.
#[component]
pub fn Machines(#[prop(into)] after: Signal<bool>) -> impl IntoView {
    let s = store();
    let form = RwSignal::new(None::<Form>);
    let phase = Memo::new(move |_| with_chosen(|p| match &p.status {
        PrinterStatus::Online(live) => Some(live.phase),
        _ => None,
    })
    .flatten());
    let turn = Signal::derive(move || match (phase.get(), after.get()) {
        (Some(PrintPhase::Finished), true) => Turn::Done,
        (Some(phase), _) if active(phase) => Turn::Now,
        (_, true) => Turn::Now,
        _ => Turn::Idle,
    });
    // Read through memos: the printer reports every second, and only the card's live part is drawn anew for that.
    let problem = Memo::new(move |_| s.printers.with(|p| match p {
        None => Some(None),
        Some(Err(e)) => Some(Some(e.clone())),
        Some(Ok(_)) => None,
    }));
    let names = Memo::new(move |_| s.printers.with(|p| match p {
        Some(Ok(p)) => p.printers.iter().map(|p| (p.link.serial.clone(), title(&p.link))).collect::<Vec<_>>(),
        _ => vec![],
    }));
    let serial = Memo::new(move |_| with_chosen(|p| p.link.serial.clone()));
    let body = move || {
        if let Some(what) = form.get() {
            return view! { <PrinterForm what form /> }.into_any();
        }
        match (problem.get(), serial.get()) {
            (Some(None), _) => view! { <p class="pane-note">"Asking for the printers…"</p> }.into_any(),
            (Some(Some(e)), _) => view! {
                <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p>
                <button type="button" class="btn small" on:click=move |_| load()>"Try again"</button>
            }
            .into_any(),
            (None, None) => view! {
                <p class="pane-note">"No printer added. With one, Yard checks a slice against what is loaded, and follows the print."</p>
                <button type="button" class="btn small" on:click=move |_| form.set(Some(Form::Add))>{icon(icons::PLUS)}"Add a printer"</button>
            }
            .into_any(),
            (None, Some(serial)) => view! {
                {(names.with(Vec::len) > 1).then(|| view! {
                    <div class="row">
                        <span class="row-l">"Printer"</span>
                        <Choice title="Printer" options=names value=Signal::derive(move || with_chosen(|p| p.link.serial.clone()).unwrap_or_default()) on_change=move |serial: String| s.printer.set(Some(serial)) />
                    </div>
                })}
                <Machine serial form />
            }
            .into_any(),
        }
    };
    view! {
        <section id="step-printer" class=move || turn.get().class()>
            <Step n=5 title="Printer" turn tail="Read only" />
            {body}
        </section>
    }
}

/// Now and wanted, as "218 / 220 °C"; `None` for what the printer has not told.
fn degrees([now, wanted]: [f64; 2]) -> Option<String> {
    let (now, wanted) = (now.round(), wanted.round());
    if now == 0.0 && wanted == 0.0 {
        None
    } else if wanted > 0.0 {
        Some(format!("{now} / {wanted} °C"))
    } else {
        Some(format!("{now} °C"))
    }
}

fn tray(tray: Tray) -> impl IntoView {
    let empty = tray.material.is_empty();
    let tip = if empty { String::new() } else if tray.active { format!("{}, in use", tray.name) } else { tray.name.clone() };
    view! {
        <li class="tray" class:vacant=empty class:active=tray.active aria-current=tray.active.then_some("true") data-tip=tip>
            <i class="tray-dot" style:background=(!empty).then_some(tray.color)></i>
            <span class="tray-slot">{tray.slot}</span>
            <span class="tray-name">{if empty { "Empty".to_owned() } else { tray.material }}{(!empty && !tray.name.is_empty()).then(|| view! { <em>{tray.name}</em> })}</span>
            {tray.remain.filter(|_| !empty).map(|left| view! { <span class="tray-left"><i><b style:width=format!("{}%", left.min(100))></b></i>{left}" %"</span> })}
        </li>
    }
}

/// What an online printer reports. Made anew with every report: nothing here holds a state of its own.
fn live_view(live: Live) -> impl IntoView {
    let (class, name) = phase_look(live.phase);
    let job = !matches!(live.phase, PrintPhase::Unknown | PrintPhase::Idle);
    let running = active(live.phase);
    let percent = if live.phase == PrintPhase::Finished { 100 } else { live.percent.min(100) };
    let nozzle = match (live.nozzle_size, degrees(live.nozzle)) {
        (Some(size), Some(heat)) => Some(format!("{} mm · {heat}", fmt(size))),
        (Some(size), None) => Some(format!("{} mm", fmt(size))),
        (None, heat) => heat,
    };
    view! {
        <p class=format!("phase {class}")>
            <strong>{name}</strong>
            {job.then(|| view! { <span>{live.job}</span><output>{percent}" %"</output> })}
        </p>
        {job.then(|| view! {
            <div class=format!("meter {class}") role="progressbar" aria-label="Progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow=percent.to_string()><i style:width=format!("{percent}%")></i></div>
        })}
        <dl class="facts">
            {(running && live.layers > 0).then(|| view! { <dt>"Layer"</dt><dd>{live.layer}" of "{live.layers}</dd> })}
            {live.minutes_left.filter(|_| running).map(|m| view! { <dt>"Time left"</dt><dd>{time_left(m)}</dd> })}
            {nozzle.map(|nozzle| view! { <dt>"Nozzle"</dt><dd>{nozzle}</dd> })}
            {degrees(live.bed).map(|bed| view! { <dt>"Bed"</dt><dd>{bed}</dd> })}
            {live.chamber.map(|chamber| view! { <dt>"Chamber"</dt><dd>{chamber.round()}" °C"</dd> })}
        </dl>
        {(!live.trays.is_empty()).then(|| view! { <ul class="trays" aria-label="Spools">{live.trays.into_iter().map(tray).collect_view()}</ul> })}
        {live
            .errors
            .into_iter()
            .map(|e| {
                let (class, d) = if e.serious { ("problem", icons::CIRCLE_ALERT) } else { ("aged", icons::TRIANGLE_ALERT) };
                view! { <p class=class role=if e.serious { "alert" } else { "status" }>{icon(d)}<span>{e.text}" "<code>{e.code}</code></span></p> }
            })
            .collect_view()}
    }
}

/// One printer's card: who it is, with the way to change and forget it, and what it reports.
#[component]
fn Machine(serial: String, form: RwSignal<Option<Form>>) -> impl IntoView {
    let s = store();
    let serial = StoredValue::new(serial);
    let printer = move |f: &mut dyn FnMut(&LinkedPrinter)| {
        s.printers.with(|p| {
            if let Some(p) = p.as_ref().and_then(|p| p.as_ref().ok()).and_then(|p| p.printers.iter().find(|p| serial.with_value(|serial| p.link.serial == *serial))) {
                f(p);
            }
        })
    };
    let link = Memo::new(move |_| {
        let mut link = PrinterLink::default();
        printer(&mut |p| link = p.link.clone());
        link
    });
    let status = Memo::new(move |_| {
        let mut status = None;
        printer(&mut |p| status = Some(p.status.clone()));
        status
    });
    let forgetting = RwSignal::new(false);
    let forget = move |_| {
        let serial = serial.get_value();
        spawn_local(async move {
            match net::delete(&format!("/api/printers/{}", net::encode(&serial))).await {
                Ok(()) => load(),
                Err(e) => s.error(e),
            }
        });
    };
    let change = move || form.set(Some(Form::Change(link.get_untracked())));
    view! {
        <div class="machine">
            <header class="machine-head">
                <i
                    class="machine-dot"
                    class:online=move || status.with(|st| matches!(st, Some(PrinterStatus::Online(_))))
                    class:offline=move || status.with(|st| matches!(st, Some(PrinterStatus::Offline { .. })))
                    aria-hidden="true"
                ></i>
                <span class="machine-name">
                    <strong>{move || link.with(title)}</strong>
                    <span>{move || link.with(|l| [&l.model, &l.ip].into_iter().filter(|t| !t.is_empty() && **t != title(l)).cloned().collect::<Vec<_>>().join(" · "))}</span>
                </span>
                <Menu label="Change, forget, add another" trigger=|| icon(icons::ELLIPSIS)>
                    <Item label="Change name, address or code" on_click=move |_| change() />
                    <Item label="Forget this printer" danger=true on_click=move |_| forgetting.set(true) />
                    <div class="menu-sep"></div>
                    <Item label="Add another printer" icon=icons::PLUS on_click=move |_| form.set(Some(Form::Add)) />
                </Menu>
            </header>
            <Show when=move || forgetting.get()>
                <div class="confirm" role="alertdialog" aria-label="Forget this printer">
                    <span>"Forget it? Adding it again takes its access code."</span>
                    <button type="button" class="btn ghost small" on:click=move |_| forgetting.set(false)>"Keep"</button>
                    <button type="button" class="btn small" on:click=forget>"Forget"</button>
                </div>
            </Show>
            {move || status.get().map(|status| match status {
                PrinterStatus::Connecting => view! { <p class="pane-note linking"><span class="spin">{icon(icons::LOADER_CIRCLE)}</span>"Connecting…"</p> }.into_any(),
                PrinterStatus::Offline { why } => view! {
                    <p class="phase failed"><strong>"Offline"</strong></p>
                    <p class="machine-why">{why}</p>
                    <button type="button" class="btn small" on:click=move |_| change()>"Change address or code"</button>
                }
                .into_any(),
                PrinterStatus::Online(live) => live_view(*live).into_any(),
            })}
        </div>
    }
}

/// Adds a printer, found on the network or typed in, or changes one. Either asks for what stands on the printer's own screen.
#[component]
fn PrinterForm(what: Form, form: RwSignal<Option<Form>>) -> impl IntoView {
    let s = store();
    let old = match what {
        Form::Change(link) => Some(link),
        Form::Add => None,
    };
    let changing = old.is_some();
    let old = old.unwrap_or_default();
    let (name, ip, serial, model, code) = (RwSignal::new(old.name), RwSignal::new(old.ip), RwSignal::new(old.serial), RwSignal::new(old.model), RwSignal::new(String::new()));
    let (busy, problem, looking) = (RwSignal::new(false), RwSignal::new(None::<String>), RwSignal::new(false));
    let code_field = NodeRef::<html::Input>::new();
    let look = move || {
        if looking.get_untracked() {
            return;
        }
        looking.set(true);
        problem.set(None);
        spawn_local(async move {
            // Takes the seconds a printer needs to announce itself. What it found comes with the printers.
            let looked = net::post_only("/api/printers/discover", &json!({})).await;
            looking.set(false);
            match looked {
                Ok(()) => load(),
                Err(e) => problem.set(Some(e)),
            }
        });
    };
    if !changing {
        look();
    }
    let found = Memo::new(move |_| s.printers.with(|p| match p {
        Some(Ok(p)) => p.found.clone(),
        _ => vec![],
    }));
    let pick = move |link: PrinterLink| {
        name.set(title(&link));
        ip.set(link.ip);
        serial.set(link.serial);
        model.set(link.model);
        if let Some(field) = code_field.get_untracked() {
            let _ = field.focus();
        }
    };
    let complete = move || !serial.with(|v| v.trim().is_empty()) && !ip.with(|v| v.trim().is_empty()) && (changing || !code.with(|v| v.trim().is_empty()));
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() || !complete() {
            return;
        }
        let trimmed = |v: RwSignal<String>| v.with_untracked(|v| v.trim().to_owned());
        let add = AddPrinter { serial: trimmed(serial), ip: trimmed(ip), code: Some(trimmed(code)).filter(|c| !c.is_empty()), name: trimmed(name), model: trimmed(model) };
        busy.set(true);
        problem.set(None);
        spawn_local(async move {
            let answer = net::post::<Printers>("/api/printers", &add).await;
            busy.set(false);
            match answer {
                Ok(printers) => {
                    take(printers);
                    s.printer.set(Some(add.serial));
                    form.set(None);
                }
                Err(e) => problem.set(Some(e)),
            }
        });
    };
    let field = move |label: &'static str, value: RwSignal<String>, placeholder: &'static str| {
        view! {
            <label class="row">
                <span class="row-l">{label}</span>
                <input type="text" class="text" spellcheck="false" autocomplete="off" autocapitalize="off" placeholder=placeholder prop:value=move || value.get() on:input=move |ev| value.set(event_target_value(&ev)) />
            </label>
        }
    };
    view! {
        <form class="machine" on:submit=submit>
            <header class="machine-head">
                <span class="machine-name"><strong>{if changing { "Change the printer" } else { "Add a printer" }}</strong></span>
                <button type="button" class="key" aria-label="Cancel" data-tip="Cancel" on:click=move |_| form.set(None)>{icon(icons::X)}</button>
            </header>
            {(!changing).then(|| view! {
                <div class="found">
                    <p class="found-head">
                        "On your network"
                        {move || if looking.get() {
                            view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span> }.into_any()
                        } else {
                            view! { <button type="button" class="link" on:click=move |_| look()>"Look again"</button> }.into_any()
                        }}
                    </p>
                    {move || {
                        let list = found.get();
                        if list.is_empty() {
                            let none = if looking.get() { "Looking for printers…" } else { "None found. It has to be switched on and on this network. Or type it in below." };
                            return view! { <p class="pane-note">{none}</p> }.into_any();
                        }
                        list.into_iter()
                            .map(|link| {
                                let chosen = Signal::derive({
                                    let serial_of = link.serial.clone();
                                    move || serial.with(|s| *s == serial_of)
                                });
                                let (label, hint) = (title(&link), link.ip.clone());
                                view! {
                                    <button type="button" class="mi" role="radio" aria-checked=move || chosen.get().to_string() on:click=move |_| pick(link.clone())>
                                        <span class="mi-ic">{move || chosen.get().then(|| icon(icons::CHECK))}</span>
                                        <span class="mi-label">{label}</span>
                                        <span class="mi-hint">{hint}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }}
                </div>
            })}
            {field("Name", name, "Workshop P2S")}
            {field("Address", ip, "192.168.1.50")}
            {if changing {
                view! { <div class="row"><span class="row-l">"Serial"</span><span class="fixed">{move || serial.get()}</span></div> }.into_any()
            } else {
                field("Serial", serial, "15 characters").into_any()
            }}
            <label class="row">
                <span class="row-l">"Access code"</span>
                <input
                    node_ref=code_field
                    type="text"
                    class="text code"
                    spellcheck="false"
                    autocomplete="off"
                    autocapitalize="off"
                    placeholder=if changing { "Unchanged" } else { "8 characters" }
                    prop:value=move || code.get()
                    on:input=move |ev| code.set(event_target_value(&ev))
                />
            </label>
            <p class="pane-note">"On the printer's screen: Settings → LAN Only. The access code and the address are on that page. LAN Only Mode itself can stay off."</p>
            <p class="pane-note reads">{icon(icons::EYE)}<span>"Yard only reads the printer. It starts, stops and changes nothing there."</span></p>
            {move || problem.get().map(|e| view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> })}
            <div class="acts">
                <button type="button" class="btn ghost small" on:click=move |_| form.set(None)>"Cancel"</button>
                <button type="submit" class="btn primary small" disabled=move || busy.get() || !complete() aria-busy=move || busy.get().to_string()>
                    {move || busy.get().then(|| view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span> })}
                    {if changing { "Save" } else { "Add" }}
                </button>
            </div>
        </form>
    }
}

/// Asks the server what the project had printed.
fn load_prints() {
    let s = store();
    let Some(path) = s.peek(|st| st.path.clone()) else { return };
    spawn_local(async move {
        let answer = net::get::<Vec<PrintRecord>>("/api/prints").await;
        // Another project was opened meanwhile: its own record is on the way. And what is the same is not drawn anew.
        if s.peek(|st| st.path == path).unwrap_or(false) && s.prints.with_untracked(|p| p.as_ref() != Some(&answer)) {
            s.prints.set(Some(answer));
        }
    });
}

/// The facts of a failed print, as a question for the agent.
fn why(r: &PrintRecord) -> String {
    let s = store();
    let printer = r.serial.as_ref().and_then(|serial| s.printers.with_untracked(|p| p.as_ref()?.as_ref().ok()?.printers.iter().find(|p| p.link.serial == *serial).cloned()));
    let mut text = format!("The print \"{}\" failed. It was sent {} with {}", r.job, clock(r.sent), program(r.sender));
    if let Some(p) = &printer {
        text += &format!(" to {}", title(&p.link));
    }
    text += &format!(": {} ({}), {}, {}, planned {} and {} g.", plural(r.parts.len(), "part", "parts"), r.parts.join(", "), r.material, plural(r.plates, "plate", "plates"), duration(r.seconds), fmt((r.grams * 10.0).round() / 10.0));
    // What the printer says now belongs to this print only while it still holds it.
    if let Some(PrinterStatus::Online(live)) = printer.map(|p| p.status)
        && live.job == r.job
        && !live.errors.is_empty()
    {
        text += &format!(" The printer reports: {}.", live.errors.iter().map(|e| format!("{} ({})", e.text, e.code)).collect::<Vec<_>>().join("; "));
    }
    if !r.note.is_empty() {
        text += &format!(" My note: {}.", r.note.trim_end_matches('.'));
    }
    text + &format!(" Why did it fail, and what should change before the next try? It is print {} in Yard's record.", r.id)
}

/// Records shown before the rest is asked for.
const RECENT: usize = 4;

/// The sixth step: what was handed over and what became of it. The printer tells the server some of that; the rest the user says.
#[component]
pub fn Printed() -> impl IntoView {
    let s = store();
    let all = RwSignal::new(false);
    let open = RwSignal::new(None::<String>);
    // The server writes down what a printer tells it: asked again when one goes from one phase to another, and for another project.
    let phases = Memo::new(move |_| s.printers.with(|p| match p {
        Some(Ok(p)) => p.printers.iter().map(|p| match &p.status {
            PrinterStatus::Online(live) => Some(live.phase),
            _ => None,
        }).collect::<Vec<_>>(),
        _ => vec![],
    }));
    let path = Memo::new(move |_| s.watch(|st| st.path.clone()));
    Effect::new(move |_| {
        // Read, not only tracked: a memo nobody reads looks at nothing.
        phases.with(|_| ());
        if path.get().is_some() {
            load_prints();
        }
    });
    let ids = Memo::new(move |_| s.prints.with(|p| match p {
        Some(Ok(list)) => list.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        _ => vec![],
    }));
    let problem = Memo::new(move |_| s.prints.with(|p| p.as_ref().and_then(|p| p.as_ref().err().cloned())));
    let turn = Signal::derive(move || if ids.with(Vec::is_empty) { Turn::Wait } else { Turn::Idle });
    view! {
        <section class=move || turn.get().class()>
            <Step n=6 title="Printed" turn tail=Signal::derive(move || match ids.with(Vec::len) { 0 => String::new(), n => n.to_string() }) />
            {move || match problem.get() {
                Some(e) => view! {
                    <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p>
                    <button type="button" class="btn small" on:click=move |_| load_prints()>"Try again"</button>
                }
                .into_any(),
                None if ids.with(Vec::is_empty) => view! { <p class="pane-note">{move || if s.prints.with(Option::is_none) { "Asking what was printed…" } else { "Nothing printed yet. What you hand over is written down here." }}</p> }.into_any(),
                None => ().into_any(),
            }}
            <ul class="prints">
                <For each=move || ids.with(|ids| ids.iter().take(if all.get() { usize::MAX } else { RECENT }).cloned().collect::<Vec<_>>()) key=|id| id.clone() children=move |id| view! { <PrintRow id open /> } />
            </ul>
            {move || (!all.get() && ids.with(Vec::len) > RECENT).then(|| view! { <button type="button" class="link" on:click=move |_| all.set(true)>"All "{ids.with(Vec::len)}</button> })}
        </section>
    }
}

/// One print: when, what, how long and how heavy, and how it went. Opens to say that, and to write a note.
#[component]
fn PrintRow(id: String, open: RwSignal<Option<String>>) -> impl IntoView {
    let s = store();
    let id = StoredValue::new(id);
    let record = Memo::new(move |_| s.prints.with(|p| p.as_ref()?.as_ref().ok()?.iter().find(|r| id.with_value(|id| r.id == *id)).cloned()));
    let is_open = move || open.with(|open| id.with_value(|id| open.as_ref() == Some(id)));
    let update = move |change: PrintUpdate| {
        let url = id.with_value(|id| format!("/api/prints/{}", net::encode(id)));
        spawn_local(async move {
            match net::post::<PrintRecord>(&url, &change).await {
                Ok(now) => s.prints.update(|prints| {
                    if let Some(Ok(list)) = prints
                        && let Some(old) = list.iter_mut().find(|r| r.id == now.id)
                    {
                        *old = now;
                    }
                }),
                Err(e) => s.error(e),
            }
        });
    };
    let row = move |r: PrintRecord| {
        let (class, d, word) = match r.outcome {
            Outcome::Sent => ("", icons::CIRCLE_DASHED, "Handed over"),
            Outcome::Printing => ("printing", icons::LOADER_CIRCLE, "Printing"),
            Outcome::Done => ("done", icons::CHECK, "Done"),
            Outcome::Failed => ("failed", icons::CIRCLE_ALERT, "Failed"),
        };
        let facts = format!("{word} · {} · {} · {} g", plural(r.parts.len(), "part", "parts"), duration(r.seconds), fmt((r.grams * 10.0).round() / 10.0));
        let printer = r.serial.as_ref().and_then(|serial| s.printers.with_untracked(|p| p.as_ref()?.as_ref().ok()?.printers.iter().find(|p| p.link.serial == *serial).map(|p| title(&p.link))));
        let set = move |outcome: Outcome, d: &'static str, label: &'static str| {
            let on = r.outcome == outcome;
            view! {
                <button type="button" class="btn small" aria-pressed=on.to_string() on:click=move |_| if !on { update(PrintUpdate { outcome: Some(outcome), note: None }) }>{icon(d)}{label}</button>
            }
        };
        let failed = (r.outcome == Outcome::Failed).then(|| {
            let question = why(&r);
            view! { <button type="button" class="btn small ask-why" on:click=move |_| crate::viewport::ask(question.clone())>{icon(icons::BOT)}"Ask the agent why"</button> }
        });
        let note = r.note.clone();
        view! {
            <button
                type="button"
                class=format!("print-main {class}")
                aria-expanded=move || is_open().to_string()
                on:click=move |_| {
                    let closing = open.with_untracked(|open| id.with_value(|id| open.as_ref() == Some(id)));
                    open.set((!closing).then(|| id.get_value()));
                }
            >
                <span class="print-ic" class:spin=r.outcome == Outcome::Printing aria-hidden="true">{icon(d)}</span>
                <span class="print-text">
                    <strong><span>{r.job}</span><em>{clock(r.sent)}</em></strong>
                    <span>{facts}</span>
                    {(!r.note.is_empty()).then(|| view! { <span class="print-note">{r.note}</span> })}
                </span>
            </button>
            <Show when=is_open>
                <div class="print-more">
                    <dl class="facts">
                        <dt>"Parts"</dt>
                        <dd>{r.parts.join(", ")}</dd>
                        <dt>"Material"</dt>
                        <dd>{r.material.clone()}</dd>
                        {(r.plates > 1).then(|| view! { <dt>"Plates"</dt><dd>{r.plates}</dd> })}
                        <dt>"Sent with"</dt>
                        <dd>{program(r.sender)}</dd>
                        {printer.clone().map(|name| view! { <dt>"Printer"</dt><dd>{name}</dd> })}
                        {r.finished.map(|at| view! { <dt>"Ended"</dt><dd>{clock(at)}</dd> })}
                    </dl>
                    <div class="acts">{set(Outcome::Done, icons::CHECK, "Done")}{set(Outcome::Failed, icons::X, "Failed")}</div>
                    <TextField title="Note" placeholder="A note: what happened, what to change" value=Signal::stored(note.clone()) on_commit=move |note: String| update(PrintUpdate { outcome: None, note: Some(note) }) />
                </div>
            </Show>
            {failed}
        }
    };
    view! { <li class="print">{move || record.get().map(row)}</li> }
}
