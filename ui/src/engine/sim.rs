//! What the Simulate tab puts in the 3D view: parts where their motions are pulled to, taking hold of them with the pointer,
//! and what the tests found. Nothing here reaches the document.

use std::{collections::HashSet, f64::consts::TAU};

use glam::{DMat3, DMat4, DVec3, Mat4, Quat, Vec2, Vec3};
use leptos::prelude::{GetUntracked, Set, WithUntracked};
use yard_model::{Doc, Frames, LoadField, LoadRequest, LoadResult, MeshData, MotionKind, Node, Print, ShakeRequest, ShakeResult, TipResult};
use yard_render::{Line, Look, Overlay, Pickable, Ray, Renderer, ramp};

use super::{ACCENT, ACCENT_HI, Drag, Drawn, Engine, WHITE, ease, rgb};
use crate::store::{Hud, HudField, Side, Swung, store};

const CLASH: [f32; 3] = [0.95, 0.33, 0.35];
const WARN: [f32; 4] = [0.95, 0.71, 0.24, 1.0];
/// What sets a mark off from the colours under it.
const DARK: [f32; 4] = [0.05, 0.05, 0.05, 1.0];
/// Keys of the loaded shape's meshes on the GPU.
pub const FIELD: &str = "load:";
/// Milliseconds the bending takes from unloaded to loaded.
const BEND: f64 = 700.0;
/// Swings a second that a swinging shape is shown to make at most: slow enough to follow.
const PACE: f64 = 1.5;
/// Milliseconds a pushed shape is held before it is let go.
const HELD: f64 = 600.0;
/// The share of its swing below which one that dies down is over.
const LEFT: f64 = 0.05;
/// Swings that a steady one makes where less motion was asked for.
const FEW: f64 = 4.0;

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
    Shake(Box<Shaking>),
    Tip(TipResult),
    Fall(Falling),
}

impl Show {
    /// The shape that stands in the tested objects' place.
    fn shape(&self) -> Option<&Shape> {
        match self {
            Show::Load(l) => Some(&l.shape),
            Show::Shake(k) => Some(&k.ways[k.way].shape),
            _ => None,
        }
    }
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

/// The surface of what was tested, in its objects' place: each point as far from where it is modelled as the test found, in the colours of a number it has there.
struct Shape {
    /// The objects it stands in for.
    ids: Vec<String>,
    mesh: MeshData,
    /// Its points as modelled, and how far the test moves each.
    rest: Vec<[f32; 3]>,
    moved: Vec<[f32; 3]>,
    /// What the colours show at each point, as a share of the most there is, and that most. None: the parts' own colours.
    values: Vec<f32>,
    most: f32,
    /// The mesh on the GPU: how many times what the test found it is moved, whether it stands in a place, and its key.
    drawn: Option<(f32, bool, String)>,
    serial: u32,
    /// The shape as it is drawn, for the pointer.
    pickable: Option<Pickable>,
}

impl Shape {
    fn new(ids: Vec<String>, mut mesh: MeshData, moved: Vec<[f32; 3]>, serial: u32) -> Shape {
        // Feature edges are points of their own, which nothing says how to move.
        mesh.edges.clear();
        mesh.edge_ids.clear();
        Shape { ids, rest: mesh.positions.clone(), mesh, moved, values: Vec::new(), most: 0.0, drawn: None, serial, pickable: None }
    }

    /// How many times what the test found the shape may be moved to read well: its furthest point goes a little of its size then.
    fn room(&self) -> f32 {
        let (lo, hi) = self.rest.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p))));
        let most = self.moved.iter().map(|m| Vec3::from(*m).length()).fold(0.0, f32::max);
        // Next to no movement is the solver's rounding.
        if most > 1e-6 { (hi - lo).length() * 0.06 / most } else { 1.0 }
    }

    /// Takes the numbers its colours show; none: the parts' own colours.
    fn chart(&mut self, raw: Vec<f32>) {
        let most = raw.iter().copied().fold(1e-9, f32::max);
        self.values = raw.into_iter().map(|v| v / most).collect();
        self.most = most;
        self.drawn = None;
    }

    /// Puts it on the GPU moved `by` times what the test found, its colours `tone` of the scale; `plain`: in the parts' own. In a place it is lit like everything there, without lines.
    fn put(&mut self, renderer: &mut Renderer, by: f32, tone: f32, plain: bool, placed: bool) {
        if self.drawn.as_ref().is_none_or(|(was, stood, _)| *was != by || *stood != placed) {
            for ((p, rest), moved) in self.mesh.positions.iter_mut().zip(&self.rest).zip(&self.moved) {
                *p = (Vec3::from(*rest) + Vec3::from(*moved) * by).to_array();
            }
            self.pickable = None;
            self.serial += 1;
            let key = format!("{FIELD}{}", self.serial);
            renderer.retain(|key| !key.starts_with(FIELD));
            if plain || placed {
                self.mesh.colors = if plain { self.own() } else { self.values.iter().map(|v| ramp(v * tone)).collect() };
                renderer.upload(&key, &self.mesh);
            } else {
                renderer.upload_field(&key, &mut self.mesh, &self.values);
            }
            self.drawn = Some((by, placed, key));
        }
        if let Some((_, false, key)) = &self.drawn
            && !plain
        {
            renderer.tone_field(key, tone);
        }
    }

    /// Where a ray meets the shape as it is drawn: how far along, the object, that point as modelled, and `by` times the number its colours show there.
    fn touch(&mut self, ray: &Ray, clip: Option<(Vec3, f32)>, by: f32) -> Option<(f32, String, Vec3, Option<f32>)> {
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
        let value = (!self.values.is_empty()).then(|| corners.iter().zip(shares).map(|(v, s)| self.values[*v] * s).sum::<f32>() * self.most * by);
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

/// The shape a load test bent, in the colours of a map: what the map shows is at the tested weight, in the map's unit.
struct Loaded {
    shape: Shape,
    used: Vec<f32>,
    stress: Vec<f32>,
    map: Map,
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
            Map::Bending => self.shape.moved.iter().map(|m| Vec3::from(*m).length()).collect(),
            Map::Plain => Vec::new(),
        };
        self.shape.chart(raw);
    }
}

/// One way a shaken thing swings by itself.
struct Way {
    /// Its shape, the furthest point 1 mm from where it is modelled, in the colours of how far each point goes.
    shape: Shape,
    /// Times a second it swings, and is shown to; and the swings it makes until a tenth is left, at the soonest.
    hz: f64,
    pace: f64,
    tenth: f64,
}

/// The shape a shake test found, swinging.
struct Shaking {
    /// The ways it swings, in the order of `ShakeResult::swings`, and the one watched.
    ways: Vec<Way>,
    way: usize,
    /// The way the push starts most: it is shown pushed and let go, as far as the push takes it. The others swing steadily, as far as reads well: how far they go depends on what shakes them.
    main: usize,
    /// mm that the furthest point of the main way goes at the tested push, counted to the side the push takes it.
    far: f32,
    /// Newtons of the tested push, and of the one shown: how far it swings grows with it.
    tested: f64,
    push: f64,
    /// Whether the swing is shown larger than true, and how far its furthest point may go to read well.
    larger: bool,
    room: f32,
    /// When it was let go.
    start: f64,
    /// Less motion was asked for: nothing moves before it is played, and no swinging goes on and on.
    calm: bool,
    /// The middle of what was pushed, how far the main way's shape takes that along, and the way of the push.
    centre: Vec3,
    goes: Vec3,
    toward: Vec3,
    /// Where it stands when its middle is elsewhere, and how far the shape takes that along.
    foot: Option<(Vec3, Vec3)>,
}

impl Shaking {
    fn pushed(&self) -> bool {
        self.way == self.main
    }

    /// mm that the furthest point of the main way goes at the push shown.
    fn far(&self) -> f32 {
        self.far * (self.push / self.tested) as f32
    }

    /// How many times larger than true the push's swing reads well.
    fn auto(&self) -> f32 {
        round_figure((self.room / self.far().abs()).clamp(1.0, 1e6))
    }

    /// How many times its shape the way watched is moved where it is furthest.
    fn reach(&self) -> f32 {
        if self.pushed() { self.far() * if self.larger { self.auto() } else { 1.0 } } else { self.room }
    }

    /// Where its colours are on the scale, and what the furthest point has of what they show: mm at the push shown, or percent of itself.
    fn scale(&self) -> (f32, f32) {
        if !self.pushed() {
            return (1.0, 100.0);
        }
        let far = self.far().abs();
        (far / round_up(far as f64) as f32, far)
    }

    /// Where in its swing it is at `now`, 1 being where the push took it, and whether it still moves.
    fn swing(&self, now: f64) -> (f32, bool) {
        let way = &self.ways[self.way];
        let t = (now - self.start) / 1000.0;
        // Held for a moment before it is let go.
        if t < 0.0 {
            return (1.0, true);
        }
        let turn = (TAU * way.pace * t).cos();
        if !self.pushed() {
            // Shaken at its own pace it goes on swinging; only a few times where less motion was asked for.
            return if self.calm && t * way.pace >= FEW { (1.0, false) } else { (turn as f32, true) };
        }
        // Let go, it dies down; then it is pushed again and held.
        let left = 10_f64.powf(-t * way.pace / way.tenth);
        if left > LEFT {
            return ((turn * left) as f32, true);
        }
        let again = (t + LEFT.log10() * way.tenth / way.pace) * 1000.0 / BEND;
        (ease(again.clamp(0.0, 1.0) as f32), again < 1.0)
    }

    fn seen(&self) -> Swung {
        let way = &self.ways[self.way];
        let slower = way.hz / way.pace;
        if !self.pushed() {
            return Swung { push: self.push, top: 100.0, larger: 0.0, slower };
        }
        Swung { push: self.push, top: round_up(self.far().abs() as f64), larger: if self.larger { self.auto() as f64 } else { 1.0 }, slower }
    }
}

/// How far a thing goes that stands on a shape, as the shape moves: it rests on every point within `wide / 2` of `at`, its middle is at `centre`, and it turns about their middle as they do.
/// As the server takes what is carried.
fn carried(rest: &[[f32; 3]], moved: &[[f32; 3]], at: DVec3, wide: f64, centre: DVec3) -> DVec3 {
    let point = |i: usize| Vec3::from(rest[i]).as_dvec3();
    let goes = |i: usize| Vec3::from(moved[i]).as_dvec3();
    let under: Vec<usize> = (0..rest.len()).filter(|i| point(*i).distance(at) <= wide / 2.0).collect();
    // Narrower than the surface is cut: the nearest point of it.
    if under.len() < 3 {
        return if rest.is_empty() { DVec3::ZERO } else { goes(nearest(rest, at.as_vec3())) };
    }
    let share = 1.0 / under.len() as f64;
    let middle = under.iter().map(|i| point(*i)).sum::<DVec3>() * share;
    let mean = under.iter().map(|i| goes(*i)).sum::<DVec3>() * share;
    // The turn that fits them best.
    let (mut spread, mut turned) = (DMat3::ZERO, DVec3::ZERO);
    for i in &under {
        let from = point(*i) - middle;
        spread += DMat3::from_diagonal(DVec3::splat(from.length_squared())) - DMat3::from_cols(from * from.x, from * from.y, from * from.z);
        turned += from.cross(goes(*i) - mean);
    }
    let size = spread.x_axis.x + spread.y_axis.y + spread.z_axis.z;
    // Points in one line say nothing of a turn about it.
    let turn = if spread.determinant() > 1e-9 * size.powi(3) { spread.inverse() * turned } else { DVec3::ZERO };
    mean + turn.cross(centre - middle)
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
    overlay.dots.push((p, 6.0, DARK));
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

    /// Whether a tested shape is drawn in this object's place.
    pub(super) fn sim_replaced(&self, id: &str) -> bool {
        self.sim.show.shape().is_some_and(|shape| shape.ids.iter().any(|i| i == id))
    }

    /// The key of the tested shape's mesh on the GPU.
    pub(super) fn sim_field(&self) -> Option<&str> {
        self.sim.show.shape()?.drawn.as_ref().map(|(.., key)| key.as_str())
    }

    /// Puts the tested shape on the GPU as far bent or swung as it is at `now`.
    pub(super) fn sim_upload(&mut self, renderer: &mut Renderer, now: f64, placed: bool) {
        match &mut self.sim.show {
            Show::Load(l) => {
                // The colours come up with the bending, as the weight comes on.
                let on = l.share() * ease(((now - l.start) / BEND).clamp(0.0, 1.0) as f32);
                let by = on * if l.larger { l.auto() } else { 1.0 };
                let tone = on * l.shape.most / l.map.top(&l.tested) as f32;
                l.shape.put(renderer, by, tone, l.map == Map::Plain, placed);
            }
            Show::Shake(k) => {
                // Still, it is where the push took it. The colours say how far each place gets: they stay.
                let swing = if store().playing.get_untracked() { k.swing(now).0 } else { 1.0 };
                let (by, tone) = (swing * k.reach(), k.scale().0);
                k.ways[k.way].shape.put(renderer, by, tone, false, placed);
            }
            _ => {}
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
            Show::Shake(k) => {
                let s = store();
                // Nothing moves that is held still or not looked at: no frames are drawn for it then.
                if !s.playing.get_untracked() || !simulating() {
                    return false;
                }
                let moves = k.swing(now).1;
                if !moves {
                    s.playing.set(false);
                }
                moves
            }
            _ => false,
        }
    }

    /// The object under the pointer as this tab shows it, the point of it as modelled, and what the map of a loaded shape says there.
    pub(super) fn sim_pick(&mut self, at: Vec2) -> Option<(String, Vec3, Option<f32>)> {
        let (ray, clip) = (self.camera.ray(at, self.vp), self.clip());
        // What the colours show is told for the weight or the push shown.
        let (tested, ids) = match &mut self.sim.show {
            Show::Load(l) => (l.shape.touch(&ray, clip, l.share()), l.shape.ids.clone()),
            Show::Shake(k) => {
                let most = k.scale().1;
                let shape = &mut k.ways[k.way].shape;
                (shape.touch(&ray, clip, most), shape.ids.clone())
            }
            _ => (None, Vec::new()),
        };
        let other = self.pick_of(at, |id| !ids.iter().any(|i| i == id)).map(|(d, hit)| (hit.distance, d.id, hit.point, None));
        tested.into_iter().chain(other).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id, point, value)| (id, point, value))
    }

    /// The pointer is over the scene with nothing held: shows what it could take hold of.
    pub(super) fn sim_hover(&mut self, at: Vec2) {
        let s = store();
        let placing = s.placing.get_untracked();
        let hit = self.sim_pick(at);
        let told = match &self.sim.show {
            Show::Load(l) => Some(match l.map {
                Map::Stress => ("Stress", "MPa"),
                Map::Strength => ("Strength used", "%"),
                _ => ("Bends", "mm"),
            }),
            Show::Shake(k) => Some(if k.pushed() { ("Swings", "mm") } else { ("Of the furthest", "%") }),
            _ => None,
        };
        if let Some((label, unit)) = told {
            let value = hit.as_ref().and_then(|(.., value)| *value).filter(|_| !placing);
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
        if self.sim.show.shape().is_some() {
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
        let LoadField { mesh, moved, used, stress } = field;
        let [lo, hi] = mesh.bounds().unwrap_or_default().map(Vec3::from);
        let toward = v3(request.toward).normalize_or_zero();
        let nearest = |to: Vec3| nearest(&mesh.positions, to);
        // A load that is spread is marked in the middle of the side it presses on.
        let load = nearest(request.at.map_or_else(|| (lo + hi) / 2.0 - toward * ((hi - lo) / 2.0).dot(toward.abs()), v3));
        let weakest = nearest(v3(result.weakest_at));
        let shape = Shape::new(result.parts.iter().map(|p| p.id.clone()).collect(), mesh, moved, 0);
        let mut loaded = Loaded { room: shape.room(), shape, used, stress, map, tested: result.clone(), now: result.clone(), load, weakest, marked: true, toward, larger: true, start: super::now() };
        loaded.chart();
        let auto = loaded.auto();
        // A readout by the pointer now tells what is there, not what a drag did: keys no longer correct it.
        self.last = None;
        self.sim_show(Show::Load(Box::new(loaded)));
        auto
    }

    /// The object `id` gives way to a shape that is looked for in its place, in the colours of its stress under `kg`, neither bent nor marked. Shapes that follow each other keep one scale.
    pub fn sim_shape(&mut self, id: &str, field: LoadField, kg: f64) {
        let LoadField { mesh, moved, used, stress } = field;
        let before = match &self.sim.show {
            Show::Load(l) if !l.marked => l.tested.stress,
            _ => 0.0,
        };
        let tested = LoadResult { kg, stress: before.max(stress.iter().copied().fold(0.0, f32::max) as f64), ..LoadResult::default() };
        let shape = Shape::new(vec![id.to_owned()], mesh, vec![[0.0; 3]; moved.len()], self.sim.shapes);
        let mut loaded = Loaded { shape, used, stress, map: Map::Stress, now: tested.clone(), tested, load: 0, weakest: 0, marked: false, toward: Vec3::ZERO, larger: false, room: 1.0, start: 0.0 };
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
            tested.shape.drawn = None;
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

    /// The tested objects give way to the shape that swings. `fields` are the shapes of the ways it swings, in the result's order; `main` is the way the push starts most,
    /// which is shown pushed and let go. Answers how it is shown.
    pub fn sim_shake(&mut self, fields: Vec<LoadField>, result: &ShakeResult, request: &ShakeRequest, main: usize) -> Swung {
        if main >= fields.len().min(result.swings.len()) {
            return Swung::default();
        }
        let (centre, toward) = (DVec3::from(result.at), DVec3::from(result.toward));
        // What it carries stands where the request says; with nothing on it, it was pushed right where the result says.
        let at = request.at.map_or(centre, DVec3::from);
        let ways: Vec<Way> = fields
            .into_iter()
            .zip(&result.swings)
            .map(|(field, swing)| {
                let mut shape = Shape::new(result.parts.clone(), field.mesh, field.moved, 0);
                shape.chart(field.used);
                Way { shape, hz: swing.hz, pace: swing.hz.min(PACE), tenth: (swing.still[0] * swing.hz).max(1.0) }
            })
            .collect();
        let shape = &ways[main].shape;
        // How far the shape takes the pushed point along the push says how far the push takes the shape: its share of what the push does there.
        let goes = carried(&shape.rest, &shape.moved, at, request.foot, centre);
        let along = goes.dot(toward);
        let far = result.swings[main].share * result.sway / along.abs().max(0.02) * if along < 0.0 { -1.0 } else { 1.0 };
        let foot = request.centre.filter(|_| at != centre).map(|_| (at.as_vec3(), Vec3::from(shape.moved[nearest(&shape.rest, at.as_vec3())])));
        let calm = super::place::calm();
        let shaking = Shaking {
            room: shape.room(),
            ways,
            way: main,
            main,
            far: far as f32,
            tested: result.push,
            push: result.push,
            larger: true,
            start: super::now() + HELD,
            calm,
            centre: centre.as_vec3(),
            goes: goes.as_vec3(),
            toward: toward.as_vec3(),
            foot,
        };
        let seen = shaking.seen();
        self.last = None;
        self.sim_show(Show::Shake(Box::new(shaking)));
        store().playing.set(!calm);
        seen
    }

    /// Watches another way it swings, from where it is furthest. Answers how it is shown.
    pub fn sim_way(&mut self, way: usize) -> Option<Swung> {
        let Show::Shake(k) = &mut self.sim.show else { return None };
        if way >= k.ways.len() {
            return None;
        }
        k.way = way;
        k.ways[way].shape.drawn = None;
        let (calm, seen) = (k.calm, k.seen());
        self.sim_unhover();
        self.sim_play(!calm);
        Some(seen)
    }

    /// Shows the swinging shape under another push than the tested one. Answers how it is shown.
    pub fn sim_push(&mut self, newtons: f64) -> Option<Swung> {
        let Show::Shake(k) = &mut self.sim.show else { return None };
        k.push = newtons;
        let seen = k.seen();
        self.invalidate();
        Some(seen)
    }

    /// Shows the swing `larger` than true or as it is, and lets it go again. Answers how it is shown.
    pub fn sim_larger(&mut self, larger: bool) -> Option<Swung> {
        let Show::Shake(k) = &mut self.sim.show else { return None };
        k.larger = larger;
        let (calm, seen) = (k.calm, k.seen());
        self.sim_play(!calm);
        Some(seen)
    }

    /// Lets the swinging shape go, or holds it where the push took it.
    pub fn sim_play(&mut self, on: bool) {
        if let Show::Shake(k) = &mut self.sim.show {
            k.start = super::now();
            store().playing.set(on);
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
        self.arrow_wide(overlay, a, b, color, 2.5);
    }

    fn arrow_wide(&self, overlay: &mut Overlay, a: Vec3, b: Vec3, color: [f32; 4], width: f32) {
        let dir = (b - a).normalize_or_zero();
        let side = dir.cross(self.camera.eye() - b).normalize_or_zero();
        let head = (self.camera.mm_per_px(b, self.vp) * 11.0).min((b - a).length() * 0.5);
        overlay.lines.push(line(a, b, color, width));
        for side in [side, -side] {
            overlay.lines.push(line(b, b - dir * head + side * head * 0.5, color, width));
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
                let (at, weakest) = (Vec3::from(l.shape.mesh.positions[l.load]), Vec3::from(l.shape.mesh.positions[l.weakest]));
                let reach = self.camera.mm_per_px(at, self.vp) * 56.0;
                // Onto the surface when it presses, away from it when it pulls.
                if Vec3::from(l.shape.mesh.normals[l.load]).dot(l.toward) < 0.0 {
                    self.arrow(overlay, at - l.toward * reach, at, ACCENT);
                } else {
                    self.arrow(overlay, at, at + l.toward * reach, ACCENT);
                }
                dot(overlay, weakest, WARN);
            }
            // The push, where it took the thing to: from there it was let go.
            Show::Shake(k) if k.pushed() => {
                let by = k.reach();
                let at = k.centre + k.goes * by;
                // What it carries has its middle away from where it stands: the lever the push has.
                if let Some((foot, goes)) = k.foot {
                    overlay.lines.push(line(foot + goes * by, at, WHITE, 1.5));
                }
                // It is pushed where the shape has the colours of the arrow: a dark edge sets it off.
                let from = at - k.toward * self.camera.mm_per_px(at, self.vp) * 56.0;
                self.arrow_wide(overlay, from, at, DARK, 5.5);
                self.arrow(overlay, from, at, ACCENT);
                dot(overlay, at, ACCENT);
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
