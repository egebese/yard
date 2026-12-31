//! The left panel: the tree of objects, and the parameters that drive their dimensions.

use std::collections::HashSet;

use leptos::{html, prelude::*};
use serde_json::json;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent, PointerEvent};
use yard_model::{Num, Op, Print};

use crate::{
    actions, icons,
    store::store,
    widgets::{NumField, TextField, icon},
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    id: String,
    depth: usize,
    group: bool,
    open: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Before,
    After,
    Inside,
}

pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "box" => icons::SHAPE_BOX,
        "cylinder" => icons::SHAPE_CYLINDER,
        "cone" => icons::SHAPE_CONE,
        "tube" => icons::SHAPE_TUBE,
        "sphere" => icons::SHAPE_SPHERE,
        "torus" => icons::SHAPE_TORUS,
        "prism" => icons::SHAPE_PRISM,
        "wedge" => icons::SHAPE_WEDGE,
        "extrude" => icons::PENCIL_RULER,
        "revolve" => icons::ROTATE_CCW,
        "sweep" | "loft" => icons::SPLINE,
        "text" => icons::TYPE,
        "thread" => icons::SHAPE_THREAD,
        "group" => icons::GROUP,
        _ => icons::CUBOID,
    }
}

#[component]
pub fn Outline() -> impl IntoView {
    let s = store();
    let collapsed = RwSignal::new(HashSet::<String>::new());
    let rows = Memo::new(move |_| {
        let closed = collapsed.get();
        s.watch(|st| {
            let mut out = Vec::new();
            // Depth first, children in document order.
            fn walk<'a>(doc: &'a yard_model::Doc, parent: Option<&'a str>, depth: usize, closed: &HashSet<String>, out: &mut Vec<Row>) {
                for n in doc.children(parent) {
                    let open = n.is_group() && !closed.contains(&n.id);
                    out.push(Row { id: n.id.clone(), depth, group: n.is_group(), open });
                    if open {
                        walk(doc, Some(&n.id), depth + 1, closed, out);
                    }
                }
            }
            walk(&st.doc, None, 0, &closed, &mut out);
            out
        })
        .unwrap_or_default()
    });
    // The row being dragged, and where it would go.
    let press = StoredValue::new(None::<(String, f64, f64)>);
    let dragging = RwSignal::new(None::<String>);
    let target = RwSignal::new(None::<(String, Place)>);
    let dragged = StoredValue::new(false);

    let moved = move |ev: PointerEvent| {
        let Some((id, x, y)) = press.get_value() else { return };
        let (cx, cy) = (ev.client_x() as f64, ev.client_y() as f64);
        if dragging.with_untracked(Option::is_none) {
            if (cx - x).hypot(cy - y) < 5.0 {
                return;
            }
            dragging.set(Some(id.clone()));
            dragged.set_value(true);
        }
        let over = web_sys::window().and_then(|w| w.document()).and_then(|d| d.element_from_point(cx as f32, cy as f32)).and_then(|el| el.closest("[data-id]").ok().flatten());
        let place = over.and_then(|el| {
            let over_id = el.get_attribute("data-id")?;
            let r = el.get_bounding_client_rect();
            let f = (cy - r.top()) / r.height().max(1.0);
            let place = if el.get_attribute("data-group").is_some() && (0.28..0.72).contains(&f) {
                Place::Inside
            } else if f < 0.5 {
                Place::Before
            } else {
                Place::After
            };
            // Not onto itself, nor into its own inside.
            let fits = s.peek(|st| !st.doc.is_within(&over_id, &id)).unwrap_or(false);
            fits.then_some((over_id, place))
        });
        if target.with_untracked(|t| *t != place) {
            target.set(place);
        }
    };
    let released = move |_: PointerEvent| {
        press.set_value(None);
        let (Some(id), place) = (dragging.get_untracked(), target.get_untracked()) else { return };
        dragging.set(None);
        target.set(None);
        let Some((over, place)) = place else { return };
        let op = s
            .peek(|st| {
                let t = st.doc.node(&over)?;
                Some(match place {
                    Place::Inside => Op::Reparent { id: id.clone(), parent: Some(over.clone()), index: None },
                    _ => {
                        // The server counts places among the siblings without the one that moves.
                        let at = st.doc.children(t.parent.as_deref()).filter(|n| n.id != id).position(|n| n.id == over)?;
                        Op::Reparent { id: id.clone(), parent: t.parent.clone(), index: Some(at + usize::from(place == Place::After)) }
                    }
                })
            })
            .flatten();
        if let Some(op) = op {
            s.ops(format!("Move {} in the outline", s.names(std::slice::from_ref(&id))), vec![op]);
        }
    };

    let row = move |row: Row| {
        let id = StoredValue::new(row.id.clone());
        let node = move || s.node(&id.get_value());
        let flag = move |key: &'static str| {
            Signal::derive(move || {
                s.watch(|st| st.doc.node(&id.get_value()).is_some_and(|n| match key {
                    "hole" => n.hole,
                    "hidden" => n.hidden,
                    _ => n.locked,
                }))
                .unwrap_or(false)
            })
        };
        let (hole, hidden, locked) = (flag("hole"), flag("hidden"), flag("locked"));
        let unprinted = Signal::derive(move || s.watch(|st| st.doc.node(&id.get_value()).is_some_and(|n| n.parent.is_none() && n.print == Print::Never)).unwrap_or(false));
        let selected = move || s.sel.with(|ids| ids.contains(&id.get_value()));
        let error = Signal::derive(move || s.watch(|st| st.eval.get(&id.get_value()).and_then(|ev| ev.error.clone())).flatten());
        let renaming = move || s.renaming.with(|r| r.as_ref() == Some(&id.get_value()));
        let place = move |p: Place| target.with(|t| t.as_ref().is_some_and(|(over, at)| *over == id.get_value() && *at == p));
        let act = move |key: &'static str, label: &'static str, on: Signal<bool>, d_on: &'static str, d_off: &'static str, tip_on: &'static str, tip_off: &'static str| {
            view! {
                <button
                    type="button"
                    class="node-act"
                    class:on=move || on.get()
                    aria-label=move || if on.get() { tip_on } else { tip_off }
                    aria-pressed=move || on.get().to_string()
                    data-tip=move || if on.get() { tip_on } else { tip_off }
                    on:click=move |ev| {
                        ev.stop_propagation();
                        actions::toggle(&[id.get_value()], key, label);
                    }
                >
                    {move || icon(if on.get() { d_on } else { d_off })}
                </button>
            }
        };
        let keys = move |ev: KeyboardEvent| {
            let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) else { return };
            if ev.target().is_some_and(|t| t != ***el) {
                return;
            }
            let step = |next: bool| {
                let to = if next { el.next_element_sibling() } else { el.previous_element_sibling() };
                if let Some(to) = to.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
                    let _ = to.focus();
                }
            };
            match ev.key().as_str() {
                "ArrowDown" => step(true),
                "ArrowUp" => step(false),
                "ArrowRight" if row.group => collapsed.update(|c| {
                    c.remove(&id.get_value());
                }),
                "ArrowLeft" if row.group => collapsed.update(|c| {
                    c.insert(id.get_value());
                }),
                "Enter" | " " => s.select_in_tree(&id.get_value(), ev.shift_key() || ev.meta_key() || ev.ctrl_key()),
                _ => return,
            }
            ev.prevent_default();
        };
        view! {
            <div
                role="treeitem"
                class="node"
                tabindex="0"
                data-id=row.id.clone()
                data-group=row.group.then_some("")
                attr:aria-level=(row.depth + 1).to_string()
                aria-selected=move || selected().to_string()
                aria-expanded=row.group.then(|| row.open.to_string())
                style=format!("--depth:{}", row.depth)
                class:hov=move || s.hover.with(|h| h.as_ref() == Some(&id.get_value()))
                class:off=move || hidden.get()
                class:unseen=move || s.unseen.with(|unseen| unseen.contains(&id.get_value()))
                class:moving=move || dragging.with(|d| d.as_ref() == Some(&id.get_value()))
                class:before=move || place(Place::Before)
                class:after=move || place(Place::After)
                class:inside=move || place(Place::Inside)
                on:pointerdown=move |ev| {
                    let on_control = ev.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|e| e.closest("button, input").ok().flatten().is_some());
                    if ev.button() == 0 && !on_control {
                        if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                            let _ = el.set_pointer_capture(ev.pointer_id());
                        }
                        press.set_value(Some((id.get_value(), ev.client_x() as f64, ev.client_y() as f64)));
                    }
                }
                on:pointermove=moved
                on:pointerup=released
                on:pointercancel=released
                on:pointerenter=move |_| s.hover.set(Some(id.get_value()))
                on:pointerleave=move |_| s.hover.set(None)
                on:click=move |ev| {
                    if !dragged.get_value() {
                        s.select_in_tree(&id.get_value(), ev.shift_key() || ev.meta_key() || ev.ctrl_key());
                    }
                    dragged.set_value(false);
                }
                on:dblclick=move |_| s.renaming.set(Some(id.get_value()))
                on:keydown=keys
            >
                {if row.group {
                    view! {
                        <button
                            type="button"
                            class="twist"
                            class:open=row.open
                            tabindex="-1"
                            aria-label=if row.open { "Collapse" } else { "Expand" }
                            on:click=move |ev| {
                                ev.stop_propagation();
                                collapsed.update(|c| {
                                    if !c.remove(&id.get_value()) {
                                        c.insert(id.get_value());
                                    }
                                });
                            }
                        >
                            {icon(icons::CHEVRON_RIGHT)}
                        </button>
                    }
                    .into_any()
                } else {
                    view! { <span class="twist"></span> }.into_any()
                }}
                <span class="node-ic" style:color=move || node().map(|n| n.color)>{move || icon(if hole.get() { icons::CIRCLE_DASHED } else { node().map_or(icons::CUBOID, |n| kind_icon(n.shape.kind())) })}</span>
                {move || {
                    if renaming() {
                        let field = NodeRef::<html::Input>::new();
                        Effect::new(move |_| {
                            if let Some(el) = field.get() {
                                let _ = el.focus();
                                el.select();
                            }
                        });
                        let finish = move |save: Option<String>| {
                            if let Some(name) = save.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty() && node().is_some_and(|node| node.name != *n)) {
                                s.patch(&id.get_value(), "Rename", json!({ "name": name }));
                            }
                            s.renaming.set(None);
                        };
                        view! {
                            <input
                                node_ref=field
                                class="node-rename"
                                aria-label="Name"
                                prop:value=node().map(|n| n.name).unwrap_or_default()
                                on:click=|ev| ev.stop_propagation()
                                on:dblclick=|ev| ev.stop_propagation()
                                on:blur=move |ev| finish(Some(event_target_value(&ev)))
                                on:keydown=move |ev: KeyboardEvent| match ev.key().as_str() {
                                    "Enter" => finish(Some(event_target_value(&ev))),
                                    "Escape" => {
                                        ev.stop_propagation();
                                        finish(None);
                                    }
                                    _ => {}
                                }
                            />
                        }
                        .into_any()
                    } else {
                        view! { <span class="node-name">{move || node().map(|n| n.name)}</span> }.into_any()
                    }
                }}
                {move || error.get().map(|e| view! { <span class="node-err" role="img" aria-label=format!("Problem: {e}") data-tip=e>{icon(icons::TRIANGLE_ALERT)}</span> })}
                {move || unprinted.get().then(|| view! { <span class="node-mark" role="img" aria-label="Not printed" data-tip="Not printed">{icon(icons::BAN)}</span> })}
                <span class="node-acts">
                    {act("hole", "Toggle hole on", hole, icons::CIRCLE_DASHED, icons::CIRCLE_DASHED, "A hole: click to make solid", "Make a hole")}
                    {act("hidden", "Show or hide", hidden, icons::EYE_OFF, icons::EYE, "Hidden: click to show", "Hide")}
                    {act("locked", "Lock or unlock", locked, icons::LOCK, icons::LOCK_OPEN, "Locked: click to unlock", "Lock")}
                </span>
            </div>
        }
    };
    let count = move || s.watch(|st| st.doc.nodes.len()).unwrap_or(0);
    view! {
        <section class="pane grow">
            <header class="pane-head">
                <h2>"Objects"</h2>
                <span class="count">{count}</span>
            </header>
            <div class="tree" role="tree" aria-label="Objects" class:dragging=move || dragging.with(Option::is_some)>
                <For each=move || rows.get() key=|r| r.clone() children=row />
                <Show when=move || count() == 0>
                    <p class="pane-none">"Nothing yet. Drag a shape onto the bed."</p>
                </Show>
            </div>
        </section>
    }
}

/// The table of named dimensions.
#[component]
pub fn Parameters() -> impl IntoView {
    let s = store();
    let names = Memo::new(move |_| s.watch(|st| st.doc.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>()).unwrap_or_default());
    let (new_name, new_value) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let name_field = NodeRef::<html::Input>::new();
    let add = move || {
        let (name, value) = (new_name.get_untracked().trim().to_owned(), new_value.get_untracked().trim().to_owned());
        if name.is_empty() || value.is_empty() {
            return;
        }
        s.ops_then(format!("Add parameter {name}"), vec![Op::Param { name, value: Some(Num::parse(&value)), note: None }], move |_, _| {
            new_name.set(String::new());
            new_value.set(String::new());
            if let Some(el) = name_field.get_untracked() {
                let _ = el.focus();
            }
        });
    };
    let enter = move |ev: KeyboardEvent| {
        if ev.key() == "Enter" {
            add();
        }
    };
    let row = move |name: String| {
        let name = StoredValue::new(name);
        let param = move || s.watch(|st| st.doc.params.iter().find(|p| p.name == name.get_value()).cloned()).flatten();
        let set = move |(value, live): (Num, bool)| {
            let op = vec![Op::Param { name: name.get_value(), value: Some(value), note: None }];
            let label = format!("Set {}", name.get_value());
            if live { s.live(&format!("param {}", name.get_value()), label, op) } else { s.ops(label, op) }
        };
        let note = move |note: String| {
            if let Some(p) = param() {
                s.ops(format!("Describe {}", p.name), vec![Op::Param { name: p.name, value: Some(p.value), note: Some(note) }]);
            }
        };
        view! {
            <div class="param" role="row">
                <span class="param-name" role="cell" data-tip=name.get_value()>{name.get_value()}</span>
                <NumField label="" title=format!("Value of {}", name.get_value()) value=Signal::derive(move || param().map(|p| p.value)) on_commit=set />
                <TextField title=format!("Note for {}", name.get_value()) class="param-note" placeholder="Note" value=Signal::derive(move || param().map(|p| p.note).unwrap_or_default()) on_commit=note />
                <button type="button" class="node-act" aria-label=format!("Delete {}", name.get_value()) data-tip="Delete" on:click=move |_| s.ops(format!("Delete parameter {}", name.get_value()), vec![Op::Param { name: name.get_value(), value: None, note: None }])>
                    {icon(icons::X)}
                </button>
            </div>
        }
    };
    view! {
        <section class="pane">
            <header class="pane-head">
                <h2>"Parameters"</h2>
                <span class="count">{move || names.with(Vec::len)}</span>
            </header>
            <div class="params" role="table" aria-label="Parameters">
                <For each=move || names.get() key=|n| n.clone() children=row />
                <div class="param new" role="row">
                    <input node_ref=name_field class="text" aria-label="New parameter name" placeholder="name" spellcheck="false" autocomplete="off" prop:value=move || new_name.get() on:input=move |ev| new_name.set(event_target_value(&ev)) on:keydown=enter />
                    <input class="text" aria-label="New parameter value" placeholder="value or formula" spellcheck="false" autocomplete="off" prop:value=move || new_value.get() on:input=move |ev| new_value.set(event_target_value(&ev)) on:keydown=enter />
                    <button type="button" class="node-act on" aria-label="Add parameter" data-tip="Add parameter" disabled=move || new_name.with(|n| n.trim().is_empty()) || new_value.with(|v| v.trim().is_empty()) on:click=move |_| add()>
                        {icon(icons::PLUS)}
                    </button>
                </div>
                <p class="pane-note">"Use a name in any dimension, as in " <code>"wall*2"</code> "."</p>
            </div>
        </section>
    }
}
