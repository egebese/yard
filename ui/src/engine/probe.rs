//! Pointing at geometry: picking edges and faces of a CAD object, and measuring between points.

use std::rc::Rc;

use leptos::prelude::{GetUntracked, Set, Update, WithUntracked};
use glam::{Mat4, Vec2, Vec3};
use yard_model::MeshData;
use yard_render::{Line, Overlay, Pickable, edge_near};

use super::{ACCENT, ACCENT_HI, Engine, WHITE};
use crate::store::{Measured, Picks, Tool, store};

/// What is under the pointer while a pointing tool is active.
#[derive(Default)]
pub struct Probe {
    edge: Option<u32>,
    face: Option<u32>,
    point: Option<Vec3>,
}

enum Found {
    Edge(u32, Vec3),
    Face(u32, Vec3),
}

fn f64s(v: Vec3) -> [f64; 3] {
    v.to_array().map(|c| (c as f64 * 1e4).round() / 1e4)
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::from(p.map(|c| c as f32))
}

impl Engine {
    /// The object edges and faces are picked on: the first selected one, when it is drawn.
    fn probe_target(&self) -> Option<(Rc<MeshData>, Mat4, String)> {
        let id = store().sel.with_untracked(|ids| ids.first().cloned())?;
        self.shown(&id)
    }

    fn probe_at(&mut self, at: Vec2) -> Option<Found> {
        let (mesh, matrix, hash) = self.probe_target()?;
        let ray = self.camera.ray(at, self.vp);
        let hit = self.pickables.entry(hash).or_insert_with(|| Pickable::new(&mesh)).hit(&ray, matrix);
        if let Some((edge, p)) = edge_near(&mesh, matrix, &self.camera, self.vp, at, 8.0, hit.map(|h| h.distance)) {
            return Some(Found::Edge(edge, p));
        }
        hit.map(|h| Found::Face(h.face, matrix.inverse().transform_point3(h.point)))
    }

    pub fn probe_hover(&mut self, at: Vec2) {
        let (edge, face) = match self.probe_at(at) {
            Some(Found::Edge(id, _)) => (Some(id), None),
            Some(Found::Face(id, _)) => (None, Some(id)),
            None => (None, None),
        };
        let _ = self.canvas.style().set_property("cursor", if edge.is_some() || face.is_some() { "pointer" } else { "" });
        if (edge, face) != (self.probe.edge, self.probe.face) {
            (self.probe.edge, self.probe.face) = (edge, face);
            self.invalidate();
        }
    }

    /// Adds the edge or face under the pointer to the picks, or takes it out again.
    pub fn probe_click(&mut self, at: Vec2) {
        let Some((_, _, hash)) = self.probe_target() else { return };
        let Some(found) = self.probe_at(at) else { return };
        store().picks.update(|picks| {
            if picks.hash != hash {
                *picks = Picks { hash, ..Picks::default() };
            }
            let (list, id, p) = match found {
                Found::Edge(id, p) => (&mut picks.edges, id, p),
                Found::Face(id, p) => (&mut picks.faces, id, p),
            };
            match list.iter().position(|(i, _)| *i == id) {
                Some(at) => {
                    list.remove(at);
                }
                None => list.push((id, f64s(p))),
            }
        });
    }

    /// Picks belong to one mesh of one object: they go when it changes.
    pub fn probe_check(&mut self) {
        let s = store();
        if s.picks.with_untracked(|p| p.edges.is_empty() && p.faces.is_empty()) {
            return;
        }
        let hash = self.probe_target().map(|t| t.2);
        if s.picks.with_untracked(|p| Some(&p.hash) != hash.as_ref()) {
            s.picks.set(Picks::default());
        }
    }

    /// A point to measure from under the pointer: a corner or an edge of an object if one is near, else the surface, else the bed.
    fn measure_point(&mut self, at: Vec2) -> Option<Vec3> {
        let surface = self.pick(at).map(|(_, hit)| hit);
        let ray = self.camera.ray(at, self.vp);
        let mut best: Option<(f32, Vec3)> = None;
        for d in self.drawn().iter().filter(|d| d.live) {
            let Some(mesh) = self.meshes.get(&d.mesh) else { continue };
            let mut offer = |score: f32, p: Vec3| {
                let hidden = surface.is_some_and(|hit| (p - ray.origin).dot(ray.dir) > hit.distance + 0.5);
                if !hidden && best.is_none_or(|b| score < b.0) {
                    best = Some((score, p));
                }
            };
            for seg in &mesh.edges {
                let [a, b] = seg.map(|p| d.matrix.transform_point3(Vec3::from(p)));
                let (Some(sa), Some(sb)) = (self.camera.project(a, self.vp), self.camera.project(b, self.vp)) else { continue };
                // Corners win over the edges that meet in them.
                for (p, sp) in [(a, sa), (b, sb)] {
                    if sp.distance(at) < 10.0 {
                        offer(sp.distance(at) - 10.0, p);
                    }
                }
                let t = ((at - sa).dot(sb - sa) / (sb - sa).length_squared().max(1e-6)).clamp(0.0, 1.0);
                let away = at.distance(sa + (sb - sa) * t);
                if away < 6.0 {
                    offer(away, a.lerp(b, t));
                }
            }
        }
        best.map(|b| b.1).or(surface.map(|hit| hit.point)).or_else(|| self.bed_point(at))
    }

    pub fn measure_hover(&mut self, at: Vec2) {
        self.probe.point = self.measure_point(at);
        let _ = self.canvas.style().set_property("cursor", "crosshair");
        self.invalidate();
    }

    pub fn measure_click(&mut self, at: Vec2) {
        let Some(p) = self.measure_point(at) else { return };
        store().measure.update(|m| {
            *m = match *m {
                Some(Measured { a, b: None }) => Some(Measured { a, b: Some(f64s(p)) }),
                _ => Some(Measured { a: f64s(p), b: None }),
            }
        });
    }

    pub(super) fn probe_draw(&self, overlay: &mut Overlay) {
        let s = store();
        let line = |a: Vec3, b: Vec3, color: [f32; 4], width: f32| Line { a, b, color, width, on_top: true };
        match s.tool.get_untracked() {
            Tool::Pick => {
                let Some((mesh, matrix, hash)) = self.probe_target() else { return };
                let picks = s.picks.get_untracked();
                let picked = |list: &[(u32, [f64; 3])], id: u32| picks.hash == hash && list.iter().any(|(i, _)| *i == id);
                for (seg, id) in mesh.edges.iter().zip(&mesh.edge_ids) {
                    let (on, hot) = (picked(&picks.edges, *id), self.probe.edge == Some(*id));
                    if on || hot {
                        let [a, b] = seg.map(|p| matrix.transform_point3(Vec3::from(p)));
                        overlay.lines.push(line(a, b, if on { ACCENT } else { ACCENT_HI }, if hot { 4.5 } else { 3.5 }));
                    }
                }
                for (tri, id) in mesh.triangles.iter().zip(&mesh.faces) {
                    let (on, hot) = (picked(&picks.faces, *id), self.probe.face == Some(*id));
                    if on || hot {
                        let alpha = if on && hot { 0.6 } else if on { 0.45 } else { 0.22 };
                        overlay.triangles.push((tri.map(|i| matrix.transform_point3(Vec3::from(mesh.positions[i as usize]))), [1.0, 0.416, 0.122, alpha]));
                    }
                }
            }
            Tool::Measure => {
                let mut dot = |p: Vec3, color: [f32; 4]| {
                    overlay.dots.push((p, 6.0, [0.05, 0.05, 0.05, 1.0]));
                    overlay.dots.push((p, 4.5, color));
                };
                let measured = s.measure.get_untracked();
                let (a, b) = match measured {
                    Some(Measured { a, b: Some(b) }) => (Some(vec(a)), Some(vec(b))),
                    Some(Measured { a, b: None }) => (Some(vec(a)), self.probe.point),
                    None => (None, None),
                };
                if let (Some(a), Some(b)) = (a, b) {
                    // The way from a to b along x, then y, then z, behind the straight line.
                    let (c1, c2) = (Vec3::new(b.x, a.y, a.z), Vec3::new(b.x, b.y, a.z));
                    overlay.lines.push(line(a, c1, [1.0, 0.31, 0.28, 0.7], 1.5));
                    overlay.lines.push(line(c1, c2, [0.27, 0.87, 0.49, 0.7], 1.5));
                    overlay.lines.push(line(c2, b, [0.25, 0.62, 1.0, 0.7], 1.5));
                    overlay.lines.push(line(a, b, WHITE, 2.0));
                }
                if let Some(a) = a {
                    dot(a, ACCENT);
                }
                if let Some(p) = self.probe.point.filter(|_| !matches!(measured, Some(Measured { b: Some(_), .. }))) {
                    dot(p, ACCENT_HI);
                }
                if let Some(Measured { b: Some(b), .. }) = measured {
                    dot(vec(b), ACCENT);
                }
            }
            _ => {}
        }
    }
}
