//! 2D outlines to CAD edges and polygons.

use cadrum::Edge;
use glam::{DVec2, DVec3};
use yard_model::{Loop, Num, Pt, Sketch};

use crate::{Result, bail, val};

/// One closed outline as exact segments.
#[derive(Clone, Debug)]
pub struct Outline {
    segs: Vec<Seg>,
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Line(DVec2, DVec2),
    Arc(DVec2, DVec2, DVec2),
    Circle(DVec2, f64),
}

/// An outline with the holes directly inside it.
pub struct Region {
    pub outer: Outline,
    pub holes: Vec<Outline>,
}

fn v2(p: &[Num; 2]) -> DVec2 {
    DVec2::new(val(&p[0]), val(&p[1]))
}

fn lift(p: DVec2) -> DVec3 {
    p.extend(0.0)
}

impl Outline {
    pub fn new(l: &Loop) -> Result<Outline> {
        match l {
            Loop::Circle { at, d } => {
                positive("circle diameter", val(d))?;
                Ok(Outline { segs: vec![Seg::Circle(v2(at), val(d) / 2.0)] })
            }
            Loop::Rect { at, size, r } => {
                let half = v2(size) / 2.0;
                positive("rectangle size", half.min_element())?;
                let r = val(r);
                if r < 0.0 || r > half.min_element() + 1e-9 {
                    bail!("corner radius {r} doesn't fit a {} × {} rectangle", half.x * 2.0, half.y * 2.0);
                }
                let c = v2(at);
                let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| Corner { p: c + half * DVec2::new(x, y), r, via: None });
                path(&corners)
            }
            Loop::Polygon { at, sides, flats, rot } => {
                if !(3..=360).contains(sides) {
                    bail!("a polygon has 3 to 360 sides, not {sides}");
                }
                positive("polygon size", val(flats))?;
                let step = std::f64::consts::TAU / *sides as f64;
                let radius = val(flats) / 2.0 / (step / 2.0).cos();
                // Lies on a flat side before `rot`.
                let first = -std::f64::consts::FRAC_PI_2 - step / 2.0 + val(rot).to_radians();
                let corners: Vec<Corner> = (0..*sides).map(|i| Corner { p: v2(at) + DVec2::from_angle(first + step * i as f64) * radius, r: 0.0, via: None }).collect();
                path(&corners)
            }
            Loop::Slot { at, len, d, rot } => {
                let (len, d) = (val(len), val(d));
                positive("slot width", d)?;
                if len <= d {
                    bail!("a slot must be longer ({len}) than wide ({d})");
                }
                let (h, r) = ((len - d) / 2.0, d / 2.0);
                let turn = DVec2::from_angle(val(rot).to_radians());
                let p = |x: f64, y: f64| v2(at) + turn.rotate(DVec2::new(x, y));
                Ok(Outline {
                    segs: vec![Seg::Line(p(-h, -r), p(h, -r)), Seg::Arc(p(h, -r), p(h + r, 0.0), p(h, r)), Seg::Line(p(h, r), p(-h, r)), Seg::Arc(p(-h, r), p(-h - r, 0.0), p(-h, -r))],
                })
            }
            Loop::Path { pts } => path(&pts.iter().map(|Pt { x, y, r, via }| Corner { p: DVec2::new(val(x), val(y)), r: r.as_ref().map_or(0.0, val), via: via.as_ref().map(v2) }).collect::<Vec<_>>()),
        }
    }

    pub fn edges(&self) -> Result<Vec<Edge>> {
        self.segs
            .iter()
            .map(|s| {
                Ok(match *s {
                    Seg::Line(a, b) => Edge::line(lift(a), lift(b))?,
                    Seg::Arc(a, m, b) => Edge::arc_3pts(lift(a), lift(m), lift(b))?,
                    Seg::Circle(c, r) => Edge::circle(r, DVec3::Z)?.translate(lift(c)),
                })
            })
            .collect()
    }

    /// The outline as a polygon, curves within about 5° per side.
    pub fn polygon(&self) -> Vec<DVec2> {
        let mut out = Vec::new();
        for s in &self.segs {
            match *s {
                Seg::Line(a, _) => out.push(a),
                Seg::Circle(c, r) => out.extend((0..72).map(|i| c + DVec2::from_angle(std::f64::consts::TAU * i as f64 / 72.0) * r)),
                Seg::Arc(a, m, b) => match circumcentre(a, m, b) {
                    None => out.push(a),
                    Some(c) => {
                        let angle = |p: DVec2| (p - c).to_angle();
                        let tau = std::f64::consts::TAU;
                        let ccw = (m - a).perp_dot(b - m) > 0.0;
                        let mut sweep = (angle(b) - angle(a)).rem_euclid(tau);
                        if !ccw {
                            sweep -= tau;
                        }
                        let n = (sweep.abs().to_degrees() / 5.0).ceil().max(1.0) as usize;
                        out.extend((0..n).map(|i| c + DVec2::from_angle(sweep * i as f64 / n as f64).rotate(a - c)));
                    }
                },
            }
        }
        out
    }
}

struct Corner {
    p: DVec2,
    r: f64,
    via: Option<DVec2>,
}

/// Lines and arcs through corners, closed, with rounded corners where asked.
fn path(pts: &[Corner]) -> Result<Outline> {
    let n = pts.len();
    if n < 2 || (n == 2 && pts.iter().all(|p| p.via.is_none())) {
        bail!("an outline needs at least 3 points");
    }
    // Where the segment arriving at and the one leaving each corner stop short for its rounding.
    let mut ends: Vec<(DVec2, DVec2, Option<DVec2>)> = Vec::with_capacity(n);
    for i in 0..n {
        let (prev, cur, next) = (&pts[(i + n - 1) % n], &pts[i], &pts[(i + 1) % n]);
        if cur.r <= 0.0 {
            ends.push((cur.p, cur.p, None));
            continue;
        }
        if cur.via.is_some() || next.via.is_some() {
            bail!("point {}: only corners between straight lines can be rounded", i + 1);
        }
        let (a, b) = ((prev.p - cur.p).normalize_or_zero(), (next.p - cur.p).normalize_or_zero());
        let half = a.angle_to(b).abs() / 2.0;
        if half < 1e-4 || half > std::f64::consts::FRAC_PI_2 - 1e-4 {
            ends.push((cur.p, cur.p, None));
            continue;
        }
        let back = cur.r / half.tan();
        let bisector = (a + b).normalize();
        ends.push((cur.p + a * back, cur.p + b * back, Some(cur.p + bisector * (cur.r / half.sin() - cur.r))));
    }
    let mut segs = Vec::with_capacity(n * 2);
    for i in 0..n {
        let j = (i + 1) % n;
        let (from, to) = (ends[i].1, ends[j].0);
        match pts[j].via {
            Some(via) => segs.push(Seg::Arc(from, via, to)),
            None => {
                let full = pts[j].p - pts[i].p;
                if full.length() < 1e-9 {
                    bail!("points {} and {} are in the same place", i + 1, j + 1);
                }
                if (to - from).dot(full) < -1e-9 * full.length() {
                    bail!("the corner radius at point {} or {} is too large for the line between them", i + 1, j + 1);
                }
                if from.distance(to) > 1e-7 {
                    segs.push(Seg::Line(from, to));
                }
            }
        }
        if let Some(mid) = ends[j].2 {
            segs.push(Seg::Arc(ends[j].0, mid, ends[j].1));
        }
    }
    Ok(Outline { segs })
}

fn circumcentre(a: DVec2, b: DVec2, c: DVec2) -> Option<DVec2> {
    let (ab, ac) = (b - a, c - a);
    let d = 2.0 * ab.perp_dot(ac);
    (d.abs() > 1e-12).then(|| a + DVec2::new(ac.y * ab.length_squared() - ab.y * ac.length_squared(), ab.x * ac.length_squared() - ac.x * ab.length_squared()) / d)
}

pub fn positive(what: &str, v: f64) -> Result<()> {
    if v > 1e-6 { Ok(()) } else { bail!("{what} must be above 0") }
}

fn inside(p: DVec2, poly: &[DVec2]) -> bool {
    let mut odd = false;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

/// Sorts a sketch's outlines into solid regions and their holes by which lies in which.
pub fn regions(sketch: &Sketch) -> Result<Vec<Region>> {
    if sketch.loops.is_empty() {
        bail!("the sketch is empty");
    }
    let outlines = sketch.loops.iter().map(Outline::new).collect::<Result<Vec<_>>>()?;
    let polys: Vec<Vec<DVec2>> = outlines.iter().map(Outline::polygon).collect();
    let within = |i: usize, j: usize| i != j && polys[i].iter().all(|p| inside(*p, &polys[j]));
    let depth: Vec<usize> = (0..polys.len()).map(|i| (0..polys.len()).filter(|j| within(i, *j)).count()).collect();
    Ok((0..polys.len())
        .filter(|i| depth[*i].is_multiple_of(2))
        .map(|i| Region { outer: outlines[i].clone(), holes: (0..polys.len()).filter(|j| depth[*j] == depth[i] + 1 && within(*j, i)).map(|j| outlines[j].clone()).collect() })
        .collect())
}

impl Region {
    /// The outer outline's edges, then each hole's.
    pub fn edges(&self) -> Result<Vec<Edge>> {
        let mut out = self.outer.edges()?;
        for h in &self.holes {
            out.extend(h.edges()?);
        }
        Ok(out)
    }
}
