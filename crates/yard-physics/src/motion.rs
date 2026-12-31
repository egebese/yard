//! Takes every motion from one end to the other and looks at what it runs into.

use glam::{DMat4, DVec3};
use manifold3d::Manifold;
use yard_kernel::{Piece, Result};
use yard_model::{Contact, Doc, Env, Motion, MotionKind, Run, Simulation, Values};

use crate::{bounds, moved, pose};

/// Shared volume in mm³ that is more than touching.
const OVERLAP: f64 = 0.5;
/// Passing closer than this is worth telling, in mm.
const NEAR: f64 = 5.0;
/// The shortest stride along something that is touched or almost touched, in mm. Nothing solid is thinner.
const STRIDE: f64 = 1.0;
/// How exactly the place of a collision is found, in mm.
const EXACT: f64 = 0.05;

struct Body {
    solid: Manifold,
    min: DVec3,
    max: DVec3,
}

impl Body {
    fn new(solid: Manifold) -> Option<Body> {
        let [min, max] = bounds(&solid)?;
        Some(Body { solid, min, max })
    }

    fn corners(&self) -> [DVec3; 8] {
        std::array::from_fn(|i| DVec3::new([self.min.x, self.max.x][i & 1], [self.min.y, self.max.y][i >> 1 & 1], [self.min.z, self.max.z][i >> 2]))
    }
}

/// mm between two boxes; 0 when they overlap.
fn apart([lo, hi]: [DVec3; 2], other: &Body) -> f64 {
    (lo - other.max).max(other.min - hi).max(DVec3::ZERO).length()
}

/// What two solids share when that is more than touching, and where.
fn overlap(a: &Manifold, b: &Manifold) -> Option<DVec3> {
    let both = a.intersection(b);
    let [lo, hi] = bounds(&both)?;
    (both.volume() > OVERLAP).then(|| (lo + hi) / 2.0)
}

/// The pieces as modelled.
fn bodies(pieces: &[Piece]) -> Vec<Option<Body>> {
    pieces.iter().map(|p| Body::new(p.solid.clone())).collect()
}

/// Where two of them overlap.
fn meet(all: &[Option<Body>], a: usize, b: usize) -> Option<DVec3> {
    let (a, b) = (all[a].as_ref()?, all[b].as_ref()?);
    if apart([a.min, a.max], b) > 0.0 { None } else { overlap(&a.solid, &b.solid) }
}

/// One motion with everything that carries it in place.
struct Path<'a> {
    motion: &'a Motion,
    carrier: DMat4,
}

impl Path<'_> {
    /// From where its things are at 0 to where they are at `value`.
    fn at(&self, value: f64) -> DMat4 {
        self.carrier * self.motion.matrix(value) * self.carrier.inverse()
    }

    /// The most any point of `body` moves per unit of the motion, in mm.
    fn speed(&self, body: &Body) -> f64 {
        match self.motion.kind {
            MotionKind::Slide => 1.0,
            MotionKind::Turn => {
                let (centre, axis) = (self.carrier.transform_point3(DVec3::from(self.motion.at)), self.carrier.transform_vector3(self.motion.direction()));
                body.corners().iter().map(|c| (*c - centre).reject_from(axis).length()).fold(0.0, f64::max).to_radians()
            }
        }
    }
}

struct Swept {
    /// The value and place of the first hit.
    hit: Option<(f64, DVec3)>,
    /// The closest it came, and the value there.
    closest: Option<(f64, f64)>,
}

/// Moves `a` from 0 to `end` past `b`.
fn sweep(path: &Path, a: &Body, b: &Body, end: f64) -> Swept {
    let speed = path.speed(a);
    let mut closest: Option<(f64, f64)> = None;
    let (mut before, mut done) = (0.0, 0.0);
    loop {
        let value = end.signum() * done;
        let m = path.at(value);
        let corners = a.corners().map(|c| m.transform_point3(c));
        let span = [corners.iter().fold(DVec3::INFINITY, |l, c| l.min(*c)), corners.iter().fold(DVec3::NEG_INFINITY, |h, c| h.max(*c))];
        let mut gap = apart(span, b);
        if gap < NEAR {
            let here = moved(&a.solid, m);
            gap = here.min_gap(&b.solid, NEAR);
            if gap < NEAR && closest.is_none_or(|(g, _)| gap < g - 1e-6) {
                closest = Some((gap, value));
            }
            if gap <= 0.0
                && let Some(mut at) = overlap(&here, &b.solid)
            {
                let (mut free, mut hit) = (before, done);
                while (hit - free) * speed > EXACT {
                    let half = (free + hit) / 2.0;
                    match overlap(&moved(&a.solid, path.at(end.signum() * half)), &b.solid) {
                        Some(p) => (hit, at) = (half, p),
                        None => free = half,
                    }
                }
                return Swept { hit: Some((end.signum() * free, at)), closest };
            }
        }
        if done >= end.abs() || speed <= 0.0 {
            return Swept { hit: None, closest };
        }
        before = done;
        done = (done + gap.max(STRIDE) / speed).min(end.abs());
    }
}

/// How far the motions really get on their way to `values`, each with the others there already, and what stops them.
/// Pairs that overlap as modelled don't stop each other.
pub fn reach(doc: &Doc, pieces: &[Piece], values: &Values) -> Result<(Values, Vec<Contact>)> {
    let (mut reached, mut stopped) = (values.clone(), Vec::new());
    if values.values().all(|v| *v == 0.0) {
        return Ok((reached, stopped));
    }
    let env = Env::new(&doc.params)?;
    let rest = bodies(pieces);
    for m in &doc.motions {
        let Some(asked) = reached.get(&m.id).copied().filter(|v| *v != 0.0) else { continue };
        let [from, to] = m.range(&env)?;
        let asked = asked.clamp(from, to);
        reached.insert(m.id.clone(), asked);
        let way = run(doc, pieces, m, [asked.min(0.0), asked.max(0.0)], &reached, |a, b| meet(&rest, a, b).is_none());
        // At the very end of the way the search is no finer than this.
        if let Some(first) = way.hits.into_iter().next().filter(|h| (asked - h.value).abs() > 2.0 * EXACT) {
            reached.insert(m.id.clone(), first.value);
            stopped.push(first);
        }
    }
    Ok((reached, stopped))
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

/// Takes one motion from 0 to both ends, with the others at `values`. `free` tells which pairs are looked at.
fn run(doc: &Doc, pieces: &[Piece], motion: &Motion, [from, to]: [f64; 2], values: &Values, free: impl Fn(usize, usize) -> bool) -> Run {
    let mut run = Run { motion: motion.id.clone(), from, to, free: [from, to], ..Run::default() };
    if let Some(lost) = motion.ids.iter().find(|id| !pieces.iter().any(|p| doc.is_within(&p.id, id))) {
        let name = doc.node(lost).map_or(lost.as_str(), |n| &n.name);
        run.error = Some(format!("{name} can't move by itself: it is hidden, has no shape, or is joined with others in a group"));
        return run;
    }
    let mut start = values.clone();
    start.insert(motion.id.clone(), 0.0);
    let path = Path { motion, carrier: motion.on.as_ref().map_or(DMat4::IDENTITY, |on| doc.carry(on, values)) };
    let goes = |i: usize| doc.motion_of(&pieces[i].id).is_some_and(|m| doc.is_carried(&m.id, &motion.id));
    let place = |i: usize| Body::new(moved(&pieces[i].solid, pose(doc, &pieces[i].id, &start)));
    let (movers, others): (Vec<usize>, Vec<usize>) = (0..pieces.len()).partition(|i| goes(*i));
    let movers: Vec<(usize, Body)> = movers.into_iter().filter_map(|i| Some((i, place(i)?))).collect();
    let others: Vec<(usize, Body)> = others.into_iter().filter_map(|i| Some((i, place(i)?))).collect();
    // Closest pass of each thing, unless it is hit.
    let mut near: Vec<Contact> = Vec::new();
    for (o, other) in &others {
        let mut pass: Option<Contact> = None;
        let mut hit = false;
        for end in [from, to] {
            if end == 0.0 {
                continue;
            }
            let mut first: Option<Contact> = None;
            for (i, body) in movers.iter().filter(|(i, _)| free(*i, *o)) {
                let contact = |value: f64, gap: f64, at: Option<DVec3>| Contact { part: pieces[*i].id.clone(), with: pieces[*o].id.clone(), value: round(value), gap: round(gap), at: at.map(Into::into) };
                let Swept { hit: stop, closest } = sweep(&path, body, other, end);
                if let Some((value, at)) = stop
                    && first.as_ref().is_none_or(|f| value.abs() < f.value.abs())
                {
                    first = Some(contact(value, 0.0, Some(at)));
                }
                if let Some((gap, value)) = closest
                    && pass.as_ref().is_none_or(|p| gap < p.gap)
                {
                    pass = Some(contact(value, gap, None));
                }
            }
            if let Some(first) = first {
                hit = true;
                if end < 0.0 {
                    run.free[0] = run.free[0].max(first.value);
                } else {
                    run.free[1] = run.free[1].min(first.value);
                }
                run.hits.push(first);
            }
        }
        near.extend(pass.filter(|_| !hit));
    }
    run.hits.sort_by(|a, b| a.value.abs().total_cmp(&b.value.abs()));
    near.sort_by(|a, b| a.gap.total_cmp(&b.gap));
    run.near = near;
    run
}

/// What every motion runs into with the others at `values`, and what overlaps there.
pub fn simulate(doc: &Doc, pieces: &[Piece], values: &Values) -> Result<Simulation> {
    let env = Env::new(&doc.params)?;
    let ranges = doc.motions.iter().map(|m| Ok(m.range(&env)?)).collect::<Result<Vec<_>>>()?;
    let values: Values = doc.motions.iter().zip(&ranges).map(|(m, [from, to])| (m.id.clone(), values.get(&m.id).map_or(0.0, |v| v.clamp(*from, *to)))).collect();
    let owner: Vec<Option<&Motion>> = pieces.iter().map(|p| doc.motion_of(&p.id)).collect();
    // Pairs that can come nearer to each other or part.
    let pairs: Vec<(usize, usize)> = (0..pieces.len()).flat_map(|a| (0..a).map(move |b| (a, b))).filter(|(a, b)| owner[*a].map(|m| &m.id) != owner[*b].map(|m| &m.id)).map(|(a, b)| if owner[a].is_some() { (a, b) } else { (b, a) }).collect();
    let rest = bodies(pieces);
    let joined: Vec<(usize, usize)> = pairs.iter().copied().filter(|(a, b)| meet(&rest, *a, *b).is_some()).collect();
    let free = |a: usize, b: usize| !joined.contains(&(a, b)) && !joined.contains(&(b, a));

    let posed: Vec<Option<Body>> = pieces.iter().map(|p| Body::new(moved(&p.solid, pose(doc, &p.id, &values)))).collect();
    let overlaps = pairs
        .iter()
        .filter(|(a, b)| free(*a, *b))
        .filter_map(|&(a, b)| {
            let at = meet(&posed, a, b)?;
            Some(Contact { part: pieces[a].id.clone(), with: pieces[b].id.clone(), value: owner[a].map_or(0.0, |m| values[&m.id]), gap: 0.0, at: Some(at.into()) })
        })
        .collect();

    let runs = std::thread::scope(|s| {
        let work: Vec<_> = doc.motions.iter().zip(&ranges).map(|(m, r)| s.spawn(|| run(doc, pieces, m, *r, &values, free))).collect();
        work.into_iter().map(|w| w.join().expect("a sweep only measures")).collect()
    });
    Ok(Simulation { rev: 0, runs, overlaps, joined: joined.iter().map(|(a, b)| [pieces[*a].id.clone(), pieces[*b].id.clone()]).collect() })
}
