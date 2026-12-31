//! How firmly something stands: its centre of gravity over the outline it stands on.

use glam::{DVec2, DVec3};
use manifold3d::Manifold;
use yard_kernel::{Piece, Result};
use yard_model::{Doc, TipRequest, TipResult};

use crate::motion::reach;
use crate::{G, bail, bounds, chosen, moved, pose};

/// What is within this many mm of the lowest point stands on the ground.
const FOOT: f64 = 0.3;

fn triangles(solid: &Manifold) -> impl Iterator<Item = [DVec3; 3]> {
    let (props, n, idx) = solid.to_mesh_f64();
    let corners: Vec<[DVec3; 3]> = idx.as_chunks::<3>().0.iter().map(|t| t.map(|i| DVec3::from_slice(&props[i as usize * n..]))).collect();
    corners.into_iter()
}

fn centre(solid: &Manifold) -> DVec3 {
    // Sums of signed tetrahedra from the origin.
    let (sum, volume) = triangles(solid).fold((DVec3::ZERO, 0.0), |(sum, volume), [a, b, c]| {
        let v = a.dot(b.cross(c));
        (sum + (a + b + c) * v, volume + v)
    });
    sum / (4.0 * volume)
}

/// Counter-clockwise outline around `points`.
fn hull(mut points: Vec<DVec2>) -> Vec<DVec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup_by(|a, b| a.distance(*b) < 1e-6);
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = DVec2>| {
        let mut out: Vec<DVec2> = Vec::new();
        for p in points {
            while out.len() > 1 && (out[out.len() - 1] - out[out.len() - 2]).perp_dot(p - out[out.len() - 1]) <= 1e-9 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter().copied());
    out.extend(half(&mut points.iter().rev().copied()));
    out
}

pub fn tip(doc: &Doc, pieces: &[Piece], req: &TipRequest) -> Result<TipResult> {
    if !req.kg.is_finite() || req.kg < 0.0 {
        bail!("the extra weight is in kg, 0 or more");
    }
    let (values, stopped) = reach(doc, pieces, &req.values)?;
    let bodies: Vec<(Manifold, f64)> = chosen(doc, pieces, &req.ids)?.into_iter().map(|i| (moved(&pieces[i].solid, pose(doc, &pieces[i].id, &values)), pieces[i].kg)).collect();
    let (lo, hi) = bodies.iter().filter_map(|(s, _)| bounds(s)).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), [a, b]| (lo.min(a), hi.max(b)));
    let (mut kg, mut sum) = bodies.iter().fold((0.0, DVec3::ZERO), |(kg, sum), (s, w)| (kg + w, sum + centre(s) * *w));
    if req.kg > 0.0 {
        kg += req.kg;
        sum += req.at.map_or(DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z), DVec3::from) * req.kg;
    }
    let centre = sum / kg;
    let base = hull(bodies.iter().flat_map(|(s, _)| triangles(s)).flatten().filter(|p| p.z < lo.z + FOOT).map(DVec3::truncate).collect());
    // The edge nearest to under the centre is the one it tips over. On a point or a line it tips at once.
    let (margin, toward) = if base.len() < 3 {
        (0.0, DVec2::X)
    } else {
        (0..base.len())
            .map(|i| {
                let (a, b) = (base[i], base[(i + 1) % base.len()]);
                let out = -(b - a).perp().normalize();
                ((a - centre.truncate()).dot(out), out)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("an outline has edges")
    };
    let height = hi.z - lo.z;
    Ok(TipResult {
        rev: 0,
        kg,
        centre: centre.into(),
        base: base.into_iter().map(Into::into).collect(),
        base_z: lo.z,
        margin,
        toward: toward.into(),
        angle: (margin.max(0.0) / (centre.z - lo.z)).atan().to_degrees(),
        push: kg * G * margin.max(0.0) / height,
        height,
        stopped,
    })
}
