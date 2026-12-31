//! Will it print? Measures each part against the printer.

use std::collections::BTreeMap;

use glam::{DMat4, DQuat, DVec3};
use manifold3d::Manifold;
use yard_model::{Advice, AdviceKind, Axis, Doc, GroupOp, Issue, Level, Mod, Node, NodeEval, Op, Part, Print, Report, Shape, euler, quat, tidy};

use crate::body::DISPLAY;
use crate::{Result, WorldPart};

struct Tri {
    corners: [DVec3; 3],
    centre: DVec3,
    normal: DVec3,
    area: f64,
    low: f64,
}

fn tris(solid: &Manifold) -> Vec<Tri> {
    let (props, n, idx) = solid.to_mesh_f64();
    let point = |i: u64| DVec3::from_slice(&props[i as usize * n..]);
    idx.as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(point);
            let cross = (b - a).cross(c - a);
            Tri { corners: [a, b, c], centre: (a + b + c) / 3.0, normal: cross.normalize_or_zero(), area: cross.length() / 2.0, low: a.z.min(b.z).min(c.z) }
        })
        .collect()
}

/// Closer to the bed than this counts as on it.
const TOUCH: f64 = 0.02;

/// Shared volume in mm³ that is more than touching.
const OVERLAP: f64 = 0.5;

fn near([lo, hi]: [DVec3; 2], [olo, ohi]: [DVec3; 2]) -> bool {
    (lo.cmple(ohi + TOUCH) & olo.cmple(hi + TOUCH)).all()
}

/// The area hanging more steeply than the limit, and the area on the bed, with the model turned by `turn` and set down.
fn stance(tris: &[Tri], turn: DQuat, limit: f64) -> (f64, f64) {
    let up = turn.inverse() * DVec3::Z;
    let floor = tris.iter().map(|t| t.centre.dot(up)).fold(f64::INFINITY, f64::min);
    tris.iter().fold((0.0, 0.0), |(hang, touch), t| {
        let down = -t.normal.dot(up);
        if down > 0.999 && t.centre.dot(up) - floor < TOUCH {
            (hang, touch + t.area)
        } else if down > limit {
            (hang + t.area, touch)
        } else {
            (hang, touch)
        }
    })
}

/// A printer spans a gap this wide between two walls without supports.
const BRIDGE: f64 = 22.0;
/// And lays this much over an edge.
const LEDGE: f64 = 1.2;

/// The hanging area that neither spans a short gap nor clings to a wall, as the part stands. `floor` is its lowest point.
fn sagging(solid: &Manifold, tris: &[Tri], limit: f64, floor: f64) -> f64 {
    let hanging = || tris.iter().filter(|t| -t.normal.z > limit && !(t.normal.z < -0.999 && t.low - floor < TOUCH));
    // Looks every 3 mm or so.
    let steps = |t: &Tri| ((t.area * 2.0).sqrt() / 3.0).ceil().clamp(1.0, 40.0) as usize;
    // A sculpted model hangs in thousands of places: its area says enough.
    if hanging().map(|t| steps(t).pow(2)).sum::<usize>() > 40_000 {
        return hanging().map(|t| t.area).sum();
    }
    let wall = |from: DVec3, to: DVec3| solid.ray_cast(from.into(), to.into()).into_iter().map(|h| DVec3::from(h.position).distance(from)).fold(f64::INFINITY, f64::min);
    let held = |p: DVec3| {
        // The first layers squeeze out under a rounded bottom edge.
        if p.z - floor < 0.5 {
            return true;
        }
        let p = p - DVec3::Z * 0.3;
        (0..4).any(|k| {
            let (y, x) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
            let reach = DVec3::new(x, y, 0.0) * BRIDGE;
            let (one, other) = (wall(p, p + reach), wall(p, p - reach));
            one + other <= BRIDGE || one.min(other) <= LEDGE
        })
    };
    hanging()
        .map(|t| {
            let ([a, b, c], n) = (t.corners, steps(t));
            let point = |u: f64, v: f64| a + (b - a) * (u / n as f64) + (c - a) * (v / n as f64);
            let free = (0..n)
                .flat_map(|i| (0..n - i).flat_map(move |j| [Some((i as f64 + 1.0 / 3.0, j as f64 + 1.0 / 3.0)), (i + j + 1 < n).then_some((i as f64 + 2.0 / 3.0, j as f64 + 2.0 / 3.0))]))
                .flatten()
                .filter(|&(u, v)| !held(point(u, v)))
                .count();
            t.area * free as f64 / (n * n) as f64
        })
        .sum()
}

/// The thinnest place where two surfaces face away from each other, and where it is.
fn thinnest(solid: &Manifold, tris: &[Tri], reach: f64) -> Option<(f64, DVec3)> {
    // Largest triangles first: slivers say little about walls.
    let mut order: Vec<&Tri> = tris.iter().filter(|t| t.area > 1e-3).collect();
    order.sort_by(|a, b| b.area.total_cmp(&a.area));
    let mut best: Option<(f64, DVec3)> = None;
    for t in order.into_iter().take(6000) {
        let start = t.centre - t.normal * 1e-4;
        let end = t.centre - t.normal * reach;
        let exit = solid.ray_cast(start.into(), end.into()).into_iter().filter(|h| h.crossing < 0).min_by(|a, b| a.distance.total_cmp(&b.distance));
        let Some(exit) = exit else { continue };
        // Wedge-shaped edges get arbitrarily thin; only near-parallel sides make a wall.
        if DVec3::from(exit.normal).dot(-t.normal) < 0.94 {
            continue;
        }
        let d = DVec3::from(exit.position).distance(t.centre);
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, (t.centre + DVec3::from(exit.position)) / 2.0));
        }
    }
    best
}

pub fn report(doc: &Doc, eval: &BTreeMap<String, NodeEval>, parts: &[WorldPart]) -> Result<Report> {
    let p = &doc.printer;
    let bed = DVec3::from(p.bed);
    let limit = p.overhang.to_radians().sin() + 1e-3;
    let mut measured = Vec::new();
    let mut issues = Issues(Vec::new());

    for n in &doc.nodes {
        let e = &eval[&n.id];
        if let Some(error) = &e.error {
            let level = if e.mesh.is_none() || !matches!(n.shape, Shape::Mesh { .. }) { Level::Error } else { Level::Info };
            issues.add(level, "broken", Some(&n.id), format!("{}: {error}", n.name), None, vec![]);
        }
        if n.hole && n.parent.is_none() && !n.hidden {
            issues.add(Level::Info, "loose_hole", Some(&n.id), format!("{} is a hole outside any group, so it cuts nothing. Group it with the object it should cut.", n.name), None, vec![]);
        }
    }

    // A part printed by itself has no neighbours, and always stands in the middle of the bed.
    let mut solids: Vec<(&Node, Manifold, [DVec3; 2], Option<DMat4>)> = Vec::new();
    for part in parts {
        let solid = part.body.to_manifold(DISPLAY)?;
        if let Some(b) = solid.bounding_box() {
            solids.push((part.node, solid, [b.min().into(), b.max().into()], part.moved));
        }
    }
    for (i, (node, solid, [lo, hi], moved)) in solids.iter().enumerate() {
        let (id, name, lo, hi) = (node.id.as_str(), node.name.as_str(), *lo, *hi);
        let ids = || vec![id.to_owned()];
        let join = |other: &Node| vec![Op::Group { ids: vec![other.id.clone(), id.to_owned()], id: None, name: Some(other.name.clone()), mode: GroupOp::Union }];
        let size = hi - lo;
        let tris = tris(solid);
        let turned = |axis: Axis, deg: f64| match node.print {
            Print::Apart(now) => vec![Op::Set { id: id.to_owned(), patch: serde_json::json!({ "print": Print::Apart(euler(quat((axis.vec() * deg).into()) * quat(now))) }) }],
            _ => vec![Op::Rotate { ids: ids(), axis, deg, about: None }, Op::Drop { ids: ids() }],
        };
        let first = issues.0.len();

        let fits = |s: DVec3| s.z <= bed.z + 1e-6 && ((s.x <= bed.x + 1e-6 && s.y <= bed.y + 1e-6) || (s.y <= bed.x + 1e-6 && s.x <= bed.y + 1e-6));
        if !fits(size) {
            let other = [(DVec3::new(size.x, size.z, size.y), Axis::X), (DVec3::new(size.z, size.y, size.x), Axis::Y)].into_iter().find(|(s, _)| fits(*s));
            let (hint, fix) = match other {
                Some((_, axis)) => ("It fits when turned on its side.", turned(axis, 90.0)),
                None => ("Cut it into pieces with `trim`, or scale it down.", vec![]),
            };
            issues.add(Level::Error, "too_big", Some(id), format!("{name} is {:.1} × {:.1} × {:.1} mm, larger than the {:.0} × {:.0} × {:.0} mm printer. {hint}", size.x, size.y, size.z, bed.x, bed.y, bed.z), None, fix);
        } else if (lo.truncate().cmplt(-bed.truncate() / 2.0 - 1e-6) | hi.truncate().cmpgt(bed.truncate() / 2.0 + 1e-6)).any() {
            let half = bed.truncate() / 2.0;
            let by = (-half - lo.truncate()).max(glam::DVec2::ZERO) + (half - hi.truncate()).min(glam::DVec2::ZERO);
            issues.add(Level::Error, "off_bed", Some(id), format!("{name} reaches over the edge of the bed."), None, vec![Op::Move { ids: ids(), by: [by.x, by.y, 0.0] }]);
        }
        if lo.z < -TOUCH {
            issues.add(Level::Error, "off_bed", Some(id), format!("{name} goes {:.2} mm below the bed.", -lo.z), Some(DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z)), vec![Op::Drop { ids: ids() }]);
        } else if let Some((under, ..)) = solids.iter().enumerate().filter(|(j, _)| *j != i && lo.z > TOUCH).map(|(_, s)| s).find(|(_, s, [olo, ohi], apart)| moved.is_none() && apart.is_none() && near([lo, hi], [*olo, *ohi]) && solid.min_gap(s, 0.1) <= TOUCH) {
            // Overlapping ones are reported as such.
            if solids.iter().all(|(n, s, ..)| n.id != under.id || solid.intersection(s).volume() <= OVERLAP) {
                issues.add(Level::Warning, "unjoined", Some(id), format!("{name} rests on {} without being joined to it. Group them to print as one.", under.name), None, join(under));
            }
        } else if lo.z > TOUCH {
            issues.add(Level::Error, "floating", Some(id), format!("{name} floats {:.2} mm above the bed.", lo.z), Some(DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z)), vec![Op::Drop { ids: ids() }]);
        }

        let pieces = solid.decompose();
        if pieces.len() > 1 {
            let loose: Vec<_> = pieces.iter().filter_map(|p| p.bounding_box()).filter(|b| b.min()[2] > lo.z + TOUCH).collect();
            if let Some(b) = loose.first() {
                issues.add(Level::Error, "loose_parts", Some(id), format!("{} of the {} pieces of {name} hang in the air, touching nothing.", loose.len(), pieces.len()), Some(b.center().into()), vec![]);
            } else if !matches!(node.shape, Shape::Group { op: GroupOp::Assembly }) {
                issues.add(Level::Info, "loose_parts", Some(id), format!("{name} is {} separate pieces.", pieces.len()), None, vec![]);
            }
        }

        let wall = thinnest(solid, &tris, size.length() + 1.0);
        if let Some((d, at)) = wall.filter(|(d, _)| *d < p.nozzle * 2.0 - 0.01) {
            let (level, what) = if d < p.nozzle - 0.01 { (Level::Error, "won't print") } else { (Level::Warning, "will be weak") };
            issues.add(level, "thin_wall", Some(id), format!("{name} has a {d:.2} mm wall, which {what} with a {} mm nozzle. Make it {:.1} mm or more.", p.nozzle, p.nozzle * 2.0), Some(at), vec![]);
        }

        let (hang, touch) = stance(&tris, DQuat::IDENTITY, limit);
        let hang = if hang > 15.0 { sagging(solid, &tris, limit, lo.z) } else { hang };
        // Spots smaller than a fingertip come out rough, not wrong.
        if hang > 40.0 {
            let worst = tris.iter().filter(|t| -t.normal.z > limit && !(t.normal.z < -0.999 && t.low - lo.z < TOUCH)).max_by(|a, b| a.area.total_cmp(&b.area)).map(|t| t.centre);
            // Would another side down be clearly better?
            let quarter = std::f64::consts::FRAC_PI_2;
            let turns = [(Axis::X, 90.0), (Axis::X, -90.0), (Axis::X, 180.0), (Axis::Y, 90.0), (Axis::Y, -90.0)];
            let better = turns
                .into_iter()
                .map(|(axis, deg)| (axis, deg, stance(&tris, DQuat::from_axis_angle(axis.vec(), deg / 90.0 * quarter), limit)))
                .filter(|(_, _, (h, t))| *h < hang * 0.4 && *t > (touch * 0.5).max(25.0))
                .min_by(|a, b| a.2.0.total_cmp(&b.2.0));
            let (hint, fix) = match better {
                Some((axis, deg, (h, _))) if h < 0.5 => ("Turned another way it has none.".into(), turned(axis, deg)),
                Some((axis, deg, (h, _))) => (format!("Turning it leaves only {h:.0} mm²."), turned(axis, deg)),
                None => ("Print it with supports, or give those faces a chamfer.".into(), vec![]),
            };
            issues.add(Level::Warning, "overhang", Some(id), format!("{name} has {hang:.0} mm² hanging more than {:.0}° from vertical. {hint}", p.overhang), worst, fix);
        }
        if lo.z.abs() <= TOUCH && touch < (size.x * size.y * 0.03).max(20.0) {
            // Scans and generated models rarely have a flat foot: slicing off the lowest bit gives them one.
            let e = &eval[id];
            let sliced = node.mods.iter().any(|m| matches!(m, Mod::Trim { axis: Axis::Z, .. }));
            let upright = matches!(node.shape, Shape::Mesh { .. }) && e.rot == [0.0; 3] && node.parent.is_none() && !sliced && moved.is_none();
            let fix = if upright {
                let mut mods = node.mods.clone();
                mods.push(Mod::Trim { axis: Axis::Z, at: tidy((lo.z - e.pos[2] + (size.z * 0.015).max(0.6)) / e.scale).into(), above: false });
                vec![Op::Set { id: id.into(), patch: serde_json::json!({ "mods": mods }) }, Op::Drop { ids: ids() }]
            } else {
                vec![]
            };
            issues.add(Level::Warning, "small_contact", Some(id), format!("{name} touches the bed with only {touch:.0} mm². Use a brim, or flatten its underside."), None, fix);
        }

        let cm3 = solid.volume() / 1000.0;
        measured.push(Part {
            id: id.into(),
            name: name.into(),
            size: size.to_array().map(|v| (v * 100.0).round() / 100.0),
            volume_cm3: (cm3 * 100.0).round() / 100.0,
            grams: (cm3 * p.density * 10.0).round() / 10.0,
            watertight: solid.status().is_ok(),
            min_wall: wall.map(|w| (w.0 * 100.0).round() / 100.0),
            overhang_mm2: hang.round(),
            contact_mm2: touch.round(),
        });
        // Places are shown in the scene, not on the bed the part was measured on.
        if let Some(back) = moved.map(|m| m.inverse()) {
            for at in issues.0[first..].iter_mut().filter_map(|i| i.at.as_mut()) {
                *at = back.transform_point3(DVec3::from(*at)).into();
            }
        }
        for (other, s, bounds, apart) in &solids[..i] {
            if moved.is_some() || apart.is_some() || !near([lo, hi], *bounds) {
                continue;
            }
            let shared = solid.intersection(s);
            if shared.volume() > OVERLAP {
                let message = format!("{name} and {} overlap by {:.1} mm³. Group them to print as one, or move them apart.", other.name, shared.volume());
                issues.add(Level::Warning, "overlap", Some(id), message, shared.bounding_box().map(|b| b.center().into()), join(other));
            }
        }
    }
    issues.0.sort_by_key(|i| i.level);
    Ok(Report { issues: issues.0, parts: measured })
}

/// What a report means for the slicer: which parts need supports or a brim, and why.
pub fn advice(report: &Report) -> Vec<Advice> {
    let of_issues = report.issues.iter().filter_map(|i| {
        let about = match i.code.as_str() {
            "overhang" => AdviceKind::Supports,
            "small_contact" => AdviceKind::Brim,
            _ => return None,
        };
        Some(Advice { about, node: i.node.clone(), message: i.message.clone(), fix: i.fix.clone() })
    });
    // A tower on a small foot gets knocked over by the nozzle.
    let shaky = |p: &&Part| p.contact_mm2 >= 20.0 && p.size[2].powi(2) > 25.0 * p.contact_mm2 && !report.issues.iter().any(|i| i.code == "small_contact" && i.node.as_ref() == Some(&p.id));
    let of_parts = report.parts.iter().filter(shaky).map(|p| Advice {
        about: AdviceKind::Brim,
        node: Some(p.id.clone()),
        message: format!("{} stands {:.0} mm tall on only {:.0} mm². A brim holds it.", p.name, p.size[2], p.contact_mm2),
        fix: vec![],
    });
    of_issues.chain(of_parts).collect()
}

struct Issues(Vec<Issue>);

impl Issues {
    fn add(&mut self, level: Level, code: &str, node: Option<&str>, message: String, at: Option<DVec3>, fix: Vec<Op>) {
        self.0.push(Issue { level, code: code.into(), node: node.map(Into::into), message, at: at.map(Into::into), fix });
    }
}
