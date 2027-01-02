//! What the Simulate tab puts in the 3D view: parts where their motions are pulled to, taking hold of them with the pointer,
//! and what the tests found. Nothing here reaches the document.

use std::collections::HashSet;

use glam::{DMat4, Mat4, Quat, Vec2, Vec3};
use leptos::prelude::{GetUntracked, Set, WithUntracked};
use yard_model::{Doc, Frames, LoadField, LoadRequest, LoadResult, MeshData, MotionKind, Node, Print, TipResult};
use yard_render::{Line, Look, Overlay, Pickable, Ray, Renderer, ramp};

use super::{ACCENT, ACCENT_HI, Drag, Drawn, Engine, WHITE, ease, rgb};
use crate::store::{Hud, HudField, Side, store};

const CLASH: [f32; 3] = [0.95, 0.33, 0.35];
const WARN: [f32; 4] = [0.95, 0.71, 0.24, 1.0];
/// Keys of the loaded shape's meshes on the GPU.
pub const FIELD: &str = "load:";
/// Milliseconds the bending takes from unloaded to loaded.
const BEND: f64 = 700.0;

/// Whether the view shows the scene as the Simulate tab poses it.
pub fn simulating() -> bool {
    let s = store();
    s.side.get_untracked() == Side::Simulate && s.sketch.with_untracked(Option::is_none) && !super::previewing()
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::from(p.map(|c| c as f32))
}

/// The objects that move apart from each other, as the server takes them: scenery that nothing moves is taken apart too.
fn pieces(doc: &Doc) -> Vec<&Node> {
    doc.pieces(|n| n.parent.is_none() && n.print == Print::Never && doc.motion_of(&n.id).is_none())
}

#[derive(Default)]
pub struct Sim {
    /// Objects that overlap where the motions are now.
    clash: HashSet<String>,
    /// The motion being edited: its axis and travel are drawn.
    editing: Option<String>,
    /// The motion whose parts are under the pointer.
    hot: Option<String>,
    show: Show,
    /// The load test a lighter part is looked for from, set aside while the shapes tried are shown in its place.
    tested: Option<Box<Loaded>>,
    /// Shapes shown so far while a lighter part is looked for: each has a key of its own on the GPU.
    shapes: u32,
}

/// What a test found, in the view.
#[derive(Default)]
enum Show {
    #[default]
    Nothing,
    Load(Box<Loaded>),
    Tip(TipResult),
    Fall(Falling),
}

/// What the colours of a loaded shape stand for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Map {
    /// Stress in the plastic, MPa.
    #[default]
    Stress,
    /// How much of a poor print's strength is used, %.
    Strength,
    /// How far each point moves, mm.
    Bending,
    /// The parts in their own colours.
    Plain,
}

impl Map {
    /// The top of the scale, in the map's own unit. It stays where the test put it, so that another weight shows against it.
    pub fn top(self, tested: &LoadResult) -> f64 {
        match self {
            Map::Stress => round_up(tested.stress),
            Map::Bending => round_up(tested.sag),
            Map::Strength | Map::Plain => 100.0,
        }
    }
}

fn three_figures(v: f32) -> f64 {
    format!("{v:.2e}").parse().unwrap_or(0.0)
}

/// The next figure up that a scale reads well with.
fn round_up(v: f64) -> f64 {
    let v = v.max(1e-6);
    let ten = 10_f64.powf(v.log10().floor());
    ten * [1.0, 1.2, 1.6, 2.0, 2.4, 3.0, 4.0, 5.0, 6.0, 8.0].into_iter().find(|m| v <= m * ten * 1.001).unwrap_or(10.0)
}

/// The shape a load test bent, in the colours of a map.
struct Loaded {
    /// The objects it stands in for.
    ids: Vec<String>,
    mesh: MeshData,
    /// Its points without the load, and how far the load moves each.
    rest: Vec<[f32; 3]>,
    moved: Vec<[f32; 3]>,
    used: Vec<f32>,
    stress: Vec<f32>,
    map: Map,
    /// What the map shows at each point, as a share of the most there is, and that most: at the tested weight, in the map's unit.
    values: Vec<f32>,
    most: f32,
    tested: LoadResult,
    /// The same for the weight shown.
    now: LoadResult,
    /// The points nearest to where the load is and to where it gives way first.
    load: usize,
    weakest: usize,
    /// Whether they are shown.
    marked: bool,
    toward: Vec3,
    /// Whether the bending is shown larger than true, by how much at most for it to read well at the tested weight, and when it began.
    larger: bool,
    room: f32,
    start: f64,
    /// The mesh on the GPU: how far it is bent, whether it stands in a place, and its key.
    drawn: Option<(f32, bool, String)>,
    serial: u32,
    /// The shape as it is drawn, for the pointer.
    pickable: Option<Pickable>,
}

impl Loaded {
    /// The weight shown as a share of the tested one.
    fn share(&self) -> f32 {
        (self.now.kg / self.tested.kg) as f32
    }

    /// How many times larger than true the bending reads well.
    fn auto(&self) -> f32 {
        round_figure((self.room / self.share().max(1.0)).clamp(1.0, 1000.0))
    }

    /// Takes the values of its map.
    fn chart(&mut self) {
        let raw: Vec<f32> = match self.map {
            Map::Stress => self.stress.clone(),
            Map::Strength => self.used.iter().map(|u| u * 100.0).collect(),
            Map::Bending => self.moved.iter().map(|m| Vec3::from(*m).length()).collect(),
            Map::Plain => Vec::new(),
        };
        self.most = raw.iter().copied().fold(1e-9, f32::max);
        self.values = raw.into_iter().map(|v| v / self.most).collect();
        self.drawn = None;
    }

    /// Where a ray meets the shape as it is drawn: how far along, the object, that point as modelled, and what the map says there.
    fn touch(&mut self, ray: &Ray, clip: Option<(Vec3, f32)>) -> Option<(f32, String, Vec3, Option<f32>)> {
        let hit = self.pickable.get_or_insert_with(|| Pickable::new(&self.mesh)).hit(ray, Mat4::IDENTITY)?;
        if clip.is_some_and(|(n, at)| n.dot(hit.point) > at) {
            return None;
        }
        let corners = self.mesh.triangles[hit.triangle as usize].map(|v| v as usize);
        let [a, b, c] = corners.map(|v| Vec3::from(self.mesh.positions[v]));
        // Each corner counts by the share of the triangle across from it.
        let whole = (b - a).cross(c - a);
        let share = |p: Vec3, q: Vec3| (p - hit.point).cross(q - hit.point).dot(whole) / whole.length_squared().max(1e-12);
        let shares = [share(b, c), share(c, a), share(a, b)];
        let rest = corners.iter().zip(shares).map(|(v, s)| Vec3::from(self.rest[*v]) * s).sum();
        let value = (self.map != Map::Plain).then(|| corners.iter().zip(shares).map(|(v, s)| self.values[*v] * s).sum::<f32>() * self.most * self.share());
        Some((hit.distance, self.ids.get(hit.face as usize)?.clone(), rest, value))
    }

    /// The colours of the parts themselves.
    fn own(&self) -> Vec<[u8; 4]> {
        let colors: Vec<[u8; 4]> = store()
            .peek(|st| self.ids.iter().map(|id| rgb(st.doc.node(id).map_or("", |n| &n.color))).map(|c| [c[0], c[1], c[2], 1.0].map(|v| (v * 255.0) as u8)).collect())
            .unwrap_or_default();
        let mut out = vec![[201, 204, 209, 255]; self.rest.len()];
        for (t, part) in self.mesh.triangles.iter().zip(&self.mesh.faces) {
            if let Some(color) = colors.get(*part as usize) {
                t.iter().for_each(|v| out[*v as usize] = *color);
            }
        }
        out
    }
}

/// A recording of things falling.
struct Falling {
    /// The objects of its bodies, in their order.
    ids: Vec<String>,
    frames: Frames,
    /// When the clock was last moved on.
    last: Option<f64>,
}

impl Falling {
    fn seconds(&self) -> f64 {
        self.frames.len().saturating_sub(1) as f64 / self.frames.rate.max(1.0) as f64
    }

    /// What comes in front of an object's own matrix at `clock`, between the two frames around it.
    fn pose(&self, id: &str, clock: f64) -> Option<Mat4> {
        let body = self.ids.iter().position(|b| b == id)?;
        let at = (clock * self.frames.rate as f64).clamp(0.0, self.frames.len().saturating_sub(1) as f64);
        let of = |frame: usize| {
            let p = self.frames.poses.get(frame * self.frames.bodies + body)?;
            Some((Vec3::new(p[0], p[1], p[2]), Quat::from_xyzw(p[3], p[4], p[5], p[6])))
        };
        let ((from, turn), (to, turned)) = (of(at.floor() as usize)?, of(at.ceil() as usize)?);
        let t = at.fract() as f32;
        Some(Mat4::from_rotation_translation(turn.slerp(turned, t), from.lerp(to, t)))
    }
}

fn nearest(points: &[[f32; 3]], to: Vec3) -> usize {
    (0..points.len()).min_by(|a, b| Vec3::from(points[*a]).distance_squared(to).total_cmp(&Vec3::from(points[*b]).distance_squared(to))).unwrap_or(0)
}

/// 1, 2 or 5 times a power of ten, at most `v`.
fn round_figure(v: f32) -> f32 {
    let ten = 10_f32.powf(v.log10().floor());
    ten * match v / ten {
        m if m >= 5.0 => 5.0,
        m if m >= 2.0 => 2.0,
        _ => 1.0,
    }
}

/// A part held by the pointer and taken along its motion.
pub struct Pull {
    motion: String,
    turns: bool,
    /// The motion's axis where the motions that carry it have it now.
    axis: Vec3,
    /// Where the part was taken hold of; for a turn, the point of the axis level with that.
    centre: Vec3,
    /// From the axis to where a turning part was taken hold of.
    arm: Vec3,
    start: f64,
    /// How far the pointer has taken it since, before the ends of its travel hold it back.
    by: f64,
    range: [f64; 2],
}

fn line(a: Vec3, b: Vec3, color: [f32; 4], width: f32) -> Line {
    Line { a, b, color, width, on_top: true }
}

fn dot(overlay: &mut Overlay, p: Vec3, color: [f32; 4]) {
    overlay.dots.push((p, 6.0, [0.05, 0.05, 0.05, 1.0]));
    overlay.dots.push((p, 4.5, color));
}

impl Engine {
    /// The scene as the Simulate tab shows it: every piece by itself, where the motions are pulled to or the fall has taken it.
    pub(super) fn sim_drawn(&self) -> Vec<Drawn> {
        let s = store();
        let values = s.pose.get_untracked();
        let clock = s.clock.get_untracked();
        let falling = match &self.sim.show {
            Show::Fall(f) => Some(f),
            _ => None,
        };
        s.peek(|st| {
            let doc = &st.doc;
            let mut out = Vec::new();
            for n in pieces(doc) {
                let Some((mesh, own)) = self.shown.get(&n.id) else { continue };
                let motion = doc.motion_of(&n.id);
                let front = falling.and_then(|f| f.pose(&n.id, clock)).or_else(|| motion.map(|m| doc.carry(&m.id, &values).as_mat4()));
                let color = rgb(&n.color);
                out.push(Drawn {
                    id: n.id.clone(),
                    mesh: mesh.clone(),
                    matrix: front.map_or(*own, |front| front * *own),
                    color: if self.sim.clash.contains(&n.id) { Vec3::from(color).lerp(CLASH.into(), 0.8).to_array() } else { color },
                    look: if n.hole { Look::Hole } else { Look::Solid },
                    live: !doc.nodes.iter().any(|lock| lock.locked && doc.is_within(&n.id, &lock.id)),
                    lit: self.sim.hot.as_ref().is_some_and(|hot| motion.is_some_and(|m| doc.is_carried(&m.id, hot))),
                });
            }
            out
        })
        .unwrap_or_default()
    }

    /// Whether the loaded shape is drawn in this object's place.
    pub(super) fn sim_replaced(&self, id: &str) -> bool {
        matches!(&self.sim.show, Show::Load(l) if l.ids.iter().any(|i| i == id))
    }

    /// The key of the loaded shape's mesh on the GPU.
    pub(super) fn sim_field(&self) -> Option<&str> {
        match &self.sim.show {
            Show::Load(l) => l.drawn.as_ref().map(|(.., key)| key.as_str()),
            _ => None,
        }
    }

    /// Puts the loaded shape on the GPU as far bent as it is at `now`; in a place it is lit like everything there, without lines.
    pub(super) fn sim_upload(&mut self, renderer: &mut Renderer, now: f64, placed: bool) {
        let Show::Load(l) = &mut self.sim.show else { return };
        // The colours come up with the bending, as the weight comes on.
        let on = l.share() * ease(((now - l.start) / BEND).clamp(0.0, 1.0) as f32);
        let by = on * if l.larger { l.auto() } else { 1.0 };
        let tone = on * l.most / l.map.top(&l.tested) as f32;
        if l.drawn.as_ref().is_none_or(|(was, stood, _)| *was != by || *stood != placed) {
            for ((p, rest), moved) in l.mesh.positions.iter_mut().zip(&l.rest).zip(&l.moved) {
                *p = (Vec3::from(*rest) + Vec3::from(*moved) * by).to_array();
            }
            l.pickable = None;
            l.serial += 1;
            let key = format!("{FIELD}{}", l.serial);
            renderer.retain(|key| !key.starts_with(FIELD));
            if l.map == Map::Plain || placed {
                l.mesh.colors = if l.map == Map::Plain { l.own() } else { l.values.iter().map(|v| ramp(v * tone)).collect() };
                renderer.upload(&key, &l.mesh);
            } else {
                renderer.upload_field(&key, &mut l.mesh, &l.values);
            }
            l.drawn = Some((by, placed, key));
        }
        if let Some((_, false, key)) = &l.drawn
            && l.map != Map::Plain
        {
            renderer.tone_field(key, tone);
        }
    }

    /// Moves a playback or a bending on; `true` while one runs.
    pub(super) fn sim_tick(&mut self, now: f64) -> bool {
        match &mut self.sim.show {
            Show::Fall(f) => {
                let s = store();
                if !s.playing.get_untracked() {
                    f.last = None;
                    return false;
                }
                let passed = f.last.map_or(0.0, |last| ((now - last) / 1000.0).clamp(0.0, 0.1));
                f.last = Some(now);
                let clock = (s.clock.get_untracked() + passed).min(f.seconds());
                s.clock.set(clock);
                if clock >= f.seconds() {
                    s.playing.set(false);
                }
                true
            }
            Show::Load(l) => now - l.start < BEND,
            _ => false,
        }
    }

    /// The object under the pointer as this tab shows it, the point of it as modelled, and what the map of a loaded shape says there.
    pub(super) fn sim_pick(&mut self, at: Vec2) -> Option<(String, Vec3, Option<f32>)> {
        let (ray, clip) = (self.camera.ray(at, self.vp), self.clip());
        let (loaded, ids) = match &mut self.sim.show {
            Show::Load(l) => (l.touch(&ray, clip), l.ids.clone()),
            _ => (None, Vec::new()),
        };
        let other = self.pick_of(at, |id| !ids.iter().any(|i| i == id)).map(|(d, hit)| (hit.distance, d.id, hit.point, None));
        loaded.into_iter().chain(other).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id, point, value)| (id, point, value))
    }

    /// The pointer is over the scene with nothing held: shows what it could take hold of.
    pub(super) fn sim_hover(&mut self, at: Vec2) {
        let s = store();
        let placing = s.placing.get_untracked();
        let hit = self.sim_pick(at);
        if let Show::Load(l) = &self.sim.show {
            let value = hit.as_ref().and_then(|(.., value)| *value).filter(|_| !placing);
            let (label, unit) = match l.map {
                Map::Stress => ("Stress", "MPa"),
                Map::Strength => ("Strength used", "%"),
                _ => ("Bends", "mm"),
            };
            s.hud.set(value.map(|value| Hud { x: at.x, y: at.y, fields: vec![HudField { label, value: three_figures(value), unit, typed: None }], active: usize::MAX, typing: true }));
        }
        let id = hit.map(|(id, ..)| id);
        let hot = id.as_ref().filter(|_| !placing).and_then(|id| s.peek(|st| st.doc.motion_of(id).map(|m| m.id.clone())).flatten());
        self.cursor(if placing {
            "crosshair"
        } else if hot.is_some() {
            "grab"
        } else {
            ""
        });
        if hot != self.sim.hot {
            self.sim.hot = hot;
            self.invalidate();
        }
        if s.hover.get_untracked() != id {
            s.hover.set(id);
        }
    }

    pub(super) fn sim_unhover(&mut self) {
        if matches!(self.sim.show, Show::Load(_)) {
            store().hud.set(None);
        }
        if self.sim.hot.take().is_some() {
            self.invalidate();
        }
    }

    /// The click that says where a test's weight goes: on the surface under it.
    pub(super) fn sim_place(&mut self, at: Vec2) {
        let s = store();
        if let Some((_, point, _)) = self.sim_pick(at) {
            s.placed.set(Some(point.to_array().map(|c| (c as f64 * 100.0).round() / 100.0)));
            s.placing.set(false);
        }
    }

    /// Takes hold of the part under the pointer, if a motion moves it.
    pub(super) fn pull_begin(&mut self, id: &str, from: Vec2) {
        let s = store();
        let Some((_, hit)) = self.pick(from) else { return };
        let values = s.pose.get_untracked();
        let found = s
            .peek(|st| {
                let m = st.doc.motion_of(id)?;
                let range = s.env.with_untracked(|env| m.range(env)).ok()?;
                // Its axis as modelled, taken along by what carries it.
                let carried = m.on.as_deref().map_or(DMat4::IDENTITY, |on| st.doc.carry(on, &values)).as_mat4();
                Some((m.id.clone(), m.kind == MotionKind::Turn, carried.transform_vector3(m.direction().as_vec3()).normalize_or_zero(), carried.transform_point3(v3(m.at)), range))
            })
            .flatten();
        let Some((motion, turns, axis, at, range)) = found else { return };
        let centre = if turns { at + axis * (hit.point - at).dot(axis) } else { hit.point };
        let arm = hit.point - centre;
        // Held on its axis, a turning part gives the pointer nothing to turn it by.
        if turns && arm.length() < 1.0 {
            return;
        }
        let start = values.get(&motion).copied().unwrap_or(0.0);
        self.drag = Drag::Pull(Pull { motion, turns, axis, centre, arm, start, by: 0.0, range });
    }

    /// Takes the held part to where the pointer is now: along its axis for a slide, about it for a turn.
    pub(super) fn pull(&mut self, p: &mut Pull, at: Vec2, free: bool) {
        let s = store();
        let ray = self.camera.ray(at, self.vp);
        // How far along the line through `point` the pointer is; nowhere when it looks straight down the line.
        let along = |point: Vec3, dir: Vec3| {
            let (lean, to) = (dir.dot(ray.dir), point - ray.origin);
            (1.0 - lean * lean > 1e-4).then(|| (lean * ray.dir.dot(to) - dir.dot(to)) / (1.0 - lean * lean))
        };
        if p.turns {
            let now = Quat::from_axis_angle(p.axis, (p.by as f32).to_radians()) * p.arm;
            let more = if ray.dir.dot(p.axis).abs() > 0.25 {
                ray.plane(p.centre, p.axis).map(|to| p.axis.dot(now.cross(to - p.centre)).atan2(now.dot(to - p.centre)))
            } else {
                // Seen from the side the turn's plane is a line: the pointer goes along the part's path instead.
                along(p.centre + now, p.axis.cross(now).normalize_or_zero()).map(|mm| mm / now.length())
            };
            p.by += more.unwrap_or(0.0).to_degrees() as f64;
        } else if let Some(mm) = along(p.centre, p.axis) {
            p.by = mm as f64;
        }
        let step = match s.snap.get_untracked() {
            snap if free || snap == 0.0 => 0.01,
            _ if p.turns => 1.0,
            snap => snap,
        };
        let value = (((p.start + p.by) / step).round() * step).clamp(p.range[0], p.range[1]);
        s.pull(&p.motion, value);
        let (label, unit) = if p.turns { ("Turn", "°") } else { ("Slide", "mm") };
        // No field takes keys: the readout only tells.
        s.hud.set(Some(Hud { x: at.x, y: at.y, fields: vec![HudField { label, value, unit, typed: None }], active: usize::MAX, typing: true }));
        self.cursor("grabbing");
    }

    /// Tints what overlaps where the motions are now.
    pub fn sim_clash(&mut self, ids: HashSet<String>) {
        if self.sim.clash != ids {
            self.sim.clash = ids;
            self.invalidate();
        }
    }

    /// Draws the axis and travel of a motion while it is edited.
    pub fn sim_edit(&mut self, motion: Option<String>) {
        self.sim.editing = motion;
        self.invalidate();
    }

    fn sim_show(&mut self, show: Show) {
        self.sim_unhover();
        self.sim.show = show;
        self.sim.tested = None;
        if let Some(r) = &mut self.renderer {
            r.retain(|key| !key.starts_with(FIELD));
        }
        self.invalidate();
    }

    /// The tested objects give way to the shape the load bent, in the colours of `map`. Answers how many times larger than true the bending reads well.
    pub fn sim_load(&mut self, field: LoadField, result: &LoadResult, request: &LoadRequest, map: Map) -> f32 {
        let LoadField { mut mesh, moved, used, stress } = field;
        // Feature edges are points of their own, which nothing says how to move.
        mesh.edges.clear();
        mesh.edge_ids.clear();
        let [lo, hi] = mesh.bounds().unwrap_or_default().map(Vec3::from);
        let most = moved.iter().map(|m| Vec3::from(*m).length()).fold(0.0, f32::max);
        // Next to no bending is the solver's rounding.
        let room = if most > 1e-6 { (hi - lo).length() * 0.06 / most } else { 1.0 };
        let toward = v3(request.toward).normalize_or_zero();
        let nearest = |to: Vec3| nearest(&mesh.positions, to);
        // A load that is spread is marked in the middle of the side it presses on.
        let load = nearest(request.at.map_or_else(|| (lo + hi) / 2.0 - toward * ((hi - lo) / 2.0).dot(toward.abs()), v3));
        let weakest = nearest(v3(result.weakest_at));
        let mut loaded = Loaded {
            ids: result.parts.iter().map(|p| p.id.clone()).collect(),
            rest: mesh.positions.clone(),
            mesh,
            moved,
            used,
            stress,
            map,
            values: Vec::new(),
            most: 0.0,
            tested: result.clone(),
            now: result.clone(),
            load,
            weakest,
            marked: true,
            toward,
            larger: true,
            room,
            start: super::now(),
            drawn: None,
            serial: 0,
            pickable: None,
        };
        loaded.chart();
        let auto = loaded.auto();
        // A readout by the pointer now tells what is there, not what a drag did: keys no longer correct it.
        self.last = None;
        self.sim_show(Show::Load(Box::new(loaded)));
        auto
    }

    /// The object `id` gives way to a shape that is looked for in its place, in the colours of its stress under `kg`, neither bent nor marked. Shapes that follow each other keep one scale.
    pub fn sim_shape(&mut self, id: &str, field: LoadField, kg: f64) {
        let LoadField { mut mesh, moved, used, stress } = field;
        mesh.edges.clear();
        mesh.edge_ids.clear();
        let before = match &self.sim.show {
            Show::Load(l) if !l.marked => l.tested.stress,
            _ => 0.0,
        };
        let tested = LoadResult { kg, stress: before.max(stress.iter().copied().fold(0.0, f32::max) as f64), ..LoadResult::default() };
        let mut loaded = Loaded {
            ids: vec![id.to_owned()],
            rest: mesh.positions.clone(),
            moved: vec![[0.0; 3]; moved.len()],
            mesh,
            used,
            stress,
            map: Map::Stress,
            values: Vec::new(),
            most: 0.0,
            now: tested.clone(),
            tested,
            load: 0,
            weakest: 0,
            marked: false,
            toward: Vec3::ZERO,
            larger: false,
            room: 1.0,
            start: 0.0,
            drawn: None,
            serial: self.sim.shapes,
            pickable: None,
        };
        self.sim.shapes += 1;
        loaded.chart();
        // The load test it began from comes back if the search ends with nothing to keep.
        if let Show::Load(tested) = std::mem::replace(&mut self.sim.show, Show::Load(Box::new(loaded)))
            && tested.marked
        {
            self.sim.tested = Some(tested);
        }
        self.invalidate();
    }

    /// The search for a lighter shape is over with nothing to keep: the load test it began from is in the view again.
    pub fn sim_unshape(&mut self) {
        if let Some(mut tested) = self.sim.tested.take() {
            tested.drawn = None;
            self.sim_show(Show::Load(tested));
        } else if matches!(&self.sim.show, Show::Load(shape) if !shape.marked) {
            // A search of the agent's began from no test of the user's: the part itself is in view again.
            self.sim_clear();
        }
    }

    /// Colours the loaded shape by something else.
    pub fn sim_map(&mut self, map: Map) {
        if let Show::Load(l) = &mut self.sim.show {
            l.map = map;
            l.chart();
            self.invalidate();
        }
    }

    /// Shows the loaded shape under another weight than the tested one. Answers how many times larger than true its bending reads well.
    pub fn sim_weigh(&mut self, now: &LoadResult) -> f32 {
        // While a lighter shape is looked for, the weight is the test's that waits behind it.
        let l = match (&mut self.sim.tested, &mut self.sim.show) {
            (Some(l), _) | (None, Show::Load(l)) => l,
            _ => return 1.0,
        };
        l.now = now.clone();
        let auto = l.auto();
        self.invalidate();
        auto
    }

    /// Puts the weight on again, with the bending shown `larger` than true or as it is.
    pub fn sim_bend(&mut self, larger: bool) {
        if let Show::Load(l) = &mut self.sim.show {
            l.larger = larger;
            l.start = super::now();
            self.invalidate();
        }
    }

    pub fn sim_tip(&mut self, result: TipResult) {
        self.sim_show(Show::Tip(result));
    }

    /// Plays a fall: `ids` are the objects of the recording's bodies, in its order. The store's clock says where it is.
    pub fn sim_fall(&mut self, frames: Frames, ids: Vec<String>) {
        self.sim_show(Show::Fall(Falling { ids, frames, last: None }));
    }

    /// Takes what a test found out of the view.
    pub fn sim_clear(&mut self) {
        self.sim_show(Show::Nothing);
    }

    /// The Simulate tab was left: nothing of it stays.
    pub fn sim_leave(&mut self) {
        self.sim = Sim::default();
        self.sim_clear();
    }

    /// An arrow whose head is turned to the viewer.
    fn arrow(&self, overlay: &mut Overlay, a: Vec3, b: Vec3, color: [f32; 4]) {
        let dir = (b - a).normalize_or_zero();
        let side = dir.cross(self.camera.eye() - b).normalize_or_zero();
        let head = (self.camera.mm_per_px(b, self.vp) * 11.0).min((b - a).length() * 0.5);
        overlay.lines.push(line(a, b, color, 2.5));
        for side in [side, -side] {
            overlay.lines.push(line(b, b - dir * head + side * head * 0.5, color, 2.5));
        }
    }

    pub(super) fn sim_draw(&self, overlay: &mut Overlay) {
        let s = store();
        if let Some(p) = s.placed.get_untracked() {
            dot(overlay, v3(p), ACCENT);
        }
        self.motion_draw(overlay);
        match &self.sim.show {
            Show::Load(l) if l.marked => {
                let (at, weakest) = (Vec3::from(l.mesh.positions[l.load]), Vec3::from(l.mesh.positions[l.weakest]));
                let reach = self.camera.mm_per_px(at, self.vp) * 56.0;
                // Onto the surface when it presses, away from it when it pulls.
                if Vec3::from(l.mesh.normals[l.load]).dot(l.toward) < 0.0 {
                    self.arrow(overlay, at - l.toward * reach, at, ACCENT);
                } else {
                    self.arrow(overlay, at, at + l.toward * reach, ACCENT);
                }
                dot(overlay, weakest, WARN);
            }
            Show::Tip(t) => {
                let ground = |x: f64, y: f64| Vec3::new(x as f32, y as f32, t.base_z as f32);
                for (i, a) in t.base.iter().enumerate() {
                    let b = t.base[(i + 1) % t.base.len()];
                    overlay.lines.push(line(ground(a[0], a[1]), ground(b[0], b[1]), WHITE, 2.0));
                }
                let centre = v3(t.centre);
                let foot = ground(t.centre[0], t.centre[1]);
                let toward = Vec3::new(t.toward[0] as f32, t.toward[1] as f32, 0.0);
                overlay.lines.push(line(centre, foot, ACCENT_HI, 1.5));
                // From under the centre of gravity to the edge it tips over.
                overlay.lines.push(line(foot, foot + toward * t.margin as f32, WARN, 2.5));
                // The push at the top that tips it.
                let top = foot + Vec3::Z * t.height as f32;
                self.arrow(overlay, top, top + toward * self.camera.mm_per_px(top, self.vp) * 56.0, WARN);
                dot(overlay, foot, ACCENT_HI);
                dot(overlay, centre, ACCENT);
            }
            _ => {}
        }
    }

    /// The axis and the travel of the motion being edited.
    fn motion_draw(&self, overlay: &mut Overlay) {
        let s = store();
        let Some(id) = &self.sim.editing else { return };
        let values = s.pose.get_untracked();
        let found = s
            .peek(|st| {
                let m = st.doc.motion(id)?;
                let range = s.env.with_untracked(|env| m.range(env)).ok()?;
                Some((m.clone(), range.map(|v| v as f32), m.on.as_deref().map_or(DMat4::IDENTITY, |on| st.doc.carry(on, &values)).as_mat4()))
            })
            .flatten();
        let Some((m, [from, to], carried)) = found else { return };
        let axis = carried.transform_vector3(m.direction().as_vec3()).normalize_or_zero();
        let now = values.get(id).copied().unwrap_or(0.0) as f32;
        // The middle of what moves, as modelled, and how large it is.
        let body = self.bounds(&m.ids).map(|[lo, hi]| (carried.transform_point3((lo + hi) / 2.0), (hi - lo).length()));
        match (m.kind, body) {
            (MotionKind::Slide, Some((mid, _))) => {
                self.arrow(overlay, mid + axis * from, mid + axis * to, ACCENT);
                dot(overlay, mid, WHITE);
                dot(overlay, mid + axis * now, ACCENT_HI);
            }
            (MotionKind::Slide, None) => {}
            (MotionKind::Turn, body) => {
                let at = carried.transform_point3(v3(m.at));
                let (mid, size) = body.unwrap_or((at, 40.0));
                let centre = at + axis * (mid - at).dot(axis);
                let arm = Some(mid - centre).filter(|arm| arm.length() > 5.0).unwrap_or_else(|| axis.any_orthonormal_vector() * 20.0);
                let half = (size / 2.0).max(20.0);
                self.arrow(overlay, centre - axis * half, centre + axis * half, ACCENT);
                // The path of the middle from one end of the travel to the other.
                let point = |degrees: f32| centre + Quat::from_axis_angle(axis, degrees.to_radians()) * arm;
                let steps = ((to - from) / 6.0).ceil().clamp(1.0, 120.0);
                for i in 0..steps as usize {
                    let ends = [i, i + 1].map(|k| point(from + (to - from) * k as f32 / steps));
                    overlay.lines.push(line(ends[0], ends[1], ACCENT_HI, 1.5));
                }
                overlay.lines.push(line(centre, point(0.0), WHITE, 1.0));
                dot(overlay, at, ACCENT);
                dot(overlay, point(now), ACCENT_HI);
            }
        }
    }
}
