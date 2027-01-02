//! What a point of a part is made of: wood and metal are the same all through, a print is a skin of solid layers around infill.

use glam::{DMat3, DQuat, DVec3};
use manifold3d::{CrossSection, JoinType, Manifold};
use yard_model::{Break, Infill, Material, Printing};

use crate::{bounds, moved};

pub type Mat<const R: usize, const C: usize> = [[f64; C]; R];

/// Sideways shrinking when stretched, about right for plastics, wood and metal.
const POISSON: f64 = 0.33;
/// mm around a point whose mean stress says whether it breaks there: a peak smaller than that breaks no plastic. Along the layers and, as they part more suddenly, across them.
/// That is the theory of critical distances, and why a bar bears more when bent than when pulled (`STRENGTH.md`).
pub const REACH: [f64; 2] = [2.0, 1.0];
/// How much of the pull that parts two layers they take when slid along each other: von Mises, 1/√3.
const SHEAR: f64 = 0.577;

/// How much of what a solid piece stands a skin of `thick` mm does that has infill behind it: thin ones peel off and buckle. From bending bars and tubes (`STRENGTH.md`).
fn skin(thick: f64) -> f64 {
    0.72 + 0.28 * ((thick - 0.87) / (2.4 - 0.87)).clamp(0.0, 1.0)
}

/// Stiffness as seen from the world of a material with its own axes `turn`ed (xx, yy, zz, xy, yz, zx; shear as angles).
fn turned(own: &Mat<6, 6>, turn: DQuat) -> Mat<6, 6> {
    let r = DMat3::from_quat(turn).transpose().to_cols_array_2d();
    const PAIRS: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (0, 1), (1, 2), (2, 0)];
    // `r[a][k]`: how much of the material's axis k lies along the world's axis a.
    let t: Mat<6, 6> = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let ((a, b), (k, l)) = (PAIRS[i], PAIRS[j]);
            let one = r[a][k] * r[b][l];
            if k == l { one } else { one + r[a][l] * r[b][k] }
        })
    });
    let half: Mat<6, 6> = std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|m| t[i][m] * own[m][j]).sum()));
    std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|m| half[i][m] * t[j][m]).sum()))
}

fn shear(e: f64) -> f64 {
    e / (2.0 * (1.0 + POISSON))
}

/// Something that is the same every way within its layers, with Young's moduli along and across them.
fn stacked(along: f64, across: f64) -> Mat<6, 6> {
    let (side, through) = (-POISSON / along, -POISSON / along.max(across));
    let m = DMat3::from_cols_array(&[1.0 / along, side, through, side, 1.0 / along, through, through, through, 1.0 / across]).inverse().to_cols_array_2d();
    let mut own = [[0.0; 6]; 6];
    for (i, row) in m.iter().enumerate() {
        own[i][..3].copy_from_slice(row);
    }
    (own[3][3], own[4][4], own[5][5]) = (shear(along), shear(across), shear(across));
    own
}

/// Infill in its own axes, x and y along the walls of a grid: thin plates standing on the bed, or the same every way. Checked against single cells worked out in full (`STRENGTH.md`).
fn sparse(pattern: Infill, r: f64, along: f64, across: f64) -> Mat<6, 6> {
    let even = 0.3 * r + 0.7 * r.powi(3);
    // Stretched one way in the layers, both ways, and slid: shares of a plate's stiffness.
    let [one, both, slid] = match pattern {
        Infill::Even => return stacked(even * along, even * across),
        Infill::Grid => [0.5 * r, 0.0, 0.2 * r.powi(3) * shear(1.0)],
        Infill::Triangles => [0.375 * r, 0.125 * r, 0.125 * r],
    };
    let plate = 1.0 / (1.0 - POISSON * POISSON);
    let (e, up) = (plate * along, plate * across.min(along));
    let mut own = [[0.0; 6]; 6];
    (own[0][0], own[1][1], own[2][2]) = (one * e, one * e, 0.92 * r * up);
    (own[0][1], own[1][0], own[3][3]) = (both * e, both * e, slid * e);
    for i in 0..2 {
        (own[i][2], own[2][i]) = (POISSON * 0.46 * r * up, POISSON * 0.46 * r * up);
        own[4 + i][4 + i] = 0.5 * r * shear(across);
    }
    own
}

/// What a part is made of, seen from the world's axes.
#[derive(Clone)]
pub struct Stuff {
    /// From the infill's axes to the world's; its z is across the layers.
    turn: DMat3,
    solid: Mat<6, 6>,
    core: Mat<6, 6>,
    /// MPa along the layers, across them and sliding them: of a poor print, and of a good one.
    takes: [[f64; 3]; 2],
    /// `None` when it is not layered.
    pattern: Option<Infill>,
    density: f64,
}

/// How far a stress is towards giving way, for a poor print and for a good one, and how the poor one goes.
pub type Used = ([f64; 2], Break);

impl Stuff {
    pub fn new(m: &Material, bed: Option<DQuat>, printing: &Printing) -> Stuff {
        let (poor, good) = (m.strength * (1.0 - m.spread), m.strength * (1.0 + m.spread));
        let Some((bed, layers)) = bed.zip(m.layers) else {
            let same = stacked(m.stiffness, m.stiffness);
            return Stuff { turn: DMat3::IDENTITY, solid: same, core: same, takes: [[poor; 3], [good; 3]], pattern: None, density: 1.0 };
        };
        let across = |sign: f64| layers.strength * (1.0 + sign * layers.spread);
        let turn = bed.inverse() * DQuat::from_rotation_z(std::f64::consts::FRAC_PI_4);
        let density = if printing.infill >= SOLID { 1.0 } else { (printing.infill as f64 / 100.0).max(0.01) };
        let skin = if density < 1.0 { skin(printing.side) } else { 1.0 };
        Stuff {
            turn: DMat3::from_quat(turn),
            solid: turned(&stacked(m.stiffness, layers.stiffness), turn),
            core: turned(&sparse(printing.pattern, density, m.stiffness, layers.stiffness), turn),
            takes: [(poor, across(-1.0)), (good, across(1.0))].map(|(along, across)| [along, across, SHEAR * across]).map(|t| t.map(|v| skin * v)),
            pattern: Some(printing.pattern),
            density,
        }
    }

    pub fn layered(&self) -> bool {
        self.pattern.is_some()
    }

    /// The stiffness of a box of which `skin` is solid.
    pub fn mix(&self, skin: f64) -> Mat<6, 6> {
        std::array::from_fn(|i| std::array::from_fn(|j| skin * self.solid[i][j] + (1.0 - skin) * self.core[i][j]))
    }

    /// How much plastic is in a box of which `skin` is solid, as a share of a full one.
    pub fn full(&self, skin: f64) -> f64 {
        skin + (1.0 - skin) * self.density
    }

    /// The stresses that a strain puts into the skin and into the infill.
    pub fn stresses(&self, strain: &[f64; 6]) -> [[f64; 6]; 2] {
        [&self.solid, &self.core].map(|d| std::array::from_fn(|i| (0..6).map(|j| d[i][j] * strain[j]).sum()))
    }

    /// MPa in the plastic itself, from the mean stress of the skin or of the infill as if that were spread over the whole.
    pub fn stress(&self, mean: &[f64; 6], core: bool) -> f64 {
        equivalent(mean) / if core { self.density } else { 1.0 }
    }

    /// `around` a point: the mean stress within `REACH[0]` and within `REACH[1]` of it.
    pub fn used(&self, around: &[[f64; 6]; 2], core: bool) -> Used {
        let Some(pattern) = self.pattern else {
            let s = equivalent(&around[1]);
            return (self.takes.map(|t| s / t[0]), Break::Through);
        };
        let own = |[x, y, z, xy, yz, zx]: [f64; 6]| (self.turn.transpose() * DMat3::from_cols_array(&[x, xy, zx, xy, y, yz, zx, yz, z]) * self.turn).to_cols_array_2d();
        let [[x, xy, _], [_, y, _], _] = own(around[0]);
        let [_, _, [zx, yz, z]] = own(around[1]);
        let (apart, slide) = (z.max(0.0), zx.hypot(yz));
        if !core {
            let s = equivalent(&around[0]);
            let both = self.takes.map(|t| (s / t[0], (apart / t[1]).hypot(slide / t[2])));
            return (both.map(|(a, b)| a.max(b)), if both[0].1 > both[0].0 { Break::Layers } else { Break::Through });
        }
        // What the walls of the infill carry, as if it were spread over the whole.
        let r = self.density;
        let flat = equivalent(&[x, y, 0.0, xy, 0.0, 0.0]);
        let even = 0.28 * r + 0.35 * r.powi(3);
        let (along, up, slid) = match pattern {
            Infill::Even => (flat / even, even, even),
            Infill::Grid => (x.abs().max(y.abs()) / (0.5 * r) + xy.abs() / (0.15 * r * r), 0.92 * r, 0.5 * r),
            Infill::Triangles => (flat / (0.33 * r), 0.92 * r, 0.5 * r),
        };
        (self.takes.map(|t| (along / t[0]).max((apart / up / t[1]).hypot(slide / slid / t[2]))), Break::Infill)
    }
}

/// A stress state as one number (von Mises).
fn equivalent([x, y, z, xy, yz, zx]: &[f64; 6]) -> f64 {
    (((x - y).powi(2) + (y - z).powi(2) + (z - x).powi(2)) / 2.0 + 3.0 * (xy * xy + yz * yz + zx * zx)).sqrt()
}

/// From this many percent on, slicers lay solid lines.
const SOLID: u32 = 95;

/// Where a print is infill, layer by layer.
pub struct Inside {
    turn: DQuat,
    base: f64,
    thick: f64,
    layers: Vec<Strips>,
    /// mm³ of the part that is infill.
    pub volume: f64,
}

/// Grams of plastic that a printed part takes, without supports.
pub fn grams(solid: &Manifold, m: &Material, bed: DQuat, p: &Printing) -> f64 {
    let empty = Inside::new(solid, bed, p).map_or(0.0, |inside| inside.volume * (1.0 - p.infill as f64 / 100.0));
    (solid.volume() - empty) / 1000.0 * m.density
}

/// Slices looked at, at most: finer than the skin is thick for anything that fits a printer.
const SLICES: f64 = 400.0;

impl Inside {
    /// `None` when it is solid all through.
    pub fn new(solid: &Manifold, turn: DQuat, p: &Printing) -> Option<Inside> {
        if p.infill >= SOLID {
            return None;
        }
        let stood = moved(solid, glam::DMat4::from_quat(turn));
        let [lo, hi] = bounds(&stood)?;
        let thick = ((hi.z - lo.z) / SLICES).max(0.2);
        let count = ((hi.z - lo.z) / thick).ceil() as i64;
        let cuts: Vec<CrossSection> = (0..count).map(|k| stood.slice_to_cross_section(lo.z + (k as f64 + 0.5) * thick)).collect();
        let steps = |deep: f64| (deep / thick).round().max(1.0) as i64;
        let (over, under) = (steps(p.top), steps(p.bottom));
        let mut volume = 0.0;
        let layers: Vec<Strips> = (0..count)
            .map(|k| {
                let mut core = cuts[k as usize].offset(-p.side, JoinType::Miter, 2.0, 0);
                for to in [k + over, k + (over + 1) / 2, k - under, k - (under + 1) / 2] {
                    match usize::try_from(to).ok().and_then(|to| cuts.get(to)) {
                        Some(cut) if !core.is_empty() => core = core.intersection(cut),
                        _ => return Strips::default(),
                    }
                }
                volume += core.area() * thick;
                Strips::new(&core.to_polygons())
            })
            .collect();
        layers.iter().any(|l| !l.edges.is_empty()).then_some(Inside { turn, base: lo.z, thick, layers, volume })
    }

    pub fn sparse(&self, p: DVec3) -> bool {
        let q = self.turn * p;
        let k = (q.z - self.base) / self.thick;
        if k < 0.0 {
            return false;
        }
        self.layers.get(k as usize).is_some_and(|l| l.within(q.x, q.y))
    }
}

/// Polygons cut into strips, so that asking whether a point is within looks only at the edges beside it.
#[derive(Default)]
struct Strips {
    from: f64,
    high: f64,
    /// The edges in each strip, from one point to the next.
    edges: Vec<Vec<[[f64; 2]; 2]>>,
}

impl Strips {
    fn new(loops: &[Vec<[f64; 2]>]) -> Strips {
        let points = || loops.iter().flatten().map(|p| p[1]);
        let (from, to) = (points().fold(f64::INFINITY, f64::min), points().fold(f64::NEG_INFINITY, f64::max));
        if from >= to || !from.is_finite() {
            return Strips::default();
        }
        let count = points().count().div_ceil(4).clamp(1, 512);
        let high = (to - from) / count as f64;
        let mut edges = vec![Vec::new(); count];
        for l in loops {
            for (i, b) in l.iter().enumerate() {
                let a = l[(i + l.len() - 1) % l.len()];
                let strip = |y: f64| (((y - from) / high) as usize).min(count - 1);
                for s in &mut edges[strip(a[1].min(b[1]))..=strip(a[1].max(b[1]))] {
                    s.push([a, *b]);
                }
            }
        }
        Strips { from, high, edges }
    }

    fn within(&self, x: f64, y: f64) -> bool {
        if y < self.from {
            return false;
        }
        let crossed = |[a, b]: &&[[f64; 2]; 2]| (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0];
        self.edges.get(((y - self.from) / self.high) as usize).is_some_and(|edges| edges.iter().filter(crossed).count() % 2 == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Young's modulus along the world's x.
    fn pulled(c: &Mat<6, 6>) -> f64 {
        let mut m = *c;
        let mut e = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        for i in 0..6 {
            let pivot = m[i][i];
            m[i].iter_mut().for_each(|v| *v /= pivot);
            e[i] /= pivot;
            let row = m[i];
            for j in (0..6).filter(|j| *j != i) {
                let f = m[j][i];
                m[j].iter_mut().zip(row).for_each(|(v, r)| *v -= f * r);
                e[j] -= f * e[i];
            }
        }
        1.0 / e[0]
    }

    #[test]
    fn layers_are_as_stiff_whichever_way_they_are_turned() {
        let own = stacked(2600.0, 1500.0);
        let onto_x = DQuat::from_rotation_arc(DVec3::Z, DVec3::X);
        assert!((pulled(&own) - 2600.0).abs() < 1e-6 && (pulled(&turned(&own, onto_x)) - 1500.0).abs() < 1e-6);
        // At 45°: 4/E = 1/E1 + 1/E3 + 1/G - 2ν/E1.
        let slant = DQuat::from_rotation_arc(DVec3::Z, DVec3::new(1.0, 0.0, 1.0).normalize());
        let want = 4.0 / (1.0 / 2600.0 + 1.0 / 1500.0 + 1.0 / shear(1500.0) - 2.0 * POISSON / 2600.0);
        assert!((pulled(&turned(&own, slant)) - want).abs() < 1e-6 * want);
    }

    #[test]
    fn strips_know_what_is_within() {
        let square = |c: f64, r: f64| vec![[c - r, c - r], [c + r, c - r], [c + r, c + r], [c - r, c + r]];
        let mut hole = square(5.0, 2.0);
        hole.reverse();
        let s = Strips::new(&[square(5.0, 5.0), hole, square(20.0, 1.0)]);
        for (x, y, want) in [(1.0, 5.0, true), (5.0, 5.0, false), (9.0, 1.0, true), (5.0, 8.0, true), (12.0, 5.0, false), (20.0, 20.5, true), (20.0, 15.0, false), (1.0, -1.0, false), (1.0, 30.0, false)] {
            assert_eq!(s.within(x, y), want, "{x} {y}");
        }
        assert!(!Strips::new(&[]).within(0.0, 0.0));
    }

    /// The simple formulas against single cells of infill worked out in full: shares of the plastic's stiffness.
    #[test]
    fn infill_is_as_stiff_as_its_cells() {
        let at_45 = DQuat::from_rotation_z(std::f64::consts::FRAC_PI_4);
        let up = DQuat::from_rotation_arc(DVec3::Z, DVec3::X);
        for (pattern, density, along, slant, across) in [
            (Infill::Grid, 0.15, 0.081, 0.001, 0.144),
            (Infill::Grid, 0.25, 0.135, 0.005, 0.234),
            (Infill::Grid, 0.4, 0.218, 0.021, 0.36),
            (Infill::Even, 0.15, 0.048, 0.048, 0.048),
            (Infill::Even, 0.25, 0.089, 0.089, 0.089),
            (Infill::Even, 0.6, 0.335, 0.335, 0.335),
        ] {
            let own = sparse(pattern, density, 1.0, 1.0);
            for (got, want) in [(pulled(&own), along), (pulled(&turned(&own, at_45)), slant), (pulled(&turned(&own, up)), across)] {
                assert!((got - want).abs() < 0.12 * want + 0.001, "{pattern:?} {density}: {got}, not {want}");
            }
        }
    }
}
