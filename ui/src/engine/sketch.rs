//! Sketching: 2D outlines drawn on a plane in the 3D view, with snapping and typed sizes, that become an extrusion or a revolution.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use leptos::prelude::{GetUntracked, Set, WithUntracked};
use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};
use yard_model::{Env, Loop, NodeInit, Num, Op, Pt, Shape, View, tidy};
use yard_render::{Camera, Line, Overlay, Viewport};

use super::{ACCENT, ACCENT_HI, Engine, WHITE, input::type_into};
use crate::store::{Hud, HudField, SketchTool, SketchUi, store};

const GUIDE: [f32; 4] = [0.4, 0.75, 1.0, 0.8];

pub struct Sketch {
    /// The object whose sketch this is; `None` for a new one.
    pub node: Option<String>,
    /// From the sketch's plane to the world.
    plane: Mat4,
    loops: Vec<Loop>,
    tool: SketchTool,
    /// Points placed so far of the outline being drawn.
    draft: Vec<Vec2>,
    /// For a line: the point each segment's arc passes through, per point it arrives at.
    vias: Vec<Option<Vec2>>,
    arc: bool,
    /// The end of an arc that still waits for its middle point.
    arc_end: Option<Vec2>,
    cursor: Vec2,
    pointer: Vec2,
    typed: [Option<String>; 2],
    pub active: usize,
    picked: Option<(usize, Option<usize>)>,
    grabbed: Option<(usize, usize)>,
    amount: Num,
    revolve: bool,
    sides: u32,
    slot: f32,
    back: Camera,
    guides: Vec<(Vec2, Vec2)>,
    snapped: bool,
}

struct Corner {
    p: Vec2,
    r: f32,
    via: Option<Vec2>,
}

fn num(v: f32) -> Num {
    Num::Val(((v as f64) * 1000.0).round() / 1000.0)
}

fn nums(p: Vec2) -> [Num; 2] {
    [num(p.x), num(p.y)]
}

fn circumcentre(a: Vec2, b: Vec2, c: Vec2) -> Option<Vec2> {
    let (ab, ac) = (b - a, c - a);
    let d = 2.0 * ab.perp_dot(ac);
    (d.abs() > 1e-6).then(|| a + Vec2::new(ac.y * ab.length_squared() - ab.y * ac.length_squared(), ab.x * ac.length_squared() - ac.x * ab.length_squared()) / d)
}

/// Points along the arc from `a` through `m` towards `b`, without `b`.
fn arc(a: Vec2, m: Vec2, b: Vec2, out: &mut Vec<Vec2>) {
    let Some(c) = circumcentre(a, m, b) else { return out.push(a) };
    let angle = |p: Vec2| (p - c).to_angle();
    let mut sweep = (angle(b) - angle(a)).rem_euclid(TAU);
    if (m - a).perp_dot(b - m) <= 0.0 {
        sweep -= TAU;
    }
    let n = (sweep.abs().to_degrees() / 6.0).ceil().max(1.0) as usize;
    out.extend((0..n).map(|i| c + Vec2::from_angle(sweep * i as f32 / n as f32).rotate(a - c)));
}

/// The closed polyline through corners, as the kernel builds it: arcs through `via`, corners between straight lines rounded.
fn trace(pts: &[Corner]) -> Vec<Vec2> {
    let n = pts.len();
    let mut ends = Vec::with_capacity(n);
    for i in 0..n {
        let (prev, cur, next) = (&pts[(i + n - 1) % n], &pts[i], &pts[(i + 1) % n]);
        let (a, b) = ((prev.p - cur.p).normalize_or_zero(), (next.p - cur.p).normalize_or_zero());
        let half = a.angle_to(b).abs() / 2.0;
        if cur.r <= 0.0 || cur.via.is_some() || next.via.is_some() || half < 1e-4 || half > FRAC_PI_2 - 1e-4 {
            ends.push((cur.p, cur.p, None));
            continue;
        }
        let back = cur.r / half.tan();
        ends.push((cur.p + a * back, cur.p + b * back, Some(cur.p + (a + b).normalize() * (cur.r / half.sin() - cur.r))));
    }
    let mut out = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        match pts[j].via {
            Some(via) => arc(ends[i].1, via, ends[j].0, &mut out),
            None => out.push(ends[i].1),
        }
        if let Some(mid) = ends[j].2 {
            arc(ends[j].0, mid, ends[j].1, &mut out);
        }
    }
    out
}

fn polygon_corners(at: Vec2, sides: u32, flats: f32, rot: f32) -> Vec<Corner> {
    let step = TAU / sides.max(3) as f32;
    let radius = flats / 2.0 / (step / 2.0).cos();
    let first = -FRAC_PI_2 - step / 2.0 + rot.to_radians();
    (0..sides.max(3)).map(|i| Corner { p: at + Vec2::from_angle(first + step * i as f32) * radius, r: 0.0, via: None }).collect()
}

fn slot_corners(at: Vec2, len: f32, d: f32, rot: f32) -> Vec<Corner> {
    let (h, r) = (((len - d) / 2.0).max(0.0), d / 2.0);
    let turn = Vec2::from_angle(rot.to_radians());
    let p = |x: f32, y: f32| at + turn.rotate(Vec2::new(x, y));
    vec![
        Corner { p: p(-h, -r), r: 0.0, via: Some(p(-h - r, 0.0)) },
        Corner { p: p(h, -r), r: 0.0, via: None },
        Corner { p: p(h, r), r: 0.0, via: Some(p(h + r, 0.0)) },
        Corner { p: p(-h, r), r: 0.0, via: None },
    ]
}

fn rect_corners(at: Vec2, size: Vec2, r: f32) -> Vec<Corner> {
    let r = r.clamp(0.0, size.min_element() / 2.0);
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| Corner { p: at + size / 2.0 * Vec2::new(x, y), r, via: None }).into()
}

struct Eval<'a>(&'a Env);

impl Eval<'_> {
    fn f(&self, n: &Num) -> f32 {
        self.0.get(n).unwrap_or(0.0) as f32
    }

    fn v(&self, p: &[Num; 2]) -> Vec2 {
        Vec2::new(self.f(&p[0]), self.f(&p[1]))
    }

    fn outline(&self, l: &Loop) -> Vec<Vec2> {
        match l {
            Loop::Circle { at, d } => {
                let (c, r) = (self.v(at), self.f(d) / 2.0);
                (0..64).map(|i| c + Vec2::from_angle(TAU * i as f32 / 64.0) * r).collect()
            }
            Loop::Rect { at, size, r } => trace(&rect_corners(self.v(at), self.v(size), self.f(r))),
            Loop::Polygon { at, sides, flats, rot } => trace(&polygon_corners(self.v(at), *sides, self.f(flats), self.f(rot))),
            Loop::Slot { at, len, d, rot } => trace(&slot_corners(self.v(at), self.f(len), self.f(d), self.f(rot))),
            Loop::Path { pts } => trace(&pts.iter().map(|p| Corner { p: Vec2::new(self.f(&p.x), self.f(&p.y)), r: p.r.as_ref().map_or(0.0, |r| self.f(r)), via: p.via.as_ref().map(|v| self.v(v)) }).collect::<Vec<_>>()),
        }
    }

    /// The points an outline is edited by: its centre and a point that sizes it, or a path's points followed by its arcs' middles.
    fn handles(&self, l: &Loop) -> Vec<Vec2> {
        match l {
            Loop::Circle { at, d } => vec![self.v(at), self.v(at) + Vec2::X * self.f(d) / 2.0],
            Loop::Rect { at, size, .. } => vec![self.v(at), self.v(at) + self.v(size) / 2.0],
            Loop::Polygon { at, sides, flats, rot } => vec![self.v(at), polygon_corners(self.v(at), *sides, self.f(flats), self.f(rot))[0].p],
            Loop::Slot { at, len, d, rot } => vec![self.v(at), self.v(at) + Vec2::from_angle(self.f(rot).to_radians()) * (self.f(len) - self.f(d)) / 2.0],
            Loop::Path { pts } => pts.iter().map(|p| Vec2::new(self.f(&p.x), self.f(&p.y))).chain(pts.iter().filter_map(|p| p.via.as_ref().map(|v| self.v(v)))).collect(),
        }
    }

    fn move_handle(&self, l: &mut Loop, handle: usize, p: Vec2) {
        match l {
            Loop::Path { pts } => {
                let n = pts.len();
                if handle < n {
                    (pts[handle].x, pts[handle].y) = (num(p.x), num(p.y));
                } else if let Some(pt) = pts.iter_mut().filter(|pt| pt.via.is_some()).nth(handle - n) {
                    pt.via = Some(nums(p));
                }
            }
            Loop::Circle { at, .. } | Loop::Rect { at, .. } | Loop::Polygon { at, .. } | Loop::Slot { at, .. } if handle == 0 => *at = nums(p),
            Loop::Circle { at, d } => *d = num((p - self.v(at)).length().max(0.05) * 2.0),
            Loop::Rect { at, size, .. } => *size = nums(((p - self.v(at)).abs() * 2.0).max(Vec2::splat(0.1))),
            Loop::Polygon { at, sides, flats, rot } => {
                let (v, step) = (p - self.v(at), TAU / *sides as f32);
                *flats = num((v.length() * 2.0 * (step / 2.0).cos()).max(0.1));
                *rot = num((v.to_angle() + FRAC_PI_2 + step / 2.0).to_degrees().rem_euclid(360.0));
            }
            Loop::Slot { at, len, d, rot } => {
                let v = p - self.v(at);
                *len = num(v.length() * 2.0 + self.f(d));
                *rot = num(v.to_angle().to_degrees());
            }
        }
    }
}

impl Sketch {
    fn world(&self, p: Vec2) -> Vec3 {
        self.plane.transform_point3(p.extend(0.0))
    }

    fn screen(&self, p: Vec2, camera: &Camera, vp: Viewport) -> Option<Vec2> {
        camera.project(self.world(p), vp)
    }

    fn on_plane(&self, at: Vec2, camera: &Camera, vp: Viewport) -> Option<Vec2> {
        let hit = camera.ray(at, vp).plane(self.plane.transform_point3(Vec3::ZERO), self.plane.transform_vector3(Vec3::Z).normalize())?;
        Some(self.plane.inverse().transform_point3(hit).truncate())
    }

    /// The last point placed, which lengths and angles are measured from.
    fn anchor(&self) -> Option<Vec2> {
        self.draft.last().copied()
    }

    /// The pointer's position on the plane, drawn to points, to the previous point's axes and to the grid.
    fn snap(&mut self, at: Vec2, free: bool, camera: &Camera, vp: Viewport, env: &Env) -> Vec2 {
        self.guides.clear();
        self.snapped = false;
        let Some(raw) = self.on_plane(at, camera, vp) else { return self.cursor };
        if free {
            return raw;
        }
        let eval = Eval(env);
        let mut points = vec![Vec2::ZERO];
        points.extend(self.draft.iter().copied());
        for (i, l) in self.loops.iter().enumerate() {
            let own = self.grabbed.is_some_and(|(g, _)| g == i);
            points.extend(eval.handles(l).into_iter().filter(|_| !own));
            if let Loop::Rect { at, size, .. } = l
                && !own
            {
                points.extend(rect_corners(eval.v(at), eval.v(size), 0.0).iter().map(|c| c.p));
            }
        }
        let near = points.iter().filter_map(|p| Some((self.screen(*p, camera, vp)?.distance(at), *p))).filter(|(d, _)| *d < 9.0).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, p)) = near {
            self.snapped = true;
            return p;
        }
        let step = store().snap.get_untracked() as f32;
        let grid = |v: f32| if step > 0.0 { (v / step).round() * step } else { v };
        let mut p = Vec2::new(grid(raw.x), grid(raw.y));
        if let Some(prev) = self.anchor().filter(|_| self.grabbed.is_none())
            && let Some(sp) = self.screen(prev, camera, vp)
        {
            if (sp.y - at.y).abs() < 6.0 && (sp.x - at.x).abs() > 12.0 {
                p.y = prev.y;
                self.guides.push((prev, p));
            } else if (sp.x - at.x).abs() < 6.0 && (sp.y - at.y).abs() > 12.0 {
                p.x = prev.x;
                self.guides.push((prev, p));
            }
        }
        p
    }

    fn typed(&self, k: usize) -> Option<f32> {
        self.typed[k].as_ref().and_then(|t| t.parse().ok())
    }

    /// Where the next click would go: the pointer, unless typed numbers say otherwise.
    fn aim(&self) -> Vec2 {
        let Some(a) = self.anchor() else { return self.cursor };
        let v = self.cursor - a;
        match self.tool {
            SketchTool::Rect => {
                let side = |d: f32, typed: Option<f32>| typed.map_or(d, |t| if d < 0.0 { -t } else { t });
                a + Vec2::new(side(v.x, self.typed(0)), side(v.y, self.typed(1)))
            }
            SketchTool::Circle => a + v.try_normalize().unwrap_or(Vec2::X) * self.typed(0).map_or(v.length(), |d| d / 2.0),
            SketchTool::Polygon => {
                let apothem = (PI / self.sides as f32).cos();
                a + v.try_normalize().unwrap_or(Vec2::X) * self.typed(0).map_or(v.length(), |flats| flats / 2.0 / apothem)
            }
            SketchTool::Slot if self.draft.len() == 1 => a + v.try_normalize().unwrap_or(Vec2::X) * self.typed(0).map_or(v.length(), |len| (len - self.slot).max(0.1)),
            SketchTool::Line if self.arc_end.is_none() => {
                let angle = self.typed(1).map_or(v.to_angle(), f32::to_radians);
                a + Vec2::from_angle(angle) * self.typed(0).unwrap_or(v.length())
            }
            _ => self.cursor,
        }
    }

    /// Width of the slot being drawn, from how far the pointer is from its centre line.
    fn slot_width(&self) -> f32 {
        let (a, b) = (self.draft[0], self.draft[1]);
        let away = (self.cursor - a).perp_dot((b - a).normalize_or_zero()).abs() * 2.0;
        self.typed(0).unwrap_or(away).max(0.1)
    }

    fn fields(&self) -> Vec<HudField> {
        let Some(a) = self.anchor() else { return vec![] };
        let v = self.aim() - a;
        let field = |k: usize, label, value: f32, unit| HudField { label, value: (value as f64 * 1000.0).round() / 1000.0, unit, typed: self.typed[k].clone() };
        match self.tool {
            SketchTool::Rect => vec![field(0, "W", v.x.abs(), "mm"), field(1, "H", v.y.abs(), "mm")],
            SketchTool::Circle => vec![field(0, "⌀", v.length() * 2.0, "mm")],
            SketchTool::Polygon => vec![field(0, "Flats", v.length() * 2.0 * (PI / self.sides as f32).cos(), "mm")],
            SketchTool::Slot if self.draft.len() == 1 => vec![field(0, "Length", v.length() + self.slot, "mm")],
            SketchTool::Slot => vec![field(0, "Width", self.slot_width(), "mm")],
            SketchTool::Line if self.arc_end.is_none() => vec![field(0, "Length", v.length(), "mm"), field(1, "Angle", v.to_angle().to_degrees(), "°")],
            _ => vec![],
        }
    }

    fn rest(&mut self) {
        self.draft.clear();
        self.vias.clear();
        self.arc_end = None;
        self.typed = [None, None];
        self.active = 0;
    }

    fn add(&mut self, l: Loop) {
        self.loops.push(l);
        self.picked = Some((self.loops.len() - 1, None));
        self.rest();
    }

    fn close_path(&mut self) -> bool {
        if self.draft.len() < 3 && !(self.draft.len() == 2 && self.vias.iter().any(Option::is_some)) {
            return false;
        }
        let pts = self.draft.iter().zip(&self.vias).map(|(p, via)| Pt { x: num(p.x), y: num(p.y), r: None, via: via.map(nums) }).collect();
        self.add(Loop::Path { pts });
        true
    }

    /// A click (or Enter) at `p`: the next point of the outline being drawn.
    fn place(&mut self, p: Vec2) {
        let first = self.draft.first().copied();
        match self.tool {
            SketchTool::Edit => return,
            _ if first.is_none() => {
                self.draft.push(p);
                self.vias.push(None);
            }
            SketchTool::Rect => {
                let (a, size) = (self.draft[0], (p - self.draft[0]).abs());
                if size.min_element() > 1e-3 {
                    self.add(Loop::Rect { at: nums((a + p) / 2.0), size: nums(size), r: Num::ZERO });
                }
            }
            SketchTool::Circle => {
                let r = (p - self.draft[0]).length();
                if r > 1e-3 {
                    self.add(Loop::Circle { at: nums(self.draft[0]), d: num(r * 2.0) });
                }
            }
            SketchTool::Polygon => {
                let (v, step) = (p - self.draft[0], TAU / self.sides as f32);
                if v.length() > 1e-3 {
                    self.add(Loop::Polygon { at: nums(self.draft[0]), sides: self.sides, flats: num(v.length() * 2.0 * (step / 2.0).cos()), rot: num((v.to_angle() + FRAC_PI_2 + step / 2.0).to_degrees().rem_euclid(360.0)) });
                }
            }
            SketchTool::Slot if self.draft.len() == 1 => {
                if p.distance(self.draft[0]) > 1e-3 {
                    self.draft.push(p);
                }
            }
            SketchTool::Slot => {
                let (a, b) = (self.draft[0], self.draft[1]);
                self.slot = self.slot_width();
                self.add(Loop::Slot { at: nums((a + b) / 2.0), len: num(a.distance(b) + self.slot), d: num(self.slot), rot: num((b - a).to_angle().to_degrees()) });
            }
            SketchTool::Line => {
                let closing = first.is_some_and(|f| f.distance(p) < 1e-4);
                if let Some(end) = self.arc_end.take() {
                    // `p` is the point the arc passes through.
                    if first.is_some_and(|f| f.distance(end) < 1e-4) {
                        self.vias[0] = Some(p);
                        self.close_path();
                    } else {
                        self.draft.push(end);
                        self.vias.push(Some(p));
                    }
                } else if self.arc && self.anchor().is_some_and(|a| a.distance(p) > 1e-4) {
                    self.arc_end = Some(p);
                } else if closing {
                    self.close_path();
                } else if self.anchor().is_some_and(|a| a.distance(p) > 1e-4) {
                    self.draft.push(p);
                    self.vias.push(None);
                }
            }
        }
        self.typed = [None, None];
        self.active = 0;
    }

    fn ui(&self) -> SketchUi {
        let picked = self.picked.and_then(|(l, pt)| {
            let outline = self.loops.get(l)?;
            let value = match (outline, pt) {
                (Loop::Path { pts }, Some(i)) => serde_json::to_value(pts.get(i)?),
                _ => serde_json::to_value(outline),
            };
            Some((l, pt, value.ok()?))
        });
        SketchUi { tool: self.tool, revolve: self.revolve, amount: self.amount.clone(), editing: self.node.is_some(), loops: self.loops.len(), arc: self.arc, sides: self.sides, picked }
    }

    pub fn draw(&self, e: &Engine, overlay: &mut Overlay) {
        let env = store().env.get_untracked();
        let eval = Eval(&env);
        let mut line = |a: Vec2, b: Vec2, color: [f32; 4], width: f32| overlay.lines.push(Line { a: self.world(a), b: self.world(b), color, width, on_top: true });
        let reach = 400.0;
        line(Vec2::X * -reach, Vec2::X * reach, [0.9, 0.35, 0.3, 0.45], 1.0);
        line(Vec2::Y * -reach, Vec2::Y * reach, if self.revolve { ACCENT } else { [0.3, 0.8, 0.45, 0.45] }, if self.revolve { 1.5 } else { 1.0 });
        let mut closed = |pts: &[Vec2], color: [f32; 4], width: f32| {
            for (i, a) in pts.iter().enumerate() {
                line(*a, pts[(i + 1) % pts.len()], color, width);
            }
        };
        for (i, l) in self.loops.iter().enumerate() {
            let picked = self.picked.is_some_and(|(p, _)| p == i);
            closed(&eval.outline(l), if picked { ACCENT } else { WHITE }, if picked { 2.5 } else { 1.8 });
        }
        // The outline being drawn, up to the pointer.
        let aim = self.aim();
        match (self.tool, &self.draft[..]) {
            (SketchTool::Rect, [a]) => closed(&trace(&rect_corners((*a + aim) / 2.0, (aim - *a).abs(), 0.0)), ACCENT_HI, 2.0),
            (SketchTool::Circle, [a]) => closed(&(0..64).map(|i| *a + Vec2::from_angle(TAU * i as f32 / 64.0) * a.distance(aim)).collect::<Vec<_>>(), ACCENT_HI, 2.0),
            (SketchTool::Polygon, [a]) => {
                let (v, step) = (aim - *a, TAU / self.sides as f32);
                closed(&trace(&polygon_corners(*a, self.sides, v.length() * 2.0 * (step / 2.0).cos(), (v.to_angle() + FRAC_PI_2 + step / 2.0).to_degrees())), ACCENT_HI, 2.0);
            }
            (SketchTool::Slot, [a]) => closed(&trace(&slot_corners((*a + aim) / 2.0, a.distance(aim) + self.slot, self.slot, (aim - *a).to_angle().to_degrees())), ACCENT_HI, 2.0),
            (SketchTool::Slot, [a, b]) => closed(&trace(&slot_corners((*a + *b) / 2.0, a.distance(*b) + self.slot_width(), self.slot_width(), (*b - *a).to_angle().to_degrees())), ACCENT_HI, 2.0),
            (SketchTool::Line, pts) if !pts.is_empty() => {
                let mut path = Vec::new();
                for (i, p) in pts.iter().enumerate().skip(1) {
                    match self.vias[i] {
                        Some(via) => arc(pts[i - 1], via, *p, &mut path),
                        None => path.push(pts[i - 1]),
                    }
                }
                let last = pts[pts.len() - 1];
                match self.arc_end {
                    Some(end) => arc(last, aim, end, &mut path),
                    None => path.push(last),
                }
                path.push(self.arc_end.unwrap_or(aim));
                for pair in path.windows(2) {
                    line(pair[0], pair[1], ACCENT_HI, 2.0);
                }
            }
            _ => {}
        }
        for (a, b) in &self.guides {
            line(*a + (*a - *b) * 0.25, *b + (*b - *a) * 0.25, GUIDE, 1.0);
        }
        let mut dot = |p: Vec2, radius: f32, color: [f32; 4]| {
            overlay.dots.push((self.world(p), radius + 1.5, [0.05, 0.05, 0.05, 1.0]));
            overlay.dots.push((self.world(p), radius, color));
        };
        for (i, l) in self.loops.iter().enumerate() {
            let picked = self.picked.filter(|(p, _)| *p == i);
            if self.tool != SketchTool::Edit && picked.is_none() {
                continue;
            }
            for (h, p) in eval.handles(l).into_iter().enumerate() {
                let hot = picked.is_some_and(|(_, pt)| pt == Some(h)) || self.grabbed == Some((i, h));
                dot(p, if hot { 5.0 } else { 3.5 }, if hot { ACCENT } else { WHITE });
            }
        }
        for p in &self.draft {
            dot(*p, 3.5, ACCENT_HI);
        }
        if self.tool != SketchTool::Edit {
            dot(aim, if self.snapped { 5.0 } else { 3.0 }, if self.snapped { GUIDE } else { ACCENT_HI });
        }
        let _ = e;
    }
}

impl Engine {
    /// Opens the sketch of an extrusion or revolution, or starts a new one on the bed.
    pub fn sketch_begin(&mut self, node: Option<String>) {
        let s = store();
        let (plane, loops, amount, revolve) = match &node {
            None => (Mat4::IDENTITY, vec![], Num::Val(10.0), false),
            Some(id) => {
                let Some(plane) = s.peek(|st| st.eval.get(id).map(|ev| super::mat(&ev.matrix))).flatten() else { return };
                match s.peek(|st| st.doc.node(id).map(|n| n.shape.clone())).flatten() {
                    Some(Shape::Extrude { sketch, h }) => (plane, sketch.loops, h, false),
                    Some(Shape::Revolve { sketch, angle }) => (plane, sketch.loops, angle, true),
                    _ => return,
                }
            }
        };
        let back = self.camera.clone();
        let flat = plane.transform_vector3(Vec3::Z).normalize().z > 0.99;
        if flat {
            let mut to = self.heading();
            to.look(View::Top);
            match node.as_ref().and_then(|id| self.bounds(std::slice::from_ref(id))) {
                Some([lo, hi]) => {
                    to.fit(lo, hi, self.vp);
                    to.distance *= 1.8;
                }
                None => to.target.z = 0.0,
            }
            self.set_ortho(true);
            self.fly(to);
        }
        let tool = if loops.is_empty() { SketchTool::Rect } else { SketchTool::Edit };
        self.sketch = Some(Sketch { node, plane, loops, tool, draft: vec![], vias: vec![], arc: false, arc_end: None, cursor: Vec2::ZERO, pointer: Vec2::ZERO, typed: [None, None], active: 0, picked: None, grabbed: None, amount, revolve, sides: 6, slot: 6.0, back, guides: vec![], snapped: false });
        self.last = None;
        s.hud.set(None);
        self.sketch_changed();
    }

    /// Tells the sketch bar what changed and redraws.
    pub fn sketch_changed(&mut self) {
        if let Some(k) = &mut self.sketch {
            k.grabbed = None;
        }
        store().sketch.set(self.sketch.as_ref().map(Sketch::ui));
        self.sketch_refresh();
    }

    /// Updates the readout by the pointer and redraws.
    pub fn sketch_refresh(&mut self) {
        let hud = self.sketch.as_ref().and_then(|k| {
            let fields = k.fields();
            (!fields.is_empty()).then_some(Hud { x: k.pointer.x, y: k.pointer.y, fields, active: k.active, typing: true })
        });
        let s = store();
        if s.hud.with_untracked(|old| *old != hud) {
            s.hud.set(hud);
        }
        self.invalidate();
    }

    pub fn sketch_hover(&mut self, at: Vec2, free: bool) {
        let env = store().env.get_untracked();
        let (camera, vp) = (self.camera.clone(), self.vp);
        if let Some(k) = &mut self.sketch {
            k.pointer = at;
            k.cursor = k.snap(at, free, &camera, vp, &env);
        }
        self.sketch_refresh();
    }

    /// Takes hold of a point of an outline under the pointer; `false` when there is none.
    pub fn sketch_grab(&mut self, at: Vec2) -> bool {
        let env = store().env.get_untracked();
        let (camera, vp) = (self.camera.clone(), self.vp);
        let Some(k) = self.sketch.as_mut().filter(|k| k.tool == SketchTool::Edit) else { return false };
        let mut best: Option<(f32, usize, usize)> = None;
        for (i, l) in k.loops.iter().enumerate() {
            for (h, p) in Eval(&env).handles(l).into_iter().enumerate() {
                let Some(d) = k.screen(p, &camera, vp).map(|sp| sp.distance(at)).filter(|d| *d < 10.0) else { continue };
                // The picked outline's points win where several lie together.
                let d = if k.picked.is_some_and(|(p, _)| p == i) { d - 4.0 } else { d };
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, i, h));
                }
            }
        }
        let Some((_, l, h)) = best else { return false };
        k.grabbed = Some((l, h));
        let point = matches!(&k.loops[l], Loop::Path { pts } if h < pts.len()).then_some(h);
        k.picked = Some((l, point));
        store().sketch.set(Some(k.ui()));
        self.invalidate();
        true
    }

    pub fn sketch_drag(&mut self, at: Vec2, free: bool) {
        let env = store().env.get_untracked();
        let (camera, vp) = (self.camera.clone(), self.vp);
        let Some(k) = &mut self.sketch else { return };
        let Some((l, h)) = k.grabbed else { return };
        let p = k.snap(at, free, &camera, vp, &env);
        Eval(&env).move_handle(&mut k.loops[l], h, p);
        store().sketch.set(Some(k.ui()));
    }

    pub fn sketch_click(&mut self, at: Vec2) {
        let env = store().env.get_untracked();
        let (camera, vp) = (self.camera.clone(), self.vp);
        let Some(k) = &mut self.sketch else { return };
        if k.tool == SketchTool::Edit {
            // Picks the outline whose line is nearest.
            let mut best: Option<(f32, usize)> = None;
            for (i, l) in k.loops.iter().enumerate() {
                let pts: Vec<Vec2> = Eval(&env).outline(l).into_iter().filter_map(|p| k.screen(p, &camera, vp)).collect();
                for (j, a) in pts.iter().enumerate() {
                    let b = pts[(j + 1) % pts.len()];
                    let t = ((at - *a).dot(b - *a) / (b - *a).length_squared().max(1e-6)).clamp(0.0, 1.0);
                    let d = at.distance(*a + (b - *a) * t);
                    if d < 7.0 && best.is_none_or(|b| d < b.0) {
                        best = Some((d, i));
                    }
                }
            }
            k.picked = best.map(|(_, i)| (i, None));
        } else {
            k.pointer = at;
            k.cursor = k.snap(at, false, &camera, vp, &env);
            let p = k.aim();
            k.place(p);
        }
        self.sketch_changed();
    }

    /// A double click ends a line by closing it.
    pub fn sketch_close(&mut self) {
        if let Some(k) = self.sketch.as_mut().filter(|k| k.tool == SketchTool::Line) {
            k.close_path();
        }
        self.sketch_changed();
    }

    pub fn sketch_key(&mut self, key: &str) -> bool {
        let Some(k) = &mut self.sketch else { return false };
        let drawing = !k.draft.is_empty();
        let used = match key {
            "Enter" => {
                let typed = k.typed.iter().any(Option::is_some);
                if drawing && k.tool == SketchTool::Line && !typed && k.arc_end.is_none() {
                    if !k.close_path() {
                        store().info("An outline needs at least 3 points");
                    }
                } else if drawing {
                    let p = k.aim();
                    k.place(p);
                } else {
                    self.sketch_done();
                    return true;
                }
                true
            }
            "Escape" => {
                if drawing {
                    k.rest();
                } else if k.tool != SketchTool::Edit {
                    k.tool = SketchTool::Edit;
                } else if k.picked.is_some() {
                    k.picked = None;
                } else {
                    return false;
                }
                true
            }
            "Tab" if drawing => {
                k.active = (k.active + 1) % k.fields().len().max(1);
                true
            }
            "Backspace" | "Delete" if !drawing || k.typed[k.active].is_none() => {
                if drawing {
                    if k.arc_end.take().is_none() {
                        k.draft.pop();
                        k.vias.pop();
                    }
                } else {
                    self.sketch_delete();
                    return true;
                }
                true
            }
            k_ if drawing && type_into(&mut k.typed[k.active], k_) => true,
            "v" | "e" => self.sketch_tool(SketchTool::Edit),
            "r" => self.sketch_tool(SketchTool::Rect),
            "c" => self.sketch_tool(SketchTool::Circle),
            "p" => self.sketch_tool(SketchTool::Polygon),
            "o" => self.sketch_tool(SketchTool::Slot),
            "l" => self.sketch_tool(SketchTool::Line),
            "u" => {
                k.arc = !k.arc;
                k.tool = SketchTool::Line;
                true
            }
            _ => false,
        };
        if used {
            self.sketch_changed();
        }
        used
    }

    pub fn sketch_tool(&mut self, tool: SketchTool) -> bool {
        if let Some(k) = &mut self.sketch {
            k.rest();
            k.tool = tool;
            if tool != SketchTool::Line {
                k.arc = false;
            }
        }
        self.sketch_changed();
        true
    }

    /// Settings from the sketch bar.
    pub fn sketch_set(&mut self, change: impl FnOnce(&mut SketchSettings)) {
        if let Some(k) = &mut self.sketch {
            let mut settings = SketchSettings { arc: k.arc, sides: k.sides, amount: k.amount.clone(), revolve: k.revolve };
            change(&mut settings);
            if settings.revolve != k.revolve {
                settings.amount = Num::Val(if settings.revolve { 360.0 } else { 10.0 });
            }
            (k.arc, k.sides, k.amount, k.revolve) = (settings.arc, settings.sides.clamp(3, 64), settings.amount, settings.revolve);
        }
        self.sketch_changed();
    }

    /// Changes a field of the picked outline or point, by its JSON key and index.
    pub fn sketch_field(&mut self, key: &str, index: Option<usize>, value: Value) {
        let Some(k) = &mut self.sketch else { return };
        let Some((l, pt)) = k.picked else { return };
        let Some(outline) = k.loops.get_mut(l) else { return };
        let set = |json: &mut Value| match index {
            Some(i) => json[key][i] = value,
            None => json[key] = value,
        };
        match (outline, pt) {
            (Loop::Path { pts }, Some(i)) if i < pts.len() => {
                let mut json = serde_json::to_value(&pts[i]).unwrap_or_default();
                set(&mut json);
                if let Ok(new) = serde_json::from_value(json) {
                    pts[i] = new;
                }
            }
            (outline, _) => {
                let mut json = serde_json::to_value(&*outline).unwrap_or_default();
                set(&mut json);
                if let Ok(new) = serde_json::from_value(json) {
                    *outline = new;
                }
            }
        }
        self.sketch_changed();
    }

    /// Removes the picked point, or the picked outline.
    pub fn sketch_delete(&mut self) {
        let Some(k) = &mut self.sketch else { return };
        let Some((l, pt)) = k.picked.take() else { return };
        match (k.loops.get_mut(l), pt) {
            (Some(Loop::Path { pts }), Some(i)) if pts.len() > 3 => {
                pts.remove(i);
                k.picked = Some((l, None));
            }
            (Some(_), _) => {
                k.loops.remove(l);
            }
            _ => {}
        }
        self.sketch_changed();
    }

    /// Makes the sketch a solid. It stays open until the server has taken it.
    pub fn sketch_done(&mut self) {
        let s = store();
        let Some(k) = &mut self.sketch else { return };
        k.rest();
        if k.loops.is_empty() {
            return s.info("Draw an outline first: pick a shape and click on the bed");
        }
        let sketch = yard_model::Sketch { loops: k.loops.clone() };
        let shape = if k.revolve { Shape::Revolve { sketch, angle: k.amount.clone() } } else { Shape::Extrude { sketch, h: k.amount.clone() } };
        let leave = |s: crate::store::Store, ids: Vec<String>| {
            super::with(|e| e.sketch_leave());
            s.select(ids);
        };
        match &k.node {
            Some(id) => {
                let name = s.names(std::slice::from_ref(id));
                s.ops_then(format!("Edit sketch of {name}"), vec![Op::Set { id: id.clone(), patch: json!({ "shape": shape }) }], move |s, r| leave(s, r.ids));
            }
            None => {
                let mut node = NodeInit::from(shape);
                place_in_scope(&mut node, k.plane);
                s.ops_then(if k.revolve { "Add revolution" } else { "Add extrusion" }, vec![Op::Add { node }], move |s, r| leave(s, r.ids));
            }
        }
        self.sketch_changed();
    }

    /// Closes the sketch without making anything, and puts the camera back.
    pub fn sketch_leave(&mut self) {
        if let Some(k) = self.sketch.take() {
            self.set_ortho(k.back.ortho);
            self.fly(k.back);
        }
        let s = store();
        s.hud.set(None);
        s.sketch.set(None);
        self.invalidate();
    }
}

pub struct SketchSettings {
    pub arc: bool,
    pub sides: u32,
    pub amount: Num,
    pub revolve: bool,
}

/// Puts a new object at a world placement, in the group being worked in.
pub fn place_in_scope(node: &mut NodeInit, world: Mat4) {
    let s = store();
    node.parent = s.scope.with_untracked(|scope| scope.last().cloned());
    let outer = node.parent.as_ref().and_then(|p| s.peek(|st| st.eval.get(p).map(|ev| super::mat(&ev.matrix))).flatten()).unwrap_or(Mat4::IDENTITY);
    let (scale, rot, pos) = (outer.inverse() * world).to_scale_rotation_translation();
    node.pos = Some(pos.to_array().map(|v| Num::Val(tidy(v as f64))));
    node.rot = Some(yard_model::euler(glam::DQuat::from_xyzw(rot.x as f64, rot.y as f64, rot.z as f64, rot.w as f64)).map(Num::Val));
    if (scale.x - 1.0).abs() > 1e-4 {
        node.scale = Some(Num::Val(tidy(scale.x as f64)));
    }
}
