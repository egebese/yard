//! The sets of the places, made in code at true size: a handful of meshes each, put down as often as needed.
//! Everything is millimetres in the set's own coordinates (see `place::Layout`) and leaves here in the world's.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec2, Vec3};

use crate::place::{self, BAY, DESK_FLOOR, Layout, Place, RACK_DEPTH, Staged};

/// A corner of a triangle, laid out like the renderer's own so designs and sets share a pipeline.
/// `tint` multiplies the colour; its alpha darkens what is tucked away.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct V {
    pub p: [f32; 3],
    pub n: [f32; 3],
    pub tint: [u8; 4],
}

/// One placing of a mesh: three rows of its matrix, colour with the material in alpha, and the material's numbers.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Inst {
    pub rows: [[f32; 4]; 3],
    pub color: [f32; 4],
    pub params: [f32; 4],
}

impl Inst {
    pub fn new(at: Mat4, m: Mat, seed: f32) -> Inst {
        Inst { rows: [at.row(0).to_array(), at.row(1).to_array(), at.row(2).to_array()], color: [m.rgb[0], m.rgb[1], m.rgb[2], m.kind as f32], params: [m.rough, seed, m.tile, m.extra] }
    }
}

/// What a surface is made of; the kinds are those of `stage.wgsl`.
#[derive(Clone, Copy)]
pub(crate) struct Mat {
    pub rgb: [f32; 3],
    pub kind: u8,
    pub rough: f32,
    /// Millimetres one tile of the noise covers.
    pub tile: f32,
    pub extra: f32,
}

pub(crate) const PLAIN: u8 = 0;
const CONCRETE: u8 = 1;
const WOOD: u8 = 2;
const CARD: u8 = 3;
const WALL: u8 = 4;
const SHEET: u8 = 5;
const FIGURE: u8 = 6;
const METAL: u8 = 7;
const GLOW: u8 = 8;
const PLANKS: u8 = 9;
const MATTE: u8 = 10;
const SHADE: u8 = 20;
const LINE: u8 = 21;

const fn hex(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

const fn mat(kind: u8, c: u32, rough: f32, tile: f32, extra: f32) -> Mat {
    Mat { rgb: hex(c), kind, rough, tile, extra }
}

/// Paint, plastic, glaze: smooth, with a faint grain of `extra`.
const fn plain(c: u32, rough: f32) -> Mat {
    mat(PLAIN, c, rough, 60.0, 0.03)
}

const fn wood(c: u32, rough: f32) -> Mat {
    mat(WOOD, c, rough, 340.0, 0.0)
}

const fn matte(c: u32) -> Mat {
    mat(MATTE, c, 0.85, 40.0, 0.0)
}

const fn metal(c: u32, rough: f32) -> Mat {
    mat(METAL, c, rough, 30.0, 0.0)
}

const fn glow(c: u32, strength: f32) -> Mat {
    mat(GLOW, c, 1.0, 100.0, strength)
}

/// The rough plastic of a printed design in its own colour.
pub(crate) fn plastic(rgb: [f32; 3]) -> Mat {
    Mat { rgb, kind: PLAIN, rough: 0.46, tile: 9.0, extra: 0.035 }
}

/// A mesh put down a number of times.
pub(crate) struct Batch {
    pub mesh: usize,
    pub instances: Vec<Inst>,
    /// Shadows of walls and ceilings would darken the whole room.
    pub casts: bool,
    /// Blended onto what lies under it.
    pub decal: bool,
    /// Belongs to the figure, which can be left out.
    pub person: bool,
}

/// The mesh of the figure: made once and kept, whichever warehouse is shown.
pub(crate) const PERSON: usize = usize::MAX;

pub(crate) struct Set {
    pub meshes: Vec<Vec<V>>,
    pub batches: Vec<Batch>,
    /// World bounds of everything that casts a shadow.
    pub bounds: [Vec3; 2],
}

pub(crate) fn build(staged: &Staged) -> Set {
    let l = staged.layout();
    let mut b = Build::new(l.origin);
    match staged.place {
        Place::Desk => desk(&mut b, &l),
        Place::Wall => wall(&mut b, &l),
        Place::Warehouse => warehouse(&mut b, &l, staged),
    }
    Set { meshes: b.meshes, batches: b.batches, bounds: [b.lo, b.hi] }
}

struct Build {
    origin: Vec3,
    /// Where what is put next stands in the set: a piece of furniture is built around its own origin.
    frame: Mat4,
    casts: bool,
    person: bool,
    meshes: Vec<Vec<V>>,
    batches: Vec<Batch>,
    lo: Vec3,
    hi: Vec3,
    count: u32,
    random: u32,
}

const CUBE: usize = 0;
const QUAD: usize = 1;

impl Build {
    fn new(origin: Vec3) -> Build {
        let n = [0.0, 0.0, 1.0];
        let quad = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[x, y]| V { p: [x, y, 0.0], n, tint: [255; 4] });
        Build { origin, frame: Mat4::IDENTITY, casts: true, person: false, meshes: vec![cube(), quad.to_vec()], batches: Vec::new(), lo: Vec3::INFINITY, hi: Vec3::NEG_INFINITY, count: 0, random: 0x2545_f491 }
    }

    fn mesh(&mut self, v: Vec<V>) -> usize {
        self.meshes.push(v);
        self.meshes.len() - 1
    }

    /// 0..1, the same every time a set is built.
    fn random(&mut self) -> f32 {
        self.random = self.random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.random >> 8) as f32 / (1 << 24) as f32
    }

    fn add(&mut self, mesh: usize, at: Mat4, m: Mat, decal: bool) {
        let at = Mat4::from_translation(self.origin) * self.frame * at;
        self.count += 1;
        let seed = (self.count as f32 * 0.618_034).fract();
        let (casts, person) = (self.casts && !decal, self.person);
        if casts {
            let reach = if mesh == PERSON { Vec3::new(330.0, 250.0, 1750.0) } else { self.meshes[mesh].iter().fold(Vec3::ZERO, |r, v| r.max(Vec3::from(v.p).abs())) };
            for i in 0..8 {
                let corner = at.transform_point3(reach * Vec3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 }));
                (self.lo, self.hi) = (self.lo.min(corner), self.hi.max(corner));
            }
        }
        let inst = Inst::new(at, m, seed);
        match self.batches.iter_mut().find(|b| b.mesh == mesh && b.casts == casts && b.decal == decal && b.person == person) {
            Some(batch) => batch.instances.push(inst),
            None => self.batches.push(Batch { mesh, instances: vec![inst], casts, decal, person }),
        }
    }

    fn put(&mut self, mesh: usize, at: Mat4, m: Mat) {
        self.add(mesh, at, m, false);
    }

    /// A box between two corners.
    fn boxed(&mut self, lo: Vec3, hi: Vec3, m: Mat) {
        self.put(CUBE, Mat4::from_scale_rotation_translation(hi - lo, Quat::IDENTITY, (lo + hi) / 2.0), m);
    }

    /// A box around `middle`, turned about z by degrees.
    fn block(&mut self, middle: Vec3, size: Vec3, turn: f32, m: Mat) {
        self.put(CUBE, Mat4::from_scale_rotation_translation(size, Quat::from_rotation_z(turn.to_radians()), middle), m);
    }

    /// A bar from `a` to `b`, `size` across.
    fn bar(&mut self, a: Vec3, b: Vec3, size: Vec2, m: Mat) {
        let along = b - a;
        self.put(CUBE, Mat4::from_scale_rotation_translation(Vec3::new(along.length(), size.x, size.y), Quat::from_rotation_arc(Vec3::X, along.normalize()), (a + b) / 2.0), m);
    }

    /// The soft dark patch something leaves on the floor under it.
    fn shade(&mut self, middle: Vec3, size: Vec2, turn: f32, strength: f32, inner: f32) {
        let at = Mat4::from_scale_rotation_translation(size.extend(1.0), Quat::from_rotation_z(turn.to_radians()), middle);
        self.add(QUAD, at, mat(SHADE, 0, strength, 100.0, inner), true);
    }

    /// Runs `f` with everything it puts standing at `at`, turned about z.
    fn stand(&mut self, at: Vec3, turn: f32, f: impl FnOnce(&mut Build)) {
        let before = self.frame;
        self.frame = before * Mat4::from_rotation_translation(Quat::from_rotation_z(turn.to_radians()), at);
        f(self);
        self.frame = before;
    }
}

fn v(p: Vec3, n: Vec3) -> V {
    V { p: p.into(), n: n.into(), tint: [255; 4] }
}

fn quad(out: &mut Vec<V>, p: [Vec3; 4], n: [Vec3; 4]) {
    for i in [0, 1, 2, 0, 2, 3] {
        out.push(v(p[i], n[i]));
    }
}

/// A box from `lo` to `hi`, shaded by `shade` of 255.
fn slab(out: &mut Vec<V>, lo: Vec3, hi: Vec3, shade: u8) {
    let (middle, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
    for i in 0..3 {
        let [n, u, w] = std::array::from_fn(|j| Vec3::AXES[(i + j) % 3]);
        for sign in [-1.0, 1.0] {
            let n = n * sign;
            let from = out.len();
            quad(out, [n - u - w * sign, n + u - w * sign, n + u + w * sign, n - u + w * sign].map(|p| middle + p * half), [n; 4]);
            out[from..].iter_mut().for_each(|v| v.tint = [shade, shade, shade, 255]);
        }
    }
}

/// One millimetre each way around the origin; boxes of every size are this, stretched.
fn cube() -> Vec<V> {
    let mut out = Vec::new();
    slab(&mut out, Vec3::splat(-0.5), Vec3::splat(0.5), 255);
    out
}

/// A plate with rounded corners and eased edges, lying on z = 0 around the origin.
fn tablet(w: f32, d: f32, h: f32, corner: f32, ease: f32) -> Vec<V> {
    const STEPS: usize = 6;
    let ease = ease.min(h / 2.0);
    let corner = corner.min(w.min(d) / 2.0).max(ease);
    let mut ring = Vec::with_capacity(4 * (STEPS + 1));
    for (i, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].into_iter().enumerate() {
        for k in 0..=STEPS {
            let (s, c) = (FRAC_PI_2 * (i as f32 + k as f32 / STEPS as f32)).sin_cos();
            let n = Vec3::new(c, s, 0.0);
            ring.push((Vec3::new(sx * (w / 2.0 - corner), sy * (d / 2.0 - corner), 0.0) + n * corner, n));
        }
    }
    let mut out = Vec::new();
    let z = |z: f32| Vec3::Z * z;
    for i in 0..ring.len() {
        let ((a, na), (b, nb)) = (ring[i], ring[(i + 1) % ring.len()]);
        let (ia, ib) = (a - na * ease, b - nb * ease);
        out.extend([v(Vec3::ZERO, -Vec3::Z), v(ib, -Vec3::Z), v(ia, -Vec3::Z)]);
        quad(&mut out, [ia, ib, b + z(ease), a + z(ease)], [(na - Vec3::Z).normalize(), (nb - Vec3::Z).normalize(), (nb - Vec3::Z).normalize(), (na - Vec3::Z).normalize()]);
        quad(&mut out, [a + z(ease), b + z(ease), b + z(h - ease), a + z(h - ease)], [na, nb, nb, na]);
        quad(&mut out, [a + z(h - ease), b + z(h - ease), ib + z(h), ia + z(h)], [(na + Vec3::Z).normalize(), (nb + Vec3::Z).normalize(), (nb + Vec3::Z).normalize(), (na + Vec3::Z).normalize()]);
        out.extend([v(z(h), Vec3::Z), v(ia + z(h), Vec3::Z), v(ib + z(h), Vec3::Z)]);
    }
    out
}

/// A profile of (radius, z) turned about z. Its outside is to the right of the way it runs; a bend of more than 40° stays sharp.
fn lathe(profile: &[(f32, f32)], around: usize) -> Vec<V> {
    let normals: Vec<Vec2> = profile.windows(2).map(|w| Vec2::new(w[1].1 - w[0].1, w[0].0 - w[1].0).normalize_or_zero()).collect();
    let blend = |k: usize, other: Option<usize>| match other {
        Some(o) if normals[k].dot(normals[o]) > 0.76 => (normals[k] + normals[o]).normalize(),
        _ => normals[k],
    };
    let mut out = Vec::new();
    for k in 0..normals.len() {
        let (n0, n1) = (blend(k, k.checked_sub(1)), blend(k, (k + 1 < normals.len()).then_some(k + 1)));
        let ((r0, z0), (r1, z1)) = (profile[k], profile[k + 1]);
        for j in 0..around {
            let [a, b] = [j, j + 1].map(|j| Vec2::from_angle(TAU * j as f32 / around as f32));
            let at = |dir: Vec2, r: f32, z: f32| (dir * r).extend(z);
            let n = |dir: Vec2, n: Vec2| (dir * n.x).extend(n.y);
            quad(&mut out, [at(a, r0, z0), at(b, r0, z0), at(b, r1, z1), at(a, r1, z1)], [n(a, n0), n(b, n0), n(b, n1), n(a, n1)]);
        }
    }
    out
}

/// A straight rod with flat sides, from z0 to z1.
fn prism(radius: f32, z0: f32, z1: f32, sides: usize) -> Vec<V> {
    let mut out = Vec::new();
    for j in 0..sides {
        let [a, b] = [j, j + 1].map(|j| Vec2::from_angle(TAU * j as f32 / sides as f32) * radius);
        let n = (a + b).normalize().extend(0.0);
        quad(&mut out, [a.extend(z0), b.extend(z0), b.extend(z1), a.extend(z1)], [n; 4]);
    }
    out
}

/// A bent tube in the xz plane around the origin, from one angle to another: the handle of a mug.
fn bend(major: f32, minor: f32, from: f32, to: f32) -> Vec<V> {
    let mut out = Vec::new();
    let (along, around) = (18, 10);
    let at = |i: usize, j: usize| {
        let (s, c) = (from + (to - from) * i as f32 / along as f32).sin_cos();
        let out = Vec3::new(c, 0.0, s);
        let (ts, tc) = (TAU * j as f32 / around as f32).sin_cos();
        let n = out * tc + Vec3::Y * ts;
        (out * major + n * minor, n)
    };
    for i in 0..along {
        for j in 0..around {
            let [a, b, c, d] = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            quad(&mut out, [a.0, b.0, c.0, d.0], [a.1, b.1, c.1, d.1]);
        }
    }
    out
}

fn ball(radius: f32) -> Vec<V> {
    let profile: Vec<(f32, f32)> = (0..=12).map(|i| (PI * i as f32 / 12.0).sin_cos()).map(|(s, c)| (radius * s, -radius * c)).collect();
    lathe(&profile, 20)
}

/// A pallet of 1200 × 1000 mm, 144 high, on z = 0: seven deck boards on three bearers, nine blocks, three runners.
fn pallet() -> Vec<V> {
    let mut out = Vec::new();
    let mut shade = 0x9e37_79b9_u32;
    let mut board = |lo: Vec3, hi: Vec3| {
        shade = shade.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        slab(&mut out, lo, hi, 205 + (shade >> 27) as u8 * 3 / 2);
    };
    for i in 0..7 {
        let y = -450.0 + i as f32 * 150.0;
        board(Vec3::new(-600.0, y - 50.0, 122.0), Vec3::new(600.0, y + 50.0, 144.0));
    }
    for x in [-550.0, 0.0, 550.0] {
        board(Vec3::new(x - 50.0, -500.0, 100.0), Vec3::new(x + 50.0, 500.0, 122.0));
        for y in [-450.0, 0.0, 450.0] {
            board(Vec3::new(x - 50.0, y - 50.0, 22.0), Vec3::new(x + 50.0, y + 50.0, 100.0));
        }
    }
    for y in [-450.0, 0.0, 450.0] {
        board(Vec3::new(-600.0, y - 50.0, 0.0), Vec3::new(600.0, y + 50.0, 22.0));
    }
    out
}

/// A neutral standing figure, 1750 mm tall, facing -y, its feet either side of the origin: short hair, a shirt with an open collar
/// over trousers, shoes, the weight on one leg. Blended round shapes, meshed where their distance field is zero, in tones of white and grey.
pub(crate) fn person() -> Vec<V> {
    fn smooth(a: f32, b: f32, k: f32) -> f32 {
        let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
        b + (a - b) * h - k * h * (1.0 - h)
    }
    fn egg(p: Vec3, middle: Vec3, r: Vec3) -> f32 {
        (((p - middle) / r).length() - 1.0) * r.min_element()
    }
    fn limb(p: Vec3, a: Vec3, b: Vec3, ra: f32, rb: f32) -> f32 {
        let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
        (p - a.lerp(b, t)).length() - (ra + (rb - ra) * t)
    }
    let w = Vec3::new;
    // Nothing of a part is nearer than this where the part is not looked for at all.
    const AWAY: f32 = 1e3;
    /// Skin, hair, shirt, trousers and shoes, as shades of the figure's white.
    const TONES: [u8; 5] = [208, 132, 255, 178, 246];
    let parts = |p: Vec3| -> [f32; 5] {
        // Head, trunk and arms are the same on both sides.
        let m = w(p.x.abs(), p.y, p.z);
        let (mut skin, mut hair, mut shirt, mut trousers, mut shoes) = (AWAY, AWAY, AWAY, AWAY, AWAY);
        if p.z > 1330.0 {
            // A skull with a jaw before and under it, a nose and ears; an eighth of the height from chin to crown.
            let mut head = smooth(egg(m, w(0.0, 10.0, 1661.0), w(76.0, 94.0, 89.0)), egg(m, w(0.0, -22.0, 1584.0), w(57.0, 60.0, 68.0)), 34.0);
            head = smooth(head, limb(m, w(0.0, -76.0, 1626.0), w(0.0, -88.0, 1601.0), 8.0, 11.0), 18.0);
            head = smooth(head, egg(m, w(76.0, 16.0, 1614.0), w(9.0, 18.0, 27.0)), 6.0);
            skin = smooth(head, limb(m, w(0.0, 16.0, 1430.0), w(0.0, 4.0, 1545.0), 54.0, 49.0), 18.0);
            // The chest under the open collar.
            skin = skin.min(egg(m, w(0.0, 6.0, 1300.0), w(160.0, 100.0, 166.0)));
            // Hair lies over the skull from the forehead round to the nape.
            let line = 1618.0 + (10.0 - p.y).clamp(-34.0, 86.0);
            hair = egg(m, w(0.0, 17.0, 1666.0), w(83.0, 101.0, 92.0)).max(line - p.z);
        }
        let (elbow, wrist) = (w(234.0, 24.0, 1135.0), w(241.0, -38.0, 915.0));
        if p.z > 700.0 && p.z < 1010.0 && m.x > 150.0 {
            let hand = smooth(egg(m, w(242.0, -50.0, 828.0), w(19.0, 39.0, 52.0)), egg(m, w(239.0, -63.0, 770.0), w(16.0, 28.0, 40.0)), 14.0);
            skin = skin.min(smooth(hand, limb(m, w(228.0, -78.0, 842.0), w(222.0, -92.0, 792.0), 11.0, 9.0), 8.0));
            skin = skin.min(limb(m, wrist, w(242.0, -46.0, 870.0), 27.0, 25.0));
        }
        if p.z > 820.0 && p.z < 1540.0 {
            let mut t = egg(m, w(0.0, 4.0, 1300.0), w(172.0, 112.0, 172.0));
            // Shoulders that fall from the neck.
            t = smooth(t, limb(m, w(0.0, 12.0, 1466.0), w(174.0, 6.0, 1402.0), 42.0, 54.0), 40.0);
            t = smooth(t, egg(m, w(0.0, -2.0, 1100.0), w(152.0, 108.0, 176.0)), 50.0);
            t = smooth(t, egg(m, w(0.0, 4.0, 958.0), w(171.0, 121.0, 112.0)), 45.0);
            // The hem hangs over the trousers.
            t = t.max(870.0 - p.z);
            // Sleeves, a little bent, ending in a cuff at the wrist.
            let sleeve = smooth(limb(m, w(198.0, 6.0, 1398.0), elbow, 53.0, 45.0), limb(m, elbow, wrist, 44.0, 37.0), 16.0);
            t = smooth(t, sleeve.max((m - wrist).dot((wrist - elbow).normalize()) - 4.0), 22.0);
            // The collar: open in a V down the chest, its edges turned over, and a band round the neck behind.
            let open = (m.x - (p.z - 1392.0) * 0.4).max(1392.0 - p.z).max(p.y + 40.0);
            t = t.max(-open);
            t = smooth(t, egg(m, w(0.0, 14.0, 1466.0), w(78.0, 72.0, 22.0)).max(-open), 6.0);
            shirt = smooth(t, limb(m, w(7.0, -101.0, 1402.0), w(47.0, -70.0, 1490.0), 8.0, 10.0), 9.0);
        }
        if p.z < 1020.0 {
            // The left leg carries; the right is at ease, its knee forward and its foot out.
            let carrying = smooth(limb(p, w(94.0, 4.0, 900.0), w(97.0, -2.0, 500.0), 84.0, 62.0), limb(p, w(97.0, -2.0, 500.0), w(99.0, 14.0, 70.0), 61.0, 50.0), 22.0);
            let eased = smooth(limb(p, w(-94.0, 2.0, 900.0), w(-113.0, -46.0, 505.0), 84.0, 62.0), limb(p, w(-113.0, -46.0, 505.0), w(-133.0, -6.0, 70.0), 61.0, 50.0), 22.0);
            trousers = smooth(smooth(egg(m, w(0.0, 8.0, 930.0), w(158.0, 110.0, 118.0)), carrying, 30.0), eased, 30.0).max(56.0 - p.z);
        }
        if p.z < 150.0 {
            let shoe = |heel: Vec3, toe: Vec3| smooth(limb(p, heel, toe, 47.0, 40.0), limb(p, heel + w(0.0, -30.0, 30.0), heel + w(0.0, -34.0, 70.0), 40.0, 38.0), 16.0);
            shoes = shoe(w(99.0, 52.0, 42.0), w(104.0, -146.0, 30.0)).min(shoe(w(-128.0, 34.0, 42.0), w(-170.0, -158.0, 30.0)));
        }
        [skin, hair, shirt, trousers, shoes]
    };
    // One body: its parts meet in soft creases, and its soles stand flat on the floor.
    let field = |p: Vec3| parts(p).into_iter().fold(AWAY, |d, part| smooth(d, part, 4.0)).max(-p.z);
    // The tone of the nearest part, running into its neighbour's over a few millimetres so that hems and the hairline are clean lines.
    let tone = |p: Vec3| {
        let parts = parts(p);
        let nearest = parts.into_iter().fold(AWAY, f32::min);
        let (sum, weight) = parts.iter().zip(TONES).fold((0.0, 0.0), |(sum, weight), (d, tone)| {
            let share = (1.0 - (d - nearest) / 5.0).max(0.0);
            (sum + share * tone as f32, weight + share)
        });
        (sum / weight) as u8
    };
    const CELL: f32 = 8.0;
    let lo = w(-328.0, -236.0, -8.0);
    let [nx, ny, nz] = [82_usize, 54, 222];
    let at = |i: usize, j: usize, k: usize| lo + w(i as f32, j as f32, k as f32) * CELL;
    let mut values = vec![0.0_f32; (nx + 1) * (ny + 1) * (nz + 1)];
    let value = |i: usize, j: usize, k: usize| (k * (ny + 1) + j) * (nx + 1) + i;
    for k in 0..=nz {
        for j in 0..=ny {
            for i in 0..=nx {
                values[value(i, j, k)] = field(at(i, j, k));
            }
        }
    }
    // One point in every cell the surface passes through, at the middle of where it cuts the cell's edges.
    let cell = |i: usize, j: usize, k: usize| (k * ny + j) * nx + i;
    let mut points: Vec<Option<(Vec3, Vec3)>> = vec![None; nx * ny * nz];
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let (mut sum, mut cuts) = (Vec3::ZERO, 0.0);
                for axis in 0..3 {
                    for corner in 0..4 {
                        let mut a = [i, j, k];
                        a[(axis + 1) % 3] += corner & 1;
                        a[(axis + 2) % 3] += corner >> 1;
                        let mut b = a;
                        b[axis] += 1;
                        let (fa, fb) = (values[value(a[0], a[1], a[2])], values[value(b[0], b[1], b[2])]);
                        if (fa < 0.0) != (fb < 0.0) {
                            sum += at(a[0], a[1], a[2]).lerp(at(b[0], b[1], b[2]), fa / (fa - fb));
                            cuts += 1.0;
                        }
                    }
                }
                if cuts > 0.0 {
                    let p = sum / cuts;
                    let slope = |axis: Vec3| field(p + axis * 3.0) - field(p - axis * 3.0);
                    points[cell(i, j, k)] = Some((p, w(slope(Vec3::X), slope(Vec3::Y), slope(Vec3::Z)).normalize_or_zero()));
                }
            }
        }
    }
    // Across every edge of the grid that the surface cuts, the points of the four cells around it make a face.
    let mut out = Vec::new();
    for k in 1..nz {
        for j in 1..ny {
            for i in 1..nx {
                let inside = values[value(i, j, k)] < 0.0;
                for axis in 0..3 {
                    let mut next = [i, j, k];
                    next[axis] += 1;
                    if inside == (values[value(next[0], next[1], next[2])] < 0.0) {
                        continue;
                    }
                    let around = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(u, w)| {
                        let mut c = [i, j, k];
                        c[(axis + 1) % 3] -= u;
                        c[(axis + 2) % 3] -= w;
                        points[cell(c[0], c[1], c[2])]
                    });
                    if let [Some(a), Some(b), Some(c), Some(d)] = around {
                        let from = out.len();
                        quad(&mut out, [a.0, b.0, c.0, d.0], [a.1, b.1, c.1, d.1]);
                        for v in &mut out[from..] {
                            let shade = tone(v.p.into());
                            v.tint = [shade, shade, shade, 255];
                        }
                    }
                }
            }
        }
    }
    out
}

const OAK: Mat = wood(0xc39a6b, 0.5);
const WHITE: Mat = plain(0xf1efea, 0.45);
const DARK_STEEL: Mat = plain(0x2a2c30, 0.42);
const WALL_WHITE: Mat = mat(WALL, 0xe2ded6, 0.92, 420.0, 0.0);
const FLOORBOARDS: Mat = mat(PLANKS, 0xa9845c, 0.52, 520.0, 0.0);
// A ceiling is lit by the whole room under it: drawn evenly bright.
const CEILING: Mat = glow(0xeeebe5, 0.78);

/// The room around a set, seen softly through the haze: nothing of it casts a shadow.
fn shell(b: &mut Build, lo: Vec3, hi: Vec3, floor: Mat, walls: Mat, ceiling: Mat) {
    b.casts = false;
    let t = 150.0;
    b.boxed(Vec3::new(lo.x, lo.y, lo.z - 50.0), Vec3::new(hi.x, hi.y, lo.z), floor);
    b.boxed(Vec3::new(lo.x, hi.y, lo.z), Vec3::new(hi.x, hi.y + t, hi.z), walls);
    b.boxed(Vec3::new(lo.x, lo.y - t, lo.z), Vec3::new(hi.x, lo.y, hi.z), walls);
    b.boxed(Vec3::new(lo.x - t, lo.y - t, lo.z), Vec3::new(lo.x, hi.y + t, hi.z), walls);
    b.boxed(Vec3::new(hi.x, lo.y - t, lo.z), Vec3::new(hi.x + t, hi.y + t, hi.z), walls);
    b.boxed(Vec3::new(lo.x, lo.y, hi.z), Vec3::new(hi.x, hi.y, hi.z + t), ceiling);
    b.casts = true;
}

/// A book lying flat: two boards, a spine along its left, and the pages between.
fn book(b: &mut Build, size: Vec3, cover: Mat) {
    let (w, d, h) = (size.x / 2.0, size.y / 2.0, size.z);
    b.boxed(Vec3::new(-w, -d, 0.0), Vec3::new(w, d, 2.0), cover);
    b.boxed(Vec3::new(-w, -d, h - 2.0), Vec3::new(w, d, h), cover);
    b.boxed(Vec3::new(-w, -d, 0.0), Vec3::new(-w + 2.5, d, h), cover);
    b.boxed(Vec3::new(-w + 2.5, -d + 3.0, 2.0), Vec3::new(w - 3.0, d - 3.0, h - 2.0), matte(0xefeadc));
}

/// A plant in a pot: stiff upright leaves, about 420 mm tall.
fn plant(b: &mut Build, pot: Mat) {
    let body = b.mesh(lathe(&[(0.0, 0.0), (52.0, 0.0), (56.0, 4.0), (74.0, 128.0), (76.0, 134.0), (70.0, 134.0), (66.0, 122.0), (0.0, 122.0)], 28));
    b.put(body, Mat4::IDENTITY, pot);
    let leaf = b.mesh(ball(1.0));
    for i in 0..9 {
        let turn = i as f32 * 2.4;
        let (lean, tall) = (0.10 + 0.05 * b.random() + 0.012 * i as f32, 190.0 + 110.0 * b.random());
        let root = Vec3::new(turn.cos(), turn.sin(), 0.0) * (8.0 + 3.0 * i as f32);
        let q = Quat::from_rotation_z(turn) * Quat::from_rotation_y(lean);
        let green = [0x4d7a4a, 0x5b8a52, 0x3f6b44][i % 3];
        let wide = 24.0 + 6.0 * b.random();
        b.put(leaf, Mat4::from_scale_rotation_translation(Vec3::new(5.0, wide, tall / 2.0), q, root + Vec3::Z * 118.0 + q * Vec3::Z * tall / 2.0), mat(MATTE, green, 0.6, 30.0, 0.0));
    }
}

fn desk(b: &mut Build, l: &Layout) {
    let [a, z] = place::desk(l.half);
    let floor = DESK_FLOOR;
    let clear = l.half.x.max(l.half.y) + 40.0;
    shell(b, Vec3::new(-2600.0, a.y - 2600.0, floor), Vec3::new(3000.0, z.y + 1700.0, floor + 2600.0), FLOORBOARDS, WALL_WHITE, CEILING);
    let wall = z.y + 1700.0;

    // The desk: an oak top on a dark steel frame.
    let top = b.mesh(tablet(z.x - a.x, z.y - a.y, 30.0, 16.0, 2.5));
    b.put(top, Mat4::from_translation(Vec3::new(0.0, (a.y + z.y) / 2.0, -30.0)), OAK);
    for x in [a.x + 60.0, z.x - 110.0] {
        for y in [a.y + 60.0, z.y - 110.0] {
            b.boxed(Vec3::new(x, y, floor), Vec3::new(x + 50.0, y + 50.0, -30.0), DARK_STEEL);
        }
        b.boxed(Vec3::new(x, a.y + 110.0, -90.0), Vec3::new(x + 50.0, z.y - 110.0, -30.0), DARK_STEEL);
    }
    b.shade(Vec3::new(0.0, (a.y + z.y) / 2.0, floor + 2.0), Vec2::new(z.x - a.x + 500.0, z.y - a.y + 500.0), 0.0, 0.5, 0.45);

    // A mug of 82 mm with coffee in it, to the right.
    b.stand(Vec3::new(clear + 75.0, 52.0, 0.0), -38.0, |b| {
        let glaze = plain(0xf0ede6, 0.16);
        let body = b.mesh(lathe(&[(0.0, 0.0), (37.0, 0.0), (41.0, 4.0), (41.0, 92.0), (40.0, 95.0), (38.0, 95.0), (37.0, 92.0), (36.5, 9.0), (0.0, 7.0)], 40));
        b.put(body, Mat4::IDENTITY, glaze);
        let coffee = b.mesh(lathe(&[(36.9, 78.0), (0.0, 78.0)], 40));
        b.put(coffee, Mat4::IDENTITY, plain(0x2a160c, 0.08));
        let handle = b.mesh(bend(24.0, 5.5, -1.9, 1.9));
        b.put(handle, Mat4::from_scale_rotation_translation(Vec3::new(1.0, 1.25, 1.0), Quat::IDENTITY, Vec3::new(47.0, 0.0, 50.0)), glaze);
        b.shade(Vec3::new(4.0, 3.0, 0.4), Vec2::splat(128.0), 0.0, 0.62, 0.42);
    });

    // A phone, face up.
    b.stand(Vec3::new(clear + 66.0, -92.0, 0.0), -14.0, |b| {
        let body = b.mesh(tablet(71.5, 147.0, 7.8, 11.0, 1.6));
        b.put(body, Mat4::IDENTITY, plain(0x2b2d31, 0.32));
        let glass = b.mesh(tablet(67.5, 143.0, 0.5, 9.5, 0.2));
        b.put(glass, Mat4::from_translation(Vec3::Z * 7.6), plain(0x08090b, 0.07));
        b.shade(Vec3::new(1.5, 1.5, 0.4), Vec2::new(92.0, 168.0), 0.0, 0.55, 0.7);
    });

    // A coin right before the design: what a small part is measured by.
    b.stand(place::coin(l.half), 0.0, |b| {
        let rim = b.mesh(lathe(&[(0.0, 0.0), (11.1, 0.0), (11.6, 0.4), (11.6, 1.9), (11.1, 2.3), (8.3, 2.3), (8.1, 2.1), (0.0, 2.1)], 48));
        b.put(rim, Mat4::IDENTITY, metal(0xc8a24a, 0.38));
        let heart = b.mesh(lathe(&[(8.1, 2.1), (8.1, 2.25), (0.0, 2.25)], 48));
        b.put(heart, Mat4::IDENTITY, metal(0xc4c6c8, 0.34));
        b.shade(Vec3::new(0.4, 0.4, 0.3), Vec2::splat(31.0), 0.0, 0.5, 0.6);
    });

    // An A5 notebook with its elastic band, and a pencil pointing at the design.
    b.stand(Vec3::new(-(clear + 96.0), 78.0, 0.0), 8.0, |b| {
        let cover = b.mesh(tablet(148.0, 210.0, 1.6, 5.0, 0.5));
        let navy = mat(MATTE, 0x27364b, 0.8, 30.0, 0.0);
        b.put(cover, Mat4::IDENTITY, navy);
        b.put(cover, Mat4::from_translation(Vec3::Z * 12.0), navy);
        b.boxed(Vec3::new(-74.0, -105.0, 1.0), Vec3::new(-71.0, 105.0, 12.6), navy);
        b.boxed(Vec3::new(-71.0, -102.5, 1.6), Vec3::new(71.5, 102.5, 12.0), matte(0xf0ecdf));
        b.boxed(Vec3::new(44.0, -105.6, -0.2), Vec3::new(51.0, 105.6, 13.9), matte(0x14171c));
        b.shade(Vec3::new(2.0, 2.0, 0.4), Vec2::new(172.0, 234.0), 0.0, 0.6, 0.74);
    });
    b.stand(Vec3::new(-(l.half.x + 18.0), -(l.half.y + 26.0), 3.4), 201.0, |b| {
        let lying = Mat4::from_rotation_y(FRAC_PI_2);
        let lead = b.mesh(lathe(&[(0.0, 0.0), (1.1, 4.0)], 12));
        b.put(lead, lying, plain(0x2c2c2e, 0.4));
        let cone = b.mesh(lathe(&[(1.1, 4.0), (3.5, 22.0)], 12));
        b.put(cone, lying, mat(WOOD, 0xd9b48a, 0.6, 40.0, 0.0));
        let shaft = b.mesh(prism(3.9, 22.0, 160.0, 6));
        b.put(shaft, lying, plain(0xe6b332, 0.3));
        let ferrule = b.mesh(lathe(&[(3.9, 160.0), (3.9, 172.0)], 16));
        b.put(ferrule, lying, metal(0xc9c2b0, 0.32));
        let rubber = b.mesh(lathe(&[(3.6, 172.0), (3.6, 180.0), (2.6, 182.0), (0.0, 182.0)], 16));
        b.put(rubber, lying, matte(0xd68a84));
        b.shade(Vec3::new(91.0, 0.8, -3.0), Vec2::new(190.0, 13.0), 0.0, 0.5, 0.8);
    });

    // A compact keyboard at the back left.
    b.stand(Vec3::new(-(clear + 215.0), 268.0, 0.0), 4.0, |b| {
        let base = b.mesh(tablet(318.0, 128.0, 9.0, 9.0, 1.4));
        b.put(base, Mat4::IDENTITY, metal(0xc4c6c9, 0.42));
        const PITCH: f32 = 19.05;
        let caps = [17.4, 22.2, 117.4].map(|w| b.mesh(tablet(w, 17.4, 7.6, 2.6, 1.5)));
        let (light, dark) = (plain(0xefeeea, 0.55), plain(0x9a9ea6, 0.55));
        for row in 0..6 {
            let y = (2.5 - row as f32) * PITCH;
            if row < 5 {
                for col in 0..15 {
                    let edge = col == 0 || col >= 13 || row == 0;
                    b.put(caps[0], Mat4::from_translation(Vec3::new((col as f32 - 7.0) * PITCH, y, 9.0)), if edge { dark } else { light });
                }
            } else {
                let mut x = -7.5 * PITCH;
                for (i, units) in [1.25, 1.25, 1.25, 6.25, 1.25, 1.25, 1.25, 1.25].into_iter().enumerate() {
                    let wide = units * PITCH;
                    b.put(caps[if i == 3 { 2 } else { 1 }], Mat4::from_translation(Vec3::new(x + wide / 2.0, y, 9.0)), if i == 3 { light } else { dark });
                    x += wide;
                }
            }
        }
        b.shade(Vec3::new(3.0, 3.0, 0.4), Vec2::new(350.0, 160.0), 0.0, 0.6, 0.78);
    });

    // A screen behind, dark and a little turned.
    b.stand(Vec3::new(70.0, place::monitor(l.half), 0.0), -5.0, |b| {
        let upright = Mat4::from_rotation_x(FRAC_PI_2);
        let panel = b.mesh(tablet(560.0, 330.0, 14.0, 9.0, 2.0));
        b.put(panel, Mat4::from_translation(Vec3::new(0.0, 0.0, 285.0)) * upright, plain(0x15161a, 0.3));
        let screen = b.mesh(tablet(544.0, 312.0, 0.6, 4.0, 0.1));
        b.put(screen, Mat4::from_translation(Vec3::new(0.0, -14.0, 287.0)) * upright, plain(0x0b0d12, 0.06));
        b.boxed(Vec3::new(-30.0, 2.0, 6.0), Vec3::new(30.0, 16.0, 250.0), metal(0xb4b6b9, 0.4));
        let foot = b.mesh(tablet(230.0, 170.0, 6.0, 22.0, 1.5));
        b.put(foot, Mat4::from_translation(Vec3::new(0.0, -10.0, 0.0)), metal(0xb4b6b9, 0.4));
        b.shade(Vec3::new(3.0, -8.0, 0.4), Vec2::new(262.0, 200.0), 0.0, 0.5, 0.7);
    });

    // The room behind: a window on the left, a low shelf with books and a plant, a picture, a lamp.
    let window = a.y - 300.0;
    b.casts = false;
    b.boxed(Vec3::new(-2601.0, window, floor + 950.0), Vec3::new(-2590.0, window + 1500.0, floor + 2250.0), glow(0xe6f0fa, 2.6));
    for (lo, hi) in [(Vec3::new(0.0, -50.0, 900.0), Vec3::new(0.0, 1550.0, 950.0)), (Vec3::new(0.0, -50.0, 2250.0), Vec3::new(0.0, 1550.0, 2300.0)), (Vec3::new(0.0, -50.0, 950.0), Vec3::new(0.0, 0.0, 2250.0)), (Vec3::new(0.0, 1500.0, 950.0), Vec3::new(0.0, 1550.0, 2250.0)), (Vec3::new(0.0, 730.0, 950.0), Vec3::new(0.0, 770.0, 2250.0))] {
        b.boxed(Vec3::new(-2600.0, window + lo.y, floor + lo.z), Vec3::new(-2560.0, window + hi.y, floor + hi.z), WHITE);
    }
    b.boxed(Vec3::new(-2600.0, wall - 14.0, floor), Vec3::new(3000.0, wall, floor + 90.0), WHITE);
    b.casts = true;
    b.boxed(Vec3::new(300.0, wall - 400.0, floor), Vec3::new(2100.0, wall - 10.0, floor + 800.0), plain(0xe9e5dc, 0.5));
    b.shade(Vec3::new(1200.0, wall - 200.0, floor + 2.0), Vec2::new(2100.0, 700.0), 0.0, 0.5, 0.7);
    let mut x = 420.0;
    for (i, cover) in [0x8c3b32, 0x2f4858, 0xd8c9a8, 0x4d6a52, 0xc98a3c, 0x38404a, 0xb7b0a2, 0x7a2f3a, 0x2c5d73, 0xe0d7c2, 0x55504a].into_iter().enumerate() {
        let (thick, tall) = (26.0 + 22.0 * b.random(), 205.0 + 70.0 * b.random());
        b.boxed(Vec3::new(x, wall - 300.0 + 12.0 * (i % 3) as f32, floor + 800.0), Vec3::new(x + thick, wall - 120.0, floor + 800.0 + tall), matte(cover));
        x += thick + 1.5;
    }
    b.stand(Vec3::new(1780.0, wall - 210.0, floor + 800.0), 0.0, |b| plant(b, plain(0xe6e1d6, 0.5)));
    b.boxed(Vec3::new(760.0, wall - 26.0, floor + 1230.0), Vec3::new(1380.0, wall - 2.0, floor + 2030.0), wood(0x3b3028, 0.5));
    b.boxed(Vec3::new(782.0, wall - 28.0, floor + 1252.0), Vec3::new(1358.0, wall - 20.0, floor + 2008.0), matte(0xf0ece3));
    b.boxed(Vec3::new(900.0, wall - 29.0, floor + 1420.0), Vec3::new(1240.0, wall - 27.0, floor + 1840.0), matte(0xc47a5a));
    b.boxed(Vec3::new(1010.0, wall - 30.0, floor + 1560.0), Vec3::new(1300.0, wall - 28.0, floor + 1760.0), matte(0x2f4a5a));
    // The lamp in the corner.
    b.stand(Vec3::new(-1950.0, wall - 420.0, floor), 0.0, |b| {
        let foot = b.mesh(lathe(&[(0.0, 0.0), (140.0, 0.0), (140.0, 16.0), (12.0, 22.0), (12.0, 1420.0), (0.0, 1420.0)], 24));
        b.put(foot, Mat4::IDENTITY, DARK_STEEL);
        let hood = b.mesh(lathe(&[(190.0, 1360.0), (130.0, 1640.0)], 32));
        b.casts = false;
        b.put(hood, Mat4::IDENTITY, glow(0xffe2b8, 1.9));
        b.casts = true;
        b.shade(Vec3::new(0.0, 0.0, 2.0), Vec2::splat(520.0), 0.0, 0.4, 0.3);
    });
}

fn wall(b: &mut Build, l: &Layout) {
    let painted = mat(WALL, 0x93a8a0, 0.93, 420.0, 0.0);
    shell(b, Vec3::new(-4000.0, -4500.0, 0.0), Vec3::new(4000.0, 0.0, 2700.0), FLOORBOARDS, painted, CEILING);
    b.boxed(Vec3::new(-4000.0, -16.0, 0.0), Vec3::new(4000.0, 0.0, 95.0), WHITE);

    // A switch of 80 mm beside the design and a door beyond it: two things everybody knows the size of.
    // What the opening view cannot show whole stands outside it.
    let hung = l.lift >= 880.0;
    let (low, high, seen) = place::wall_view(l.half);
    let middle = l.lift + l.half.z;
    b.stand(place::switch(l.half), 0.0, |b| {
        let upright = Mat4::from_rotation_x(FRAC_PI_2);
        let plate = b.mesh(tablet(81.0, 81.0, 9.0, 5.0, 1.8));
        b.put(plate, upright, plain(0xf4f3ef, 0.35));
        let rocker = b.mesh(tablet(40.0, 62.0, 4.0, 2.5, 1.0));
        b.put(rocker, Mat4::from_translation(Vec3::new(0.0, -9.0, 0.0)) * Mat4::from_rotation_x(FRAC_PI_2 - 0.06), plain(0xf4f3ef, 0.3));
    });
    let door = (l.half.x + 520.0).max(560.0).max(if middle + low < 0.0 { 0.0 } else { l.half.x + seen * 1.15 });
    b.stand(Vec3::new(door, 0.0, 0.0), 0.0, |b| {
        let frame = plain(0xf3f1ec, 0.4);
        b.boxed(Vec3::new(0.0, -22.0, 0.0), Vec3::new(75.0, 0.0, 2115.0), frame);
        b.boxed(Vec3::new(895.0, -22.0, 0.0), Vec3::new(970.0, 0.0, 2115.0), frame);
        b.boxed(Vec3::new(0.0, -22.0, 2040.0), Vec3::new(970.0, 0.0, 2115.0), frame);
        b.boxed(Vec3::new(75.0, -8.0, 6.0), Vec3::new(895.0, 2.0, 2040.0), plain(0xece9e2, 0.38));
        for (lo, hi) in [(300.0, 900.0), (1050.0, 1900.0)] {
            b.boxed(Vec3::new(190.0, -10.0, lo), Vec3::new(780.0, -8.0, hi), plain(0xe7e4dc, 0.38));
        }
        // The handle, 1050 mm up.
        let steel = metal(0xb9bbbd, 0.3);
        let rose = b.mesh(lathe(&[(0.0, 0.0), (26.0, 0.0), (26.0, 7.0), (9.0, 9.0), (9.0, 48.0), (0.0, 48.0)], 24));
        b.put(rose, Mat4::from_translation(Vec3::new(140.0, -8.0, 1050.0)) * Mat4::from_rotation_x(FRAC_PI_2), steel);
        b.bar(Vec3::new(140.0, -50.0, 1050.0), Vec3::new(270.0, -50.0, 1050.0), Vec2::splat(17.0), steel);
    });

    // A sideboard under a small design, beside a large one.
    let side = if hung { -270.0 } else { -(l.half.x + 1000.0) };
    b.stand(Vec3::new(side, 0.0, 0.0), 0.0, |b| {
        let walnut = wood(0x86603f, 0.45);
        b.boxed(Vec3::new(-750.0, -430.0, 150.0), Vec3::new(750.0, -14.0, 740.0), walnut);
        let top = b.mesh(tablet(1530.0, 445.0, 22.0, 6.0, 2.0));
        b.put(top, Mat4::from_translation(Vec3::new(0.0, -228.0, 740.0)), walnut);
        for x in [-250.0, 250.0] {
            b.boxed(Vec3::new(x - 1.5, -431.5, 158.0), Vec3::new(x + 1.5, -429.0, 732.0), plain(0x2a1d14, 0.6));
        }
        let knob = b.mesh(ball(9.0));
        for x in [-275.0, 225.0, 275.0] {
            b.put(knob, Mat4::from_translation(Vec3::new(x, -440.0, 560.0)), metal(0xb99a5c, 0.35));
        }
        for x in [-690.0, 690.0] {
            for y in [-390.0, -60.0] {
                b.bar(Vec3::new(x, y, 150.0), Vec3::new(x * 1.03, y, 0.0), Vec2::splat(34.0), wood(0x5d4330, 0.5));
            }
        }
        b.shade(Vec3::new(0.0, -220.0, 2.0), Vec2::new(1800.0, 720.0), 0.0, 0.62, 0.6);
        // A plant, three books and a vase on it; the plant, the tallest, furthest from what hangs over it.
        let vase = b.mesh(lathe(&[(0.0, 0.0), (44.0, 0.0), (48.0, 4.0), (68.0, 70.0), (72.0, 120.0), (58.0, 190.0), (34.0, 236.0), (31.0, 262.0), (37.0, 284.0), (33.0, 284.0), (27.0, 262.0), (27.0, 230.0), (0.0, 228.0)], 40));
        b.put(vase, Mat4::from_translation(Vec3::new(540.0, -230.0, 762.0)), plain(0xe9e4d8, 0.22));
        b.shade(Vec3::new(544.0, -227.0, 762.4), Vec2::splat(200.0), 0.0, 0.5, 0.35);
        for (i, (size, cover)) in [(Vec3::new(250.0, 180.0, 28.0), 0x8c3b32), (Vec3::new(232.0, 165.0, 22.0), 0xd9cba9), (Vec3::new(205.0, 148.0, 18.0), 0x34495e)].into_iter().enumerate() {
            let z = [762.0, 790.0, 812.0][i];
            b.stand(Vec3::new(90.0 + 6.0 * i as f32, -225.0, z), 12.0 - 9.0 * i as f32, |b| book(b, size, mat(MATTE, cover, 0.7, 30.0, 0.0)));
        }
        b.shade(Vec3::new(94.0, -222.0, 762.4), Vec2::new(300.0, 230.0), 12.0, 0.55, 0.7);
        b.stand(Vec3::new(-520.0, -215.0, 762.0), 0.0, |b| plant(b, plain(0xe6e1d6, 0.5)));
        b.shade(Vec3::new(-517.0, -212.0, 762.4), Vec2::splat(210.0), 0.0, 0.5, 0.35);
    });

    // A picture: beside the design where the view takes all of it in, else well to the left of what the view shows.
    let beside = l.half.x + 400.0;
    let whole = beside + 260.0 < seen * 0.62 && middle + low < 1100.0 && middle + high > 1860.0;
    let picture = if whole { -beside } else { -(l.half.x + seen * 1.15 + 300.0).max(beside) };
    b.stand(Vec3::new(picture, 0.0, 1480.0), 0.0, |b| {
        b.boxed(Vec3::new(-260.0, -26.0, -360.0), Vec3::new(260.0, 0.0, 360.0), wood(0xc39a6b, 0.5));
        b.boxed(Vec3::new(-240.0, -28.0, -340.0), Vec3::new(240.0, -20.0, 340.0), matte(0xf1ede4));
        b.boxed(Vec3::new(-150.0, -29.0, -200.0), Vec3::new(90.0, -27.0, 150.0), matte(0xc8785a));
        b.boxed(Vec3::new(-20.0, -30.0, -90.0), Vec3::new(160.0, -28.0, 90.0), matte(0x2f4a5a));
        b.boxed(Vec3::new(-110.0, -31.0, 60.0), Vec3::new(20.0, -29.0, 220.0), matte(0xe3b56d));
    });
}

/// A row of pallet racks whose front is at `front`, reaching `depth` away from the aisle.
fn rack(b: &mut Build, front: f32, depth: f32, length: f32, pallet: usize, drum: usize) {
    const LEVELS: [f32; 4] = [0.0, 1650.0, 3300.0, 4950.0];
    let (blue, orange, yellow) = (plain(0x1f4a93, 0.42), plain(0xcf5a26, 0.45), plain(0xe6b420, 0.5));
    let y = |into: f32| front + depth.signum() * into;
    let frames = (2.0 * length / BAY).round() as usize;
    for i in 0..=frames {
        let x = -length + i as f32 * BAY;
        for into in [35.0, depth.abs() - 35.0] {
            b.block(Vec3::new(x, y(into), 3150.0), Vec3::new(90.0, 70.0, 6300.0), 0.0, blue);
        }
        for k in 0..6 {
            let z = 250.0 + 1150.0 * k as f32;
            b.bar(Vec3::new(x, y(70.0), z), Vec3::new(x, y(depth.abs() - 70.0), z), Vec2::new(40.0, 25.0), blue);
            if k < 5 {
                let (near, far) = if k % 2 == 0 { (70.0, depth.abs() - 70.0) } else { (depth.abs() - 70.0, 70.0) };
                b.bar(Vec3::new(x, y(near), z), Vec3::new(x, y(far), z + 1150.0), Vec2::new(40.0, 25.0), blue);
            }
        }
        // A guard before every upright.
        b.block(Vec3::new(x, y(-20.0), 200.0), Vec3::new(150.0, 40.0, 400.0), 0.0, yellow);
        b.block(Vec3::new(x, y(35.0), 6.0), Vec3::new(160.0, 150.0, 12.0), 0.0, blue);
    }
    for i in 0..frames {
        let x = -length + i as f32 * BAY;
        for level in &LEVELS[1..] {
            for into in [25.0, depth.abs() - 25.0] {
                b.boxed(Vec3::new(x + 45.0, y(into) - 25.0, level - 130.0), Vec3::new(x + BAY - 45.0, y(into) + 25.0, *level), orange);
            }
        }
        for (n, level) in LEVELS.into_iter().enumerate() {
            for slot in [-670.0, 670.0] {
                if b.random() < 0.09 {
                    continue;
                }
                let at = Vec3::new(x + BAY / 2.0 + slot + 30.0 * (b.random() - 0.5), y(depth.abs() / 2.0) + 40.0 * (b.random() - 0.5), level);
                let turn = 2.4 * (b.random() - 0.5);
                if n == 0 {
                    b.shade(at + Vec3::Z * 1.5, Vec2::new(1420.0, 1220.0), turn, 0.72, 0.72);
                }
                b.stand(at, turn, |b| load(b, pallet, drum));
            }
        }
    }
}

/// A pallet with what stands on it: cartons, brown or white, or four drums.
fn load(b: &mut Build, pallet: usize, drum: usize) {
    b.put(pallet, Mat4::IDENTITY, mat(WOOD, 0xc8a878, 0.7, 420.0, 0.0));
    let what = b.random();
    if what < 0.14 {
        for (x, y) in [(-295.0, -245.0), (295.0, -245.0), (-295.0, 245.0), (295.0, 245.0)] {
            b.put(drum, Mat4::from_translation(Vec3::new(x, y, 144.0)), plain(0x1d3f7d, 0.38));
        }
        return;
    }
    let (white, layers) = (what > 0.80, if b.random() < 0.55 { 3 } else { 2 });
    let tall = 380.0 + 40.0 * b.random();
    for layer in 0..layers {
        for (i, (x, y)) in [(-292.0, -244.0), (292.0, -244.0), (-292.0, 244.0), (292.0, 244.0)].into_iter().enumerate() {
            // The top layer is not always full.
            if layer == layers - 1 && layer > 0 && i == 3 && b.random() < 0.3 {
                continue;
            }
            let shade = 0.9 + 0.14 * b.random();
            let rgb = if white { hex(0xd9d5cb) } else { hex(0xb48d62) }.map(|c| c * shade);
            let at = Vec3::new(x + 14.0 * (b.random() - 0.5), y + 14.0 * (b.random() - 0.5), 144.0 + tall * (layer as f32 + 0.5));
            let turn = 3.0 * (b.random() - 0.5);
            b.block(at, Vec3::new(572.0, 476.0, tall - 2.0), turn, Mat { rgb, kind: CARD, rough: 0.82, tile: 260.0, extra: 0.0 });
        }
    }
}

/// A hand pallet truck, forks along +x from the origin.
fn truck(b: &mut Build, wheel: usize) {
    let (red, black) = (plain(0xc93a22, 0.4), plain(0x1d1e20, 0.5));
    for y in [-190.0, 190.0] {
        b.boxed(Vec3::new(0.0, y - 80.0, 38.0), Vec3::new(1150.0, y + 80.0, 86.0), red);
        b.put(wheel, Mat4::from_scale_rotation_translation(Vec3::new(0.4, 0.4, 1.3), Quat::from_rotation_x(FRAC_PI_2), Vec3::new(1010.0, y + 39.0, 40.0)), black);
    }
    b.boxed(Vec3::new(-110.0, -270.0, 38.0), Vec3::new(0.0, 270.0, 150.0), red);
    b.boxed(Vec3::new(-260.0, -85.0, 80.0), Vec3::new(-110.0, 85.0, 400.0), red);
    for y in [-75.0, 15.0] {
        b.put(wheel, Mat4::from_translation(Vec3::new(-185.0, y + 60.0, 100.0)) * Mat4::from_rotation_x(FRAC_PI_2), black);
    }
    let (foot, grip) = (Vec3::new(-185.0, 0.0, 400.0), Vec3::new(-520.0, 0.0, 1150.0));
    b.bar(foot, grip, Vec2::splat(36.0), black);
    let low = foot.lerp(grip, 0.84);
    for y in [-150.0, 150.0] {
        b.bar(low, grip + Vec3::Y * y, Vec2::splat(26.0), black);
    }
    b.bar(grip - Vec3::Y * 160.0, grip + Vec3::Y * 160.0, Vec2::splat(30.0), black);
    b.shade(Vec3::new(450.0, 0.0, 1.5), Vec2::new(1700.0, 760.0), 0.0, 0.6, 0.6);
}

fn warehouse(b: &mut Build, l: &Layout, staged: &Staged) {
    let (behind, across, length) = place::racks(l.half);
    let (back, fore, end, roof) = (behind + RACK_DEPTH + 600.0, across - RACK_DEPTH - 600.0, length + 1500.0, 8200.0);
    b.casts = false;
    b.boxed(Vec3::new(-end, fore, -200.0), Vec3::new(end, back, 0.0), mat(CONCRETE, 0xa9a7a0, 0.55, 1200.0, 0.0));
    let sheet = mat(SHEET, 0xcdd2d6, 0.5, 900.0, 250.0);
    b.block(Vec3::new(0.0, back + 50.0, roof / 2.0), Vec3::new(2.0 * end, 100.0, roof), 0.0, sheet);
    b.block(Vec3::new(0.0, fore - 50.0, roof / 2.0), Vec3::new(2.0 * end, 100.0, roof), 0.0, sheet);
    for x in [-end - 50.0, end + 50.0] {
        b.block(Vec3::new(x, (fore + back) / 2.0, roof / 2.0), Vec3::new(back - fore, 100.0, roof), 90.0, sheet);
    }
    b.boxed(Vec3::new(-end, fore, roof), Vec3::new(end, back, roof + 100.0), glow(0x8b9196, 0.5));
    // Strip lights under the roof, over the aisle and the racks.
    for i in 0..9 {
        for y in [fore + 1700.0, (fore + back) / 2.0 - 1800.0, (fore + back) / 2.0 + 1800.0, back - 1700.0] {
            let x = (i as f32 - 4.0) * 4400.0;
            b.boxed(Vec3::new(x - 900.0, y - 120.0, roof - 60.0), Vec3::new(x + 900.0, y + 120.0, roof), glow(0xf4f7fa, 3.0));
        }
    }
    b.casts = true;
    // The yellow lines of the aisle.
    for y in [behind - 1150.0, across + 1150.0] {
        let at = Mat4::from_scale_rotation_translation(Vec3::new(2.0 * end, 100.0, 1.0), Quat::IDENTITY, Vec3::new(0.0, y, 1.0));
        b.add(QUAD, at, mat(LINE, 0xe0b020, 0.5, 700.0, 0.0), true);
    }

    let pallet = b.mesh(pallet());
    let drum = b.mesh(lathe(&[(0.0, 0.0), (272.0, 0.0), (285.0, 12.0), (285.0, 285.0), (292.0, 296.0), (285.0, 307.0), (285.0, 575.0), (292.0, 586.0), (285.0, 597.0), (285.0, 868.0), (272.0, 880.0), (262.0, 880.0), (262.0, 868.0), (0.0, 868.0)], 36));
    rack(b, behind, RACK_DEPTH, length, pallet, drum);
    rack(b, across, -RACK_DEPTH, length, pallet, drum);

    // Empty pallets and a pallet truck in the aisle, clear of the design.
    b.stand(Vec3::new(-(l.half.x + 1750.0), behind - 2050.0, 0.0), 7.0, |b| {
        for i in 0..4 {
            b.put(pallet, Mat4::from_rotation_translation(Quat::from_rotation_z(0.03 * (i % 2) as f32 - 0.015 * i as f32), Vec3::Z * 144.0 * i as f32), mat(WOOD, 0xc4a373, 0.7, 420.0, 0.0));
        }
        b.shade(Vec3::Z * 1.5, Vec2::new(1460.0, 1260.0), 0.0, 0.75, 0.72);
    });
    let wheel = b.mesh(lathe(&[(0.0, -30.0), (86.0, -30.0), (100.0, -18.0), (100.0, 18.0), (86.0, 30.0), (0.0, 30.0)], 24));
    b.stand(Vec3::new(l.half.x + 2100.0, behind - 1750.0, 0.0), 205.0, |b| truck(b, wheel));

    if let Some(at) = staged.person_at() {
        b.person = true;
        b.stand(at - l.origin, 18.0, |b| {
            b.put(PERSON, Mat4::IDENTITY, mat(FIGURE, 0xf2f2f0, 0.75, 60.0, 0.0));
            b.shade(Vec3::new(8.0, 10.0, 1.5), Vec2::new(680.0, 520.0), 0.0, 0.6, 0.3);
        });
        b.person = false;
    }
}

/// The noise every material is drawn from, 256 px square and tiling, with its smaller copies: broad blotches, a fine grain,
/// streaks along u, and scattered specks.
pub(crate) fn detail() -> Vec<Vec<u8>> {
    const N: usize = 256;
    fn lattice(x: i32, y: i32, period: (i32, i32), seed: u32) -> f32 {
        let (x, y) = (x.rem_euclid(period.0) as u32, y.rem_euclid(period.1) as u32);
        let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77) ^ seed.wrapping_mul(0xc2b2_ae3d);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
        ((h ^ (h >> 15)) >> 8) as f32 / (1 << 24) as f32
    }
    // Smooth noise of `period` cells across the tile.
    fn noise(u: f32, v: f32, period: (i32, i32), seed: u32) -> f32 {
        let (x, y) = (u * period.0 as f32, v * period.1 as f32);
        let (ix, iy) = (x.floor(), y.floor());
        let (fx, fy) = (x - ix, y - iy);
        let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let at = |dx: i32, dy: i32| lattice(ix as i32 + dx, iy as i32 + dy, period, seed);
        let (a, b) = (at(0, 0) + (at(1, 0) - at(0, 0)) * sx, at(0, 1) + (at(1, 1) - at(0, 1)) * sx);
        a + (b - a) * sy
    }
    fn layered(u: f32, v: f32, period: (i32, i32), octaves: u32, seed: u32) -> f32 {
        let (mut sum, mut total, mut gain) = (0.0, 0.0, 1.0);
        for o in 0..octaves {
            sum += gain * noise(u, v, (period.0 << o, period.1 << o), seed + o);
            total += gain;
            gain *= 0.55;
        }
        sum / total
    }
    let stretch = |value: f32, by: f32| ((value - 0.5) * by + 0.5).clamp(0.0, 1.0);
    let mut level = vec![0_u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
            // The grain of wood wanders a little.
            let wander = 0.02 * (noise(u, v, (3, 3), 91) - 0.5);
            let texel = [
                stretch(layered(u, v, (6, 6), 5, 1), 2.1),
                stretch(layered(u, v, (28, 28), 3, 11), 2.0),
                stretch(layered(u, v + wander, (2, 64), 2, 23), 2.0),
                ((noise(u, v, (72, 72), 37) - 0.74) * 6.0).clamp(0.0, 1.0),
            ];
            level[(y * N + x) * 4..][..4].copy_from_slice(&texel.map(|c| (c * 255.0) as u8));
        }
    }
    let mut levels = vec![level];
    let mut n = N;
    while n > 1 {
        let from = levels.last().unwrap();
        let half = n / 2;
        let mut next = vec![0_u8; half * half * 4];
        for y in 0..half {
            for x in 0..half {
                for c in 0..4 {
                    let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(dx, dy)| from[((2 * y + dy) * n + 2 * x + dx) * 4 + c] as u32).sum();
                    next[(y * half + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push(next);
        n = half;
    }
    levels
}
