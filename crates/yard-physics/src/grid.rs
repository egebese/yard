//! Parts cut into boxes that follow their flat faces, and the equations of one box.

use std::collections::HashMap;

use glam::DVec3;
use yard_kernel::Piece;
use yard_model::Printing;

use crate::bounds;
use crate::plastic::{Inside, Mat};

/// Less of a box than this filled counts as air.
const FILLED: f64 = 0.3;

/// A box that is solid all through.
pub const EIGHTHS: u8 = 8;

/// The corners of a box, as multiples of its half size.
pub const CORNERS: [[f64; 3]; 8] = [[-1., -1., -1.], [1., -1., -1.], [-1., 1., -1.], [1., 1., -1.], [-1., -1., 1.], [1., -1., 1.], [-1., 1., 1.], [1., 1., 1.]];

/// A box-shaped element: 8 corners with 3 displacements each, and 9 inner bending modes that are solved for right away. Without them thin boards would come out far too stiff.
pub struct Element {
    pub stiffness: Mat<24, 24>,
    /// Per corner, strain from the displacements.
    pub strain: Vec<Mat<6, 24>>,
}

impl Element {
    pub fn new(size: DVec3, d: &Mat<6, 6>) -> Element {
        let half = size / 2.0;
        // Strain at a point from corner displacements and inner modes: 6 x 33.
        let strain = |p: [f64; 3]| -> Mat<6, 33> {
            let mut b = [[0.0; 33]; 6];
            let mut fill = |at: usize, [x, y, z]: [f64; 3]| {
                b[0][at] = x;
                b[1][at + 1] = y;
                b[2][at + 2] = z;
                (b[3][at], b[3][at + 1]) = (y, x);
                (b[4][at + 1], b[4][at + 2]) = (z, y);
                (b[5][at], b[5][at + 2]) = (z, x);
            };
            for (n, c) in CORNERS.iter().enumerate() {
                let f = |i: usize| 1.0 + c[i] * p[i];
                fill(n * 3, [c[0] * f(1) * f(2) / 8.0 / half.x, c[1] * f(0) * f(2) / 8.0 / half.y, c[2] * f(0) * f(1) / 8.0 / half.z]);
            }
            for i in 0..3 {
                let mut slope = [0.0; 3];
                slope[i] = -2.0 * p[i] / half[i];
                fill(24 + i * 3, slope);
            }
            b
        };
        let gauss = 1.0 / 3f64.sqrt();
        let weight = half.x * half.y * half.z;
        let mut k = vec![[0.0; 33]; 33];
        for c in CORNERS {
            let b = strain(c.map(|v| v * gauss));
            let db: Mat<6, 33> = std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|m| d[i][m] * b[m][j]).sum()));
            for (i, row) in k.iter_mut().enumerate() {
                for (j, v) in row.iter_mut().enumerate() {
                    *v += weight * (0..6).map(|m| b[m][i] * db[m][j]).sum::<f64>();
                }
            }
        }
        // Eliminates the inner modes; `k[mode][corner]` then tells how each follows from the corners.
        for p in 24..33 {
            let pivot = k[p][p];
            let row = k[p].map(|v| v / pivot);
            for (i, other) in k.iter_mut().enumerate() {
                let f = other[p];
                if i != p && f != 0.0 {
                    other.iter_mut().zip(row).for_each(|(v, r)| *v -= f * r);
                }
            }
            k[p] = row;
        }
        let bent = CORNERS
            .iter()
            .map(|c| {
                let b = strain(*c);
                std::array::from_fn(|i| std::array::from_fn(|j| b[i][j] - (24..33).map(|m| b[i][m] * k[m][j]).sum::<f64>()))
            })
            .collect();
        Element { stiffness: std::array::from_fn(|i| std::array::from_fn(|j| k[i][j])), strain: bent }
    }
}

pub type Slopes = [[[f64; 6]; 8]; 8];

/// For each two corners of a box, how the slopes of what they carry go together over it: along x, y, z, and crosswise as xy, yz, zx.
pub fn slopes(size: DVec3) -> Slopes {
    let half = size / 2.0;
    let gauss = 1.0 / 3f64.sqrt();
    let mut out = [[[0.0; 6]; 8]; 8];
    for p in CORNERS.map(|c| c.map(|v| v * gauss)) {
        let slope = CORNERS.map(|c| {
            let f = |i: usize| 1.0 + c[i] * p[i];
            [c[0] * f(1) * f(2) / 8.0 / half.x, c[1] * f(0) * f(2) / 8.0 / half.y, c[2] * f(0) * f(1) / 8.0 / half.z]
        });
        for (a, [ax, ay, az]) in slope.iter().enumerate() {
            for (b, [bx, by, bz]) in slope.iter().enumerate() {
                let own = [ax * bx, ay * by, az * bz, ax * by + ay * bx, ay * bz + az * by, az * bx + ax * bz];
                out[a][b].iter_mut().zip(own).for_each(|(sum, v)| *sum += v * half.element_product());
            }
        }
    }
    out
}

/// The flat faces of parts across each axis: where boxes had best end.
pub struct Faces([Vec<Face>; 3]);

struct Face {
    at: f64,
    area: f64,
    /// How thick the skin is that ends here; `None` at the outside itself.
    skin: Option<f64>,
}

impl Faces {
    pub fn new(parts: &[&Piece], insides: &[Option<Inside>], printing: &Printing) -> Faces {
        let mut faces: [Vec<Face>; 3] = Default::default();
        for (p, inside) in parts.iter().zip(insides) {
            let mut flat: [HashMap<(i64, bool), f64>; 3] = Default::default();
            let (props, n, idx) = p.solid.to_mesh_f64();
            for t in idx.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| DVec3::from_slice(&props[i as usize * n..]));
                let cross = (b - a).cross(c - a);
                if let Some(i) = (0..3).find(|i| cross[*i].abs() > 0.9999 * cross.length()) {
                    *flat[i].entry(((a[i] * 1000.0).round() as i64, cross[i] > 0.0)).or_default() += cross.length();
                }
            }
            for (axis, (all, own)) in faces.iter_mut().zip(flat).enumerate() {
                for ((at, out), area) in own {
                    let at = at as f64 / 1000.0;
                    all.push(Face { at, area, skin: None });
                    if inside.is_some() {
                        let up = p.bed.map_or(DVec3::Z, |bed| bed.inverse() * DVec3::Z)[axis] * if out { 1.0 } else { -1.0 };
                        let deep = if up > 0.99 {
                            printing.top
                        } else if up < -0.99 {
                            printing.bottom
                        } else {
                            printing.side
                        };
                        all.push(Face { at: if out { at - deep } else { at + deep }, area: 0.5 * area, skin: Some(deep) });
                    }
                }
            }
        }
        for axis in &mut faces {
            axis.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.at.total_cmp(&b.at)));
        }
        Faces(faces)
    }

    /// Where to cut for boxes of about the size `step`: at the biggest faces first, and evenly in between.
    pub fn lines(&self, span: [DVec3; 2], step: DVec3) -> [Vec<f64>; 3] {
        std::array::from_fn(|i| cuts(&self.0[i], [span[0][i], span[1][i]], step[i]))
    }
}

fn cuts(faces: &[Face], span: [f64; 2], step: f64) -> Vec<f64> {
    let mut at = vec![span[0], span[1]];
    for f in faces.iter().filter(|f| f.at > span[0] && f.at < span[1]) {
        // How near another cut may be. Kept in order, so only the two beside it matter.
        let room = f.skin.map_or(step / 3.0, |deep| (step / 3.0).min(0.6 * deep));
        let next = at.partition_point(|q| *q < f.at).clamp(1, at.len() - 1);
        if f.at - at[next - 1] > room && at[next] - f.at > room {
            at.insert(next, f.at);
        }
    }
    let mut out = vec![at[0]];
    for w in at.windows(2) {
        let n = ((w[1] - w[0]) / step).ceil().max(1.0) as usize;
        out.extend((1..=n).map(|i| w[0] + (w[1] - w[0]) * i as f64 / n as f64));
    }
    out
}

pub struct Cell {
    pub at: [usize; 3],
    /// Index into the loaded pieces.
    pub piece: usize,
    pub filled: f64,
    /// The share of it that is solid plastic, in steps of an eighth; the rest is infill.
    pub skin: u8,
}

pub struct Grid {
    pub lines: [Vec<f64>; 3],
    pub cells: Vec<Cell>,
    /// The cell in each box of the grid.
    index: Vec<u32>,
}

const AIR: u32 = u32::MAX;

impl Grid {
    pub fn counts(lines: &[Vec<f64>; 3]) -> [usize; 3] {
        [0, 1, 2].map(|i| lines[i].len() - 1)
    }

    fn slot(&self, [x, y, z]: [usize; 3]) -> usize {
        let [nx, ny, _] = Self::counts(&self.lines);
        x + nx * (y + ny * z)
    }

    pub fn cell(&self, at: [usize; 3]) -> Option<usize> {
        let i = self.index[self.slot(at)];
        (i != AIR).then_some(i as usize)
    }

    /// The box next to `at` along `axis`, if it is filled.
    pub fn beside(&self, at: [usize; 3], axis: usize, up: bool) -> Option<usize> {
        let mut to = at;
        to[axis] = if up { at[axis] + 1 } else { at[axis].checked_sub(1)? };
        if to[axis] >= Self::counts(&self.lines)[axis] { None } else { self.cell(to) }
    }

    pub fn size(&self, at: [usize; 3]) -> DVec3 {
        DVec3::from([0, 1, 2].map(|i| self.lines[i][at[i] + 1] - self.lines[i][at[i]]))
    }

    pub fn point(&self, node: [usize; 3]) -> DVec3 {
        DVec3::from([0, 1, 2].map(|i| self.lines[i][node[i]]))
    }

    /// Cuts the parts into boxes of about the size `step`. `insides` has where each is infill.
    pub fn new(parts: &[&Piece], insides: &[Option<Inside>], printing: &Printing, span: [DVec3; 2], step: DVec3) -> Grid {
        Self::filled(parts, insides, Faces::new(parts, insides, printing).lines(span, step))
    }

    /// The boxes between `lines` that the parts fill.
    pub fn filled(parts: &[&Piece], insides: &[Option<Inside>], lines: [Vec<f64>; 3]) -> Grid {
        let [nx, ny, nz] = Self::counts(&lines);
        // How much of each box is filled, from the lengths of four upright lines through it inside each part.
        let mut best: Vec<(f64, f64, u32)> = vec![(0.0, 0.0, 0); nx * ny * nz];
        let mut column = vec![0.0; nz];
        for (which, p) in parts.iter().enumerate() {
            let Some([lo, hi]) = bounds(&p.solid) else {
                continue;
            };
            for y in (0..ny).filter(|y| lines[1][y + 1] > lo.y && lines[1][*y] < hi.y) {
                for x in (0..nx).filter(|x| lines[0][x + 1] > lo.x && lines[0][*x] < hi.x) {
                    column.fill(0.0);
                    // Off the middle, so no line runs along an edge between triangles.
                    for (u, v) in [(0.2487, 0.2613), (0.7391, 0.2519), (0.2571, 0.7433), (0.7523, 0.7467)] {
                        let at = |l: &[f64], i: usize, f: f64| l[i] + (l[i + 1] - l[i]) * f;
                        let (px, py) = (at(&lines[0], x, u), at(&lines[1], y, v));
                        let mut z: Vec<f64> = p.solid.ray_cast([px, py, lo.z - 1.0], [px, py, hi.z + 1.0]).iter().map(|h| h.position[2]).collect();
                        z.sort_by(f64::total_cmp);
                        for inside in z.as_chunks::<2>().0 {
                            for (k, sum) in column.iter_mut().enumerate() {
                                *sum += (lines[2][k + 1].min(inside[1]) - lines[2][k].max(inside[0])).max(0.0) / 4.0;
                            }
                        }
                    }
                    for (k, len) in column.iter().enumerate().filter(|(_, len)| **len > 0.0) {
                        let share = len / (lines[2][k + 1] - lines[2][k]);
                        let b = &mut best[x + nx * (y + ny * k)];
                        b.0 += share;
                        if share > b.1 {
                            (b.1, b.2) = (share, which as u32);
                        }
                    }
                }
            }
        }
        let mut cells = Vec::new();
        let index = best
            .iter()
            .enumerate()
            .map(|(i, (all, _, piece))| {
                if *all < FILLED {
                    return AIR;
                }
                let (at, filled) = ([i % nx, i / nx % ny, i / nx / ny], all.min(1.0));
                let skin = insides[*piece as usize].as_ref().map_or(EIGHTHS, |inside| {
                    let place = |i: usize, f: f64| lines[i][at[i]] + (lines[i][at[i] + 1] - lines[i][at[i]]) * f;
                    const AT: [f64; 4] = [0.13, 0.38, 0.62, 0.87];
                    let sparse = AT.iter().flat_map(|x| AT.iter().flat_map(move |y| AT.iter().map(move |z| [*x, *y, *z]))).filter(|f| inside.sparse(DVec3::from([0, 1, 2].map(|i| place(i, f[i]))))).count();
                    ((1.0 - sparse as f64 / 64.0 / filled).max(0.0) * EIGHTHS as f64).round() as u8
                });
                cells.push(Cell { at, piece: *piece as usize, filled, skin });
                cells.len() as u32 - 1
            })
            .collect();
        Grid { lines, cells, index }
    }
}

pub fn corner(at: [usize; 3], n: usize) -> [usize; 3] {
    [at[0] + (n & 1), at[1] + (n >> 1 & 1), at[2] + (n >> 2)]
}
