//! Takes away what a flat part does not need to carry its weight. The stiffest shape for ever less plastic is looked for by the density method: every column of boxes through the layers
//! gets a share of its stiffness that is moved to where it does most. What comes out is made into openings with straight sides and round corners, and rated like any other part:
//! the lightest that Yard's standard still finds enough is the answer.

use glam::{DMat4, DQuat, DVec2, DVec3, DVec4};
use manifold3d::{CrossSection, JoinType, Manifold};
use yard_kernel::{Kernel, Piece, Result, outline};
use yard_model::{Doc, LightenRequest, Lightened, LoadField, LoadRequest, Loop, NodeInit, Num, Op, Print, Printing, Pt, Shape, Sketch, Verdict, euler};

use crate::grid::Grid;
use crate::load::{Look, Made, Model, Test, judge, screws, surface};
use crate::plastic::grams;
use crate::{G, bail, bounds, chosen, moved};

/// Columns through the part that are weighed against each other: enough to draw a strut two or three wide.
const COLUMNS: f64 = 2_000.0;
/// Boxes in each, at most: two bend out of the picture well enough, and there are points in the middle for a screw to hold.
const DEEP: f64 = 2.0;
/// How much less stiff than solid a column of half the plastic is: enough for none to stay half.
const POWER: i32 = 3;
/// What air is as stiff as.
const AIR: f64 = 1e-5;
/// The shares of the plastic that are tried, one after another.
const SHARES: [f64; 7] = [0.85, 0.7, 0.57, 0.46, 0.37, 0.29, 0.22];
/// Points on the surface of a shape that is only on the way.
const SKETCHY: f64 = 5_000.0;
/// Steps from one of them to the next.
const TURNS: usize = 12;
/// With few boxes a shape must be rated for this much more than asked, or a closer look will hardly find it enough.
const SPARE: f64 = 1.08;
/// mm of plastic that is too thin to print.
const SLIVER: f64 = 0.9;
/// Less than this share saved is not worth openings.
const WORTH: f64 = 0.1;

/// A shape that was tried.
pub struct Tried {
    /// Grams of plastic: of the part as it was, and of this.
    pub before: f64,
    pub grams: f64,
    pub field: LoadField,
}

/// A shape on the way, and the sketch of its openings.
#[derive(Default)]
struct Draft {
    grams: f64,
    /// How many pieces it is in.
    pieces: usize,
    loops: Vec<Loop>,
    solid: Manifold,
}

/// The part seen along the way its openings go.
struct Plate<'a> {
    piece: &'a Piece,
    /// The world's axes that are across, up and into the picture.
    axes: [usize; 3],
    /// Into the picture: where the part begins and ends.
    deep: [f64; 2],
    shadow: CrossSection,
    /// Of round holes that lie in the picture.
    holes: CrossSection,
    strut: f64,
}

/// A column of boxes through the part.
struct Column {
    at: DVec2,
    /// mm³
    volume: f64,
    cells: Vec<usize>,
    /// It holds the part, meets the weight or lies around a hole: it stays.
    stays: bool,
}

fn flat(axes: [usize; 3], p: DVec3) -> DVec2 {
    DVec2::new(p[axes[0]], p[axes[1]])
}

impl Plate<'_> {
    /// From the picture, with z into it, to the world.
    fn turn(axes: [usize; 3]) -> DMat4 {
        let [x, y, z] = axes.map(|a| DVec3::AXES[a].extend(0.0));
        DMat4::from_cols(x, y, z, DVec4::W)
    }

    /// The part without `cut`.
    fn without(&self, cut: &CrossSection) -> Manifold {
        if cut.is_empty() {
            return self.piece.solid.clone();
        }
        let through = cut.extrude(self.deep[1] - self.deep[0] + 2.0).translate(0.0, 0.0, self.deep[0] - 1.0);
        self.piece.solid.difference(&moved(&through, Self::turn(self.axes)))
    }

    fn round(&self, of: &CrossSection, by: f64) -> CrossSection {
        of.offset(by, JoinType::Round, 2.0, 48)
    }

    /// Without what is thinner than twice `by`; corners that stick out come out round.
    fn open(&self, of: &CrossSection, by: f64) -> CrossSection {
        self.round(&self.round(of, -by), by)
    }

    /// The openings where less than half of the plastic is left: with struts and corners as they can be printed, reaching out past the part's edge.
    fn cut(&self, columns: &[Column], left: &[f64], step: f64) -> CrossSection {
        let slack = self.strut * TOLERANCE;
        let past = (0.6 * step).max(4.0 * slack);
        let reach = past + 2.0 * step;
        let near = Near::new(columns, reach);
        let rect = self.shadow.bounds();
        let (lo, hi) = (DVec2::from(rect.min()) - 2.0 * reach, DVec2::from(rect.max()) + 2.0 * reach);
        let fine = (0.5 * step).max(0.2);
        let count = ((hi - lo) / fine).ceil();
        let (nx, ny) = (count.x as usize + 1, count.y as usize + 1);
        let values: Vec<f64> = (0..nx * ny)
            .map(|i| {
                let (x, y) = (i % nx, i / nx);
                if x == 0 || y == 0 || x + 1 == nx || y + 1 == ny {
                    return 1.0;
                }
                let p = lo + DVec2::new(x as f64, y as f64) * fine;
                let (mut sum, mut all) = (0.0, 0.0);
                near.each(columns, p, |c, far| {
                    let w = (reach - far) * columns[c].volume;
                    sum += w * left[c];
                    all += w;
                });
                if all > 0.0 { sum / all } else { 0.0 }
            })
            .collect();
        let raw = CrossSection::from_polygons(&below(&values, nx, 0.5).into_iter().map(|l| l.into_iter().map(|p| (lo + p * fine).to_array()).collect()).collect::<Vec<_>>());
        let mut cut = raw.intersection(&self.round(&self.shadow, past));
        // Struts that would come out thinner than asked are made thicker, stubs go; the part's own corners and thin places are left as they are.
        let half = 0.5 * self.strut;
        let own = self.round(&self.shadow.difference(&self.open(&self.shadow, half)), 0.1);
        let kept = self.shadow.difference(&cut);
        let stout = self.open(&kept, half);
        let thin = self.open(&kept.difference(&stout).difference(&own), 0.1 * self.strut);
        for part in thin.decompose() {
            // One that ends in the open carries nothing.
            let ties = self.round(&part, 0.2).intersection(&stout).decompose().iter().filter(|t| t.area() > 0.02).count();
            cut = if ties < 2 { cut.union(&self.round(&part, 0.1)) } else { cut.difference(&self.round(&part, 0.5 * half)) };
        }
        // What is still too thin to print goes.
        let kept = self.shadow.difference(&cut);
        let slivers = kept.difference(&self.open(&kept, SLIVER / 2.0)).difference(&own);
        cut = cut.union(&self.round(&self.open(&slivers, 0.03), 1.0));
        // On past the edge, so nothing is left standing along it.
        let on = self.round(&cut, 3.0).difference(&self.round(&self.shadow, 0.9 * past));
        cut = cut.union(&on);
        // Rounds both ways, so the edges run smoothly.
        let soft = half;
        cut = self.round(&self.round(&cut, soft), -soft);
        cut = self.open(&cut, soft.max(1.0));
        // An opening that only grazes a hole lying in the picture would leave a wall between them that thins out to nothing: it stays off.
        let grazed = cut.intersection(&self.round(&self.holes, 2.0 * SLIVER));
        cut = cut.difference(&self.open(&grazed.difference(&self.open(&grazed, 2.0 * SLIVER)), 0.2));
        self.open(&self.round(&self.round(&cut, 1.0), -1.0), 1.0)
    }

    /// The same as outlines of a sketch: few points, straight between them, with round corners.
    fn sketch(&self, cut: &CrossSection) -> Vec<Vec<(DVec2, f64)>> {
        let area = |l: &[DVec2]| (0..l.len()).map(|i| l[i].perp_dot(l[(i + 1) % l.len()])).sum::<f64>() / 2.0;
        cut.to_polygons()
            .into_iter()
            .map(|l| l.into_iter().map(DVec2::from).collect::<Vec<_>>())
            // An outline the other way round is plastic left inside an opening: it would fall out.
            .filter(|l| area(l) > 2.5 * self.strut * self.strut)
            .filter_map(|l| {
                let few = fewer(&smooth(&l, 0.5 * self.strut), self.strut * TOLERANCE);
                (few.len() > 2).then(|| {
                    let n = few.len();
                    (0..n)
                        .map(|i| {
                            let (from, to) = (few[i] - few[(i + n - 1) % n], few[(i + 1) % n] - few[i]);
                            let bend = (from.angle_to(to).abs() / 2.0).tan();
                            let r = (0.42 * from.length().min(to.length()) / bend.max(1e-6)).min(4.0 * self.strut);
                            (few[i], if bend > 0.02 && r >= 0.3 { (r * 10.0).floor() / 10.0 } else { 0.0 })
                        })
                        .collect()
                })
            })
            .collect()
    }
}

/// How far outlines may be off to need fewer points, in struts.
const TOLERANCE: f64 = 0.03;

fn loops(sketch: &[Vec<(DVec2, f64)>], origin: DVec2) -> Vec<Loop> {
    let num = |v: f64| Num::Val((v * 100.0).round() / 100.0);
    sketch
        .iter()
        .map(|l| Loop::Path { pts: l.iter().map(|(p, r)| Pt { x: num(p.x - origin.x), y: num(p.y - origin.y), r: (*r > 0.0).then(|| num(*r)), via: None }).collect() })
        .collect()
}

/// What the openings of a sketch are when it is built.
fn section(loops: &[Loop]) -> Result<CrossSection> {
    let polygons = loops.iter().map(|l| Ok(outline(l)?.into_iter().map(|p| p.to_array()).collect())).collect::<Result<Vec<Vec<[f64; 2]>>>>()?;
    Ok(CrossSection::batch_union(&polygons.iter().map(|p| CrossSection::from_simple_polygon(p)).collect::<Vec<_>>()))
}

/// A closed outline with every point moved to the mean of those within about `wide` mm along it: waves shorter than that go.
fn smooth(l: &[DVec2], wide: f64) -> Vec<DVec2> {
    let n = l.len();
    let long: f64 = (0..n).map(|i| l[i].distance(l[(i + 1) % n])).sum();
    let count = (long / (wide / 4.0)).ceil().max(12.0) as usize;
    let mut even = Vec::with_capacity(count);
    let (mut i, mut gone) = (0, 0.0);
    for k in 0..count {
        let at = long * k as f64 / count as f64;
        while gone + l[i % n].distance(l[(i + 1) % n]) < at {
            gone += l[i % n].distance(l[(i + 1) % n]);
            i += 1;
        }
        let side = l[i % n].distance(l[(i + 1) % n]);
        even.push(l[i % n].lerp(l[(i + 1) % n], if side > 0.0 { (at - gone) / side } else { 0.0 }));
    }
    let weights: Vec<(usize, f64)> = (0..=8usize).map(|k| (k, (-0.5 * (k as f64 / 4.0).powi(2)).exp())).collect();
    let all: f64 = weights.iter().map(|(k, w)| if *k == 0 { *w } else { 2.0 * w }).sum();
    (0..count).map(|i| weights.iter().map(|(k, w)| if *k == 0 { even[i] * *w } else { (even[(i + k) % count] + even[(i + count - k % count) % count]) * *w }).sum::<DVec2>() / all).collect()
}

/// Leaves out points of a closed outline that are within `off` of it without them.
fn fewer(l: &[DVec2], off: f64) -> Vec<DVec2> {
    fn split(l: &[DVec2], from: usize, to: usize, off: f64, keep: &mut Vec<usize>) {
        let n = l.len();
        let (a, b) = (l[from % n], l[to % n]);
        let way = b - a;
        let far = |p: DVec2| {
            let t = if way.length_squared() > 0.0 { ((p - a).dot(way) / way.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
            p.distance(a + way * t)
        };
        if let Some((i, d)) = (from + 1..to).map(|i| (i, far(l[i % n]))).max_by(|a, b| a.1.total_cmp(&b.1))
            && d > off
        {
            split(l, from, i, off, keep);
            keep.push(i % n);
            split(l, i, to, off, keep);
        }
    }
    let n = l.len();
    let mid = l.iter().sum::<DVec2>() / n as f64;
    let first = (0..n).max_by(|a, b| l[*a].distance_squared(mid).total_cmp(&l[*b].distance_squared(mid))).unwrap_or(0);
    let second = (first..first + n).max_by(|a, b| l[*a % n].distance_squared(l[first]).total_cmp(&l[*b % n].distance_squared(l[first]))).unwrap_or(first);
    let mut keep = vec![first];
    split(l, first, second, off, &mut keep);
    keep.push(second % n);
    split(l, second, first + n, off, &mut keep);
    keep.into_iter().map(|i| l[i]).collect()
}

/// The outlines around where `values`, given at the points of a grid `nx` wide, are below `level`; anticlockwise around them. The border of the grid has to be above.
fn below(values: &[f64], nx: usize, level: f64) -> Vec<Vec<DVec2>> {
    let ny = values.len() / nx;
    // From each side of a square that the outline goes in through, the one it leaves by. Sides: a point's own to the right are even, upwards odd.
    let mut next: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let low = |i: usize| values[i] < level;
    for y in 0..ny - 1 {
        for x in 0..nx - 1 {
            let at = y * nx + x;
            let corners = [at, at + 1, at + nx + 1, at + nx];
            let sides = [2 * at, 2 * (at + 1) + 1, 2 * (at + nx), 2 * at + 1];
            // Going round the square anticlockwise, the low part ends at one side and begins at another: with it on the left, the outline runs from its end to its beginning.
            let ends: Vec<usize> = (0..4).filter(|k| low(corners[*k]) && !low(corners[(k + 1) % 4])).collect();
            let begins: Vec<usize> = (0..4).filter(|k| !low(corners[*k]) && low(corners[(k + 1) % 4])).collect();
            let joined = ends.len() == 2 && corners.iter().map(|c| values[*c]).sum::<f64>() / 4.0 < level;
            for end in &ends {
                // The nearest beginning going back round the low corner, or on round the high one when the low corners hang together.
                let begin = if joined { (1..4).map(|s| (end + s) % 4).find(|k| begins.contains(k)) } else { (1..4).map(|s| (end + 4 - s) % 4).find(|k| begins.contains(k)) };
                if let Some(begin) = begin {
                    next.insert(sides[*end], sides[begin]);
                }
            }
        }
    }
    let place = |side: usize| {
        let a = side / 2;
        let b = if side.is_multiple_of(2) { a + 1 } else { a + nx };
        let t = (level - values[a]) / (values[b] - values[a]);
        let p = |i: usize| DVec2::new((i % nx) as f64, (i / nx) as f64);
        p(a).lerp(p(b), t)
    };
    let mut out = Vec::new();
    while let Some(start) = next.keys().min().copied() {
        let mut l = Vec::new();
        let mut at = start;
        while let Some(to) = next.remove(&at) {
            l.push(place(at));
            at = to;
        }
        if l.len() > 2 {
            out.push(l);
        }
    }
    out
}

/// Columns by where they are.
struct Near {
    reach: f64,
    squares: std::collections::HashMap<[i64; 2], Vec<usize>>,
}

impl Near {
    fn new(columns: &[Column], reach: f64) -> Near {
        let mut squares: std::collections::HashMap<[i64; 2], Vec<usize>> = Default::default();
        for (i, c) in columns.iter().enumerate() {
            squares.entry((c.at / reach).floor().to_array().map(|v| v as i64)).or_default().push(i);
        }
        Near { reach, squares }
    }

    fn each(&self, columns: &[Column], p: DVec2, mut f: impl FnMut(usize, f64)) {
        let [x, y] = (p / self.reach).floor().to_array().map(|v| v as i64);
        for at in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| [x + dx, y + dy])) {
            for i in self.squares.get(&at).into_iter().flatten() {
                let far = columns[*i].at.distance(p);
                if far < self.reach {
                    f(*i, far);
                }
            }
        }
    }
}

/// The search: how much of each column there is, and what moves it.
struct Search<'a> {
    model: Model,
    columns: &'a [Column],
    /// For each column the ones around it and how much they count: what is left of it is their mean, so nothing comes out thinner than that.
    around: Vec<Vec<(usize, f64)>>,
    places: Vec<u32>,
    forces: Vec<faer::Col<f64>>,
    leans: Vec<bool>,
    all: f64,
    /// How hard means are pushed apart, towards all or nothing.
    push: f64,
}

impl Search<'_> {
    /// What is left of each column for the plan `x`, and how that changes with the mean around it.
    fn left(&self, x: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let push = self.push;
        let ends = 2.0 * (push / 2.0).tanh();
        self.around
            .iter()
            .zip(self.columns)
            .map(|(around, c)| {
                if c.stays {
                    return (1.0, 0.0);
                }
                let mean: f64 = around.iter().map(|(i, w)| x[*i] * w).sum();
                let t = (push * (mean - 0.5)).tanh();
                (0.5 + t / ends, push * (1.0 - t * t) / ends)
            })
            .unzip()
    }

    fn volume(&self, left: &[f64]) -> f64 {
        left.iter().zip(self.columns).map(|(l, c)| l * c.volume).sum::<f64>() / self.all
    }

    /// Loads the shape and moves the plan towards a stiffer one of `share` of the plastic. Answers where the load moved it.
    fn go(&mut self, x: &mut [f64], share: f64) -> Result<faer::Col<f64>> {
        let (left, slope) = self.left(x);
        let mut stands = vec![AIR; self.model.grid.cells.len()];
        for (c, l) in self.columns.iter().zip(&left) {
            c.cells.iter().for_each(|i| stands[*i] = AIR + (1.0 - AIR) * l.powi(POWER));
        }
        self.model.soften(stands, &self.places);
        let solver = self.model.factor(&self.leans)?;
        let mut solved: Vec<faer::Col<f64>> = self.forces.iter().map(|f| faer::prelude::Solve::solve(&solver, f)).collect();
        let shifts = solved.iter().map(|s| self.model.shift(s)).collect::<Result<Vec<_>>>()?;
        // The work that each column takes up tells how much stiffer more of it would make the part.
        let gains: Vec<f64> = self
            .columns
            .iter()
            .zip(left.iter().zip(&slope))
            .map(|(c, (l, s))| if c.stays { 0.0 } else { POWER as f64 * l.powi(POWER - 1) * s * shifts.iter().map(|b| c.cells.iter().map(|i| self.model.work(*i, b)).sum::<f64>()).sum::<f64>() })
            .collect();
        let (mut gain, mut cost) = (vec![0.0; x.len()], vec![0.0; x.len()]);
        for (i, around) in self.around.iter().enumerate() {
            for (k, w) in around {
                gain[*k] += w * gains[i];
                cost[*k] += w * slope[i] * self.columns[i].volume;
            }
        }
        // The price of plastic at which just that share is bought.
        let old = x.to_vec();
        let (mut lo, mut hi) = (-60.0, 60.0);
        for _ in 0..50 {
            let price = f64::exp((lo + hi) / 2.0);
            for (k, x) in x.iter_mut().enumerate() {
                *x = (old[k] * (gain[k] / (price * cost[k]).max(1e-300)).sqrt()).clamp(old[k] - 0.2, old[k] + 0.2).clamp(0.0, 1.0);
            }
            if self.volume(&self.left(x).0) > share { lo = (lo + hi) / 2.0 } else { hi = (lo + hi) / 2.0 }
        }
        self.leans = self.model.leaning(&solved[0]);
        Ok(solved.swap_remove(0))
    }
}

/// How far a point is from the middle of a round hole.
fn from_bore(p: DVec2, ends: [DVec2; 2]) -> f64 {
    let way = ends[1] - ends[0];
    let t = if way.length_squared() > 0.0 { ((p - ends[0]).dot(way) / way.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(ends[0] + way * t)
}

/// How many pieces it is in, but for crumbs.
fn whole(solid: &Manifold) -> usize {
    solid.decompose().iter().filter(|p| p.volume() > 1.0).count()
}

/// Looks for the lightest shape that is still enough. `kernel` builds it as the edits do, so what is rated is what the user gets. `watch` gets every shape on the way and says whether to go on.
pub fn lighten(kernel: &mut Kernel, doc: &Doc, pieces: &[Piece], req: &LightenRequest, printing: &Printing, watch: &mut dyn FnMut(Tried) -> bool) -> Result<Lightened> {
    let which = chosen(doc, pieces, &req.load.ids)?;
    let [which] = which[..] else { bail!("pick the one part to make lighter") };
    let name = doc.node(&pieces[which].id).map_or("the part", |n| &n.name);
    if pieces[which].bed.is_none() || pieces[which].material.layers.is_none() {
        bail!("{name} is not printed: only prints can be made lighter");
    }
    if doc.node(&pieces[which].id).is_none_or(|n| n.parent.is_some()) {
        bail!("{name} is part of an assembly: take it out of its group first");
    }
    if doc.motion_of(&pieces[which].id).is_some() {
        bail!("{name} moves: take its motion off first");
    }
    let toward = DVec3::from(req.load.toward).normalize_or_zero();
    let Some(span) = bounds(&pieces[which].solid) else { bail!("{name} is empty") };
    let size = span[1] - span[0];

    // Seen from the side across which it is thinnest, of those that show the weight pressing.
    let along = crate::load::axis_of(toward);
    let into = (0..3).filter(|a| *a != along).min_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap_or(0);
    let axes = [(into + 1) % 3, (into + 2) % 3, into];
    if size[into] > size[axes[0]].min(size[axes[1]]) {
        bail!("{name} is not flat enough: this is for hooks, brackets, arms and other parts that lie flat on the bed with the weight pressing along it");
    }
    let mut pieces = pieces.to_vec();
    let up = pieces[which].bed.map_or(DVec3::Z, |bed| bed.inverse() * DVec3::Z);
    let turned = up[into].abs() < 0.99;
    if turned {
        pieces[which].bed = Some(DQuat::from_rotation_arc(DVec3::AXES[into], DVec3::Z));
    }
    let piece = pieces[which].clone();
    let bed = piece.bed.unwrap_or_default();
    let weigh = |solid: &Manifold| grams(solid, &piece.material, bed, printing);
    let before = weigh(&piece.solid);

    let load = LoadRequest { ids: vec![piece.id.clone()], compare: false, ..req.load.clone() };
    let (was, field) = judge(doc, &pieces, &load, printing, Look::Well)?;
    let lying = if turned { " printed lying on its side" } else { "" };
    match was.verdict() {
        Verdict::Enough => {}
        Verdict::Unrated => bail!("{name} can't be rated for this use: {}", was.notes.first().map_or("", |n| n)),
        _ => bail!("{name} is rated for {:.2} kg{lying} as it is, not {} kg: make it stronger first", was.least(), load.kg),
    }
    let stop = || yard_kernel::Error("stopped".into());
    if !watch(Tried { before, grams: before, field }) {
        return Err(stop());
    }

    let strut = req.strut.unwrap_or((2.0 * printing.side).clamp(3.0, 8.0));
    if !(1.0..=50.0).contains(&strut) {
        bail!("`strut` is the least thickness in mm, 1 to 50");
    }
    let picture = moved(&piece.solid, Plate::turn(axes).inverse());
    let shadow = CrossSection::from_polygons(&picture.project());
    let holes: Vec<CrossSection> = piece
        .bores
        .iter()
        .filter_map(|b| {
            let [from, to] = b.ends.map(|p| flat(axes, p));
            let way = to - from;
            (way.length() > 0.5 * b.d).then(|| CrossSection::square(way.length(), b.d, false).translate(0.0, -b.d / 2.0).rotate(way.to_angle().to_degrees()).translate(from.x, from.y))
        })
        .collect();
    let plate = Plate { piece: &piece, axes, deep: [span[0][into], span[1][into]], shadow, holes: CrossSection::batch_union(&holes), strut };

    // Solid all through: struts come out as thick as their walls.
    let test = Test { pieces: &pieces, parts: vec![&piece], req: &load, toward, span, volume: piece.solid.volume(), screws: screws(&[&piece], toward) };
    let made = Made { materials: vec![piece.material], beds: vec![piece.bed], printing: Printing { infill: 100, ..*printing } };
    let step = (plate.shadow.area() / COLUMNS).sqrt().max(0.4);
    let mut steps = DVec3::splat(step);
    steps[into] = step.max(size[into] / DEEP);
    let model = test.model_of(&made, Grid::new(&test.parts, &[None], &made.printing, span, steps), step)?;

    let presses: Vec<Vec<usize>> = match load.at {
        Some(at) => std::iter::once(at).chain(was.tried.iter().copied()).map(|p| model.under(p.into(), load.foot)).collect(),
        None => std::iter::once(model.open.clone()).chain(was.tried.iter().map(|p| model.under((*p).into(), load.foot))).collect(),
    };
    let mut held: Vec<DVec2> = model.held.iter().map(|p| flat(axes, *p)).collect();
    held.extend(presses.iter().flatten().map(|i| flat(axes, model.face(*i))));
    held.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    held.dedup_by(|a, b| a.distance(*b) < 1e-6);
    // Screws are among what is held; the way in for a screwdriver may go.
    let beside = |b: &yard_kernel::Bore| test.screws.iter().any(|s| { let way = (s.ends[1] - s.ends[0]).normalize_or_zero(); (b.ends[0] - s.ends[0]).cross(way).length() < 1.0 && (b.ends[1] - s.ends[0]).cross(way).length() < 1.0 });
    let screwed = matches!(&load.hold, yard_model::Pick::Named(n) if n == "screws");
    let bores: Vec<([DVec2; 2], f64)> = piece.bores.iter().filter(|b| !screwed || !beside(b)).map(|b| (b.ends.map(|p| flat(axes, p)), b.d / 2.0 + strut)).collect();
    let inner = plate.round(&plate.shadow, -strut);
    let mut index = std::collections::HashMap::new();
    let mut columns: Vec<Column> = Vec::new();
    for (i, cell) in model.grid.cells.iter().enumerate().filter(|(i, _)| model.reached[*i]) {
        let (at, size) = (model.grid.point(cell.at), model.grid.size(cell.at));
        let c = *index.entry([cell.at[axes[0]], cell.at[axes[1]]]).or_insert_with(|| {
            let p = flat(axes, at + size / 2.0);
            let stays = held.iter().any(|h| h.distance(p) < 0.75 * strut) || bores.iter().any(|(ends, r)| from_bore(p, *ends) < *r) || (req.outline && inner.winding_number(p.x, p.y) == 0);
            columns.push(Column { at: p, volume: 0.0, cells: Vec::new(), stays });
            columns.len() - 1
        });
        columns[c].volume += cell.filled * size.element_product();
        columns[c].cells.push(i);
    }
    let near = Near::new(&columns, (0.6 * strut).max(1.6 * step));
    let around = columns
        .iter()
        .map(|c| {
            let mut own = Vec::new();
            near.each(&columns, c.at, |i, far| own.push((i, (near.reach - far) * columns[i].volume)));
            let all: f64 = own.iter().map(|(_, w)| w).sum();
            own.iter_mut().for_each(|(_, w)| *w /= all);
            own
        })
        .collect();
    let first = model.press(&presses[0], toward, load.kg * G, None)?;
    let mut search = Search {
        places: model.places(),
        forces: presses.iter().map(|p| model.force(p, toward, load.kg * G)).collect(),
        leans: first.leans.iter().map(|l| l.1).collect(),
        all: columns.iter().map(|c| c.volume).sum(),
        columns: &columns,
        around,
        model,
        push: 0.0,
    };

    let origin = flat(axes, span[0]).round();
    let in_pieces = whole(&piece.solid);
    let mut turns = 0;
    // From one share down to the next.
    let mut settle = |x: &mut [f64], from: f64, to: f64, watch: &mut dyn FnMut(Tried) -> bool| -> Result<Draft> {
        let mut shape = Draft::default();
        for k in 1..=TURNS {
            // First less plastic, then no half ones.
            let done = k as f64 / TURNS as f64;
            search.push = if done <= 0.6 { 4.0 } else { 8.0 };
            let solved = search.go(x, from + (to - from) * (2.0 * done).min(1.0))?;
            turns += 1;
            if turns % 3 == 0 {
                let loops = loops(&plate.sketch(&plate.cut(&columns, &search.left(x).0, step)), origin);
                let solid = plate.without(&section(&loops)?.translate(origin.x, origin.y));
                let bent = search.model.bent(&solved, &search.leans)?;
                let shown = Piece { solid: solid.clone(), ..piece.clone() };
                shape = Draft { grams: weigh(&solid), pieces: whole(&solid), loops, solid };
                if !watch(Tried { before, grams: shape.grams, field: surface(&[&shown], &[0], &search.model, &bent.shift, |n, i| bent.strain(n, i), SKETCHY) }) {
                    return Err(stop());
                }
            }
        }
        Ok(shape)
    };
    // In two pieces it is no part any more, even if one of them would do; and what can't be loaded holds nothing.
    let holds = |shape: &Draft| {
        let mut tried = pieces.clone();
        tried[which].solid = shape.solid.clone();
        shape.pieces <= in_pieces && judge(doc, &tried, &load, printing, Look::Rough).is_ok_and(|(r, _)| r.verdict() == Verdict::Enough && r.least() >= SPARE * load.kg)
    };
    let mut good = std::thread::scope(|s| -> Result<Vec<Draft>> {
        let mut good = Vec::new();
        let mut x = vec![1.0; columns.len()];
        // A shape is rated while the next is looked for.
        let mut rated = None::<(std::thread::ScopedJoinHandle<(bool, Draft)>, Vec<f64>, f64, f64)>;
        let mut from = 1.0;
        for to in SHARES.into_iter().map(Some).chain([None]) {
            let was = x.clone();
            let next = to.map(|to| settle(&mut x, from, to, watch)).transpose()?;
            if let Some((job, was, from, to)) = rated.take() {
                let Ok((held, shape)) = job.join() else { break };
                if !held {
                    // Between the last that held and this.
                    let (mut last, mut from, mut to) = (was, from, to);
                    for _ in 0..2 {
                        let (mut x, mid) = (last.clone(), (from + to) / 2.0);
                        let shape = settle(&mut x, from, mid, watch)?;
                        if holds(&shape) {
                            good.push(shape);
                            (last, from) = (x, mid);
                        } else {
                            to = mid;
                        }
                    }
                    break;
                }
                good.push(shape);
            }
            if let Some((shape, to)) = next.zip(to) {
                rated = Some((s.spawn(|| (holds(&shape), shape)), was, from, to));
                from = to;
            }
        }
        Ok(good)
    })?;

    // The lightest that is still enough when it is built like any other object, printed and looked at closely.
    good.retain(|g| g.grams < (1.0 - WORTH) * before);
    good.sort_by(|a, b| a.grams.total_cmp(&b.grams));
    let faults = |report: &yard_model::Report, id: &str| -> Vec<String> { report.issues.iter().filter(|i| i.level == yard_model::Level::Error && i.node.as_deref() == Some(id)).map(|i| i.code.clone()).collect() };
    let old = faults(&kernel.check(doc)?, &piece.id);
    let free = |base: &str| (1..).map(|i| format!("{base}-{i}")).find(|id| doc.node(id).is_none()).expect("ids never run out");
    let (cut, light) = (free("openings"), free("light"));
    for shape in good {
        let mut at = DVec3::ZERO;
        (at[axes[0]], at[axes[1]], at[into]) = (origin.x, origin.y, ((plate.deep[0] - 1.0) * 100.0).floor() / 100.0);
        let mut openings = NodeInit::from(Shape::Extrude { sketch: Sketch { loops: shape.loops }, h: Num::Val((size[into] + 2.02).ceil()) });
        openings.id = Some(cut.clone());
        openings.name = Some("Openings".into());
        openings.hole = true;
        openings.pos = Some(at.to_array().map(Num::Val));
        openings.rot = Some(euler(Plate::turn(axes).to_scale_rotation_translation().1).map(Num::Val));
        let mut patch = serde_json::Map::new();
        if bed.angle_between(DQuat::IDENTITY) > 1e-6 {
            patch.insert("print".into(), serde_json::json!(Print::Apart(euler(bed))));
        }
        if let Some(m) = doc.node(&piece.id).and_then(|n| n.material.as_ref()) {
            patch.insert("material".into(), m.clone().into());
        }
        let mut fix = vec![Op::Add { node: openings }, Op::Group { ids: vec![piece.id.clone(), cut.clone()], id: Some(light.clone()), name: Some(name.to_owned()), mode: Default::default() }];
        if !patch.is_empty() {
            fix.push(Op::Set { id: light.clone(), patch: patch.into() });
        }

        let mut made = doc.clone();
        if yard_model::apply(&mut made, &fix, &mut |doc, id| kernel.bounds(doc, id).map_err(|e| yard_model::Error::Invalid(e.0))).is_err() {
            continue;
        }
        let Ok(mut real) = kernel.pieces(&made) else { continue };
        let Some(own) = real.iter_mut().find(|p| p.id == light) else { continue };
        own.material = piece.material;
        let (after, one) = (weigh(&own.solid), whole(&own.solid) <= in_pieces);
        if !one || after > (1.0 - WORTH) * before || faults(&kernel.check(&made)?, &light).iter().any(|code| !old.contains(code)) {
            continue;
        }
        let Ok((result, field)) = judge(&made, &real, &LoadRequest { ids: vec![light.clone()], ..load.clone() }, printing, Look::Well) else { continue };
        if result.verdict() != Verdict::Enough {
            continue;
        }
        watch(Tried { before, grams: after, field });
        let mut notes = vec!["Made for this weight at the places tried, and for nothing else: what leans on it, pulls it sideways or touches it elsewhere was not looked at.".to_owned()];
        if turned {
            notes.push("It is to be printed lying on its side now, so the openings need no supports.".into());
        }
        return Ok(Lightened { grams: [before, after], was_rated: was.least(), load: result, fix, notes });
    }
    bail!("{name} has nothing to spare for {} kg: with openings it would be too weak or have walls too thin to print, or the walls around them would take as much plastic as they save", load.kg)
}
