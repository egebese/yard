//! Yard's editor: a 3D view with panels around it, showing the document the server holds and sending it edits.

mod actions;
mod create;
mod drawing;
mod engine;
mod fields;
mod icons;
mod inspector;
mod live;
mod net;
mod outline;
mod print;
mod printer;
mod simulate;
mod slice;
mod store;
mod testing;
mod viewport;
mod widgets;

use leptos::{ev, html, prelude::*, task::spawn_local};
use serde_json::json;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::KeyboardEvent;
use yard_model::{Op, Print, Project, Restore, State, Version};

use crate::{
    store::{Mode, Side, Store, ToastKind, store},
    widgets::{Item, Key, Menu, Segmented, icon},
};

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

/// 0: both panels float over the view; 1: the inspector docks; 2: the outline docks too.
pub(crate) fn breadth() -> u8 {
    match web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|v| v.as_f64()).unwrap_or(1200.0) {
        w if w < 760.0 => 0,
        w if w < 1100.0 => 1,
        _ => 2,
    }
}

/// Whether the page is in the desktop app, whose own agent panel stands beside it (`?app`).
pub(crate) fn in_app() -> bool {
    window().location().search().is_ok_and(|q| q.trim_start_matches('?').split('&').any(|p| p == "app" || p.starts_with("app=")))
}

fn dragged_files(ev: &web_sys::DragEvent) -> Option<web_sys::DataTransfer> {
    ev.data_transfer().filter(|d| d.types().includes(&"Files".into(), 0))
}

#[component]
fn App() -> impl IntoView {
    let s = Store::install(breadth());
    widgets::install_tooltips();
    net::connect(0);
    live::guard();
    Effect::new(move |_| s.post_selection());
    // Showing only what prints needs something to leave out and something left. Without either it goes off, and says so where the view would else be empty.
    Effect::new(move |_| {
        if s.only_printed.get() && !s.mixed.get() {
            let none = s.peek(|st| st.doc.children(None).all(|n| n.hidden || n.print == Print::Never)).unwrap_or(false);
            s.show_only_printed(false);
            if none {
                s.info("Nothing that prints is left in view, so everything is shown again");
            }
        }
    });

    let width = StoredValue::new(breadth());
    let listeners = [
        window_event_listener(ev::keydown, |ev| actions::keydown(&ev)),
        window_event_listener(ev::keyup, |ev| actions::keyup(&ev)),
        window_event_listener(ev::blur, |_| {
            engine::with(|e| {
                e.space = false;
                e.held = Default::default();
            });
        }),
        window_event_listener(ev::resize, move |_| {
            let now = breadth();
            let before = width.get_value();
            if now != before {
                width.set_value(now);
                // A panel that stops being docked gets out of the view's way; one that can dock comes back.
                s.left_open.set(now >= 2);
                s.right_open.set(now >= 1 && (before >= 1 || s.right_open.get_untracked()) || now > before);
            }
        }),
        window_event_listener(ev::dragover, move |ev| {
            if dragged_files(&ev).is_some() {
                ev.prevent_default();
                if !s.dropping.get_untracked() {
                    s.dropping.set(true);
                }
            }
        }),
        window_event_listener(ev::dragleave, move |ev| {
            if ev.related_target().is_none() {
                s.dropping.set(false);
            }
        }),
        window_event_listener(ev::drop, move |ev| {
            let Some(data) = dragged_files(&ev) else { return };
            ev.prevent_default();
            s.dropping.set(false);
            let Some(list) = data.files() else { return };
            let files = (0..list.length()).filter_map(|i| list.get(i)).collect();
            let at = engine::with(|e| {
                let at = e.at(ev.client_x() as f64, ev.client_y() as f64);
                e.bed_point(at).filter(|_| e.inside(at) && s.mode.get_untracked() == Mode::Model).map(|p| (p.x.round() as f64, p.y.round() as f64))
            });
            actions::take_files(files, at.flatten());
        }),
        window_event_listener(ev::paste, move |ev| {
            let ev: web_sys::ClipboardEvent = ev.unchecked_into();
            let Some(list) = ev.clipboard_data().and_then(|d| d.files()) else { return };
            let files: Vec<web_sys::File> = (0..list.length()).filter_map(|i| list.get(i)).filter(|f| f.type_().starts_with("image/")).collect();
            if !files.is_empty() {
                ev.prevent_default();
                actions::take_files(files, None);
            }
        }),
    ];
    on_cleanup(move || listeners.into_iter().for_each(|l| l.remove()));

    let tab = move |side: Side, name: &'static str| {
        view! {
            <button type="button" role="tab" aria-selected=move || (s.side.get() == side).to_string() on:click=move |_| s.side.set(side)>
                {name}
            </button>
        }
    };
    let close_on_escape = move |ev: KeyboardEvent, open: RwSignal<bool>| {
        if ev.key() == "Escape" && breadth() < 2 {
            open.set(false);
            viewport::focus_view();
        }
    };
    view! {
        <div class="app" class:left-open=move || s.left_open.get() class:right-open=move || s.right_open.get()>
            <TopStrip />
            <div class="body">
                <aside class="panel left" aria-label="Objects and parameters" on:keydown=move |ev| close_on_escape(ev, s.left_open)>
                    <outline::Outline />
                    <outline::Parameters />
                </aside>
                <main class="centre">
                    <div class="layer" class:away=move || s.mode.get() == Mode::Drawing>
                        <viewport::Viewport />
                    </div>
                    <Show when=move || s.mode.get() == Mode::Drawing>
                        <drawing::Drawing />
                    </Show>
                    <Status />
                </main>
                <aside class="panel right" aria-label="Inspector" on:keydown=move |ev| close_on_escape(ev, s.right_open)>
                    <div class="tabs" role="tablist" aria-label="Panel">
                        {tab(Side::Inspect, "Inspect")}
                        {tab(Side::Print, "Print")}
                        {tab(Side::Create, "Create")}
                        {tab(Side::Simulate, "Simulate")}
                    </div>
                    <div class="panel-scroll" role="tabpanel">
                        {move || match s.side.get() {
                            Side::Inspect => view! { <inspector::Inspector /> }.into_any(),
                            Side::Print => view! { <print::Print /> }.into_any(),
                            Side::Create => view! { <create::Create /> }.into_any(),
                            Side::Simulate => view! { <simulate::Simulate /> }.into_any(),
                        }}
                    </div>
                </aside>
            </div>
            <Toasts />
            <Show when=move || s.dropping.get()>
                <div class="dropzone" aria-hidden="true">
                    <div>
                        {icon(icons::FILE_UP)}
                        <strong>"Drop to add"</strong>
                        <span>"STL, OBJ, 3MF, GLB, STEP, DXF and SVG land on the bed. Pictures open in Create."</span>
                    </div>
                </div>
            </Show>
        </div>
    }
}

/// What is going on that the user did not do: the agent's edits, and a lost connection.
#[component]
fn Status() -> impl IntoView {
    let s = store();
    let loaded = move || s.state.with(Option::is_some);
    // What the agent is at right now comes before what it did: the note says that when the pill has gone.
    let live = Memo::new(move |_| s.building.with(Option::is_some) || s.doing.with(Option::is_some) || s.offer.with(Option::is_some));
    // A batch of its edits is told once, not step by step.
    let batch = Memo::new(move |_| s.building.with(|p| p.as_ref().map(|p| (p.batch, p.of))));
    view! {
        <div class="status" class:low=move || s.previewing.get() aria-live="polite">
            <span class="hush">{move || batch.get().map(|(_, steps)| format!("The agent is building, in {steps} steps."))}</span>
            {move || {
                if !s.connected.get() {
                    let text = if loaded() { "Connection lost. Reconnecting…" } else { "Connecting to Yard…" };
                    Some(view! { <span class="note lost"><span class="spin">{icon(icons::LOADER_CIRCLE)}</span>{text}</span> }.into_any())
                } else if live.get() {
                    Some(view! { <live::Pill /> }.into_any())
                } else {
                    s.note.get().map(|(text, _)| view! { <span class="note agent">{icon(icons::BOT)}{text}</span> }.into_any())
                }
            }}
        </div>
    }
}

#[component]
fn Toasts() -> impl IntoView {
    let s = store();
    view! {
        <div class="toasts" role="region" aria-label="Messages">
            <For
                each=move || s.toasts.get()
                key=|t| t.id
                children=move |t| {
                    let id = t.id;
                    let (class, d) = match t.kind {
                        ToastKind::Error => ("toast error", icons::CIRCLE_ALERT),
                        ToastKind::Info => ("toast", icons::INFO),
                        ToastKind::Done => ("toast done", icons::CHECK),
                    };
                    view! {
                        <div class=class role=if t.kind == ToastKind::Error { "alert" } else { "status" }>
                            {icon(d)}
                            <span>{t.text}</span>
                            {t.action.map(|(label, run)| view! { <button type="button" class="link" on:click=move |_| run.run(())>{label}</button> })}
                            <button type="button" class="node-act on" aria-label="Dismiss" on:click=move |_| s.toasts.update(|all| all.retain(|t| t.id != id))>{icon(icons::X)}</button>
                        </div>
                    }
                }
            />
        </div>
    }
}

#[component]
fn TopStrip() -> impl IntoView {
    let s = store();
    let undo = Signal::derive(move || s.watch(|st| st.undo.clone()).flatten());
    let redo = Signal::derive(move || s.watch(|st| st.redo.clone()).flatten());
    let (strip, gap) = (NodeRef::<html::Header>::new(), NodeRef::<html::Span>::new());
    if in_app() {
        Effect::new(move |_| if let (Some(strip), Some(gap)) = (strip.get(), gap.get()) { tell_grip(&strip, &gap) });
    }
    view! {
        <header node_ref=strip class="top" role="toolbar" aria-label="Project">
            <ProjectMenu />
            <span class="top-group">
                <Key icon=icons::UNDO_2 label=Signal::derive(move || undo.get().map_or("Nothing to undo".to_owned(), |l| format!("Undo {l}"))) shortcut="⌘Z" disabled=Signal::derive(move || undo.with(Option::is_none)) on_click=move |_| s.undo(false) />
                <Key icon=icons::REDO_2 label=Signal::derive(move || redo.get().map_or("Nothing to redo".to_owned(), |l| format!("Redo {l}"))) shortcut="⌘⇧Z" disabled=Signal::derive(move || redo.with(Option::is_none)) on_click=move |_| s.undo(true) />
            </span>
            <span node_ref=gap class="grow"></span>
            <Segmented label="View" options=vec![(Mode::Model, "3D"), (Mode::Scene, "Scene"), (Mode::Drawing, "Drawing")] value=s.mode on_change=move |m: Mode| s.view(m) />
            <span class="top-group">
                <Key icon=icons::LIST_TREE label=Signal::derive(move || if s.left_open.get() { "Hide objects and parameters".to_owned() } else { "Objects and parameters".to_owned() }) on=s.left_open on_click=move |_| {
                    s.left_open.update(|o| *o = !*o);
                    // Where both float, only one is open at a time.
                    if breadth() == 0 && s.left_open.get_untracked() {
                        s.right_open.set(false);
                    }
                } />
                <Key icon=icons::PANEL_RIGHT label=Signal::derive(move || if s.right_open.get() { "Hide the inspector".to_owned() } else { "Inspector, Print, Create and Simulate".to_owned() }) on=s.right_open on_click=move |_| {
                    s.right_open.update(|o| *o = !*o);
                    if breadth() == 0 && s.right_open.get_untracked() {
                        s.left_open.set(false);
                    }
                } />
            </span>
        </header>
    }
}

/// Tells the app's window where the strip is empty, now and whenever that changes: there it takes hold of the window as of its title bar.
fn tell_grip(strip: &web_sys::HtmlElement, gap: &web_sys::HtmlElement) {
    let (top, el) = (strip.clone(), gap.clone());
    let tell = Closure::<dyn Fn()>::new(move || {
        let (strip, gap) = (top.get_bounding_client_rect(), el.get_bounding_client_rect());
        let text = json!({ "grip": { "left": gap.left(), "width": gap.width(), "height": strip.height() } }).to_string();
        if let Ok(Some(app)) = window().parent() {
            let _ = app.post_message(&JsValue::from_str(&text), "*");
        }
    });
    if let Ok(seen) = web_sys::ResizeObserver::new(tell.as_ref().unchecked_ref()) {
        seen.observe(strip);
        seen.observe(gap);
    }
    // The strip is there as long as the page.
    tell.forget();
}

/// How long ago a moment was; `fresh` says the last minute or so.
fn ago(seconds: u64, fresh: &str) -> String {
    let age = ((js_sys::Date::now() / 1000.0) as u64).saturating_sub(seconds);
    match age {
        0..90 => fresh.to_owned(),
        90..5400 => format!("{} min ago", age / 60),
        5400..129_600 => format!("{} h ago", age / 3600),
        _ => format!("{} days ago", age / 86_400),
    }
}

/// A moment by the clock here: "28 Dec, 14:32".
pub(crate) fn clock(seconds: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let date = js_sys::Date::new(&JsValue::from_f64(seconds as f64 * 1000.0));
    format!("{} {}, {:02}:{:02}", date.get_date(), MONTHS[date.get_month() as usize % 12], date.get_hours(), date.get_minutes())
}

/// The project's name; opens renaming, the other projects, a new one, and the open project as it was earlier.
#[component]
fn ProjectMenu() -> impl IntoView {
    let s = store();
    let open = RwSignal::new(false);
    let projects = RwSignal::new(None::<Result<Vec<Project>, String>>);
    let versions = RwSignal::new(None::<Result<Vec<Version>, String>>);
    let name = Signal::derive(move || s.watch(|st| st.doc.name.clone()).unwrap_or_else(|| "Yard".into()));
    let here = Signal::derive(move || s.watch(|st| st.path.clone()).unwrap_or_default());
    Effect::new(move |_| {
        if open.get() {
            spawn_local(async move { projects.set(Some(net::get("/api/projects").await)) });
            // The versions of a moment ago are not those of now, and may be another project's: they are asked for anew.
            versions.set(None);
            spawn_local(async move { versions.set(Some(net::get("/api/versions").await)) });
        }
    });
    // One step that can be undone, so it asks nothing first. The scene comes over the state socket.
    let restore = move |at: u64| {
        spawn_local(async move {
            match net::post_only("/api/restore", &Restore { at, author: "you".into() }).await {
                Ok(()) => s.toast(ToastKind::Done, format!("Back to the version of {}", clock(at)), None),
                Err(e) => s.error(e),
            }
        });
    };
    let switch = move |body: serde_json::Value| {
        open.set(false);
        spawn_local(async move {
            match net::post::<State>("/api/projects", &body).await {
                Ok(state) => s.receive(state),
                Err(e) => s.error(e),
            }
        });
    };
    let rename = NodeRef::<html::Input>::new();
    let fresh = RwSignal::new(String::new());
    view! {
        <Menu label="Project" class="project" pop_class="project-pop" open trigger=move || view! { <span class="mark" aria-hidden="true"></span><span class="project-name">{move || name.get()}</span>{icon(icons::CHEVRON_DOWN)} }>
            <div class="menu-title">"Name"</div>
            <form
                class="menu-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let new = rename.get_untracked().map(|el| el.value().trim().to_owned()).unwrap_or_default();
                    if !new.is_empty() && new != name.get_untracked() {
                        s.ops("Rename project", vec![Op::Rename { name: new }]);
                    }
                    open.set(false);
                }
            >
                <input node_ref=rename class="text" aria-label="Project name" spellcheck="false" autocomplete="off" prop:value=move || name.get() />
                <button type="submit" class="btn small">"Rename"</button>
            </form>
            <div class="menu-title">"Projects"</div>
            <div class="menu-list">
                {move || match projects.get() {
                    None => view! { <p class="menu-note">"Loading…"</p> }.into_any(),
                    Some(Err(e)) => view! { <p class="menu-note">{e}</p> }.into_any(),
                    Some(Ok(list)) => list
                        .into_iter()
                        .map(|p| {
                            // The list and the state may name the same folder through different links: its own name tells.
                            let folder = p.path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
                            let current = Signal::derive(move || here.with(|h| h.trim_end_matches('/').rsplit('/').next() == Some(folder.as_str())));
                            let path = p.path.clone();
                            view! { <Item label=p.name checked=current hint=ago(p.modified, "now") on_click=move |_| if !current.get_untracked() { switch(json!({ "path": path })) } /> }
                        })
                        .collect_view()
                        .into_any(),
                }}
            </div>
            <div class="menu-title">"New project"</div>
            <form
                class="menu-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let name = fresh.get_untracked().trim().to_owned();
                    if !name.is_empty() {
                        fresh.set(String::new());
                        switch(json!({ "name": name }));
                    }
                }
            >
                <input class="text" aria-label="Name of the new project" placeholder="Phone stand" spellcheck="false" autocomplete="off" prop:value=move || fresh.get() on:input=move |ev| fresh.set(event_target_value(&ev)) />
                <button type="submit" class="btn small" disabled=move || fresh.with(|n| n.trim().is_empty())>"Create"</button>
            </form>
            <div class="menu-sep"></div>
            <div class="menu-title">"Earlier versions"</div>
            {move || match versions.get() {
                None => view! { <p class="menu-note">"Loading…"</p> }.into_any(),
                Some(Err(e)) => view! { <p class="menu-note">{e}</p> }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! { <p class="menu-note">"None yet. Yard keeps versions as you work."</p> }.into_any(),
                Some(Ok(list)) => view! {
                    <div class="menu-list versions">
                        {list
                            .into_iter()
                            .map(|v| {
                                let objects = if v.objects == 1 { "1 object".to_owned() } else { format!("{} objects", v.objects) };
                                view! { <Item label=ago(v.at, "Just now") hint=objects tip=clock(v.at) on_click=move |_| restore(v.at) /> }
                            })
                            .collect_view()}
                    </div>
                    <p class="menu-note">"Click one to go back to it. "<kbd>"⌘Z"</kbd>" brings the present scene back."</p>
                }
                .into_any(),
            }}
        </Menu>
    }
}
