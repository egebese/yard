//! Technical drawings: views with hidden lines removed, dimensions and a title block, as SVG, DXF or PDF.

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write as _;

use cadrum::{Edge, SurfaceKind};
use glam::{DVec2, DVec3};
use manifold3d::Manifold;
use yard_model::{Doc, DrawingOptions, Env, MeshData, View};

use crate::body::{Body, DISPLAY, creases, features, length};
use crate::{Error, Result, WorldPart, bail};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    Visible,
    Hidden,
    Centre,
    Dimension,
    Frame,
}

impl Layer {
    const ALL: [Layer; 5] = [Layer::Frame, Layer::Hidden, Layer::Centre, Layer::Visible, Layer::Dimension];

    /// DXF name, DXF colour, line width on paper in mm, dashes.
    fn style(self) -> (&'static str, u8, f64, &'static str) {
        match self {
            Layer::Visible => ("VISIBLE", 7, 0.5, ""),
            Layer::Hidden => ("HIDDEN", 8, 0.25, "2 1"),
            Layer::Centre => ("CENTER", 1, 0.18, "5 1 1 1"),
            Layer::Dimension => ("DIMENSIONS", 5, 0.18, ""),
            Layer::Frame => ("FRAME", 7, 0.35, ""),
        }
    }
}

enum Prim {
    Line(DVec2, DVec2),
    Circle(DVec2, f64),
    Arrow([DVec2; 3]),
    /// Position of the baseline's middle (or left end), cap height, angle in degrees.
    Text { at: DVec2, size: f64, angle: f64, centred: bool, text: String },
}

/// A sheet of paper in mm, y up from the bottom left corner.
pub struct Sheet {
    size: DVec2,
    /// Paper mm per model mm.
    scale: f64,
    prims: Vec<(Layer, Prim)>,
}

const MARGIN: f64 = 8.0;
const TITLE: DVec2 = DVec2::new(120.0, 20.0);
/// Room around each view for its dimensions.
const GAP: f64 = 17.0;
const TEXT: f64 = 2.5;

struct Projection {
    view: View,
    right: DVec3,
    up: DVec3,
    toward: DVec3,
    /// Bounds in model mm on the view's plane.
    lo: DVec2,
    hi: DVec2,
}

impl Projection {
    fn new(view: View, points: &[DVec3]) -> Projection {
        let (toward, up) = view.frame();
        let up = (up - toward * toward.dot(up)).normalize();
        let right = up.cross(toward);
        let (lo, hi) = points.iter().map(|p| DVec2::new(p.dot(right), p.dot(up))).fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        Projection { view, right, up, toward, lo, hi }
    }
    fn flat(&self, p: DVec3) -> DVec2 {
        DVec2::new(p.dot(self.right), p.dot(self.up))
    }
}

/// Column and row of a view on the sheet, third-angle: the top view above the front, the right one to its right.
fn cell(v: View) -> (usize, usize) {
    match v {
        View::Left => (0, 1),
        View::Front => (1, 1),
        View::Right => (2, 1),
        View::Back => (3, 1),
        View::Top => (1, 0),
        View::Bottom => (1, 2),
        View::Iso => (2, 0),
    }
}

pub fn sheet(doc: &Doc, parts: &[WorldPart], opts: &DrawingOptions) -> Result<Sheet> {
    let size = match opts.sheet.to_ascii_lowercase().as_str() {
        "a4" => DVec2::new(297.0, 210.0),
        "a3" => DVec2::new(420.0, 297.0),
        s => bail!("no sheet `{s}`: use a4 or a3"),
    };
    let mut views: Vec<View> = Vec::new();
    for name in opts.views.split(',').map(str::trim).filter(|v| !v.is_empty()) {
        let view = serde_json::from_value(name.into()).map_err(|_| Error(format!("no view `{name}`: use front, back, left, right, top, bottom or iso")))?;
        if !views.contains(&view) {
            views.push(view);
        }
    }
    if views.is_empty() {
        bail!("the drawing has no views");
    }

    let meshes = parts.iter().map(|p| p.body.display()).collect::<Result<Vec<_>>>()?;
    let points: Vec<DVec3> = meshes.iter().flat_map(|m| &m.positions).map(|p| DVec3::from(p.map(f64::from))).collect();
    let all: Vec<Projection> = views.iter().map(|v| Projection::new(*v, &points)).collect();

    let (mut cols, mut rows) = ([0.0f64; 4], [0.0f64; 3]);
    for p in &all {
        let (c, r) = cell(p.view);
        let s = p.hi - p.lo;
        cols[c] = cols[c].max(s.x);
        rows[r] = rows[r].max(s.y);
    }
    let count = |a: &[f64]| a.iter().filter(|v| **v > 0.0).count() as f64;
    let room = size - DVec2::splat(MARGIN * 2.0) - DVec2::new(count(&cols) * GAP * 2.0, count(&rows) * GAP * 2.0) - DVec2::new(0.0, TITLE.y * 0.5);
    let total = DVec2::new(cols.iter().sum(), rows.iter().sum());
    const SCALES: [f64; 13] = [20.0, 10.0, 5.0, 4.0, 2.0, 1.0, 0.5, 0.25, 0.2, 0.1, 0.05, 0.02, 0.01];
    let scale = if opts.scale > 0.0 { opts.scale } else { SCALES.into_iter().find(|s| (total * *s).cmple(room).all()).unwrap_or(0.005) };

    let mut out = Sheet { size, scale, prims: vec![] };
    out.frame(doc, parts, scale);

    // Views are spread evenly over the paper above the title block.
    let spare = (size - DVec2::splat(MARGIN * 2.0) - DVec2::new(0.0, TITLE.y * 0.5) - total * scale - DVec2::new(count(&cols), count(&rows)) * GAP * 2.0).max(DVec2::ZERO) / DVec2::new(count(&cols) + 1.0, count(&rows) + 1.0);
    let place = |p: &Projection| {
        let (c, r) = cell(p.view);
        let before = |a: &[f64], n: usize, spare: f64| -> f64 { a[..n].iter().filter(|v| **v > 0.0).map(|v| v * scale + GAP * 2.0 + spare).sum::<f64>() + spare + GAP + a[n] * scale / 2.0 };
        let centre = DVec2::new(MARGIN + before(&cols, c, spare.x), size.y - MARGIN - before(&rows, r, spare.y));
        centre - (p.lo + p.hi) / 2.0 * scale
    };

    let solids = parts.iter().map(|p| p.body.to_manifold(DISPLAY)).collect::<Result<Vec<_>>>()?;
    let solid = Manifold::batch_union(&solids);
    let extent = points.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let reach = (extent.1 - extent.0).length().max(1.0);
    let sharp: Vec<Vec<DVec3>> = parts.iter().zip(&meshes).flat_map(|(p, m)| sharp_edges(&p.body, m)).collect();
    let bores: Vec<Bore> = parts.iter().flat_map(|p| find_bores(&p.body)).collect();
    let env = Env::new(&doc.params)?;

    for p in &all {
        let at = place(p);
        let paper = |q: DVec2| at + q * scale;
        // Round edges seen square-on stay true circles, so CAD programs can snap to and measure them.
        let mut lines = Vec::new();
        let mut circles: Vec<(bool, DVec2, f64)> = Vec::new();
        for edge in &sharp {
            match round(edge, p) {
                Some((c, r)) => {
                    let states: Vec<bool> = edge.windows(2).map(|w| sees(p, &solid, reach, w[0], w[1], 0.5)).collect();
                    if states.iter().all(|s| *s == states[0]) {
                        circles.push((states[0], c, r));
                    } else {
                        lines.push(edge.clone());
                    }
                }
                None => lines.push(edge.clone()),
            }
        }
        circles.sort_by_key(|c| !c.0);
        for (i, (seen, c, r)) in circles.iter().enumerate() {
            let repeated = circles[..i].iter().any(|o| o.1.distance(*c) < 0.02 && (o.2 - r).abs() < 0.02);
            if !repeated && (*seen || opts.hidden && p.view != View::Iso) {
                out.prims.push((if *seen { Layer::Visible } else { Layer::Hidden }, Prim::Circle(paper(*c), r * scale)));
            }
        }
        lines.extend(meshes.iter().flat_map(|m| silhouette(m, p.toward)));
        let (visible, hidden) = trace(&lines, p, &solid, reach);
        if opts.hidden && p.view != View::Iso {
            for (a, b) in uncovered(hidden, &visible) {
                out.line(Layer::Hidden, paper(a), paper(b));
            }
        }
        for (a, b) in &visible {
            out.line(Layer::Visible, paper(*a), paper(*b));
        }
        if p.view == View::Iso {
            continue;
        }

        let (lo, hi) = (paper(p.lo), paper(p.hi));
        for d in doc.dims.iter().filter(|d| d.view == p.view) {
            let (a, b) = (p.flat(env.vec(&d.a)?.into()), p.flat(env.vec(&d.b)?.into()));
            let text = if d.text.is_empty() { number(a.distance(b)) } else { d.text.clone() };
            out.dimension(paper(a), paper(b), d.offset, &text);
        }
        if !opts.auto_dims {
            continue;
        }
        // Each overall size is given once, on the view that shows it best.
        let first = |order: &[View]| order.iter().find(|v| views.contains(v)) == Some(&p.view);
        let size = p.hi - p.lo;
        if first(&[View::Front, View::Top, View::Back, View::Bottom]) {
            out.dimension(lo, DVec2::new(hi.x, lo.y), -10.0, &number(size.x));
        }
        if first(&[View::Front, View::Right, View::Left, View::Back]) {
            out.dimension(lo, DVec2::new(lo.x, hi.y), 10.0, &number(size.y));
        }
        match p.view {
            View::Right | View::Left if first(&[View::Right, View::Left]) => out.dimension(lo, DVec2::new(hi.x, lo.y), -10.0, &number(size.x)),
            View::Top | View::Bottom if first(&[View::Right, View::Left, View::Top, View::Bottom]) => out.dimension(lo, DVec2::new(lo.x, hi.y), 10.0, &number(size.y)),
            _ => {}
        }

        // Bores and round bosses, labelled where they show as circles.
        let along = |b: &Bore, v: View| b.axis.dot(v.frame().0).abs() > 0.9999;
        let mut groups: Vec<(f64, Vec<DVec2>)> = Vec::new();
        for b in bores.iter().filter(|b| along(b, p.view) && views.iter().find(|v| **v != View::Iso && along(b, **v)) == Some(&p.view)) {
            let c = p.flat(b.centre);
            let group = match groups.iter_mut().position(|g| (g.0 - b.diameter).abs() < 1e-3) {
                Some(i) => &mut groups[i].1,
                None => {
                    groups.push((b.diameter, vec![]));
                    &mut groups.last_mut().expect("just added").1
                }
            };
            if group.iter().all(|o| o.distance(c) > 1e-3) {
                group.push(c);
            }
        }
        groups.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut taken: Vec<f64> = Vec::new();
        for (d, centres) in groups {
            for c in &centres {
                let (c, r) = (paper(*c), d / 2.0 * scale + 1.5);
                out.line(Layer::Centre, c - DVec2::X * r, c + DVec2::X * r);
                out.line(Layer::Centre, c - DVec2::Y * r, c + DVec2::Y * r);
            }
            // The leader leaves the circle nearest the upper right, towards the free space there.
            let c = paper(centres.iter().copied().max_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y))).expect("groups are not empty"));
            let mut y = c.y + d / 2.0 * scale * 0.7 + 5.0;
            while taken.iter().any(|t| (t - y).abs() < TEXT * 1.7) {
                y += TEXT * 1.7;
            }
            taken.push(y);
            let elbow = DVec2::new(hi.x + 3.0, y);
            let dir = (elbow - c).normalize();
            let tip = c + dir * d / 2.0 * scale;
            out.prims.push((Layer::Dimension, arrow(tip, dir)));
            out.line(Layer::Dimension, tip, elbow);
            let label = if centres.len() > 1 { format!("{}× Ø{}", centres.len(), number(d)) } else { format!("Ø{}", number(d)) };
            out.line(Layer::Dimension, elbow, elbow + DVec2::X * (label.chars().count() as f64 * TEXT * 0.72 + 1.0));
            out.text(Layer::Dimension, elbow + DVec2::new(1.0, 0.8), TEXT, 0.0, false, label);
        }
    }
    Ok(out)
}

fn number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn sharp_edges(body: &Body, mesh: &MeshData) -> Vec<Vec<DVec3>> {
    match body {
        Body::Exact(solids) => solids.iter().flat_map(|s| features(s, DISPLAY)).map(|f| f.points).collect(),
        Body::Mesh { .. } => creases(&mesh.positions, &mesh.triangles).into_iter().map(|e| e.map(|p| DVec3::from(p.map(f64::from))).to_vec()).collect(),
    }
}

/// Where a smooth surface turns away from the viewer.
fn silhouette(m: &MeshData, toward: DVec3) -> Vec<Vec<DVec3>> {
    let point = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    let key = |i: u32| m.positions[i as usize].map(|v| (v * 1e4).round() as i64);
    let mut open: HashMap<([i64; 3], [i64; 3]), (f64, DVec3)> = HashMap::new();
    let mut out = Vec::new();
    for t in &m.triangles {
        let [a, b, c] = t.map(point);
        let n = (b - a).cross(c - a).normalize_or_zero();
        let facing = n.dot(toward);
        for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            match open.remove(&(key(j), key(i))) {
                // Sharper edges are drawn anyway.
                Some((other, normal)) if (other > 1e-6) != (facing > 1e-6) && normal.dot(n) > 0.82 => out.push(vec![point(i), point(j)]),
                Some(_) => {}
                None => {
                    open.insert((key(i), key(j)), (facing, n));
                }
            }
        }
    }
    out
}

type Lines = Vec<(DVec2, DVec2)>;

/// Splits lines into what the viewer sees and what the model hides.
fn trace(lines: &[Vec<DVec3>], p: &Projection, solid: &Manifold, reach: f64) -> (Lines, Lines) {
    let step = reach / 160.0;
    let (mut visible, mut hidden) = (Vec::new(), Vec::new());
    for line in lines {
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (fa, fb) = (p.flat(a), p.flat(b));
            if fa.distance(fb) < 1e-4 {
                continue;
            }
            let n = (a.distance(b) / step).ceil().max(1.0) as usize;
            let mut start = 0;
            let mut state = None;
            for i in 0..=n {
                let now = (i < n).then(|| sees(p, solid, reach, a, b, (i as f64 + 0.5) / n as f64));
                if now != state {
                    if let Some(s) = state {
                        let piece = (fa.lerp(fb, start as f64 / n as f64), fa.lerp(fb, i as f64 / n as f64));
                        if s { visible.push(piece) } else { hidden.push(piece) }
                    }
                    start = i;
                    state = now;
                }
            }
        }
    }
    (visible, hidden)
}

/// Whether the viewer sees the point `t` of the way along the edge from `a` to `b`.
fn sees(p: &Projection, solid: &Manifold, reach: f64, a: DVec3, b: DVec3, t: f64) -> bool {
    // An edge lies on the surface, so look past it on either side: it shows if one side is free.
    let side = (b - a).cross(p.toward).normalize_or_zero() * reach * 2e-4;
    [side, -side].iter().any(|s| {
        let from = a.lerp(b, t) + *s + p.toward * reach * 6e-4;
        solid.ray_cast(from.into(), (from + p.toward * reach * 1.1).into()).is_empty()
    })
}

/// Centre and radius of a closed edge that shows as a circle.
fn round(edge: &[DVec3], p: &Projection) -> Option<(DVec2, f64)> {
    let n = edge.len();
    if n < 9 || edge[0].distance(edge[n - 1]) > 1e-6 {
        return None;
    }
    let pts: Vec<DVec2> = edge[1..].iter().map(|q| p.flat(*q)).collect();
    let c = pts.iter().sum::<DVec2>() / pts.len() as f64;
    let r = pts.iter().map(|q| q.distance(c)).sum::<f64>() / pts.len() as f64;
    (r > 1e-3 && pts.iter().all(|q| (q.distance(c) / r - 1.0).abs() < 1e-3)).then_some((c, r))
}

/// Hidden lines that aren't right behind a visible one or repeated.
fn uncovered(hidden: Lines, visible: &Lines) -> Lines {
    let on = |p: DVec2, (a, b): &(DVec2, DVec2)| {
        let d = *b - *a;
        let t = ((p - *a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
        (*a + d * t).distance(p) < 0.03
    };
    if hidden.len() * (visible.len() + hidden.len()) > 60_000_000 {
        return hidden;
    }
    let mut out: Lines = Vec::new();
    for h in hidden {
        let covered = |by: &Lines| [0.1, 0.5, 0.9].iter().all(|t| by.iter().any(|v| on(h.0.lerp(h.1, *t), v)));
        if !covered(visible) && !covered(&out) {
            out.push(h);
        }
    }
    out
}

/// A full round hole or boss.
struct Bore {
    centre: DVec3,
    axis: DVec3,
    diameter: f64,
}

fn find_bores(body: &Body) -> Vec<Bore> {
    let Body::Exact(solids) = body else { return vec![] };
    let mut out = Vec::new();
    for f in solids.iter().flat_map(|s| s.iter_face()) {
        let Some(s) = f.surface() else { continue };
        let SurfaceKind::Cylinder { radius } = s.kind else { continue };
        let full = f.iter_edge().any(|e| Edge::is_loop([e]) && (length(&e.approximation_segments(DISPLAY)) / (TAU * radius) - 1.0).abs() < 0.02);
        if full {
            out.push(Bore { centre: s.origin, axis: s.axis_z, diameter: radius * 2.0 });
        }
    }
    out
}

fn arrow(tip: DVec2, dir: DVec2) -> Prim {
    let back = tip + dir * 2.6;
    Prim::Arrow([tip, back + dir.perp() * 0.45, back - dir.perp() * 0.45])
}

/// `text` as large as fits into `room`, at most `size`; what is too long at `least` ends in an ellipsis.
fn fitted(text: &str, room: f64, size: f64, least: f64) -> (String, f64) {
    let width = crate::shapes::text_width(text);
    if width * least <= room {
        return (text.to_owned(), size.min(room / width.max(1e-9)));
    }
    let mut short: String = text.to_owned();
    while short.pop().is_some() {
        let cut = format!("{}…", short.trim_end());
        if crate::shapes::text_width(&cut) * least <= room {
            return (cut, least);
        }
    }
    (short, least)
}

impl Sheet {
    fn line(&mut self, layer: Layer, a: DVec2, b: DVec2) {
        self.prims.push((layer, Prim::Line(a, b)));
    }

    fn text(&mut self, layer: Layer, at: DVec2, size: f64, angle: f64, centred: bool, text: String) {
        self.prims.push((layer, Prim::Text { at, size, angle, centred, text }));
    }

    /// A dimension between two paper points, its line `offset` to the left of a→b.
    fn dimension(&mut self, a: DVec2, b: DVec2, offset: f64, text: &str) {
        let len = a.distance(b);
        if len < 1e-6 {
            return;
        }
        let dir = (b - a) / len;
        let out = dir.perp() * offset.signum();
        let (p, q) = (a + out * offset.abs(), b + out * offset.abs());
        for (from, to) in [(a, p), (b, q)] {
            self.line(Layer::Dimension, from + out, to + out * 1.5);
        }
        let width = text.chars().count() as f64 * TEXT * 0.66;
        let inside = len > 6.5;
        if inside {
            self.line(Layer::Dimension, p, q);
            self.prims.push((Layer::Dimension, arrow(p, dir)));
            self.prims.push((Layer::Dimension, arrow(q, -dir)));
        } else {
            self.line(Layer::Dimension, p - dir * 5.0, q + dir * 5.0);
            self.prims.push((Layer::Dimension, arrow(p, -dir)));
            self.prims.push((Layer::Dimension, arrow(q, dir)));
        }
        // Text reads from the bottom or from the right.
        let mut angle = dir.to_angle().to_degrees();
        if angle > 90.0 + 1e-6 {
            angle -= 180.0;
        } else if angle <= -90.0 + 1e-6 {
            angle += 180.0;
        }
        let along = DVec2::from_angle(angle.to_radians());
        let centre = if width + 1.0 < len || !inside && width + 1.0 < 5.0 { (p + q) / 2.0 } else { q + dir * (5.0 + width / 2.0) };
        self.text(Layer::Dimension, centre + along.perp() * 0.9, TEXT, angle, true, text.to_owned());
    }

    fn frame(&mut self, doc: &Doc, parts: &[WorldPart], scale: f64) {
        let (lo, hi) = (DVec2::splat(MARGIN), self.size - MARGIN);
        let title = DVec2::new(hi.x - TITLE.x, lo.y);
        let mut rect = |a: DVec2, b: DVec2| {
            for (p, q) in [(a, DVec2::new(b.x, a.y)), (DVec2::new(b.x, a.y), b), (b, DVec2::new(a.x, b.y)), (DVec2::new(a.x, b.y), a)] {
                self.line(Layer::Frame, p, q);
            }
        };
        rect(lo, hi);
        rect(title, title + TITLE);
        self.line(Layer::Frame, title + DVec2::new(0.0, 9.0), title + DVec2::new(TITLE.x, 9.0));
        let name = match parts {
            [one] if one.node.name != doc.name => format!("{} – {}", doc.name, one.node.name),
            _ => doc.name.clone(),
        };
        let (name, size) = fitted(&name, TITLE.x - 6.0, 4.0, 2.4);
        self.text(Layer::Frame, title + DVec2::new(3.0, 12.5), size, 0.0, false, name);
        let ratio = if scale >= 1.0 { format!("{}:1", number(scale)) } else { format!("1:{}", number(1.0 / scale)) };
        // A board has its own material; what is printed is made of what the printer is loaded with.
        let material = match parts {
            [one] if one.node.material.is_some() => doc.material_of(&one.node.id).name.to_owned(),
            _ => doc.printer.material.clone(),
        };
        let cells = [("SCALE", ratio), ("UNITS", "mm".into()), ("MATERIAL", material), ("DATE", today()), ("PROJECTION", "3rd angle".into())];
        let width = TITLE.x / cells.len() as f64;
        for (i, (label, value)) in cells.into_iter().enumerate() {
            let x = width * i as f64;
            if i > 0 {
                self.line(Layer::Frame, title + DVec2::new(x, 0.0), title + DVec2::new(x, 9.0));
            }
            self.text(Layer::Frame, title + DVec2::new(x + 2.0, 6.2), 1.5, 0.0, false, label.into());
            let (value, size) = fitted(&value, width - 3.0, 2.4, 1.6);
            self.text(Layer::Frame, title + DVec2::new(x + 2.0, 2.2), size, 0.0, false, value);
        }
    }

    pub fn svg(&self) -> String {
        let DVec2 { x: w, y: h } = self.size;
        let mut s = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}" fill="#fff"/>"##);
        let put = |s: &mut String, args: std::fmt::Arguments| s.write_fmt(args).expect("writing to a string");
        for layer in Layer::ALL {
            let (name, _, width, dash) = layer.style();
            let dash = if dash.is_empty() { String::new() } else { format!(r#" stroke-dasharray="{dash}""#) };
            put(&mut s, format_args!(r##"<g id="{name}" fill="none" stroke="#111" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"{dash}>"##));
            let mut path = String::new();
            for (_, p) in self.prims.iter().filter(|p| p.0 == layer) {
                match p {
                    Prim::Line(a, b) => put(&mut path, format_args!("M{:.3} {:.3}L{:.3} {:.3}", a.x, h - a.y, b.x, h - b.y)),
                    Prim::Circle(c, r) => put(&mut s, format_args!(r#"<circle cx="{:.3}" cy="{:.3}" r="{r:.3}"/>"#, c.x, h - c.y)),
                    Prim::Arrow([a, b, c]) => put(&mut s, format_args!(r##"<path d="M{:.3} {:.3}L{:.3} {:.3}L{:.3} {:.3}Z" fill="#111" stroke="none"/>"##, a.x, h - a.y, b.x, h - b.y, c.x, h - c.y)),
                    Prim::Text { at, size, angle, centred, text } => {
                        let anchor = if *centred { r#" text-anchor="middle""# } else { "" };
                        let text = text.replace('&', "&amp;").replace('<', "&lt;");
                        // Inter's capitals are 0.727 em tall.
                        put(&mut s, format_args!(r##"<text transform="translate({:.3} {:.3}) rotate({:.2})" font-family="Inter, Helvetica, Arial, sans-serif" font-size="{:.2}" fill="#111" stroke="none"{anchor}>{text}</text>"##, at.x, h - at.y, -angle, size / 0.727));
                    }
                }
            }
            if !path.is_empty() {
                put(&mut s, format_args!(r#"<path d="{path}"/>"#));
            }
            s.push_str("</g>");
        }
        s.push_str("</svg>");
        s
    }

    pub fn pdf(&self) -> Result<Vec<u8>> {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_font_data(include_bytes!("../assets/Inter.ttf").to_vec());
        let opts = usvg::Options { fontdb: std::sync::Arc::new(fonts), font_family: "Inter".into(), ..Default::default() };
        let tree = usvg::Tree::from_str(&self.svg(), &opts).map_err(|e| Error(e.to_string()))?;
        // usvg works in CSS pixels at 96 dpi.
        let page = svg2pdf::PageOptions { dpi: 96.0 };
        svg2pdf::to_pdf(&tree, Default::default(), page).map_err(|e| Error(e.to_string()))
    }

    /// AutoCAD R12 text, at true size: one drawing unit is one millimetre of the model.
    pub fn dxf(&self) -> String {
        let mut s = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLTYPE\n70\n3\n");
        let k = 1.0 / self.scale;
        let put = |s: &mut String, args: std::fmt::Arguments| s.write_fmt(args).expect("writing to a string");
        put(&mut s, format_args!("0\nLTYPE\n2\nCONTINUOUS\n70\n0\n3\n\n72\n65\n73\n0\n40\n0\n"));
        put(&mut s, format_args!("0\nLTYPE\n2\nHIDDEN\n70\n0\n3\n__ __\n72\n65\n73\n2\n40\n{}\n49\n{}\n49\n{}\n", 3.0 * k, 2.0 * k, -k));
        put(&mut s, format_args!("0\nLTYPE\n2\nCENTER\n70\n0\n3\n____ _\n72\n65\n73\n4\n40\n{}\n49\n{}\n49\n{}\n49\n{}\n49\n{}\n", 8.0 * k, 5.0 * k, -k, k, -k));
        put(&mut s, format_args!("0\nENDTAB\n0\nTABLE\n2\nLAYER\n70\n{}\n", Layer::ALL.len()));
        for l in Layer::ALL {
            let (name, colour, _, _) = l.style();
            let line = match l {
                Layer::Hidden => "HIDDEN",
                Layer::Centre => "CENTER",
                _ => "CONTINUOUS",
            };
            put(&mut s, format_args!("0\nLAYER\n2\n{name}\n70\n0\n62\n{colour}\n6\n{line}\n"));
        }
        s.push_str("0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
        for (layer, p) in &self.prims {
            let name = layer.style().0;
            match p {
                Prim::Line(a, b) => put(&mut s, format_args!("0\nLINE\n8\n{name}\n10\n{:.5}\n20\n{:.5}\n11\n{:.5}\n21\n{:.5}\n", a.x * k, a.y * k, b.x * k, b.y * k)),
                Prim::Circle(c, r) => put(&mut s, format_args!("0\nCIRCLE\n8\n{name}\n10\n{:.5}\n20\n{:.5}\n40\n{:.5}\n", c.x * k, c.y * k, r * k)),
                Prim::Arrow([a, b, c]) => put(&mut s, format_args!("0\nSOLID\n8\n{name}\n10\n{:.5}\n20\n{:.5}\n11\n{:.5}\n21\n{:.5}\n12\n{:.5}\n22\n{:.5}\n13\n{:.5}\n23\n{:.5}\n", a.x * k, a.y * k, b.x * k, b.y * k, c.x * k, c.y * k, c.x * k, c.y * k)),
                Prim::Text { at, size, angle, centred, text } => {
                    // R12 has its own codes for signs outside ASCII.
                    let text: String = text.replace('Ø', "%%c").replace('°', "%%d").replace('×', "x").replace('–', "-").chars().map(|c| if c.is_ascii() { c.to_string() } else { format!("\\U+{:04X}", c as u32) }).collect();
                    put(&mut s, format_args!("0\nTEXT\n8\n{name}\n10\n{0:.5}\n20\n{1:.5}\n40\n{2:.5}\n1\n{text}\n50\n{angle:.3}\n", at.x * k, at.y * k, size * k));
                    if *centred {
                        put(&mut s, format_args!("72\n1\n11\n{:.5}\n21\n{:.5}\n", at.x * k, at.y * k));
                    }
                }
            }
        }
        s.push_str("0\nENDSEC\n0\nEOF\n");
        s
    }
}

/// Today as `2026-01-31` (UTC).
fn today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
    // Days since 0000-03-01, in 400-year cycles.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}
