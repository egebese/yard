//! Pointer and keys in the 3D view: orbiting, selecting, and the drags that move, turn and resize objects.
//! A drag shows its result at once on the meshes already loaded and sends one edit when it ends.

use leptos::prelude::{GetUntracked, Set, Update, WithUntracked};
use glam::{Mat4, Quat, Vec2, Vec3};
use web_sys::{KeyboardEvent, PointerEvent, WheelEvent};
use yard_model::{Axis, NodeInit, Op, tidy};
use yard_render::{Gizmo, GizmoMode, Handle};

use super::{
    Engine, default_shape,
    resize::Plan,
    sim::{Pull, simulating},
};
use crate::store::{Hud, HudField, Tool, store};

pub enum Drag {
    None,
    /// The button is down and has not moved yet: a click, or the start of a drag.
    Press { at: Vec2, hit: Option<String>, shift: bool },
    Orbit { last: Vec2 },
    Pan { last: Vec2 },
    Xform(Box<Xform>),
    /// A point of the sketch is being moved.
    Sketch,
    /// A part is taken along its motion, in the Simulate tab.
    Pull(Pull),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amount {
    /// World millimetres.
    Move(Vec3),
    /// Gizmo axis and degrees.
    Rotate(usize, f32),
    /// Growth in the object's own millimetres.
    Size(f64),
}

/// A move, turn or resize of the selection: while it is dragged, and afterwards while its readout can still be corrected.
#[derive(Clone)]
pub struct Xform {
    ids: Vec<String>,
    /// World matrices when the drag began.
    start: Vec<(String, Mat4)>,
    gizmo: Gizmo,
    /// `None` when the object's body is dragged over the bed.
    handle: Option<Handle>,
    from: Vec2,
    at: Vec2,
    grab: Vec3,
    /// World origin of the first object, which is what snaps to the grid.
    anchor: Vec3,
    amount: Amount,
    /// What has been sent already.
    sent: Option<Amount>,
    typed: [Option<String>; 2],
    active: usize,
    plan: Option<Plan>,
    scale: f32,
    key: String,
}

fn snap_to(v: f32, step: f32) -> f32 {
    if step > 0.0 { (v / step).round() * step } else { v }
}

impl Xform {
    /// The world axes the readout's fields stand for.
    fn axes(&self) -> Vec<usize> {
        match self.handle {
            Some(Handle::Axis(i)) => vec![i],
            Some(Handle::Plane(i)) if i != 2 => {
                let mut pair = vec![(i + 1) % 3, (i + 2) % 3];
                pair.sort();
                pair
            }
            _ => vec![0, 1],
        }
    }

    fn fields(&self) -> usize {
        if matches!(self.amount, Amount::Move(_)) { self.axes().len() } else { 1 }
    }

    fn apply_typed(&mut self) {
        let axes = self.axes();
        for (k, text) in self.typed.iter().enumerate() {
            let Some(v) = text.as_ref().and_then(|t| t.parse::<f64>().ok()) else { continue };
            match &mut self.amount {
                Amount::Move(by) => by[axes[k]] = v as f32,
                Amount::Rotate(_, deg) => *deg = v as f32,
                Amount::Size(by) => {
                    if let Some(plan) = self.plan.as_ref().filter(|_| v > 0.0) {
                        *by = plan.limit(plan.by_for(v));
                    }
                }
            }
        }
    }

    fn matrix(&self, start: Mat4) -> Mat4 {
        match self.amount {
            Amount::Move(by) => Mat4::from_translation(by) * start,
            Amount::Rotate(axis, deg) => {
                let turn = Quat::from_axis_angle(self.gizmo.rotation * Vec3::AXES[axis], deg.to_radians());
                Mat4::from_translation(self.gizmo.origin) * Mat4::from_quat(turn) * Mat4::from_translation(-self.gizmo.origin) * start
            }
            Amount::Size(by) => start * self.plan.as_ref().map_or(Mat4::IDENTITY, |p| p.local(by)),
        }
    }

    fn gizmo_now(&self) -> Gizmo {
        let mut g = self.gizmo.clone();
        match (self.amount, &self.plan) {
            (Amount::Move(by), _) => g.origin += by,
            (Amount::Size(by), Some(plan)) => {
                let local = plan.local(by);
                g.min = local.transform_point3(plan.lo) * self.scale;
                g.max = local.transform_point3(plan.hi) * self.scale;
            }
            _ => {}
        }
        g
    }

    fn hud(&self, typing: bool) -> Hud {
        let typed = |k: usize| self.typed[k].clone();
        let fields = match self.amount {
            Amount::Move(by) => self.axes().iter().enumerate().map(|(k, a)| HudField { label: ["X", "Y", "Z"][*a], value: by[*a] as f64, unit: "mm", typed: typed(k) }).collect(),
            Amount::Rotate(_, deg) => vec![HudField { label: "Angle", value: deg as f64, unit: "°", typed: typed(0) }],
            Amount::Size(by) => {
                let plan = self.plan.as_ref().expect("size drags have a plan");
                vec![HudField { label: plan.label, value: plan.value(by), unit: plan.unit, typed: typed(0) }]
            }
        };
        Hud { x: self.at.x, y: self.at.y, fields, active: self.active, typing }
    }

    fn is_nothing(&self) -> bool {
        match self.amount {
            Amount::Move(by) => by.length() < 1e-6,
            Amount::Rotate(_, deg) => deg.abs() < 1e-4,
            Amount::Size(by) => by.abs() < 1e-6,
        }
    }

    /// The edits that go from what was sent before (or nothing) to the amount now.
    fn ops(&self) -> Vec<Op> {
        let ids = self.ids.clone();
        match (self.amount, self.sent) {
            (Amount::Move(by), sent) => {
                let by = by - if let Some(Amount::Move(old)) = sent { old } else { Vec3::ZERO };
                vec![Op::Move { ids, by: by.to_array().map(|v| tidy(v as f64)) }]
            }
            (Amount::Rotate(axis, deg), sent) => {
                let deg = deg - if let Some(Amount::Rotate(_, old)) = sent { old } else { 0.0 };
                vec![Op::Rotate { ids, axis: [Axis::X, Axis::Y, Axis::Z][axis], deg: tidy(deg as f64), about: Some(self.gizmo.origin.to_array().map(|v| v as f64)) }]
            }
            (Amount::Size(by), sent) => {
                let from = if let Some(Amount::Size(old)) = sent { old } else { 0.0 };
                self.plan.as_ref().map_or(vec![], |p| p.ops(self.start[0].1, by, from))
            }
        }
    }

    fn label(&self) -> String {
        let verb = match self.amount {
            Amount::Move(_) => "Move",
            Amount::Rotate(..) => "Rotate",
            Amount::Size(_) => "Resize",
        };
        format!("{verb} {}", store().names(&self.ids))
    }
}

/// Appends a typed character to a number being entered; `false` when the key is not part of a number.
pub fn type_into(text: &mut Option<String>, key: &str) -> bool {
    match key {
        "Backspace" => {
            if let Some(t) = text {
                t.pop();
                if t.is_empty() {
                    *text = None;
                }
            }
            true
        }
        "-" if text.is_none() => {
            *text = Some("-".into());
            true
        }
        "." | "," if !text.as_ref().is_some_and(|t| t.contains('.')) => {
            text.get_or_insert_default().push('.');
            true
        }
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
            text.get_or_insert_default().push_str(k);
            true
        }
        _ => false,
    }
}

impl Engine {
    pub(super) fn cursor(&self, name: &str) {
        let _ = self.canvas.style().set_property("cursor", name);
    }

    /// Whether a press there takes hold of something of the model, rather than only turning the view or picking what is looked at.
    pub fn grabs(&mut self, ev: &PointerEvent) -> bool {
        if ev.button() != 0 || self.space || ev.shift_key() || self.place.staged.is_some() {
            return false;
        }
        let at = self.at(ev.client_x() as f64, ev.client_y() as f64);
        let moves = matches!(store().tool.get_untracked(), Tool::Select | Tool::Move | Tool::Rotate | Tool::Size);
        self.sketch.is_some() || self.gizmo().is_some_and(|g| g.hit(&self.camera, self.vp, at).is_some()) || (moves && !simulating() && self.pick(at).is_some())
    }

    pub fn pointer_down(&mut self, ev: &PointerEvent) {
        let at = self.at(ev.client_x() as f64, ev.client_y() as f64);
        let _ = self.canvas.set_pointer_capture(ev.pointer_id());
        let s = store();
        if self.last.take().is_some() || self.sim_field().is_some() {
            s.hud.set(None);
        }
        let shift = ev.shift_key();
        self.drag = match ev.button() {
            1 | 2 => Drag::Orbit { last: at },
            0 if self.space => {
                self.reach(at);
                Drag::Pan { last: at }
            }
            0 if self.sketch.is_some() => {
                if !shift && self.sketch_grab(at) {
                    Drag::Sketch
                } else {
                    Drag::Press { at, hit: None, shift }
                }
            }
            0 => {
                if !shift
                    && let Some(g) = self.gizmo()
                    && let Some(handle) = g.hit(&self.camera, self.vp, at)
                {
                    self.begin_gizmo(g, handle, at);
                    return;
                }
                let transforms = matches!(s.tool.get_untracked(), Tool::Select | Tool::Move | Tool::Rotate | Tool::Size);
                let hit = match transforms {
                    true if simulating() => self.sim_pick(at).map(|(id, ..)| id),
                    true => self.pick(at).map(|(d, _)| d.id),
                    false => None,
                };
                Drag::Press { at, hit, shift }
            }
            _ => Drag::None,
        };
    }

    pub fn pointer_move(&mut self, ev: &PointerEvent) {
        let at = self.at(ev.client_x() as f64, ev.client_y() as f64);
        let free = ev.meta_key() || ev.ctrl_key();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => return self.hover(at, free),
            Drag::Press { at: from, hit, shift } => {
                if at.distance(from) < 4.0 {
                    self.drag = Drag::Press { at: from, hit, shift };
                    return;
                }
                self.drag = if shift {
                    self.reach(from);
                    Drag::Pan { last: from }
                } else {
                    Drag::Orbit { last: from }
                };
                if !shift
                    && self.sketch.is_none()
                    && let Some(id) = hit
                {
                    if simulating() { self.pull_begin(&id, from) } else { self.begin_body(&id, from) }
                }
            }
            other => self.drag = other,
        }
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Orbit { last } => {
                (self.anim, self.steered) = (None, super::now());
                self.camera.orbit(at - last);
                self.cursor("grabbing");
                self.drag = Drag::Orbit { last: at };
            }
            Drag::Pan { last } => {
                (self.anim, self.steered) = (None, super::now());
                self.camera.pan(at - last, self.vp);
                self.cursor("grabbing");
                self.drag = Drag::Pan { last: at };
            }
            Drag::Xform(mut x) => {
                self.update(&mut x, at, free);
                self.drag = Drag::Xform(x);
            }
            Drag::Sketch => {
                self.sketch_drag(at, free);
                self.drag = Drag::Sketch;
            }
            Drag::Pull(mut p) => {
                self.pull(&mut p, at, free);
                self.drag = Drag::Pull(p);
            }
            other => self.drag = other,
        }
        self.invalidate();
    }

    pub fn pointer_up(&mut self, ev: &PointerEvent) {
        let _ = self.canvas.release_pointer_capture(ev.pointer_id());
        self.cursor("");
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Press { at, hit, shift } => self.click(at, hit, shift || ev.meta_key() || ev.ctrl_key()),
            Drag::Xform(x) => self.finish(*x),
            Drag::Sketch => self.sketch_changed(),
            Drag::Pull(_) => store().hud.set(None),
            _ => {}
        }
        self.invalidate();
    }

    pub fn pointer_leave(&mut self) {
        let s = store();
        if s.hover.get_untracked().is_some() {
            s.hover.set(None);
        }
        self.sim_unhover();
        if self.hot.take().is_some() {
            self.invalidate();
        }
    }

    fn hover(&mut self, at: Vec2, free: bool) {
        let s = store();
        if self.sketch.is_some() {
            return self.sketch_hover(at, free);
        }
        match s.tool.get_untracked() {
            Tool::Pick => self.probe_hover(at),
            Tool::Measure => self.measure_hover(at),
            _ if simulating() => self.sim_hover(at),
            _ => {
                let hot = self.gizmo().and_then(|g| g.hit(&self.camera, self.vp, at));
                let id = if hot.is_none() { self.pick(at).map(|(d, _)| d.id) } else { None };
                self.cursor(if hot.is_some() { "pointer" } else if id.is_some() { "move" } else { "" });
                if hot != self.hot {
                    self.hot = hot;
                    self.invalidate();
                }
                if s.hover.get_untracked() != id {
                    s.hover.set(id);
                }
            }
        }
    }

    fn click(&mut self, at: Vec2, hit: Option<String>, add: bool) {
        let s = store();
        // The layer preview is only looked at: a click there neither selects nor clears.
        if super::previewing() {
            return;
        }
        if self.sketch.is_some() {
            return self.sketch_click(at);
        }
        if simulating() && s.placing.get_untracked() {
            return self.sim_place(at);
        }
        match (s.tool.get_untracked(), hit) {
            (Tool::Pick, _) => self.probe_click(at),
            (Tool::Measure, _) => self.measure_click(at),
            // A piece may be deep inside an assembly: selected as from the outline.
            (_, Some(id)) if simulating() => s.select_in_tree(&id, add),
            (_, Some(id)) if add => s.sel.update(|ids| match ids.iter().position(|i| *i == id) {
                Some(i) => {
                    ids.remove(i);
                }
                None => ids.push(id),
            }),
            (_, Some(id)) => s.select(vec![id]),
            (_, None) if !add => s.select(vec![]),
            _ => {}
        }
    }

    /// A double click steps into a group, opens the sketch of an extrusion, or steps out again on empty space.
    pub fn double_click(&mut self, client_x: f64, client_y: f64) {
        let s = store();
        if self.sketch.is_some() {
            return self.sketch_close();
        }
        if super::previewing() || simulating() || !matches!(s.tool.get_untracked(), Tool::Select | Tool::Move | Tool::Rotate | Tool::Size) {
            return;
        }
        let at = self.at(client_x, client_y);
        match self.pick(at) {
            Some((d, _)) => match s.peek(|st| st.doc.node(&d.id).map(|n| n.shape.kind())).flatten() {
                Some("group") => {
                    s.scope.update(|scope| scope.push(d.id));
                    s.select(vec![]);
                }
                Some("extrude" | "revolve") => self.sketch_begin(Some(d.id)),
                _ => {}
            },
            None => {
                if !s.scope.with_untracked(Vec::is_empty) {
                    s.scope.update(|scope| {
                        scope.pop();
                    });
                    s.select(vec![]);
                }
            }
        }
    }

    pub fn wheel(&mut self, ev: &WheelEvent) {
        ev.prevent_default();
        let at = self.at(ev.client_x() as f64, ev.client_y() as f64);
        let unit = match ev.delta_mode() {
            1 => 16.0,
            2 => 400.0,
            _ => 1.0,
        };
        let (dx, dy) = ((ev.delta_x() * unit) as f32, (ev.delta_y() * unit) as f32);
        // A wheel turns in notches of 120; a trackpad scrolls by any amount, and its pinch arrives with ctrl held.
        let notches = js_sys::Reflect::get(ev, &"wheelDeltaY".into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32 / 120.0;
        let wheel = ev.delta_mode() != 0 || (dx == 0.0 && notches != 0.0 && notches.fract() == 0.0);
        (self.anim, self.steered) = (None, super::now());
        if ev.ctrl_key() || ev.meta_key() {
            self.zoom((dy * 0.01).exp(), at);
        } else if wheel {
            let factor = if notches != 0.0 { (-notches.clamp(-4.0, 4.0) * 0.14).exp() } else { (dy * 0.0025).exp() };
            self.zoom(factor, at);
        } else {
            self.camera.pan(Vec2::new(-dx, -dy), self.vp);
        }
        self.invalidate();
    }

    /// Safari's pinch: `factor` is the change of the fingers' distance since the last event.
    pub fn pinch(&mut self, factor: f32, client_x: f64, client_y: f64) {
        // Over a panel there is no point of the scene to hold still, so the middle stays.
        let at = self.at(client_x, client_y);
        let over = at.cmpge(Vec2::ZERO).all() && at.cmple(self.vp.size).all();
        let at = if over { at } else { self.vp.size / 2.0 };
        (self.anim, self.steered) = (None, super::now());
        self.zoom(1.0 / factor.clamp(0.2, 5.0), at);
        self.invalidate();
    }

    fn starts(&self, ids: &[String]) -> Vec<(String, Mat4)> {
        ids.iter().filter_map(|id| self.shown(id).map(|(_, m, _)| (id.clone(), m))).collect()
    }

    fn begin_gizmo(&mut self, gizmo: Gizmo, handle: Handle, at: Vec2) {
        let s = store();
        let ids = s.sel.get_untracked();
        let start = self.starts(&ids);
        let Some(first) = start.first() else { return };
        let scale = first.1.x_axis.truncate().length();
        let (plan, amount) = match handle {
            Handle::Face(axis, max) => {
                let made = s.peek(|st| {
                    let node = st.doc.node(&ids[0])?;
                    Some(Plan::new(node, st.eval.get(&ids[0])?.scale, scale as f64, axis, max, gizmo.min / scale, gizmo.max / scale))
                });
                match made.flatten() {
                    Some(Ok(plan)) => (Some(plan), Amount::Size(0.0)),
                    Some(Err(why)) => return s.info(why),
                    None => return,
                }
            }
            Handle::Ring(axis) => (None, Amount::Rotate(axis, 0.0)),
            _ => (None, Amount::Move(Vec3::ZERO)),
        };
        let x = Xform { anchor: first.1.w_axis.truncate(), ids, start, gizmo, handle: Some(handle), from: at, at, grab: Vec3::ZERO, amount, sent: None, typed: [None, None], active: 0, plan, scale, key: format!("drag-{}", super::now()) };
        self.hot = Some(handle);
        self.show(&x, true);
        self.drag = Drag::Xform(Box::new(x));
    }

    /// Starts moving the object under the pointer over the bed, with the rest of the selection if it is part of it.
    fn begin_body(&mut self, id: &str, from: Vec2) {
        let s = store();
        let mut ids = s.sel.get_untracked();
        if !ids.iter().any(|i| i == id) {
            ids = vec![id.to_owned()];
            s.select(ids.clone());
        }
        s.peek(|st| ids.retain(|id| st.doc.node(id).is_some_and(|n| !n.locked)));
        // What the view leaves out stays where it is, selected or not.
        s.unseen.with_untracked(|unseen| ids.retain(|id| !unseen.contains(id)));
        let start = self.starts(&ids);
        let (Some(first), Some([lo, hi])) = (start.first(), self.bounds(&ids)) else { return };
        let origin = (lo + hi) / 2.0;
        let grab = self.pick(from).map_or(origin, |(_, hit)| hit.point);
        let gizmo = Gizmo { mode: GizmoMode::Move, origin, rotation: Quat::IDENTITY, min: lo - origin, max: hi - origin };
        let x = Xform { anchor: first.1.w_axis.truncate(), ids, start, gizmo, handle: None, from, at: from, grab, amount: Amount::Move(Vec3::ZERO), sent: None, typed: [None, None], active: 0, plan: None, scale: 1.0, key: format!("drag-{}", super::now()) };
        self.drag = Drag::Xform(Box::new(x));
    }

    fn update(&mut self, x: &mut Xform, at: Vec2, free: bool) {
        let step = if free { 0.0 } else { store().snap.get_untracked() as f32 };
        x.at = at;
        match x.handle {
            None => {
                if let Some(p) = self.camera.ray(at, self.vp).plane(x.grab, Vec3::Z) {
                    let to = x.anchor + (p - x.grab);
                    x.amount = Amount::Move(Vec3::new(snap_to(to.x, step) - x.anchor.x, snap_to(to.y, step) - x.anchor.y, 0.0));
                }
            }
            Some(handle) => {
                let snap = match handle {
                    Handle::Ring(_) if step > 0.0 => 15.0,
                    Handle::Ring(_) | Handle::Face(..) => 0.0,
                    _ => step,
                };
                x.amount = match x.gizmo.drag(&self.camera, self.vp, handle, x.from, at, snap) {
                    yard_render::Drag::Move(by) => Amount::Move(by),
                    yard_render::Drag::Rotate { axis, degrees } => Amount::Rotate(axis, degrees),
                    yard_render::Drag::Size { by, .. } => {
                        let plan = x.plan.as_ref().expect("size drags have a plan");
                        let mut by = plan.limit((by / x.scale) as f64);
                        // The dimension lands on the grid, not the distance dragged.
                        let value = snap_to(plan.value(by) as f32, step) as f64;
                        if step > 0.0 && value > 0.0 {
                            by = plan.limit(plan.by_for(value));
                        }
                        Amount::Size(by)
                    }
                };
            }
        }
        x.apply_typed();
        self.cursor("grabbing");
        self.show(x, true);
    }

    /// Puts the drag's result on screen: the meshes, the gizmo and the readout.
    fn show(&mut self, x: &Xform, typing: bool) {
        for (id, start) in &x.start {
            self.preview.insert(id.clone(), x.matrix(*start));
        }
        self.hold = Some(x.gizmo_now());
        store().hud.set(Some(x.hud(typing)));
        self.invalidate();
    }

    fn finish(&mut self, mut x: Xform) {
        let s = store();
        self.hot = None;
        if x.is_nothing() {
            for id in &x.ids {
                self.preview.remove(id);
            }
            self.hold = None;
            s.hud.set(None);
            return;
        }
        self.preview_rev = s.peek(|st| st.rev);
        s.live(&x.key, x.label(), x.ops());
        x.sent = Some(x.amount);
        x.typed = [None, None];
        s.hud.set(Some(x.hud(false)));
        self.last = Some(x);
    }

    fn cancel_drag(&mut self) {
        if let Drag::Xform(x) = std::mem::replace(&mut self.drag, Drag::None) {
            for id in &x.ids {
                self.preview.remove(id);
            }
        }
        self.hold = None;
        self.hot = None;
        self.cursor("");
        store().hud.set(None);
        self.invalidate();
    }

    /// Makes a field of the finished drag's readout take the keys, so its value can be corrected.
    pub fn hud_focus(&mut self, field: usize) {
        if let Some(k) = &mut self.sketch {
            k.active = field.min(1);
            return self.sketch_refresh();
        }
        if let Some(x) = &mut self.last {
            x.active = field.min(x.fields() - 1);
            store().hud.set(Some(x.hud(true)));
        }
    }

    /// Keys that belong to the view while it is busy: numbers typed into the readout, Enter, Tab and Escape. `true` when the key was used.
    pub fn key(&mut self, ev: &KeyboardEvent) -> bool {
        let key = ev.key();
        if self.sketch.is_some() && !matches!(self.drag, Drag::Xform(_)) {
            return self.sketch_key(&key);
        }
        let s = store();
        let dragging = matches!(self.drag, Drag::Xform(_));
        let correcting = !dragging && self.last.is_some() && s.hud.with_untracked(|h| h.as_ref().is_some_and(|h| h.typing));
        if key == "Escape" && (dragging || self.last.is_some()) {
            self.last = None;
            self.cancel_drag();
            return true;
        }
        if key == "Tab" && self.last.is_some() && !dragging {
            let next = if correcting { self.last.as_ref().map_or(0, |x| (x.active + 1) % x.fields()) } else { 0 };
            self.hud_focus(next);
            return true;
        }
        if !dragging && !correcting {
            return false;
        }
        let mut x = match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Xform(x) => x,
            other => {
                self.drag = other;
                Box::new(self.last.take().expect("checked above"))
            }
        };
        let used = match key.as_str() {
            "Tab" => {
                x.active = (x.active + 1) % x.fields();
                true
            }
            "Enter" => {
                x.apply_typed();
                if dragging {
                    self.finish(*x);
                } else {
                    s.live(&x.key, x.label(), x.ops());
                    x.sent = Some(x.amount);
                    x.typed = [None, None];
                    s.hud.set(Some(x.hud(false)));
                    self.last = Some(*x);
                }
                return true;
            }
            k => type_into(&mut x.typed[x.active], k),
        };
        if dragging {
            if used {
                x.apply_typed();
                self.show(&x, true);
            }
            self.drag = Drag::Xform(x);
        } else {
            if used {
                s.hud.set(Some(x.hud(true)));
            }
            self.last = Some(*x);
        }
        used
    }

    /// A shape from the shelf is over the view: shows it where it would land.
    pub fn carry(&mut self, kind: &'static str, client_x: f64, client_y: f64) {
        let at = self.at(client_x, client_y);
        let place = self.landing(at).filter(|_| self.inside(at));
        let ghost = place.map(|(pos, turn)| (ghost_key(kind), Mat4::from_rotation_translation(turn, pos)));
        if ghost.is_some() || self.ghost.is_some() {
            self.ghost = ghost;
            self.invalidate();
        }
    }

    /// The shape is let go: adds it where its ghost was. `false` when that was outside the view.
    pub fn land(&mut self, kind: &'static str, client_x: f64, client_y: f64) -> bool {
        let at = self.at(client_x, client_y);
        self.ghost = None;
        self.invalidate();
        match self.landing(at).filter(|_| self.inside(at)) {
            Some((pos, turn)) => {
                add_shape(kind, pos, turn);
                true
            }
            None => false,
        }
    }

    /// Where something dropped at a screen position comes to rest: on the surface under it, turned to stand on it, or else on the bed's grid.
    fn landing(&mut self, at: Vec2) -> Option<(Vec3, Quat)> {
        if let Some((_, hit)) = self.pick(at) {
            let turn = if hit.normal.z > 0.999 { Quat::IDENTITY } else { Quat::from_rotation_arc(Vec3::Z, hit.normal) };
            return Some((hit.point, turn));
        }
        let step = store().snap.get_untracked() as f32;
        let p = self.bed_point(at)?;
        Some((Vec3::new(snap_to(p.x, step), snap_to(p.y, step), 0.0), Quat::IDENTITY))
    }

    /// The bed under the middle of the view, for things added without a place.
    pub fn centre(&self) -> Vec3 {
        let step = store().snap.get_untracked().max(1.0) as f32;
        let p = self.bed_point(self.vp.size / 2.0).filter(|p| p.length() < 2000.0).unwrap_or(Vec3::ZERO);
        Vec3::new(snap_to(p.x, step), snap_to(p.y, step), 0.0)
    }
}

fn ghost_key(kind: &'static str) -> &'static str {
    super::SHAPES.iter().position(|s| s.0 == kind).map_or("ghost:box", |i| GHOST_KEYS[i])
}

const GHOST_KEYS: [&str; 10] = ["ghost:box", "ghost:cylinder", "ghost:cone", "ghost:tube", "ghost:sphere", "ghost:torus", "ghost:prism", "ghost:wedge", "ghost:text", "ghost:thread"];

/// Adds a shelf shape to the group being worked in and selects it.
pub fn add_shape(kind: &str, pos: Vec3, turn: Quat) {
    let s = store();
    let mut node = NodeInit::from(default_shape(kind));
    super::sketch::place_in_scope(&mut node, Mat4::from_rotation_translation(turn, pos));
    let name = super::SHAPES.iter().find(|s| s.0 == kind).map_or("shape", |s| s.1);
    s.ops_then(format!("Add {name}"), vec![Op::Add { node }], |s, result| s.select(result.ids));
}
