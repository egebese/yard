//! What the keys, menus and buttons do.

use glam::Quat;
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;
use wasm_bindgen::JsCast;
use web_sys::{Element, KeyboardEvent};
use yard_model::{Align, AssetKind, Axis, GroupOp, Op, OpResult, View};

use crate::{
    engine, net,
    store::{Measured, Mode, Picks, Side, Store, ToastKind, Tool, store},
};

fn selection() -> Option<Vec<String>> {
    Some(store().sel.get_untracked()).filter(|ids| !ids.is_empty())
}

pub fn set_tool(tool: Tool) {
    let s = store();
    if s.sketch.with_untracked(Option::is_some) {
        engine::with(|e| e.sketch_leave());
    }
    if tool != Tool::Pick && s.picks.with_untracked(|p| *p != Picks::default()) {
        s.picks.set(Picks::default());
    }
    if tool != Tool::Measure && s.measure.with_untracked(Option::is_some) {
        s.measure.set(None);
    }
    s.tool.set(tool);
}

pub fn delete() {
    let s = store();
    if let Some(ids) = selection() {
        s.ops(format!("Delete {}", s.names(&ids)), vec![Op::Remove { ids }]);
        s.select(vec![]);
    }
}

pub fn duplicate() {
    let s = store();
    if let Some(ids) = selection() {
        s.ops_then(format!("Duplicate {}", s.names(&ids)), vec![Op::Duplicate { ids, by: [10.0, 0.0, 0.0] }], |s, r| s.select(r.ids));
    }
}

pub fn group(mode: GroupOp) {
    let s = store();
    if let Some(ids) = selection() {
        s.ops_then(format!("Group {}", s.names(&ids)), vec![Op::Group { ids, id: None, name: None, mode }], |s, r| s.select(r.ids));
    }
}

pub fn ungroup() {
    let s = store();
    let groups: Vec<String> = s.peek(|st| s.sel.get_untracked().into_iter().filter(|id| st.doc.node(id).is_some_and(|n| n.is_group())).collect()).unwrap_or_default();
    if groups.is_empty() {
        return;
    }
    s.scope.update(|scope| {
        if let Some(at) = scope.iter().position(|id| groups.contains(id)) {
            scope.truncate(at);
        }
    });
    let label = format!("Ungroup {}", s.names(&groups));
    s.ops_then(label, groups.into_iter().map(|id| Op::Ungroup { id }).collect(), |s, r| s.select(r.ids));
}

/// Flips a yes/no field (`hole`, `hidden`, `locked`) of objects, all to the opposite of the first.
pub fn toggle(ids: &[String], key: &str, label: &str) {
    let s = store();
    let Some(now) = s.peek(|st| ids.first().and_then(|id| st.doc.node(id)).map(|n| serde_json::to_value(n).ok().and_then(|v| v[key].as_bool()).unwrap_or(false))).flatten() else { return };
    s.ops(format!("{label} {}", s.names(ids)), ids.iter().map(|id| Op::Set { id: id.clone(), patch: json!({ key: !now }) }).collect());
}

pub fn drop_to_bed() {
    let s = store();
    if let Some(ids) = selection() {
        s.ops(format!("Drop {} to the bed", s.names(&ids)), vec![Op::Drop { ids }]);
    }
}

pub fn align(axis: Axis, to: Align) {
    let s = store();
    if let Some(ids) = selection() {
        s.ops(format!("Align {}", s.names(&ids)), vec![Op::Align { ids, axis, to }]);
    }
}

fn nudge(by: [f64; 3], big: bool) {
    let s = store();
    let Some(ids) = selection() else { return };
    let step = Some(s.snap.get_untracked()).filter(|v| *v > 0.0).unwrap_or(1.0) * if big { 10.0 } else { 1.0 };
    s.live(&format!("nudge {}", ids.join(" ")), format!("Move {}", s.names(&ids)), vec![Op::Move { ids, by: by.map(|v| v * step) }]);
}

pub fn select_all() {
    let s = store();
    let scope = s.scope.with_untracked(|scope| scope.last().cloned());
    // Only what is in view: what is left out while only what prints is shown is not taken along.
    let ids = s.peek(|st| s.unseen.with_untracked(|unseen| st.doc.children(scope.as_deref()).filter(|n| !n.hidden && !n.locked && !unseen.contains(&n.id)).map(|n| n.id.clone()).collect())).unwrap_or_default();
    s.select(ids);
}

/// Shows only what gets printed, or everything again.
pub fn only_printed() {
    let s = store();
    let on = !s.only_printed.get_untracked();
    if on && !s.mixed.get_untracked() {
        return s.info("Nothing would change: everything here is printed, or nothing is");
    }
    s.show_only_printed(on);
}

/// Adds a shelf shape in the middle of the view.
pub fn add_shape(kind: &'static str) {
    if let Some(at) = engine::with(|e| e.centre()) {
        engine::add_shape(kind, at, Quat::IDENTITY);
    }
}

pub fn sketch() {
    store().mode.set(Mode::Model);
    engine::with(|e| e.sketch_begin(None));
}

pub fn look(view: View) {
    engine::with(|e| e.look(view));
}

/// Opens the Ask field. The desktop app has its agent panel instead, and no field to open.
pub fn ask() {
    if !crate::in_app() {
        store().ask.set(true);
    }
}

/// Uploads files and places them: models and outlines on the bed at `at`, pictures in the Create panel.
pub fn take_files(files: Vec<web_sys::File>, at: Option<(f64, f64)>) {
    let s = store();
    spawn_local(async move {
        let (mut x, y) = at.unwrap_or((0.0, 0.0));
        for file in files {
            let name = file.name();
            let Some(kind) = AssetKind::of(&name) else {
                s.error(format!("{name}: Yard takes STL, OBJ, 3MF, GLB, STEP, DXF, SVG and pictures"));
                continue;
            };
            let asset: yard_model::Asset = match net::post_file(&format!("/api/assets?name={}", net::encode(&name)), &file).await {
                Ok(asset) => asset,
                Err(e) => {
                    s.error(format!("{name}: {e}"));
                    continue;
                }
            };
            if kind == AssetKind::Image {
                s.refs.update(|refs| {
                    if !refs.contains(&asset.name) {
                        refs.push(asset.name.clone());
                    }
                });
                s.picture.set(Some(asset.name));
                s.side.set(Side::Create);
                s.right_open.set(true);
                continue;
            }
            match net::post_empty::<OpResult>(&format!("/api/import?asset={}&x={x}&y={y}", net::encode(&asset.name))).await {
                Ok(result) => {
                    s.mode.set(Mode::Model);
                    s.previewing.set(false);
                    s.select(result.ids);
                    s.toast(ToastKind::Done, format!("Imported {name}"), None);
                    x += 30.0;
                }
                Err(e) => s.error(format!("{name}: {e}")),
            }
        }
    });
}

/// Adds the measured distance to the drawing, in the view that shows it at full length.
pub fn dimension(m: Measured) {
    let s = store();
    let Some(b) = m.b else { return };
    let d: [f64; 3] = std::array::from_fn(|i| (b[i] - m.a[i]).abs());
    // Looking along the axis in which the points differ least.
    let view = if d[2] <= d[0] && d[2] <= d[1] {
        View::Top
    } else if d[1] <= d[0] {
        View::Front
    } else {
        View::Right
    };
    let id = s.peek(|st| (1..).map(|i| format!("dim-{i}")).find(|id| st.doc.dims.iter().all(|d| d.id != *id))).flatten().unwrap_or_else(|| "dim-1".into());
    let dim = yard_model::Dim { id, view, a: m.a.map(Into::into), b: b.map(Into::into), offset: 8.0, text: String::new() };
    s.ops_then("Add dimension", vec![Op::Dim { dim }], |s, _| {
        s.toast(ToastKind::Done, "Added to the drawing", Some(("Open drawing".into(), Callback::new(move |_| s.mode.set(Mode::Drawing)))));
    });
}

fn target(ev: &KeyboardEvent) -> Option<Element> {
    ev.target().and_then(|t| t.dyn_into::<Element>().ok())
}

/// Whether the key goes into a text field.
fn typing(el: &Element) -> bool {
    matches!(el.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT") || el.has_attribute("contenteditable")
}

fn escape(s: Store) {
    if s.placing.get_untracked() {
        s.placing.set(false);
    } else if s.tool.get_untracked() != Tool::Select {
        set_tool(Tool::Select);
    } else if !s.scope.with_untracked(Vec::is_empty) {
        s.scope.update(|scope| {
            scope.pop();
        });
        s.select(vec![]);
    } else if !s.sel.with_untracked(Vec::is_empty) {
        s.select(vec![]);
    }
}

pub fn keydown(ev: &KeyboardEvent) {
    let s = store();
    let key = ev.key();
    let lower = key.to_lowercase();
    let cmd = ev.meta_key() || ev.ctrl_key();
    let shift = ev.shift_key();
    let Some(el) = target(ev) else { return };
    if cmd && lower == "k" {
        ev.prevent_default();
        return ask();
    }
    if typing(&el) || ev.is_composing() {
        return;
    }
    if cmd && lower == "z" {
        ev.prevent_default();
        return s.undo(shift);
    }
    // Menus, the outline and other widgets use arrows, Enter and Escape themselves.
    let in_widget = el.closest(".pop, [role=tree], [role=radiogroup], [role=dialog]").ok().flatten().is_some();
    let on_control = matches!(el.tag_name().as_str(), "BUTTON" | "A" | "SUMMARY");
    let plain = !(in_widget && matches!(key.as_str(), "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Enter" | "Escape" | "Tab" | " ")) && !(on_control && matches!(key.as_str(), "Enter" | " "));
    // A place is only looked at: W A S D move the view there as in the 3D view, and F frames the design again.
    if plain && !cmd && s.mode.get_untracked() == Mode::Scene {
        if let Some(i) = pan_key(&lower) {
            ev.prevent_default();
            if !ev.repeat() {
                engine::with(|e| {
                    e.place_touch();
                    e.hold_pan(i, ev.code());
                });
            }
            return;
        }
        if lower == "f" {
            ev.prevent_default();
            engine::with(|e| e.place_frame());
            return;
        }
    }
    if !plain || s.mode.get_untracked() != Mode::Model {
        if key == "/" && !in_widget {
            ev.prevent_default();
            ask();
        }
        return;
    }
    if cmd {
        // macOS keeps the release of a letter to itself while Command is down.
        engine::with(|e| e.held = Default::default());
    } else if let Some(i) = pan_key(&lower) {
        ev.prevent_default();
        if !ev.repeat() {
            engine::with(|e| e.hold_pan(i, ev.code()));
        }
        return;
    }
    // The layer preview takes the keys: through the layers, around the plate, and back out. Nothing edits the scene from here.
    if s.previewing.get_untracked() {
        let used = !cmd
            && match lower.as_str() {
                " " => engine::with(|e| e.space = true).is_some(),
                "f" => engine::with(|e| e.fit()).is_some(),
                "1" => engine::with(|e| e.look(if shift { View::Back } else { View::Front })).is_some(),
                "3" => engine::with(|e| e.look(if shift { View::Left } else { View::Right })).is_some(),
                "7" => engine::with(|e| e.look(if shift { View::Bottom } else { View::Top })).is_some(),
                "0" => engine::with(|e| e.look(View::Iso)).is_some(),
                "5" => engine::with(|e| e.set_ortho(!e.camera.ortho)).is_some(),
                _ => crate::slice::key(&key, shift),
            };
        if used {
            ev.prevent_default();
        }
        return;
    }
    if !cmd && !(on_control && key == "Tab") && engine::with(|e| e.key(ev)) == Some(true) {
        return ev.prevent_default();
    }
    let sketching = s.sketch.with_untracked(Option::is_some);
    let mut used = true;
    match (cmd, lower.as_str()) {
        (false, " ") => {
            engine::with(|e| e.space = true);
        }
        (false, "f") => {
            engine::with(|e| e.fit());
        }
        (false, "1") => look(if shift { View::Back } else { View::Front }),
        (false, "3") => look(if shift { View::Left } else { View::Right }),
        (false, "7") => look(if shift { View::Bottom } else { View::Top }),
        (false, "0") => look(View::Iso),
        (false, "5") => {
            engine::with(|e| e.set_ortho(!e.camera.ortho));
        }
        (false, "/") => ask(),
        _ if sketching => used = false,
        (true, "d") => duplicate(),
        (true, "g") if shift => ungroup(),
        (true, "g") => group(GroupOp::Union),
        (true, "a") => select_all(),
        (false, "v") => set_tool(Tool::Select),
        (false, "g") => set_tool(Tool::Move),
        (false, "r") => set_tool(Tool::Rotate),
        (false, "t") => set_tool(Tool::Size),
        (false, "e") => set_tool(Tool::Pick),
        (false, "m") => set_tool(Tool::Measure),
        (false, "k") => sketch(),
        (false, "b") => drop_to_bed(),
        (false, "p") => only_printed(),
        (false, "h") => {
            if let Some(ids) = selection() {
                toggle(&ids, "hole", "Toggle hole on");
            }
        }
        (false, "f2") => s.renaming.set(s.sel.with_untracked(|ids| ids.first().cloned())),
        (false, "delete" | "backspace") => delete(),
        (false, "escape") => escape(s),
        (false, "arrowleft") => nudge([-1.0, 0.0, 0.0], shift),
        (false, "arrowright") => nudge([1.0, 0.0, 0.0], shift),
        (false, "arrowup") if ev.alt_key() => nudge([0.0, 0.0, 1.0], shift),
        (false, "arrowdown") if ev.alt_key() => nudge([0.0, 0.0, -1.0], shift),
        (false, "arrowup") => nudge([0.0, 1.0, 0.0], shift),
        (false, "arrowdown") => nudge([0.0, -1.0, 0.0], shift),
        _ => used = false,
    }
    if used {
        ev.prevent_default();
    }
}

/// Which of W, A, S, D this is: they move the view up, left, down and right.
fn pan_key(key: &str) -> Option<usize> {
    ["w", "a", "s", "d"].iter().position(|k| *k == key)
}

pub fn keyup(ev: &KeyboardEvent) {
    // Option or Shift pressed meanwhile changes the character a release reports, never the physical key.
    let code = ev.code();
    engine::with(|e| e.held.iter_mut().filter(|k| k.as_deref() == Some(code.as_str())).for_each(|k| *k = None));
    if ev.key() == " " {
        engine::with(|e| e.space = false);
    }
}
