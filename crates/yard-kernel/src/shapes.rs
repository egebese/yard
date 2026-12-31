//! Shapes and the changes made to them, with every dimension already a number.

use cadrum::{Boolean, Edge, Face, Frame, Solid, SurfaceKind};
use glam::{DMat4, DQuat, DVec2, DVec3};
use manifold3d::{CrossSection, FillRule};
use yard_model::{Axis, Mod, Num, Pick, Shape, Sketch};

use crate::body::{Body, DISPLAY, features, midpoint};
use crate::sketch::{Outline, positive, regions};
use crate::{Result, bail, val, vec3};

const FONT: &[u8] = include_bytes!("../assets/Inter.ttf");

/// Builds everything except imports and groups, which need the project.
pub fn build(shape: &Shape) -> Result<Body> {
    let one = |s: Solid| Ok(Body::Exact(vec![s]));
    match shape {
        Shape::Box { size, r } => {
            let size = vec3(size);
            positive("box size", size.min_element())?;
            if val(r) > 0.0 {
                let outline = yard_model::Loop::Rect { at: [Num::ZERO, Num::ZERO], size: [size.x.into(), size.y.into()], r: r.clone() };
                return one(Solid::extrude(&Outline::new(&outline)?.edges()?, DVec3::Z * size.z)?);
            }
            let half = DVec3::new(size.x / 2.0, size.y / 2.0, 0.0);
            one(Solid::cube(-half, half + DVec3::Z * size.z))
        }
        Shape::Cylinder { d, h } => {
            positive("diameter", val(d))?;
            positive("height", val(h))?;
            one(Solid::cylinder(val(d) / 2.0, DVec3::Z * val(h)))
        }
        Shape::Cone { d1, d2, h } => {
            let (r1, r2) = (val(d1) / 2.0, val(d2) / 2.0);
            positive("height", val(h))?;
            if r1 < 0.0 || r2 < 0.0 || r1.max(r2) <= 0.0 {
                bail!("a cone needs a diameter above 0 at one end");
            }
            if (r1 - r2).abs() < 1e-9 {
                return one(Solid::cylinder(r1, DVec3::Z * val(h)));
            }
            one(Solid::cone(r1, r2, DVec3::Z * val(h)))
        }
        Shape::Tube { od, id, h } => {
            let (ro, ri) = (val(od) / 2.0, val(id) / 2.0);
            positive("height", val(h))?;
            positive("inner diameter", ri)?;
            if ri >= ro {
                bail!("the inner diameter must be smaller than the outer one");
            }
            one(Solid::extrude(&[Edge::circle(ro, DVec3::Z)?, Edge::circle(ri, DVec3::Z)?], DVec3::Z * val(h))?)
        }
        Shape::Sphere { d } => {
            positive("diameter", val(d))?;
            let r = val(d) / 2.0;
            one(Solid::sphere(r).translate(DVec3::Z * r))
        }
        Shape::Torus { d, t } => {
            let (major, minor) = (val(d) / 2.0, val(t) / 2.0);
            positive("thickness", minor)?;
            if major <= minor {
                bail!("the ring must be wider than its body is thick");
            }
            one(Solid::torus(major, minor, DVec3::Z).translate(DVec3::Z * minor))
        }
        Shape::Prism { sides, flats, h } => {
            positive("height", val(h))?;
            let outline = yard_model::Loop::Polygon { at: [Num::ZERO, Num::ZERO], sides: *sides, flats: flats.clone(), rot: Num::ZERO };
            one(Solid::extrude(&Outline::new(&outline)?.edges()?, DVec3::Z * val(h))?)
        }
        Shape::Wedge { size } => {
            let s = vec3(size);
            positive("wedge size", s.min_element())?;
            let side = [DVec3::new(-s.x / 2.0, -s.y / 2.0, 0.0), DVec3::new(-s.x / 2.0, s.y / 2.0, 0.0), DVec3::new(-s.x / 2.0, -s.y / 2.0, s.z)];
            one(Solid::extrude(&Edge::polygon(&side)?, DVec3::X * s.x)?)
        }
        Shape::Extrude { sketch, h } => {
            positive("height", val(h))?;
            each_region(sketch, |edges| Ok(Solid::extrude(edges, DVec3::Z * val(h))?))
        }
        Shape::Revolve { sketch, angle } => {
            let angle = val(angle);
            if !(angle.abs() > 0.0 && angle.abs() <= 360.0) {
                bail!("the angle must be between 0 and 360°");
            }
            for r in regions(sketch)? {
                if r.outer.polygon().iter().any(|p| p.x < -1e-6) {
                    bail!("a revolved sketch must stay on the right of the axis (x ≥ 0)");
                }
            }
            // Sketch x stays x (the radius), sketch y becomes z.
            each_region(sketch, |edges| {
                let upright: Vec<Edge> = edges.iter().map(|e| e.shallow().rotate_x(std::f64::consts::FRAC_PI_2)).collect();
                Ok(Solid::revolve(&upright, DVec3::ZERO, DVec3::Z, angle.to_radians())?)
            })
        }
        Shape::Sweep { sketch, path, bend } => {
            let pts: Vec<DVec3> = path.iter().map(vec3).collect();
            let spine = spine(&pts, val(bend))?;
            let start = (pts[1] - pts[0]).normalize();
            // The sketch's y points up unless the path starts upwards.
            let up = if start.z.abs() > 0.99 { DVec3::Y } else { DVec3::Z };
            let x = up.cross(start).normalize();
            let turn = DQuat::from_mat3(&glam::DMat3::from_cols(x, start.cross(x), start));
            let (axis, angle) = turn.to_axis_angle();
            let straight = spine.len() == 1;
            each_region(sketch, |edges| {
                let placed: Vec<Edge> = edges.iter().map(|e| e.shallow().rotate(DVec3::ZERO, axis, angle).translate(pts[0])).collect();
                if straight {
                    return Ok(Solid::extrude(&placed, pts[pts.len() - 1] - pts[0])?);
                }
                // Holes are swept on their own and cut out: a pipe shell takes one closed wire.
                let mut loops = split_loops(placed);
                let outer = Solid::sweep(&loops.remove(0), &spine, Frame::Torsion)?;
                let holes = loops.iter().map(|l| Ok(Solid::sweep(l, &spine, Frame::Torsion)?)).collect::<Result<Vec<_>>>()?;
                match holes.iter().map(Boolean::from).reduce(|a, b| a + b) {
                    Some(h) => Ok((&outer - h).build()?),
                    None => Ok(outer),
                }
            })
        }
        Shape::Loft { sections, ruled } => {
            if sections.len() < 2 {
                bail!("a loft needs at least two sections");
            }
            if sections.windows(2).any(|w| val(&w[1].z) <= val(&w[0].z)) {
                bail!("loft sections must go upwards");
            }
            let wires = sections
                .iter()
                .map(|s| match &s.sketch.loops[..] {
                    [l] => Ok(Outline::new(l)?.edges()?.into_iter().map(|e| e.translate(DVec3::Z * val(&s.z))).collect::<Vec<_>>()),
                    _ => bail!("each loft section must be exactly one outline"),
                })
                .collect::<Result<Vec<_>>>()?;
            one(Solid::loft(&wires, *ruled)?)
        }
        Shape::Text { text, size, h, font } => lettering(text, val(size), val(h), font),
        Shape::Thread { d, pitch, h, clearance } => one(thread(val(d) + val(clearance), val(pitch), val(h))?),
        Shape::Mesh { .. } | Shape::Step { .. } | Shape::Group { .. } => unreachable!("built by the kernel"),
    }
}

fn each_region(sketch: &Sketch, make: impl Fn(&[Edge]) -> Result<Solid>) -> Result<Body> {
    let solids = regions(sketch)?.iter().map(|r| make(&r.edges()?)).collect::<Result<Vec<_>>>()?;
    Ok(Body::Exact(solids))
}

/// Splits edges listed loop after loop where an edge returns to its loop's start.
fn split_loops(edges: Vec<Edge>) -> Vec<Vec<Edge>> {
    let mut out: Vec<Vec<Edge>> = Vec::new();
    let mut open: Vec<Edge> = Vec::new();
    for e in edges {
        open.push(e);
        if Edge::is_loop(&open) {
            out.push(std::mem::take(&mut open));
        }
    }
    out
}

/// The path as lines with an arc of radius `bend` in each corner.
fn spine(pts: &[DVec3], bend: f64) -> Result<Vec<Edge>> {
    if pts.len() < 2 || pts.windows(2).any(|w| w[0].distance(w[1]) < 1e-6) {
        bail!("a path needs at least two different points in a row");
    }
    let mut out = Vec::new();
    let mut from = pts[0];
    for w in pts.windows(3) {
        let (a, b) = ((w[0] - w[1]).normalize(), (w[2] - w[1]).normalize());
        let half = a.angle_between(b) / 2.0;
        if half > std::f64::consts::FRAC_PI_2 - 1e-6 {
            continue;
        }
        positive("bend (a path with corners needs one)", bend)?;
        let back = bend / half.tan();
        if back > w[0].distance(w[1]).min(w[1].distance(w[2])) || back > from.distance(w[1]) + 1e-9 {
            bail!("a bend of {bend} doesn't fit between the path's points");
        }
        let (s, e) = (w[1] + a * back, w[1] + b * back);
        if from.distance(s) > 1e-7 {
            out.push(Edge::line(from, s)?);
        }
        out.push(Edge::arc_3pts(s, w[1] + (a + b).normalize() * (bend / half.sin() - bend), e)?);
        from = e;
    }
    let last = pts[pts.len() - 1];
    if from.distance(last) > 1e-7 {
        out.push(Edge::line(from, last)?);
    }
    Ok(out)
}

/// ISO 68-1 profile: a sharp 60° thread, flattened at the root by the core and at the crest by the outside cylinder.
fn thread(d: f64, pitch: f64, h: f64) -> Result<Solid> {
    positive("height", h)?;
    positive("pitch", pitch)?;
    let r = d / 2.0;
    let tooth = 3f64.sqrt() / 2.0 * pitch;
    if r <= tooth * 1.2 {
        bail!("a pitch of {pitch} is too coarse for a {d} mm thread");
    }
    if h / pitch > 200.0 {
        bail!("{} turns are too many", (h / pitch).round());
    }
    // The ridge starts and ends on the end faces: one that runs past them makes OpenCASCADE lose the whole body.
    let helix = Edge::helix(r + tooth / 8.0 - tooth, pitch, h, DVec3::Z, DVec3::X)?;
    let (at, along) = (helix.start_point(), helix.start_tangent());
    let profile: Vec<Edge> = Edge::polygon(&[DVec3::new(0.0, -pitch / 2.0, 0.0), DVec3::new(tooth, 0.0, 0.0), DVec3::new(0.0, pitch / 2.0, 0.0)])?.into_iter().map(|e| e.align_z(along, at).translate(at)).collect();
    let ridge = Solid::sweep(&profile, &[helix], Frame::Up(DVec3::Z))?;
    let core = Solid::cylinder(r - tooth * 5.0 / 8.0, DVec3::Z * h);
    let outside = Solid::cylinder(r, DVec3::Z * h);
    let rod = ((&ridge + &core) * &outside).build()?;
    if !(core.volume()..outside.volume()).contains(&rod.volume()) {
        bail!("the CAD kernel can't make this thread; change its height or pitch a little");
    }
    Ok(rod)
}

/// How wide a line of text comes out in Yard's font, for capitals 1 high.
pub fn text_width(text: &str) -> f64 {
    let face = rustybuzz::Face::from_slice(FONT, 0).expect("the built-in font can be read");
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    let width: i32 = rustybuzz::shape(&face, &[], buffer).glyph_positions().iter().map(|p| p.x_advance).sum();
    width as f64 / face.capital_height().map_or(face.units_per_em() as f64 * 0.7, f64::from)
}

fn lettering(text: &str, size: f64, h: f64, font: &str) -> Result<Body> {
    positive("text size", size)?;
    positive("text height", h)?;
    let custom = if font.is_empty() { None } else { Some(std::fs::read(font).map_err(|e| crate::Error(format!("font {font}: {e}")))?) };
    let mut face = rustybuzz::Face::from_slice(custom.as_deref().unwrap_or(FONT), 0).ok_or_else(|| crate::Error("the font can't be read".into()))?;
    if custom.is_none() {
        // Semibold strokes survive a 0.4 mm nozzle.
        face.set_variations(&[rustybuzz::Variation { tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"), value: 650.0 }]);
    }
    let cap = face.capital_height().map_or(face.units_per_em() as f64 * 0.7, f64::from);
    let k = size / cap;
    let line_height = size * 1.6;
    let lines: Vec<&str> = text.lines().collect();
    let mut all: Vec<Vec<[f64; 2]>> = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(line);
        let run = rustybuzz::shape(&face, &[], buffer);
        let width: f64 = run.glyph_positions().iter().map(|p| p.x_advance as f64).sum::<f64>() * k;
        let mut pen = DVec2::new(-width / 2.0, -(row as f64) * line_height);
        for (g, p) in run.glyph_infos().iter().zip(run.glyph_positions()) {
            let mut outline = Glyph { at: pen + DVec2::new(p.x_offset as f64, p.y_offset as f64) * k, k, last: DVec2::ZERO, contours: vec![] };
            face.outline_glyph(rustybuzz::ttf_parser::GlyphId(g.glyph_id as u16), &mut outline);
            all.extend(outline.contours.into_iter().filter(|c| c.len() > 2));
            pen.x += p.x_advance as f64 * k;
        }
    }
    if all.is_empty() {
        bail!("the text has nothing to show");
    }
    // Variable fonts draw letters from overlapping strokes; the union makes them plain outlines.
    let flat = CrossSection::from_polygons_with_fill_rule(&all, FillRule::NonZero).simplify(size * 0.0005);
    let down = (lines.len() as f64 - 1.0) * line_height / 2.0 - size / 2.0;
    let mut solids = Vec::new();
    for part in flat.decompose() {
        let mut polys = part.to_polygons();
        polys.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
        let mut edges = Vec::new();
        for p in &polys {
            let pts: Vec<DVec3> = p.iter().map(|[x, y]| DVec3::new(*x, *y + down, 0.0)).collect();
            edges.extend(Edge::polygon(&pts)?);
        }
        solids.push(Solid::extrude(&edges, DVec3::Z * h)?);
    }
    Ok(Body::Exact(solids))
}

fn area(p: &[[f64; 2]]) -> f64 {
    p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0
}

struct Glyph {
    at: DVec2,
    k: f64,
    last: DVec2,
    contours: Vec<Vec<[f64; 2]>>,
}

impl Glyph {
    fn push(&mut self, p: DVec2) {
        self.last = p;
        if let Some(c) = self.contours.last_mut() {
            c.push((self.at + p * self.k).into());
        }
    }
}

impl rustybuzz::ttf_parser::OutlineBuilder for Glyph {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(vec![]);
        self.push(DVec2::new(x.into(), y.into()));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(DVec2::new(x.into(), y.into()));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.last, DVec2::new(x1.into(), y1.into()), DVec2::new(x.into(), y.into()));
        for i in 1..=5 {
            let t = i as f64 / 5.0;
            self.push(a.lerp(b, t).lerp(b.lerp(c, t), t));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.last, DVec2::new(x1.into(), y1.into()), DVec2::new(x2.into(), y2.into()), DVec2::new(x.into(), y.into()));
        for i in 1..=8 {
            let t = i as f64 / 8.0;
            let (ab, bc, cd) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
            self.push(ab.lerp(bc, t).lerp(bc.lerp(cd, t), t));
        }
    }
    fn close(&mut self) {}
}

/// Applies one change.
pub fn change(body: Body, m: &Mod) -> Result<Body> {
    match m {
        Mod::Fillet { r, edges } => {
            positive("fillet radius", val(r))?;
            on_edges(body, edges, "fillet", |s, e| s.fillet_edges(val(r), e), &format!("a {} mm fillet doesn't fit these edges; try a smaller one", val(r)))
        }
        Mod::Chamfer { d, edges } => {
            positive("chamfer", val(d))?;
            on_edges(body, edges, "chamfer", |s, e| s.chamfer_edges(val(d), e), &format!("a {} mm chamfer doesn't fit these edges; try a smaller one", val(d)))
        }
        Mod::Shell { t, open } => {
            positive("wall thickness", val(t))?;
            let Body::Exact(solids) = body else { bail!("only CAD bodies can be hollowed, not meshes") };
            let out = solids
                .iter()
                .map(|s| s.shell(-val(t), pick_faces(s, open)?).map_err(|_| crate::Error(format!("walls of {} mm don't fit inside this shape", val(t)))))
                .collect::<Result<Vec<_>>>()?;
            Ok(Body::Exact(out))
        }
        Mod::Array { count, step } => {
            let step = vec3(step);
            repeat(body, count_of(count)?, |i| DMat4::from_translation(step * i as f64))
        }
        Mod::Polar { count, axis, angle } => {
            let n = count_of(count)?;
            let angle = val(angle);
            let step = if (angle.abs() - 360.0).abs() < 1e-9 { angle / n as f64 } else { angle / (n.max(2) - 1) as f64 };
            repeat(body, n, |i| DMat4::from_axis_angle(axis.vec(), (step * i as f64).to_radians()))
        }
        Mod::Mirror { axis, only } => {
            let image = match &body {
                Body::Exact(s) => Body::Exact(s.iter().map(|s| s.mirror(DVec3::ZERO, axis.vec())).collect()),
                Body::Mesh { solid, .. } => Body::mesh(solid.mirror(axis.vec().into())),
            };
            if *only { Ok(image) } else { fuse(vec![body, image]) }
        }
        Mod::Trim { axis, at, above } => trim(body, *axis, val(at), *above),
    }
}

fn count_of(n: &Num) -> Result<usize> {
    let n = val(n).round();
    if (1.0..=500.0).contains(&n) { Ok(n as usize) } else { bail!("the number of copies must be 1 to 500") }
}

fn repeat(body: Body, n: usize, place: impl Fn(usize) -> DMat4) -> Result<Body> {
    fuse((0..n).map(|i| body.placed(place(i))).collect())
}

/// Copies become one body; those that don't touch stay as they are, which is much faster than a boolean.
fn fuse(copies: Vec<Body>) -> Result<Body> {
    let boxes: Vec<_> = copies.iter().map(bounds).collect::<Result<_>>()?;
    let touch = |i: usize, j: usize| boxes[i][0].cmple(boxes[j][1] + 1e-6).all() && boxes[j][0].cmple(boxes[i][1] + 1e-6).all();
    let apart = (0..copies.len()).all(|i| (0..i).all(|j| !touch(i, j)));
    if apart && copies.iter().all(Body::is_exact) {
        return Ok(Body::Exact(
            copies
                .into_iter()
                .flat_map(|b| match b {
                    Body::Exact(s) => s,
                    Body::Mesh { .. } => vec![],
                })
                .collect(),
        ));
    }
    Ok(crate::body::combine(Default::default(), copies, vec![])?.0)
}

pub fn bounds(body: &Body) -> Result<[DVec3; 2]> {
    let none = [DVec3::INFINITY, DVec3::NEG_INFINITY];
    Ok(match body {
        Body::Exact(s) => s.iter().map(Solid::bounding_box).fold(none, |a, b| [a[0].min(b[0]), a[1].max(b[1])]),
        Body::Mesh { solid, .. } => solid.bounding_box().map_or(none, |b| [b.min().into(), b.max().into()]),
    })
}

fn trim(body: Body, axis: Axis, at: f64, above: bool) -> Result<Body> {
    let normal = if above { -axis.vec() } else { axis.vec() };
    let out = match body {
        // Keeps the side the normal points to.
        Body::Mesh { solid, .. } => Body::mesh(solid.trim_by_plane(normal.into(), normal.dot(axis.vec() * at))),
        Body::Exact(solids) => {
            let [lo, hi] = bounds(&Body::Exact(solids.iter().map(Solid::shallow).collect()))?;
            let (lo, hi) = (lo - DVec3::ONE, hi + DVec3::ONE);
            let (mut a, mut b) = (lo, hi);
            let i = axis as usize;
            if above { b[i] = at } else { a[i] = at }
            if a[i] >= b[i] {
                bail!("the cut leaves nothing");
            }
            let keep = Solid::cube(a, b);
            let mut out = Vec::new();
            for s in &solids {
                out.extend((s * &keep).build_vec()?);
            }
            Body::Exact(out)
        }
    };
    if out.is_empty() {
        bail!("the cut leaves nothing");
    }
    Ok(out)
}

type Test = Box<dyn Fn(&[DVec3]) -> bool>;

fn on_edges(body: Body, pick: &Pick, what: &str, f: impl Fn(&Solid, Vec<&Edge>) -> Result<Solid, cadrum::Error>, failed: &str) -> Result<Body> {
    let Body::Exact(solids) = body else { bail!("a {what} needs a CAD body; meshes have no exact edges") };
    let mut any = false;
    let mut out = Vec::with_capacity(solids.len());
    let near = matches!(pick, Pick::Near { .. }).then(|| nearest_solid(&solids, pick));
    for (i, s) in solids.iter().enumerate() {
        let feats = features(s, DISPLAY);
        let chosen: Vec<&Edge> = match (pick, &near) {
            (Pick::Near { near }, Some(owner)) => {
                let mut picked: Vec<&Edge> = Vec::new();
                for (p, _) in near.iter().zip(owner).filter(|(_, o)| **o == i) {
                    let p = DVec3::from(*p);
                    let best = feats.iter().min_by(|a, b| a.edge.project(p).0.distance(p).total_cmp(&b.edge.project(p).0.distance(p)));
                    if let Some(best) = best
                        && picked.iter().all(|e| e.id() != best.edge.id())
                    {
                        picked.push(best.edge);
                    }
                }
                picked
            }
            (Pick::Named(name), _) => {
                let [lo, hi] = s.bounding_box();
                let level = |z: f64| move |p: &DVec3| (p.z - z).abs() < 1e-4;
                let test: Test = match name.as_str() {
                    "all" => Box::new(|_| true),
                    "vertical" => Box::new(|p| p.iter().all(|q| (q.truncate() - p[0].truncate()).length() < 1e-4)),
                    "top" => Box::new(move |p| p.iter().all(level(hi.z))),
                    "bottom" => Box::new(move |p| p.iter().all(level(lo.z))),
                    _ => bail!("no edges are called `{name}`: use all, vertical, top, bottom or near"),
                };
                feats.iter().filter(|f| test(&f.points)).map(|f| f.edge).collect()
            }
            (Pick::Near { .. }, None) => unreachable!(),
        };
        if chosen.is_empty() {
            out.push(s.shallow());
        } else {
            any = true;
            out.push(f(s, chosen).map_err(|_| crate::Error(failed.to_owned()))?);
        }
    }
    if !any {
        bail!("the {what} matches no edge");
    }
    Ok(Body::Exact(out))
}

/// For each picked point, the solid whose surface is closest.
fn nearest_solid(solids: &[Solid], pick: &Pick) -> Vec<usize> {
    let Pick::Near { near } = pick else { return vec![] };
    if solids.len() == 1 {
        return vec![0; near.len()];
    }
    let distance = |s: &Solid, p: DVec3| s.iter_face().map(|f| f.project(p).0.distance(p)).fold(f64::INFINITY, f64::min);
    near.iter().map(|p| (0..solids.len()).min_by(|a, b| distance(&solids[*a], (*p).into()).total_cmp(&distance(&solids[*b], (*p).into()))).unwrap_or(0)).collect()
}

fn pick_faces<'a>(solid: &'a Solid, pick: &Pick) -> Result<Vec<&'a Face>> {
    match pick {
        Pick::Near { near } => Ok(near
            .iter()
            .filter_map(|p| {
                let p = DVec3::from(*p);
                solid.iter_face().min_by(|a, b| a.project(p).0.distance(p).total_cmp(&b.project(p).0.distance(p)))
            })
            .collect()),
        Pick::Named(name) => {
            let dir = match name.as_str() {
                "none" => return Ok(vec![]),
                "top" => DVec3::Z,
                "bottom" => -DVec3::Z,
                "left" => -DVec3::X,
                "right" => DVec3::X,
                "front" => -DVec3::Y,
                "back" => DVec3::Y,
                _ => bail!("no face is called `{name}`: use top, bottom, left, right, front, back, none or near"),
            };
            // The flat faces looking that way that lie furthest out.
            let flat: Vec<(&Face, f64)> = solid.iter_face().filter(|f| matches!(f.surface().map(|s| s.kind), Some(SurfaceKind::Plane))).filter_map(|f| {
                let (at, n) = f.project(f.center());
                (n.dot(dir) > 0.999).then_some((f, at.dot(dir)))
            }).collect();
            let far = flat.iter().map(|f| f.1).fold(f64::NEG_INFINITY, f64::max);
            if flat.is_empty() {
                bail!("there is no flat {name} face to open");
            }
            Ok(flat.into_iter().filter(|f| f.1 > far - 1e-4).map(|f| f.0).collect())
        }
    }
}

/// The edges and faces of a CAD body, for the agent to aim at.
pub fn describe(body: &Body) -> yard_model::Geometry {
    let Body::Exact(solids) = body else { return Default::default() };
    let round = |p: DVec3| p.to_array().map(|v| (v * 1e4).round() / 1e4 + 0.0);
    let mut out = yard_model::Geometry::default();
    for s in solids {
        for f in features(s, DISPLAY) {
            let Some(mid) = midpoint(&f.points) else { continue };
            out.edges.push(yard_model::EdgeInfo { mid: round(mid), start: round(f.points[0]), end: round(f.points[f.points.len() - 1]), length: (crate::body::length(&f.points) * 1e3).round() / 1e3 });
        }
        for f in s.iter_face() {
            let (at, normal) = f.project(f.center());
            let (kind, diameter) = match f.surface().map(|s| s.kind) {
                Some(SurfaceKind::Plane) => ("plane", None),
                Some(SurfaceKind::Cylinder { radius }) => ("cylinder", Some(radius * 2.0)),
                Some(SurfaceKind::Cone { .. }) => ("cone", None),
                Some(SurfaceKind::Sphere { radius }) => ("sphere", Some(radius * 2.0)),
                Some(SurfaceKind::Torus { .. }) => ("torus", None),
                None => ("free", None),
            };
            out.faces.push(yard_model::FaceInfo { at: round(at), normal: round(normal), area: (f.area() * 100.0).round() / 100.0, kind: kind.into(), diameter });
        }
    }
    out
}
