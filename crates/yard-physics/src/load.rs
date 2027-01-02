//! Bends objects under a weight and says what they may carry: linear finite elements on a grid of boxes, with printed parts as they are printed.
//! `STRENGTH.md` has the method, the standard behind the rating and what both were checked against.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use faer::prelude::Solve;
use faer::sparse::linalg::solvers::{Llt, SymbolicLlt};
use faer::sparse::{SparseColMat, Triplet};
use faer::{Col, Side};
use glam::{DQuat, DVec3};
use yard_kernel::{Bore, Piece, Result};
use yard_model::{Allowed, Break, Doc, Env, Lasts, LoadField, LoadPart, LoadRequest, LoadResult, MATERIALS, Material, MeshData, Op, Pick, Printing, Proof, Screw, Slipped, Stakes, Try, euler};

use crate::grid::{CORNERS, EIGHTHS, Element, Faces, Grid, corner};
use crate::plastic::{Inside, REACH, Stuff, Used};
use crate::{G, bail, bounds, chosen};

/// Boxes the parts are cut into: enough for a few per cent, few enough for a second or two.
pub const BOXES: f64 = 22_000.0;
/// For comparing, and for seeing whether finer boxes change the answer.
pub const FEWER: f64 = 7_000.0;
/// Enough to see about where something leans on its wall, which takes many tries: each finer grid then starts from that.
pub const SKETCH: f64 = 2_000.0;
/// Holes up to this wide take screws.
const WIDEST_SCREW: f64 = 12.0;
/// What leans on the wall is found when another try changes nothing by more than this share.
const SETTLED: f64 = 0.005;
/// Boxes this many times bigger than would do for a single block say nothing about it any more.
const COARSE: f64 = 6.0;
/// Slender parts bow out before the weight that would do it to perfectly straight ones: only this share of that counts.
const STRAIGHT: f64 = 1.0 / 3.0;
/// Further than this share of its size a thing must not bend: it would no longer be what was worked out.
const TOO_FAR: f64 = 0.05;

/// What stays the same whatever the parts are made of.
pub struct Test<'a> {
    pub pieces: &'a [Piece],
    pub parts: Vec<&'a Piece>,
    pub req: &'a LoadRequest,
    pub toward: DVec3,
    pub span: [DVec3; 2],
    pub volume: f64,
    pub screws: Vec<Bore>,
}

/// What the parts are made of and how they are printed.
#[derive(Clone)]
pub struct Made {
    pub materials: Vec<Material>,
    pub beds: Vec<Option<DQuat>>,
    pub printing: Printing,
}

/// The equations of a test, ready for weights.
pub struct Model {
    /// No other model has it; `soften` makes it another one.
    id: usize,
    pub step: f64,
    pub grid: Grid,
    pub stuffs: Vec<Stuff>,
    elements: HashMap<Kind, Element>,
    pub reached: Vec<bool>,
    pub corners: Vec<[usize; 8]>,
    pub nodes: Vec<[usize; 3]>,
    /// Where each node's three unknowns start; `None` where it is held.
    pub unknown: Vec<Option<usize>>,
    pub held: Vec<DVec3>,
    /// Nodes whose stress means something: not next to a held one.
    judged: Vec<bool>,
    /// The share of its stiffness that each box has: all of it, but where a shape is being looked for.
    pub stands: Vec<f64>,
    matrix: SparseColMat<usize, f64>,
    symbolic: SymbolicLlt<usize>,
    wall: Vec<Leaning>,
    /// N/mm that a node at the wall is pushed back with.
    hard: f64,
    /// The outsides that meet the weight first.
    pub open: Vec<usize>,
    axis: usize,
    from_above: bool,
}

/// Something at each node, apart for each part that meets there.
type Nodal<T> = HashMap<(usize, usize), T>;

/// The nodes held still, and the side that only pushes back: its axis, and whether it is the upper one.
type Holds = (HashSet<[usize; 3]>, Option<(usize, bool)>);

/// Boxes of one size, material and share of skin are alike.
type Kind = ([i64; 3], usize, u8);

pub struct Bent {
    pub shift: Vec<DVec3>,
    used: Nodal<Used>,
    /// MPa in the plastic there: of the skin, where there is one.
    stress: Nodal<f64>,
    /// The places at the wall, and whether they lean on it.
    pub leans: Vec<(DVec3, bool)>,
    /// The solved equations of just that, for more loads on them.
    pub solver: Option<Arc<Solver>>,
}

/// Equations solved for whatever leans on the wall. Finding it is most of the work of a test.
pub struct Solver {
    /// The model it is of.
    model: usize,
    leans: Vec<bool>,
    pub factor: Llt<usize, f64>,
}

/// What Lanczos' method finds of what some forces do to a model: a small matrix with numbers only on its diagonal and `beside` it, and the moves it is about.
pub struct Lanczos {
    pub diagonal: Vec<f64>,
    pub beside: Vec<f64>,
    pub moves: Vec<Col<f64>>,
}

impl Bent {
    /// Share of its strength and MPa at a node of a part.
    pub fn strain(&self, node: usize, piece: usize) -> Option<[f64; 2]> {
        Some([self.used.get(&(node, piece))?.0[0], self.stress[&(node, piece)]])
    }

    fn leaning(&self, p: DVec3) -> bool {
        self.leans.iter().min_by(|a, b| a.0.distance_squared(p).total_cmp(&b.0.distance_squared(p))).is_none_or(|l| l.1)
    }
}

/// A node that may lean on the wall: the unknown that would go into it, and which way that is.
struct Leaning {
    node: usize,
    at: usize,
    way: f64,
}

/// A number not given before.
fn fresh() -> usize {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

pub fn failed() -> yard_kernel::Error {
    yard_kernel::Error("the parts can't be worked out: something in them is hardly connected".into())
}

/// The largest eigenvalue of a symmetric matrix with numbers only on its diagonal and `beside` it, by halving.
fn largest(diagonal: &[f64], beside: &[f64]) -> f64 {
    let reach = diagonal.iter().map(|d| d.abs()).fold(0.0, f64::max) + 2.0 * beside.iter().map(|b| b.abs()).fold(0.0, f64::max);
    let (mut lo, mut hi) = (-reach, reach);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        // All are below `mid` when no pivot of the matrix less `mid` is above 0.
        let mut pivot = -1.0;
        let below = diagonal.iter().enumerate().all(|(i, d)| {
            pivot = d - mid - if i > 0 { beside[i - 1] * beside[i - 1] / pivot } else { 0.0 };
            pivot < 0.0
        });
        if below { hi = mid } else { lo = mid }
    }
    (lo + hi) / 2.0
}

pub fn axis_of(way: DVec3) -> usize {
    way.abs().to_array().iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(2, |(i, _)| i)
}

/// The holes that screws go through: as many side by side as there are, rather across the load than along it.
pub fn screws(parts: &[&Piece], toward: DVec3) -> Vec<Bore> {
    let way = |b: &Bore| (b.ends[1] - b.ends[0]).normalize_or_zero();
    let mut bores: Vec<Bore> = parts.iter().flat_map(|p| p.bores.iter().copied()).filter(|b| b.d <= WIDEST_SCREW && way(b) != DVec3::ZERO).collect();
    // The narrowest of holes on one axis is the screw's, the others are for its head.
    bores.sort_by(|a, b| a.d.total_cmp(&b.d));
    let mut own: Vec<Bore> = Vec::new();
    for b in bores {
        let same = |o: &Bore| way(o).dot(way(&b)).abs() > 0.99 && (b.ends[0] - o.ends[0]).cross(way(o)).length() < 1.0;
        if !own.iter().any(same) {
            own.push(b);
        }
    }
    let beside = |b: &Bore| own.iter().filter(|o| way(o).dot(way(b)).abs() > 0.99).count() as f64 - way(b).dot(toward).abs() / 2.0;
    let Some(best) = own.iter().max_by(|a, b| beside(a).total_cmp(&beside(b))).copied() else {
        return Vec::new();
    };
    own.retain(|b| way(b).dot(way(&best)).abs() > 0.99);
    own
}

impl<'a> Test<'a> {
    pub fn new(doc: &Doc, pieces: &'a [Piece], req: &'a LoadRequest) -> Result<Test<'a>> {
        let toward = DVec3::from(req.toward).normalize_or_zero();
        if !toward.is_finite() || toward == DVec3::ZERO {
            bail!("`toward` is a direction like [0,0,-1]");
        }
        // Drawers and lids are loose: they only take part when asked for.
        let parts: Vec<&Piece> = chosen(doc, pieces, &req.ids)?.into_iter().map(|i| &pieces[i]).filter(|p| !req.ids.is_empty() || doc.motion_of(&p.id).is_none()).collect();
        let span = parts.iter().filter_map(|p| bounds(&p.solid)).fold([DVec3::INFINITY, DVec3::NEG_INFINITY], |[lo, hi], [a, b]| [lo.min(a), hi.max(b)]);
        let volume: f64 = parts.iter().map(|p| p.solid.volume()).sum();
        if volume.is_nan() || volume <= 0.0 {
            bail!("nothing to test: only moving parts are left, pick them to test them");
        }
        Ok(Test { pieces, screws: screws(&parts, toward), parts, req, toward, span, volume })
    }

    /// Whether what holds it is at a wall that it may lean on.
    pub fn may_lean(&self) -> bool {
        match &self.req.hold {
            Pick::Named(name) => name == "screws",
            Pick::Near { .. } => true,
        }
    }

    pub fn made(&self, printing: &Printing) -> Made {
        Made { materials: self.parts.iter().map(|p| p.material).collect(), beds: self.parts.iter().map(|p| p.bed).collect(), printing: *printing }
    }

    fn grid(&self, made: &Made, boxes: f64) -> Result<(Grid, f64)> {
        let insides: Vec<Option<Inside>> = self.parts.iter().zip(&made.materials).zip(&made.beds).map(|((p, m), bed)| m.layers.and(*bed).and_then(|bed| Inside::new(&p.solid, bed, &made.printing))).collect();
        let mut step = (self.volume / boxes).cbrt();
        let faces = Faces::new(&self.parts, &insides, &made.printing);
        // Many parts have so many faces that boxes come out far smaller than asked: found out before any is filled, which is the work.
        let mut share = (self.volume / (self.span[1] - self.span[0]).element_product()).min(1.0) / 2.0;
        loop {
            let lines = faces.lines(self.span, DVec3::splat(step));
            let all = Grid::counts(&lines).map(|n| n as f64).iter().product::<f64>();
            if all * share <= 1.8 * boxes && all <= 60.0 * boxes {
                let grid = Grid::filled(&self.parts, &insides, lines);
                if grid.cells.len() as f64 <= 1.8 * boxes {
                    return Ok((grid, step));
                }
                // Now it is known how many of them are filled.
                share = grid.cells.len() as f64 / all;
            }
            step *= 1.2;
            // The cuts under each skin stay however big the boxes get: with very many parts they alone are too many.
            if step > COARSE * (self.volume / boxes).cbrt() {
                bail!("this has too many parts or too much detail for one test: pick only what carries the weight and what holds it");
            }
        }
    }

    fn holds(&self, grid: &Grid, step: f64) -> Result<Holds> {
        let end = |axis: usize, up: bool| {
            let ends = grid.cells.iter().map(|c| c.at[axis] + up as usize);
            if up { ends.max() } else { ends.min() }.unwrap_or(0)
        };
        let side = |axis: usize, up: bool| -> HashSet<[usize; 3]> {
            let end = end(axis, up);
            grid.cells.iter().flat_map(|c| (0..8).map(|n| corner(c.at, n))).filter(|n| n[axis] == end).collect()
        };
        // How much of the part lies flat against a wall there: the wall is where most does.
        let flat = |axis: usize, up: bool| {
            let end = end(axis, up);
            grid.cells.iter().filter(|c| c.at[axis] + up as usize == end).map(|c| grid.size(c.at).element_product() / grid.size(c.at)[axis]).sum::<f64>()
        };
        let mut wall = None;
        let held = match &self.req.hold {
            Pick::Named(name) => match name.as_str() {
                "bottom" => {
                    // Where it rests on something that is not tested along; else on its lowest points.
                    let below: Vec<(&Piece, [DVec3; 2])> = self.pieces.iter().filter(|p| !self.parts.iter().any(|t| t.id == p.id)).filter_map(|p| Some((p, bounds(&p.solid)?))).collect();
                    let rests = |at: [usize; 3]| {
                        let mut p = grid.point(at) + grid.size(at) / 2.0;
                        p.z = grid.lines[2][at[2]] - 0.2;
                        below.iter().any(|(b, [lo, hi])| p.cmpge(*lo).all() && p.cmple(*hi).all() && b.solid.winding_number(p.into()) != 0)
                    };
                    let on: HashSet<[usize; 3]> = grid.cells.iter().filter(|c| grid.beside(c.at, 2, false).is_none() && rests(c.at)).flat_map(|c| (0..4).map(|n| corner(c.at, n))).collect();
                    if on.is_empty() { side(2, false) } else { on }
                }
                "top" => side(2, true),
                "left" => side(0, false),
                "right" => side(0, true),
                "front" => side(1, false),
                "back" => side(1, true),
                "screws" => {
                    let Some(first) = self.screws.first() else { bail!("no screw holes found: they are cylinders with `hole` in the part, up to {WIDEST_SCREW} mm wide. Hold a side or near points instead") };
                    let way = (first.ends[1] - first.ends[0]).normalize();
                    let axis = axis_of(way);
                    if way[axis].abs() > 0.99 {
                        wall = Some((axis, flat(axis, true) > flat(axis, false)));
                    }
                    // A screw's head is twice as wide as its shank, and clamps what is under it.
                    let clamped = |p: DVec3| {
                        self.screws.iter().any(|s| {
                            let (from, to) = (s.ends[0], s.ends[1]);
                            let along = (p - from).dot(to - from) / from.distance_squared(to);
                            (-0.01..=1.01).contains(&along) && p.distance(from + (to - from) * along) < s.d.max(s.d / 2.0 + 1.01 * step)
                        })
                    };
                    grid.cells.iter().flat_map(|c| (0..8).map(|n| corner(c.at, n))).filter(|n| clamped(grid.point(*n))).collect()
                }
                _ => bail!("`{name}` can't be held: use bottom, top, left, right, front, back, screws or near points"),
            },
            Pick::Near { near } => {
                let reach = (1.5 * step).max(8.0);
                let held: HashSet<[usize; 3]> = grid.cells.iter().flat_map(|c| (0..8).map(|n| corner(c.at, n))).filter(|n| near.iter().any(|p| grid.point(*n).distance(DVec3::from(*p)) < reach)).collect();
                // Held at a side of it, it leans on what is there.
                let sides = [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)];
                let touched = sides.into_iter().filter(|(axis, up)| *axis != axis_of(self.toward) && held.iter().any(|n| n[*axis] == end(*axis, *up)));
                wall = touched.max_by(|a, b| flat(a.0, a.1).total_cmp(&flat(b.0, b.1)));
                held
            }
        };
        Ok((held, wall))
    }

    pub fn model(&self, made: &Made, boxes: f64) -> Result<Model> {
        let (grid, step) = self.grid(made, boxes)?;
        self.model_of(made, grid, step)
    }

    pub fn model_of(&self, made: &Made, grid: Grid, step: f64) -> Result<Model> {
        let (held, wall) = self.holds(&grid, step)?;

        // Only what hangs together with a held place, box face to box face, can carry anything.
        let mut reached = vec![false; grid.cells.len()];
        let mut todo: Vec<usize> = (0..grid.cells.len()).filter(|i| (0..8).filter(|n| held.contains(&corner(grid.cells[*i].at, *n))).count() >= 4).collect();
        if todo.is_empty() {
            bail!("nothing is held there");
        }
        todo.iter().for_each(|i| reached[*i] = true);
        while let Some(i) = todo.pop() {
            for (axis, up) in [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)] {
                if let Some(next) = grid.beside(grid.cells[i].at, axis, up)
                    && !reached[next]
                {
                    reached[next] = true;
                    todo.push(next);
                }
            }
        }

        // Nodes that nothing uses are left out of the equations.
        let mut ids: HashMap<[usize; 3], usize> = HashMap::new();
        let mut nodes = Vec::new();
        let corners: Vec<[usize; 8]> = grid
            .cells
            .iter()
            .zip(&reached)
            .map(|(cell, reached)| {
                std::array::from_fn(|n| {
                    let at = corner(cell.at, n);
                    if !reached {
                        return usize::MAX;
                    }
                    *ids.entry(at).or_insert_with(|| {
                        nodes.push(at);
                        nodes.len() - 1
                    })
                })
            })
            .collect();
        let mut free = 0;
        let unknown: Vec<Option<usize>> = nodes
            .iter()
            .map(|at| {
                (!held.contains(at)).then(|| {
                    free += 3;
                    free - 3
                })
            })
            .collect();
        if free == 0 {
            bail!("everything is held still");
        }

        let stuffs: Vec<Stuff> = made.materials.iter().zip(&made.beds).map(|(m, bed)| Stuff::new(m, *bed, &made.printing)).collect();
        let mut elements: HashMap<Kind, Element> = HashMap::new();
        let mut entries: Vec<Triplet<usize, usize, f64>> = Vec::with_capacity(grid.cells.len() * 300);
        for (i, cell) in grid.cells.iter().enumerate().filter(|(i, _)| reached[*i]) {
            let e = elements.entry(kind(&grid, i)).or_insert_with(|| Element::new(grid.size(cell.at), &stuffs[cell.piece].mix(cell.skin as f64 / EIGHTHS as f64)));
            each_entry(&corners[i], &unknown, |row, col, a, b| entries.push(Triplet::new(row, col, cell.filled * e.stiffness[a][b])));
        }
        let matrix = SparseColMat::<usize, f64>::try_new_from_triplets(free, free, &entries).map_err(|_| failed())?;
        drop(entries);
        let symbolic = SymbolicLlt::try_new(matrix.symbolic(), Side::Lower).map_err(|_| failed())?;

        let wall = wall.map_or_else(Vec::new, |(axis, up)| {
            let end = if up { nodes.iter().map(|n| n[axis]).max() } else { nodes.iter().map(|n| n[axis]).min() };
            (0..nodes.len()).filter(|n| Some(nodes[*n][axis]) == end).filter_map(|node| Some(Leaning { node, at: unknown[node]? + axis, way: if up { 1.0 } else { -1.0 } })).collect()
        });
        let hard = 30.0 * step * made.materials.iter().map(|m| m.stiffness).fold(0.0, f64::max);

        // Where a weight can press: the outsides that face it, but for what is covered by others.
        let axis = axis_of(self.toward);
        let from_above = self.toward[axis] < 0.0;
        let mut first: HashMap<[usize; 2], usize> = HashMap::new();
        for i in (0..grid.cells.len()).filter(|i| grid.beside(grid.cells[*i].at, axis, from_above).is_none()) {
            let at = grid.cells[i].at;
            let nearer = |old: usize| (at[axis] > grid.cells[old].at[axis]) == from_above;
            let line = [at[(axis + 1) % 3], at[(axis + 2) % 3]];
            if first.get(&line).is_none_or(|old| nearer(*old)) {
                first.insert(line, i);
            }
        }
        let open = first.into_values().collect();
        let mut judged = vec![true; nodes.len()];
        for i in (0..grid.cells.len()).filter(|i| reached[*i] && corners[*i].iter().any(|n| unknown[*n].is_none())) {
            corners[i].iter().for_each(|n| judged[*n] = false);
        }
        if !judged.contains(&true) {
            judged = unknown.iter().map(Option::is_some).collect();
        }
        let held = held.iter().map(|n| grid.point(*n)).collect();
        Ok(Model { id: fresh(), stands: vec![1.0; grid.cells.len()], judged, step, grid, stuffs, elements, reached, corners, nodes, unknown, held, matrix, symbolic, wall, hard, open, axis, from_above })
    }
}

/// Every number of a box that goes into the lower half of the equations: its row and column there, and in the box's own.
fn each_entry(corners: &[usize; 8], unknown: &[Option<usize>], mut f: impl FnMut(usize, usize, usize, usize)) {
    for (a, row) in corners.iter().enumerate() {
        let Some(row) = unknown[*row] else { continue };
        for (b, col) in corners.iter().enumerate() {
            let Some(col) = unknown[*col] else { continue };
            for r in 0..3 {
                for c in 0..3 {
                    if row + r >= col + c {
                        f(row + r, col + c, a * 3 + r, b * 3 + c);
                    }
                }
            }
        }
    }
}

fn kind(grid: &Grid, i: usize) -> Kind {
    let cell = &grid.cells[i];
    (grid.size(cell.at).to_array().map(|v| (v * 1e6).round() as i64), cell.piece, cell.skin)
}

impl Model {
    /// The middle of the side of a box that the weight meets.
    pub fn face(&self, i: usize) -> DVec3 {
        let at = self.grid.cells[i].at;
        let mut p = self.grid.point(at) + self.grid.size(at) / 2.0;
        p[self.axis] = self.grid.lines[self.axis][at[self.axis] + self.from_above as usize];
        p
    }

    /// The boxes under a foot `wide` at `p`; the nearest one when it is narrower than they are.
    pub fn under(&self, p: DVec3, wide: f64) -> Vec<usize> {
        let outside = || (0..self.grid.cells.len()).filter(|i| self.grid.beside(self.grid.cells[*i].at, self.axis, self.from_above).is_none());
        let near: Vec<usize> = outside().filter(|i| self.face(*i).distance(p) <= wide / 2.0).collect();
        if near.is_empty() { outside().min_by(|a, b| self.face(*a).distance(p).total_cmp(&self.face(*b).distance(p))).into_iter().collect() } else { near }
    }

    /// Presses with `newtons` on the outsides of these boxes.
    pub fn press(&self, pressed: &[usize], toward: DVec3, newtons: f64, like: Option<&Bent>) -> Result<Bent> {
        self.settle(&self.force(pressed, toward, newtons), like)
    }

    /// Lets these forces act on it.
    pub fn settle(&self, force: &Col<f64>, like: Option<&Bent>) -> Result<Bent> {
        // A wall pushes back but does not pull: which nodes lean on it is found by trying, from what a similar case found.
        let mut leans: Vec<bool> = self.wall.iter().map(|w| like.is_none_or(|like| like.leaning(self.grid.point(self.nodes[w.node])))).collect();
        let own = |leans: &[bool]| Ok::<_, yard_kernel::Error>(Arc::new(Solver { model: self.id, leans: leans.to_vec(), factor: self.factor(leans)? }));
        let mut solver = match like.and_then(|like| like.solver.as_ref()).filter(|s| s.model == self.id && s.leans == leans) {
            Some(same) => same.clone(),
            None => own(&leans)?,
        };
        // What the parts themselves answer with, apart from the wall.
        let own_force = |moves: &Col<f64>, leans: &[bool]| {
            let mut out = force.clone();
            self.wall.iter().zip(leans).filter(|(_, on)| **on).for_each(|(w, _)| out[w.at] -= self.hard * moves[w.at]);
            out
        };
        let most = |moves: &Col<f64>| moves.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
        let mut solved = solver.factor.solve(force);
        let mut answers = own_force(&solved, &leans);
        for _ in 0..20 {
            let now = self.leaning(&solved);
            if now == leans {
                break;
            }
            leans = now;
            solver = own(&leans)?;
            let next = solver.factor.solve(force);
            let step = &next - &solved;
            let stiff = own_force(&next, &leans) - &answers;
            // Going all the way there would throw it from one wrong set of nodes to the next. It goes as far as the work it takes gets less: there what pulls it on and what holds it back are even.
            let (along, more) = (0..step.nrows()).fold((0.0, 0.0), |(a, b), i| (a + step[i] * (answers[i] - force[i]), b + step[i] * stiff[i]));
            let pull = |t: f64| along + t * more + self.wall.iter().map(|w| (w.way * (solved[w.at] + t * step[w.at])).max(0.0) * w.way * step[w.at]).sum::<f64>() * self.hard;
            let far = if pull(1.0) <= 0.0 {
                1.0
            } else {
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..30 {
                    let mid = (lo + hi) / 2.0;
                    if pull(mid) < 0.0 { lo = mid } else { hi = mid }
                }
                hi
            };
            solved += faer::Scale(far) * &step;
            answers += faer::Scale(far) * &stiff;
            if far * most(&step) < SETTLED * most(&solved) {
                break;
            }
        }
        Ok(Bent { solver: Some(solver), ..self.bent(&solved, &leans)? })
    }

    /// `newtons` spread over the outsides of these boxes.
    pub fn force(&self, pressed: &[usize], toward: DVec3, newtons: f64) -> Col<f64> {
        let mut force = Col::<f64>::zeros(self.matrix.ncols());
        let area = |i: usize| self.grid.size(self.grid.cells[i].at).element_product() / self.grid.size(self.grid.cells[i].at)[self.axis];
        let whole: f64 = pressed.iter().map(|i| area(*i)).sum();
        for i in pressed {
            let share = toward * (newtons * area(*i) / whole / 4.0);
            for n in (0..8).filter(|n| (CORNERS[*n][self.axis] > 0.0) == self.from_above) {
                if let Some(at) = self.unknown[self.corners[*i][n]] {
                    (0..3).for_each(|k| force[at + k] += share[k]);
                }
            }
        }
        force
    }

    /// Which nodes at the wall this presses against it.
    pub fn leaning(&self, solved: &Col<f64>) -> Vec<bool> {
        self.wall.iter().map(|w| solved[w.at] * w.way > 0.0).collect()
    }

    /// What it does to the part when these displacements answer the load.
    pub fn bent(&self, solved: &Col<f64>, leans: &[bool]) -> Result<Bent> {
        let shift = self.shift(solved)?;
        let (used, stress) = self.used(&shift);
        let leans = self.wall.iter().zip(leans).map(|(w, on)| (self.grid.point(self.nodes[w.node]), *on)).collect();
        Ok(Bent { shift, used, stress, leans, solver: None })
    }

    /// How far each node moves.
    pub fn shift(&self, solved: &Col<f64>) -> Result<Vec<DVec3>> {
        let shift: Vec<DVec3> = self.unknown.iter().map(|at| at.map_or(DVec3::ZERO, |at| DVec3::new(solved[at], solved[at + 1], solved[at + 2]))).collect();
        if !shift.iter().all(|s| s.is_finite()) {
            return Err(failed());
        }
        Ok(shift)
    }

    /// Where each number of each box goes among the matrix's values, for `soften`.
    pub fn places(&self) -> Vec<u32> {
        let (ptr, rows) = (self.matrix.symbolic().col_ptr(), self.matrix.symbolic().row_idx());
        let mut out = Vec::new();
        for i in (0..self.grid.cells.len()).filter(|i| self.reached[*i]) {
            each_entry(&self.corners[i], &self.unknown, |row, col, _, _| out.push((ptr[col] + rows[ptr[col]..ptr[col + 1]].partition_point(|r| *r < row)) as u32));
        }
        out
    }

    /// Gives the boxes other shares of their stiffness.
    pub fn soften(&mut self, stands: Vec<f64>, places: &[u32]) {
        self.stands = stands;
        self.id = fresh();
        let (_, values) = self.matrix.parts_mut();
        values.fill(0.0);
        let mut place = places.iter();
        for (i, cell) in self.grid.cells.iter().enumerate().filter(|(i, _)| self.reached[*i]) {
            let (e, share) = (&self.elements[&kind(&self.grid, i)], cell.filled * self.stands[i]);
            each_entry(&self.corners[i], &self.unknown, |_, _, a, b| {
                if let Some(at) = place.next() {
                    values[*at as usize] += share * e.stiffness[a][b];
                }
            });
        }
    }

    /// Twice the work that bending a box so takes, were it whole.
    pub fn work(&self, i: usize, shift: &[DVec3]) -> f64 {
        let u = self.moves(i, shift);
        let along = |row: &[f64; 24]| row.iter().zip(&u).map(|(k, u)| k * u).sum::<f64>();
        self.grid.cells[i].filled * self.elements[&kind(&self.grid, i)].stiffness.iter().zip(&u).map(|(row, u)| u * along(row)).sum::<f64>()
    }

    /// How many times the load it takes until slender parts bow out sideways; `None` where nothing is pressed together. Linear buckling, by Lanczos' method.
    fn bows(&self, bent: &Bent) -> Result<Option<f64>> {
        const TURNS: usize = 24;
        let solver = match &bent.solver {
            Some(solver) => solver.clone(),
            None => {
                let leans: Vec<bool> = bent.leans.iter().map(|l| l.1).collect();
                Arc::new(Solver { model: self.id, factor: self.factor(&leans)?, leans })
            }
        };
        let solver = &solver.factor;
        // What the stress in a box adds to its stiffness against its corners moving, the same for all three directions.
        let mut slopes: HashMap<[i64; 3], Box<crate::grid::Slopes>> = HashMap::new();
        let mut boxes: Vec<(usize, [[f64; 8]; 8])> = Vec::new();
        for (i, cell) in self.grid.cells.iter().enumerate().filter(|(i, _)| self.reached[*i]) {
            let key = kind(&self.grid, i);
            let (e, u) = (&self.elements[&key], self.moves(i, &bent.shift));
            let strain: [f64; 6] = std::array::from_fn(|r| e.strain.iter().map(|b| b[r].iter().zip(&u).map(|(a, b)| a * b).sum::<f64>()).sum::<f64>() / 8.0);
            let skin = cell.skin as f64 / EIGHTHS as f64;
            let [solid, core] = self.stuffs[cell.piece].stresses(&strain);
            let stress: [f64; 6] = std::array::from_fn(|k| cell.filled * (skin * solid[k] + (1.0 - skin) * core[k]));
            let slopes = slopes.entry(key.0).or_insert_with(|| Box::new(crate::grid::slopes(self.grid.size(cell.at))));
            boxes.push((i, std::array::from_fn(|a| std::array::from_fn(|b| slopes[a][b].iter().zip(&stress).map(|(s, t)| s * t).sum()))));
        }
        let free = self.matrix.ncols();
        let pressed = |v: &Col<f64>| {
            let mut out = Col::<f64>::zeros(free);
            for (i, g) in &boxes {
                let at = self.corners[*i].map(|n| self.unknown[n]);
                for (a, to) in at.iter().enumerate() {
                    let Some(to) = to else { continue };
                    for (b, from) in at.iter().enumerate() {
                        let Some(from) = from else { continue };
                        (0..3).for_each(|k| out[to + k] -= g[a][b] * v[from + k]);
                    }
                }
            }
            out
        };
        let found = self.lanczos(solver, pressed, TURNS)?;
        let most = largest(&found.diagonal, &found.beside);
        Ok((most > 1e-9).then(|| 1.0 / most))
    }

    /// How strongly `act`, the forces that moves bring about, answers itself through the model: the strongest ways come first and closest.
    pub fn lanczos(&self, solver: &Llt<usize, f64>, act: impl Fn(&Col<f64>) -> Col<f64>, turns: usize) -> Result<Lanczos> {
        let free = self.matrix.ncols();
        let dot = |a: &Col<f64>, b: &Col<f64>| (0..free).map(|i| a[i] * b[i]).sum::<f64>();
        // Any uneven start will do.
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut force = Col::<f64>::from_fn(free, |_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        });
        let mut way = solver.solve(&force);
        let mut known: Vec<(Col<f64>, Col<f64>)> = Vec::new();
        let (mut diagonal, mut beside) = (Vec::new(), Vec::new());
        for turn in 0..turns.min(free) {
            let norm = dot(&way, &force).max(0.0).sqrt();
            if !norm.is_finite() {
                return Err(failed());
            }
            if norm < 1e-12 * diagonal.iter().fold(1e-30, |m: f64, d: &f64| m.max(d.abs())) {
                break;
            }
            if turn > 0 {
                beside.push(norm);
            }
            let own = (faer::Scale(1.0 / norm) * &way, faer::Scale(1.0 / norm) * &force);
            force = act(&own.0);
            way = solver.solve(&force);
            diagonal.push(dot(&way, &own.1));
            known.push(own);
            // Twice, as rounding brings back what was taken out.
            for _ in 0..2 {
                for (v, f) in &known {
                    let c = dot(&way, f);
                    way -= faer::Scale(c) * v;
                    force -= faer::Scale(c) * f;
                }
            }
        }
        Ok(Lanczos { diagonal, beside, moves: known.into_iter().map(|(v, _)| v).collect() })
    }

    pub fn factor(&self, leans: &[bool]) -> Result<Llt<usize, f64>> {
        let mut matrix = self.matrix.clone();
        let (symbolic, values) = matrix.parts_mut();
        for (w, _) in self.wall.iter().zip(leans).filter(|(_, on)| **on) {
            // Only the lower half is kept, so a column starts with its diagonal.
            values[symbolic.col_ptr()[w.at]] += self.hard;
        }
        Llt::try_new_with_symbolic(self.symbolic.clone(), matrix.as_ref(), Side::Lower).map_err(|_| failed())
    }

    fn moves(&self, i: usize, shift: &[DVec3]) -> [f64; 24] {
        std::array::from_fn(|k| shift[self.corners[i][k / 3]][k % 3])
    }

    fn used(&self, shift: &[DVec3]) -> (Nodal<Used>, Nodal<f64>) {
        // Skin and infill stretch alike but are stressed apart: each has its own sum at a node, by volume.
        type Sums = [([f64; 6], f64); 2];
        let add = |to: &mut Sums, from: &Sums| {
            for ((sum, weight), (s, w)) in to.iter_mut().zip(from) {
                sum.iter_mut().zip(s).for_each(|(sum, s)| *sum += s);
                *weight += w;
            }
        };
        let mut stress: Nodal<Sums> = HashMap::new();
        for (i, cell) in self.grid.cells.iter().enumerate().filter(|(i, _)| self.reached[*i]) {
            let e = &self.elements[&kind(&self.grid, i)];
            let u = self.moves(i, shift);
            let volume = cell.filled * self.stands[i] * self.grid.size(cell.at).element_product();
            let skin = cell.skin as f64 / EIGHTHS as f64;
            for (n, b) in e.strain.iter().enumerate() {
                let strain: [f64; 6] = std::array::from_fn(|r| b[r].iter().zip(&u).map(|(a, b)| a * b).sum());
                let [solid, core] = self.stuffs[cell.piece].stresses(&strain);
                let own = [(solid, volume * skin), (core, volume * (1.0 - skin))].map(|(s, w)| (s.map(|v| w * v), w));
                add(stress.entry((self.corners[i][n], cell.piece)).or_default(), &own);
            }
        }
        let at: HashMap<[usize; 3], usize> = self.nodes.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let places: Vec<(usize, usize)> = stress.keys().copied().collect();
        let judge = |(n, piece): (usize, usize)| -> (Used, f64) {
            let stuff = &self.stuffs[piece];
            let mut around = [Sums::default(); 2];
            if stuff.layered() {
                let p = self.grid.point(self.nodes[n]);
                let [xs, ys, zs] = [0, 1, 2].map(|i| {
                    let l = &self.grid.lines[i];
                    l.partition_point(|v| *v < p[i] - REACH[0])..l.partition_point(|v| *v <= p[i] + REACH[0])
                });
                for z in zs {
                    for y in ys.clone() {
                        for x in xs.clone() {
                            let far = self.grid.point([x, y, z]).distance(p);
                            let Some(s) = at.get(&[x, y, z]).filter(|_| far <= REACH[0]).and_then(|m| stress.get(&(*m, piece))) else {
                                continue;
                            };
                            add(&mut around[0], s);
                            if far <= REACH[1] {
                                add(&mut around[1], s);
                            }
                        }
                    }
                }
            } else {
                around = [stress[&(n, piece)]; 2];
            }
            let own = &stress[&(n, piece)];
            let of = |core: usize| (own[core].1 > 0.0).then(|| stuff.used(&around.map(|a| a[core].0.map(|v| v / a[core].1)), core == 1));
            let used = [of(0), of(1)].into_iter().flatten().max_by(|a, b| a.0[0].total_cmp(&b.0[0])).unwrap_or_default();
            let core = (own[0].1 <= 0.0) as usize;
            let (sum, weight) = around[0][core];
            (used, stuff.stress(&sum.map(|v| v / weight), core == 1))
        };
        let many = places.len().div_ceil(std::thread::available_parallelism().map_or(1, |n| n.get())).max(1);
        std::thread::scope(|s| {
            let runs: Vec<_> = places.chunks(many).map(|own| s.spawn(|| own.iter().map(|at| (*at, judge(*at))).collect::<Vec<_>>())).collect();
            runs.into_iter().flat_map(|r| r.join().unwrap_or_default()).map(|(at, (used, stress))| ((at, used), (at, stress))).unzip()
        })
    }

    /// The busiest point of each part. Right where it is held the numbers only say how fine the grid is.
    fn worst(&self, bent: &Bent, piece: usize) -> Option<(Used, DVec3)> {
        bent.used.iter().filter(|((n, p), _)| *p == piece && self.judged[*n]).max_by(|a, b| a.1.0[0].total_cmp(&b.1.0[0])).map(|((n, _), used)| (*used, self.grid.point(self.nodes[*n])))
    }

    /// What `screws` hold: the forces at the nodes clamped by each.
    fn pulls(&self, bent: &Bent, screws: &[Bore]) -> Vec<Screw> {
        let mut force = vec![DVec3::ZERO; screws.len()];
        for (i, cell) in self.grid.cells.iter().enumerate().filter(|(i, _)| self.reached[*i]) {
            if self.corners[i].iter().all(|n| self.unknown[*n].is_some()) {
                continue;
            }
            let (e, u) = (&self.elements[&kind(&self.grid, i)], self.moves(i, &bent.shift));
            for (a, n) in self.corners[i].iter().enumerate().filter(|(_, n)| self.unknown[**n].is_none()) {
                let p = self.grid.point(self.nodes[*n]);
                let off = |s: &Bore| (p - s.ends[0]).cross((s.ends[1] - s.ends[0]).normalize_or_zero()).length();
                let own = (0..screws.len()).min_by(|a, b| off(&screws[*a]).total_cmp(&off(&screws[*b]))).unwrap_or(0);
                force[own] += DVec3::from([0, 1, 2].map(|r| cell.filled * e.stiffness[a * 3 + r].iter().zip(&u).map(|(k, u)| k * u).sum::<f64>()));
            }
        }
        let into = self.wall.first().map(|w| {
            let mut v = DVec3::ZERO;
            v[w.at % 3] = w.way;
            v
        });
        screws
            .iter()
            .zip(force)
            .map(|(s, f)| {
                let way = into.unwrap_or_else(|| (s.ends[1] - s.ends[0]).normalize_or_zero());
                // The screw holds the part back towards the wall with what would pull it out.
                Screw { at: ((s.ends[0] + s.ends[1]) / 2.0).into(), pull: if into.is_some() { f.dot(way).max(0.0) } else { f.dot(way).abs() }, side: (f - way * f.dot(way)).length() }
            })
            .collect()
    }

    /// Places to try a weight that slips: furthest out from what is held, the ends each way, and where it bends most now.
    /// Samples: a weak spot between them goes unseen.
    fn slips(&self, bent: &Bent, toward: DVec3) -> Vec<DVec3> {
        let middle = self.held.iter().sum::<DVec3>() / self.held.len().max(1) as f64;
        let most = |of: &dyn Fn(usize) -> f64| self.open.iter().copied().filter(|i| self.reached[*i]).max_by(|a, b| of(*a).total_cmp(&of(*b))).map(|i| self.face(i));
        let out = |i: usize| (self.face(i) - middle).reject_from_normalized(toward).length();
        let mut places: Vec<DVec3> = most(&out).into_iter().collect();
        for side in (0..3).filter(|side| *side != self.axis) {
            // Of a whole edge equally far that way, the corner furthest out.
            places.extend([1.0, -1.0].into_iter().filter_map(|way| most(&|i| way * self.face(i)[side] + 1e-3 * out(i))));
        }
        places.extend(most(&|i| self.corners[i].iter().map(|n| bent.shift[*n].dot(toward)).fold(0.0, f64::max)));
        let mut own: Vec<DVec3> = Vec::new();
        for p in places {
            if own.iter().all(|o| o.distance(p) > 2.0 * self.step) {
                own.push(p);
            }
        }
        own
    }
}

/// Other ways to make the same parts: layers another way, more plastic inside, other plastics.
fn tries(doc: &Doc, test: &Test, made: &Made, layered: &[usize]) -> Vec<(Try, Made)> {
    let mut out = Vec::new();
    let plain = |what: String| Try { what, rated: 0.0, fix: Vec::new(), walls: None, infill: None };
    if let [one] = layered {
        let mut top = test.parts[*one].id.as_str();
        while let Some(parent) = doc.node(top).and_then(|n| n.parent.as_deref()) {
            top = parent;
        }
        let stands = Env::new(&doc.params).and_then(|env| doc.world_matrix(top, &env)).map(|m| m.to_scale_rotation_translation().1);
        if let (Ok(stands), Some(bed)) = (stands, made.beds[*one]) {
            let up = bed.inverse() * DVec3::Z;
            for (axis, what) in [(DVec3::X, "left to right"), (DVec3::Y, "front to back"), (DVec3::Z, "bottom to top")] {
                if axis.dot(up).abs() < 0.9 {
                    let turn = DQuat::from_rotation_arc(stands.inverse() * axis, DVec3::Z);
                    let mut other = made.clone();
                    other.beds[*one] = Some(turn * stands.inverse());
                    let fix = vec![Op::Set { id: top.to_owned(), patch: serde_json::json!({ "print": yard_model::Print::Apart(euler(turn)) }) }];
                    out.push((Try { fix, ..plain(format!("Layers stacked {what}")) }, other));
                }
            }
        }
    }
    let now = &made.printing;
    let nozzle = 0.4 * now.side / Printing::new(now.walls, now.infill, 0.4).side;
    for (walls, infill) in [(now.walls.max(6), now.infill.max(25)), (now.walls, 100)] {
        if (walls, infill) != (now.walls, now.infill) && now.infill < 95 {
            let printing = Printing { walls, infill, side: Printing::new(walls, infill, nozzle).side, ..*now };
            let what = if infill == 100 { "Solid, 100 % infill".to_owned() } else { format!("{walls} walls, {infill} % infill") };
            out.push((Try { walls: Some(walls), infill: Some(infill), ..plain(what) }, Made { printing, ..made.clone() }));
        }
    }
    for id in ["pla", "petg", "asa", "pc"] {
        if let Some(m) = MATERIALS.iter().find(|m| m.id == id).filter(|_| layered.iter().any(|i| made.materials[*i].id != id)) {
            let mut other = made.clone();
            layered.iter().for_each(|i| other.materials[*i] = *m);
            let fix = layered.iter().map(|i| Op::Set { id: test.parts[*i].id.clone(), patch: serde_json::json!({ "material": id }) }).collect();
            out.push((Try { fix, ..plain(m.name.to_owned()) }, other));
        }
    }
    out
}

/// What the parts may carry by the standard: the kg, and what it left of the part that decides.
fn rate(model: &Model, bent: &Bent, made: &Made, req: &LoadRequest) -> (f64, Allowed) {
    let each = made.materials.iter().enumerate().filter_map(|(i, m)| {
        let (used, _) = model.worst(bent, i)?;
        let allowed = m.allowed(req.lasts, req.warmth, req.stakes);
        Some((req.kg * allowed.share() / used.0[0], allowed))
    });
    let (mut rated, allowed) = each.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
    let far = bent.shift.iter().map(|s| s.length()).fold(0.0, f64::max) * made.materials.iter().map(|m| m.creep(req.lasts)).fold(1.0, f64::max);
    let ends = model.nodes.iter().map(|n| model.grid.point(*n)).fold([DVec3::INFINITY, DVec3::NEG_INFINITY], |[lo, hi], p| [lo.min(p), hi.max(p)]);
    rated = rated.min(req.kg * TOO_FAR * ends[0].distance(ends[1]) / far);
    (rated, allowed)
}

/// The kg at which slender parts bow out, loaded for a moment, and what may be hung on of it for the time and warmth asked.
fn slender(model: &Model, bent: &Bent, made: &Made, req: &LoadRequest) -> Result<Option<[f64; 2]>> {
    let softer = made.materials.iter().map(|m| m.allowed(req.lasts, req.warmth, req.stakes).heat / m.creep(req.lasts)).fold(1.0, f64::min);
    Ok(model.bows(bent)?.map(|times| [req.kg * times, req.kg * times * softer * STRAIGHT]))
}

pub fn load(doc: &Doc, pieces: &[Piece], req: &LoadRequest, printing: &Printing) -> Result<(LoadResult, LoadField)> {
    judge(doc, pieces, req, printing, Look::Around)
}

/// How closely a load is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// With few boxes: some per cent off.
    Rough,
    Well,
    /// Also at other ways to make what does not hold.
    Around,
}

pub fn judge(doc: &Doc, pieces: &[Piece], req: &LoadRequest, printing: &Printing, look: Look) -> Result<(LoadResult, LoadField)> {
    if !(req.kg.is_finite() && req.kg > 0.0 && req.foot.is_finite() && req.foot > 0.0) {
        bail!("the weight in kg and the width of its foot must be above 0");
    }
    if !(-60.0..=200.0).contains(&req.warmth) {
        bail!("`warmth` is the warmest it gets, in °C");
    }
    let test = Test::new(doc, pieces, req)?;
    let (toward, made) = (test.toward, test.made(printing));
    let newtons = req.kg * G;
    let bend = |made: &Made, boxes: f64, like: Option<&Bent>| -> Result<(Model, Bent)> {
        let model = test.model(made, boxes)?;
        let pressed = req.at.map_or_else(|| model.open.clone(), |p| model.under(p.into(), req.foot));
        if let Some(loose) = pressed.iter().find(|i| !model.reached[**i]) {
            let name = doc.node(&test.parts[model.grid.cells[*loose].piece].id).map_or("a part", |n| &n.name);
            bail!("the weight rests on {name}, which nothing holds: pick what it stands on too, or hold another side");
        }
        let bent = model.press(&pressed, toward, newtons, like)?;
        Ok((model, bent))
    };
    // Where it does not do, the next finds out by itself.
    let sketch = test.may_lean().then(|| bend(&made, SKETCH, None).ok()).flatten();
    // Rough boxes are good enough to compare with.
    let rough = bend(&made, FEWER, sketch.as_ref().map(|s| &s.1))?;
    let (rough_model, rough_bent) = &rough;
    let reached_under = |model: &Model, at: DVec3| -> Vec<usize> { model.under(at, req.foot).into_iter().filter(|i| model.reached[*i]).collect() };
    let tried = rough_model.slips(rough_bent, toward);
    // None of these needs another.
    let (fine, bows, there) = std::thread::scope(|s| {
        let there: Vec<_> = tried
            .iter()
            .map(|at| {
                s.spawn(|| {
                    let bent = rough_model.press(&reached_under(rough_model, *at), toward, newtons, Some(rough_bent))?;
                    Ok((rate(rough_model, &bent, &made, req).0, slender(rough_model, &bent, &made, req)?))
                })
            })
            .collect();
        let bows = s.spawn(|| slender(rough_model, rough_bent, &made, req));
        let fine = (look != Look::Rough).then(|| bend(&made, BOXES, Some(rough_bent)));
        let done = |r: std::thread::Result<_>| r.unwrap_or_else(|_| Err(failed()));
        let there: Vec<Result<(f64, Option<[f64; 2]>)>> = there.into_iter().map(|t| done(t.join())).collect();
        (fine, bows.join().unwrap_or_else(|_| Err(failed())), there)
    });
    let fine = fine.transpose()?;
    let (model, bent) = fine.as_ref().unwrap_or(&rough);
    let bows = bows?;
    let (stress_rated, allowed) = rate(model, bent, &made, req);
    let least = |rated: f64, bows: Option<[f64; 2]>| bows.map_or(rated, |b| rated.min(b[1]));
    let rated = least(stress_rated, bows);
    // What a rough answer is in fine ones.
    let busiest = |model: &Model, bent: &Bent| (0..test.parts.len()).filter_map(|i| Some(model.worst(bent, i)?.0.0[0])).fold(0.0, f64::max);
    let finer = busiest(rough_model, rough_bent) / busiest(model, bent);
    let fine = |r: f64| r * finer;

    let mut listed: Vec<(LoadPart, [f64; 2], DVec3)> = Vec::new();
    for (i, p) in test.parts.iter().enumerate() {
        let sag = model.grid.cells.iter().enumerate().filter(|(c, cell)| cell.piece == i && model.reached[*c]).flat_map(|(c, _)| model.corners[c]).map(|n| bent.shift[n].length()).fold(0.0, f64::max);
        if let Some(((used, how), at)) = model.worst(bent, i) {
            listed.push((LoadPart { id: p.id.clone(), material: p.material.id.into(), sag, used: used[0], how }, used, at));
        }
    }
    listed.sort_by(|(a, ..), (b, ..)| b.used.total_cmp(&a.used));
    let Some((weakest, used, weakest_at)) = listed.first().cloned() else { bail!("everything is held still") };
    // A good print is held against its own busiest place, not that of the poor one.
    let good = bent.used.iter().filter(|((n, _), _)| model.judged[*n]).map(|(_, (used, _))| used[1]).fold(used[1], f64::max);
    let far = (0..bent.shift.len()).max_by(|a, b| bent.shift[*a].length_squared().total_cmp(&bent.shift[*b].length_squared())).unwrap_or(0);
    let sag = bent.shift[far].length();
    let stress = bent.stress.iter().filter(|((n, _), _)| model.judged[*n]).map(|(_, s)| *s).fold(0.0, f64::max);

    // Every place tried counts, however little worse: that little may be what is missing.
    let mut slipped: Option<Slipped> = None;
    for (at, there) in tried.iter().copied().zip(there) {
        let (stress, bows) = there?;
        let here = least(fine(stress), bows);
        if here < slipped.as_ref().map_or(rated, |s| s.rated) {
            slipped = Some(Slipped { rated: here, at: at.into() });
        }
    }

    let layered: Vec<usize> = (0..test.parts.len()).filter(|i| made.materials[*i].layers.is_some() && made.beds[*i].is_some()).collect();
    let mut notes = Vec::new();
    for m in &made.materials {
        let heat = m.allowed(req.lasts, req.warmth, req.stakes).heat;
        let note = format!("{} softens at {} °C: {} °C is too warm for {}.", m.name, m.softens, req.warmth, if req.lasts == Lasts::Always { "a load that stays" } else { "a load" });
        if heat == 0.0 && !notes.contains(&note) {
            notes.push(note);
        }
    }
    if req.stakes == Stakes::People {
        notes.push("Not rated: nothing printed at home should be what keeps someone from harm. Buy a part made for it.".into());
    }
    if (finer - 1.0).abs() > 0.25 {
        notes.push("The answer still changes with the fineness of the grid, as at a sharp inner corner: round the corners at the weakest place and test again.".into());
    }
    if req.print.orient && !layered.is_empty() {
        notes.push("The slicer is to turn the parts as it likes, and then the layers may lie another way than tested.".into());
    }
    if model.wall.is_empty() && !test.screws.is_empty() && matches!(&req.hold, Pick::Named(n) if ["left", "right", "front", "back", "top"].contains(&n.as_str())) {
        notes.push("Held by its whole side, as if glued. It has screw holes: hold it by its `screws` to test it as it hangs.".into());
    }
    if made.materials.iter().any(|m| m.id == "tpu") {
        notes.push("TPU stretches further than this method follows: only the way it bends at small loads is right.".into());
    }
    let share = allowed.share();
    let rated = (share > 0.0).then_some(rated);
    let day = |lasts| test.parts.iter().map(|p| p.material.allowed(lasts, 23.0, Stakes::Normal).time).fold(1.0, f64::min);
    // Another way to make it has to do at the worst place found here too.
    let anywhere = |made: &Made| -> Result<f64> {
        let (model, bent) = bend(made, FEWER, Some(rough_bent))?;
        let held = |bent: &Bent| Ok::<_, yard_kernel::Error>(least(fine(rate(&model, bent, made, req).0), slender(&model, bent, made, req)?));
        let put = held(&bent)?;
        let Some(slip) = &slipped else { return Ok(put) };
        Ok(put.min(held(&model.press(&reached_under(&model, slip.at.into()), toward, newtons, Some(&bent))?)?))
    };
    let worst = rated.map(|r| slipped.as_ref().map_or(r, |s| s.rated));
    let tries = if look == Look::Around && (req.compare || worst.is_none_or(|r| r < req.kg)) && !layered.is_empty() && req.stakes != Stakes::People {
        let ways = tries(doc, &test, &made, &layered);
        let found: Vec<f64> = std::thread::scope(|s| {
            let runs: Vec<_> = ways.iter().map(|(_, made)| s.spawn(|| anywhere(made))).collect();
            runs.into_iter().map(|run| run.join().ok().and_then(Result::ok).unwrap_or(0.0)).collect()
        });
        let mut tries: Vec<Try> = ways.into_iter().zip(found).map(|((t, _), rated)| Try { rated, ..t }).filter(|t| t.rated > 0.0).collect();
        tries.sort_by(|a, b| b.rated.total_cmp(&a.rated));
        tries
    } else {
        Vec::new()
    };
    // Bowed out, it is as good as broken.
    let straight = bows.map_or(f64::INFINITY, |b| b[0]);
    let out = straight < req.kg / used[0];
    let breaks = [req.kg / used[0], req.kg / good].map(|kg| kg.min(straight));
    if bows.is_some_and(|b| b[1] < stress_rated) {
        notes.push("Its slender parts would bow out sideways before the plastic gives way: that decides here. Make them shorter or thicker, or tie them together.".into());
    }
    let creep = made.materials.iter().map(|m| m.creep(req.lasts)).fold(1.0, f64::max);
    // The parts that are listed come first, in that order.
    let mut order: Vec<usize> = (0..test.parts.len()).collect();
    order.sort_by_key(|i| listed.iter().position(|(p, ..)| p.id == test.parts[*i].id).unwrap_or(usize::MAX));
    let field = surface(&test.parts, &order, model, &bent.shift, |n, i| bent.strain(n, i), 15_000.0);
    let result = LoadResult {
        rev: 0,
        id: String::new(),
        kg: req.kg,
        rated,
        allowed,
        breaks,
        bows: bows.map(|b| b[0]),
        stress,
        how: if out { Break::Bows } else { weakest.how },
        weakest_at: weakest_at.into(),
        sag,
        sag_at: model.grid.point(model.nodes[far]).into(),
        sag_later: sag * creep,
        tried: tried.into_iter().map(Into::into).collect(),
        slipped: slipped.clone().filter(|_| rated.is_some()),
        screws: if matches!(&req.hold, Pick::Named(n) if n == "screws") { model.pulls(bent, &test.screws) } else { Vec::new() },
        proof: None,
        trial: Proof { kg: (day(Lasts::Hours) / day(req.lasts)).max(0.75 / allowed.safety), hours: if req.lasts == Lasts::Moments { 0.1 } else { 24.0 } },
        printing: (!layered.is_empty()).then_some(*printing),
        tries,
        notes,
        parts: listed.into_iter().map(|(p, ..)| p).collect(),
    };
    Ok((result.with_weight(req.kg), field))
}

/// The parts' own surfaces, cut finely enough to bend, with how the nearest boxes `shift` and what `of` says of a node of a part: what `LoadField::used` and `stress` are to be.
pub fn surface(parts: &[&Piece], order: &[usize], model: &Model, shift: &[DVec3], of: impl Fn(usize, usize) -> Option<[f64; 2]>, points: f64) -> LoadField {
    let step = model.step;
    let area: f64 = parts.iter().map(|p| p.solid.surface_area()).sum();
    let length = (area / points).sqrt().max(step);
    let mut out = LoadField::default();
    for (nth, i) in order.iter().copied().enumerate() {
        let mesh = yard_kernel::display_mesh(&parts[i].solid.refine_to_length(length));
        let from = out.mesh.positions.len() as u32;
        for (at, normal) in mesh.positions.iter().zip(&mesh.normals) {
            // A little inside, so a point on the skin finds its own box.
            let inside = DVec3::from(at.map(f64::from)) - DVec3::from(normal.map(f64::from)) * (0.2 * step);
            let (moved, [used, stress]) = sample(model, shift, inside, |n| of(n, i));
            out.moved.push(moved.as_vec3().into());
            out.used.push(used as f32);
            out.stress.push(stress as f32);
        }
        out.mesh.faces.extend(vec![nth as u32; mesh.triangles.len()]);
        out.mesh.triangles.extend(mesh.triangles.iter().map(|t| t.map(|v| v + from)));
        out.mesh.positions.extend(mesh.positions);
        out.mesh.normals.extend(mesh.normals);
    }
    out.mesh = MeshData { colors: Vec::new(), edges: Vec::new(), edge_ids: Vec::new(), ..out.mesh };
    out
}

/// Displacement at a point and what `of` says of the nodes around it, from the filled box around or nearest to it.
fn sample(Model { grid, corners, reached, .. }: &Model, shift: &[DVec3], p: DVec3, of: impl Fn(usize) -> Option<[f64; 2]>) -> (DVec3, [f64; 2]) {
    let count = Grid::counts(&grid.lines);
    let home: [usize; 3] = std::array::from_fn(|i| grid.lines[i].partition_point(|l| *l <= p[i]).saturating_sub(1).min(count[i] - 1));
    let mut best: Option<(f64, usize)> = None;
    for reach in 0..=2usize {
        let around = |i: usize| home[i].saturating_sub(reach)..=(home[i] + reach).min(count[i] - 1);
        for z in around(2) {
            for y in around(1) {
                for x in around(0) {
                    let Some(c) = grid.cell([x, y, z]).filter(|c| reached[*c]) else { continue };
                    let lo = grid.point([x, y, z]);
                    let d = p.distance(p.clamp(lo, lo + grid.size([x, y, z])));
                    if best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, c));
                    }
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    let Some((_, c)) = best else { return (DVec3::ZERO, [0.0; 2]) };
    let at = grid.cells[c].at;
    let f = ((p - grid.point(at)) / grid.size(at)).clamp(DVec3::ZERO, DVec3::ONE);
    let (mut moved, mut sums, mut known) = (DVec3::ZERO, [0.0; 2], 0.0);
    for (n, node) in corners[c].iter().enumerate() {
        let w: f64 = (0..3).map(|i| if n >> i & 1 == 1 { f[i] } else { 1.0 - f[i] }).product();
        moved += shift[*node] * w;
        if let Some(values) = of(*node) {
            sums.iter_mut().zip(values).for_each(|(sum, v)| *sum += v * w);
            known += w;
        }
    }
    (moved, if known > 0.0 { sums.map(|s| s / known) } else { sums })
}
