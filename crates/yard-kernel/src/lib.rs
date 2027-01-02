//! Turns a Yard document into geometry: exact CAD solids where possible, triangles where not.

mod body;
mod check;
mod drawing;
mod export;
mod import;
mod shapes;
mod sketch;

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use glam::{DMat4, DQuat, DVec3};
use manifold3d::Manifold;
use yard_model::{Doc, DrawingOptions, Env, Format, Geometry, GroupOp, Material, MeshData, Mod, Node, NodeEval, Num, Print, Report, Shape, Sketch, quat};

use body::Body;
pub use body::display_mesh;

/// The polygon of an outline as sketches have it, curves within about 5° per side.
pub fn outline(of: &yard_model::Loop) -> Result<Vec<glam::DVec2>> {
    Ok(sketch::Outline::new(of)?.polygon())
}
use import::Imported;

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub type Result<T, E = Error> = std::result::Result<T, E>;

macro_rules! from_error {
    ($($t:ty),*) => {$(impl From<$t> for Error {
        fn from(e: $t) -> Error {
            Error(e.to_string())
        }
    })*};
}
from_error!(cadrum::Error, manifold3d::CsgError, yard_model::Error, std::io::Error);

macro_rules! bail {
    ($($t:tt)*) => { return Err(crate::Error(format!($($t)*))) };
}
pub(crate) use bail;

/// A resolved dimension.
fn val(n: &Num) -> f64 {
    match n {
        Num::Val(v) => *v,
        Num::Expr(e) => unreachable!("`{e}` was not resolved"),
    }
}

fn vec3(n: &[Num; 3]) -> DVec3 {
    DVec3::from(n.each_ref().map(val))
}

/// Evaluated geometry in its object's own space.
struct Entry {
    body: Option<Body>,
    /// The body as triangles, once something asked for them.
    solid: Option<Manifold>,
    mesh: Arc<MeshData>,
    /// Why there is no body, or what is not as asked.
    note: Option<String>,
    used: u64,
}

/// Evaluates documents of one project, reusing every object that didn't change.
pub struct Kernel {
    assets: PathBuf,
    cache: HashMap<u64, Entry>,
    /// Files already read, by asset name: reading a large scan takes seconds, and assets never change.
    imports: HashMap<String, Result<Imported>>,
    turn: u64,
}

/// An object of a group, its geometry already in the cache.
struct Member<'a> {
    key: u64,
    matrix: DMat4,
    hole: bool,
    name: &'a str,
    color: &'a str,
}

/// A visible top-level solid in world space.
struct WorldPart<'a> {
    node: &'a Node,
    body: Body,
    /// For a part printed by itself: from where it is in the scene to where `body` stands on the bed.
    moved: Option<DMat4>,
}

/// A solid of the scene for the tests of motion and physics. They take a while, so this is all they need of the project.
#[derive(Clone)]
pub struct Piece {
    pub id: String,
    /// In world space, as modelled.
    pub solid: Manifold,
    pub material: Material,
    pub kg: f64,
    /// It or a group it is in is locked.
    pub locked: bool,
    /// From how it is turned in the world to how it lies on the bed, so its layers and infill are known; `None` when it is not printed.
    pub bed: Option<DQuat>,
    pub bores: Vec<Bore>,
}

/// A round hole cut through a part, for a screw or anything else.
#[derive(Clone, Copy, Debug)]
pub struct Bore {
    pub ends: [DVec3; 2],
    pub d: f64,
}

/// Evaluations a result stays cached for without being used, so undo is instant.
const KEEP: u64 = 60;

impl Kernel {
    pub fn new(assets: PathBuf) -> Kernel {
        Kernel { assets, cache: HashMap::new(), imports: HashMap::new(), turn: 0 }
    }

    /// Evaluates every object. Errors stay with their object.
    pub fn evaluate(&mut self, doc: &Doc) -> Result<BTreeMap<String, NodeEval>> {
        self.turn += 1;
        let out = self.preview(doc)?;
        let turn = self.turn;
        self.cache.retain(|_, e| turn - e.used < KEEP);
        self.imports.retain(|name, _| doc.nodes.iter().any(|n| matches!(&n.shape, Shape::Mesh { asset, .. } | Shape::Step { asset } if asset == name)));
        Ok(out)
    }

    /// The same for a scene that is only passed through: it takes no cached result from the others.
    pub fn preview(&mut self, doc: &Doc) -> Result<BTreeMap<String, NodeEval>> {
        let env = Env::new(&doc.params)?;
        let mut out = BTreeMap::new();
        for node in &doc.nodes {
            let key = self.local(doc, node, &env)?;
            let entry = &self.cache[&key];
            let world = doc.world_matrix(&node.id, &env)?;
            let [min, max] = bounds(&entry.mesh, world).unwrap_or([world.transform_point3(DVec3::ZERO); 2]);
            let scale = world.to_scale_rotation_translation().0.x;
            out.insert(
                node.id.clone(),
                NodeEval {
                    mesh: (!entry.mesh.triangles.is_empty()).then(|| format!("{key:016x}")),
                    matrix: world.as_mat4().to_cols_array(),
                    pos: env.vec(&node.pos)?,
                    rot: env.vec(&node.rot)?,
                    scale: env.get(&node.scale)?,
                    min: min.into(),
                    max: max.into(),
                    volume: entry.body.as_ref().map_or(0.0, Body::volume) * scale.powi(3),
                    exact: entry.body.as_ref().is_some_and(Body::is_exact),
                    triangles: entry.mesh.triangles.len(),
                    error: entry.note.clone(),
                },
            );
        }
        Ok(out)
    }

    /// A mesh named by `NodeEval::mesh`.
    pub fn mesh(&self, hash: &str) -> Option<Arc<MeshData>> {
        self.cache.get(&u64::from_str_radix(hash, 16).ok()?).map(|e| e.mesh.clone())
    }

    /// World bounds of an object.
    pub fn bounds(&mut self, doc: &Doc, id: &str) -> Result<[DVec3; 2]> {
        let env = Env::new(&doc.params)?;
        let node = doc.node(id).ok_or_else(|| Error(format!("no object `{id}`")))?;
        let key = self.local(doc, node, &env)?;
        let world = doc.world_matrix(id, &env)?;
        bounds(&self.cache[&key].mesh, world).ok_or_else(|| Error(format!("{} has no shape", node.name)))
    }

    /// The edges and faces of a CAD body in its own space.
    pub fn geometry(&mut self, doc: &Doc, id: &str) -> Result<Geometry> {
        let env = Env::new(&doc.params)?;
        let node = doc.node(id).ok_or_else(|| Error(format!("no object `{id}`")))?;
        let key = self.local(doc, node, &env)?;
        match &self.cache[&key].body {
            Some(b) if b.is_exact() => Ok(shapes::describe(b)),
            _ => bail!("{} is not a CAD body", node.name),
        }
    }

    /// Will it print?
    pub fn check(&mut self, doc: &Doc) -> Result<Report> {
        let eval = self.evaluate(doc)?;
        let parts = self.printed(doc, &[])?;
        check::report(doc, &eval, &parts)
    }

    /// What the slicer should know about `ids` as they print.
    pub fn advise(&mut self, doc: &Doc, ids: &[String]) -> Result<Vec<yard_model::Advice>> {
        let eval = self.evaluate(doc)?;
        let parts = self.printed(doc, ids)?;
        Ok(check::advice(&check::report(doc, &eval, &parts)?))
    }

    /// Writes a model file of `ids`, or of every visible object.
    pub fn export(&mut self, doc: &Doc, ids: &[String], format: Format, drawing: &DrawingOptions) -> Result<Vec<u8>> {
        let mut parts = match format {
            Format::Stl | Format::ThreeMf => self.printed(doc, ids)?,
            _ => self.parts(doc, ids)?,
        };
        if parts.is_empty() {
            bail!("there is nothing to export: no visible solid objects");
        }
        if parts.len() > 1 {
            spread(&mut parts, doc.printer.bed[0])?;
        }
        match format {
            Format::Stl => export::stl(&parts),
            Format::ThreeMf => export::three_mf(doc, &parts),
            Format::Step => export::step(&parts),
            Format::Glb => export::glb(&parts),
            Format::Svg => Ok(drawing::sheet(doc, &parts, drawing)?.svg().into_bytes()),
            Format::Dxf => Ok(drawing::sheet(doc, &parts, drawing)?.dxf().into_bytes()),
            Format::Pdf => drawing::sheet(doc, &parts, drawing)?.pdf(),
        }
    }

    /// The outlines of a DXF or SVG as a sketch.
    pub fn read_sketch(name: &str, bytes: &[u8]) -> Result<Sketch> {
        import::sketch(name, bytes)
    }

    /// Every visible solid, with things that move apart from the rest and scenery taken apart. Objects without a shape are left out.
    pub fn pieces(&mut self, doc: &Doc) -> Result<Vec<Piece>> {
        self.turn += 1;
        let env = Env::new(&doc.params)?;
        let mut out = Vec::new();
        for node in doc.pieces(|n| n.parent.is_none() && n.print == Print::Never && doc.motion_of(&n.id).is_none()) {
            if node.hole {
                continue;
            }
            let key = self.local(doc, node, &env)?;
            let world = doc.world_matrix(&node.id, &env)?;
            let entry = self.cache.get_mut(&key).expect("evaluated above");
            let Some(body) = &entry.body else { continue };
            let solid = match &entry.solid {
                Some(s) => s.clone(),
                None => entry.solid.insert(body.to_manifold(body::DISPLAY)?).clone(),
            };
            let solid = Body::mesh(solid).placed(world).to_manifold(body::DISPLAY)?;
            let material = doc.material_of(&node.id);
            let kg = node.weight.unwrap_or_else(|| solid.volume() / 1e6 * material.density);
            let locked = doc.nodes.iter().any(|n| n.locked && doc.is_within(&node.id, &n.id));
            let mut top = node;
            while let Some(parent) = top.parent.as_deref().and_then(|p| doc.node(p)) {
                top = parent;
            }
            let bed = match top.print {
                Print::Placed => Some(DQuat::IDENTITY),
                Print::Apart(turn) => {
                    let (_, stands, _) = doc.world_matrix(&top.id, &env)?.to_scale_rotation_translation();
                    Some(quat(turn) * stands.inverse())
                }
                Print::Never => None,
            };
            let mut bores = Vec::new();
            for hole in doc.nodes.iter().filter(|n| n.hole && !n.hidden && n.id != node.id && doc.is_within(&n.id, &node.id)) {
                let Shape::Cylinder { d, h } = &hole.shape else { continue };
                let m = doc.world_matrix(&hole.id, &env)?;
                let (d, h) = (env.get(d)?, env.get(h)?);
                bores.push(Bore { ends: [m.transform_point3(DVec3::ZERO), m.transform_point3(DVec3::Z * h)], d: d * m.x_axis.length() });
            }
            out.push(Piece { id: node.id.clone(), solid, material, kg, locked, bed, bores });
        }
        Ok(out)
    }

    fn parts<'a>(&mut self, doc: &'a Doc, ids: &[String]) -> Result<Vec<WorldPart<'a>>> {
        let env = Env::new(&doc.params)?;
        for id in ids {
            doc.node(id).ok_or_else(|| Error(format!("no object `{id}`")))?;
        }
        let mut out = Vec::new();
        for node in &doc.nodes {
            let wanted = if ids.is_empty() { node.parent.is_none() && !node.hidden && !node.hole } else { ids.contains(&node.id) };
            if !wanted {
                continue;
            }
            let key = self.local(doc, node, &env)?;
            let world = doc.world_matrix(&node.id, &env)?;
            if let Some(body) = &self.cache[&key].body {
                out.push(WorldPart { node, body: body.placed(world), moved: None });
            }
        }
        Ok(out)
    }

    /// Parts as they go on the bed. Asked for by name, even one that is never printed comes along, as it is.
    fn printed<'a>(&mut self, doc: &'a Doc, ids: &[String]) -> Result<Vec<WorldPart<'a>>> {
        let env = Env::new(&doc.params)?;
        let mut parts = self.parts(doc, ids)?;
        parts.retain(|p| !ids.is_empty() || p.node.print != Print::Never);
        for p in &mut parts {
            let Print::Apart(turn) = p.node.print else { continue };
            let key = self.local(doc, p.node, &env)?;
            let entry = &self.cache[&key];
            let world = doc.world_matrix(&p.node.id, &env)?;
            let turned = DMat4::from_scale_rotation_translation(world.to_scale_rotation_translation().0, quat(turn), DVec3::ZERO);
            let Some([lo, hi]) = bounds(&entry.mesh, turned) else { continue };
            let on_bed = DMat4::from_translation(-DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z)) * turned;
            if let Some(body) = &entry.body {
                p.body = body.placed(on_bed);
                p.moved = Some(on_bed * world.inverse());
            }
        }
        Ok(parts)
    }

    /// Makes sure an object's geometry is in the cache and answers its key: a hash of everything the geometry depends on.
    fn local(&mut self, doc: &Doc, node: &Node, env: &Env) -> Result<u64> {
        let (shape, mods) = node.resolved(env)?;
        let mut hasher = DefaultHasher::new();
        serde_json::to_string(&(&shape, &mods)).expect("a shape serialises").hash(&mut hasher);
        let mut members = Vec::new();
        if node.is_group() {
            let assembly = matches!(shape, Shape::Group { op: GroupOp::Assembly });
            for child in doc.children(Some(&node.id)) {
                let key = self.local(doc, child, env)?;
                let m = child.matrix(env)?;
                (key, m.to_cols_array().map(f64::to_bits), child.hole).hash(&mut hasher);
                if assembly {
                    child.color.hash(&mut hasher);
                }
                members.push(Member { key, matrix: m, hole: child.hole, name: &child.name, color: &child.color });
            }
        }
        let key = hasher.finish();
        let turn = self.turn;
        if let Some(e) = self.cache.get_mut(&key) {
            e.used = turn;
            return Ok(key);
        }
        // The CAD kernel gives up on some input by panicking; that is one object's error, not the server's end.
        if let Shape::Mesh { asset, .. } | Shape::Step { asset } = &shape
            && !self.imports.contains_key(asset)
        {
            let read = || {
                let bytes = self.asset(asset)?;
                if matches!(shape, Shape::Step { .. }) { import::step(&bytes) } else { import::mesh(asset, &bytes) }
            };
            let made = catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err(Error(format!("{asset} can't be read"))));
            self.imports.insert(asset.clone(), made);
        }
        let made = catch_unwind(AssertUnwindSafe(|| self.build(&shape, &mods, &members))).unwrap_or_else(|_| Err(Error("the CAD kernel can't build this shape".into())));
        let entry = match made {
            Ok((body, mesh, note)) => Entry { body: Some(body), solid: None, mesh: Arc::new(mesh), note, used: turn },
            Err(e) => Entry { body: None, solid: None, mesh: Default::default(), note: Some(e.0), used: turn },
        };
        self.cache.insert(key, entry);
        Ok(key)
    }

    fn build(&self, shape: &Shape, mods: &[Mod], members: &[Member]) -> Result<(Body, MeshData, Option<String>)> {
        let mut notes: Vec<String> = Vec::new();
        let mut body = match shape {
            Shape::Mesh { asset, stretch } => {
                let made = self.imports[asset].as_ref().map_err(Error::clone)?;
                let by = vec3(stretch);
                if by.min_element() <= 0.0 {
                    bail!("stretch must be above 0");
                }
                if let Some(detail) = made.rebuilt {
                    notes.push(format!("The file's surface is open or crosses itself, so its solid was rebuilt with {:.2} mm detail. That solid is what prints.", detail * by.max_element()));
                }
                match made.body.share() {
                    Body::Mesh { solid, look } if by != DVec3::ONE => {
                        let look = look.map(|l| Arc::new(stretched(&l, by)));
                        Body::Mesh { solid: solid.scale(by.x, by.y, by.z), look }
                    }
                    b => b,
                }
            }
            Shape::Step { asset } => self.imports[asset].as_ref().map_err(Error::clone)?.body.share(),
            Shape::Group { op } => {
                let (mut solids, mut holes) = (Vec::new(), Vec::new());
                for Member { key, matrix, hole, name, .. } in members {
                    let e = &self.cache[key];
                    match &e.body {
                        Some(b) => if *hole { &mut holes } else { &mut solids }.push(b.placed(*matrix)),
                        None => notes.push(format!("{name} is left out: {}", e.note.as_deref().unwrap_or("it has no shape"))),
                    }
                }
                if members.is_empty() {
                    bail!("the group is empty");
                }
                let (b, note) = body::combine(*op, solids, holes)?;
                notes.extend(note);
                b
            }
            shape => shapes::build(shape)?,
        };
        for (i, m) in mods.iter().enumerate() {
            match shapes::change(body.share(), m) {
                Ok(b) => body = b,
                // Keep what worked, so there is still something to see and pick.
                Err(e) => {
                    notes.push(format!("change {}: {e}", i + 1));
                    break;
                }
            }
        }
        let mesh = match shape {
            Shape::Group { op: GroupOp::Assembly } if mods.is_empty() => self.colored(members),
            _ => None,
        };
        let mesh = mesh.map_or_else(|| body.display(), Ok)?;
        Ok((body, mesh, (!notes.is_empty()).then(|| notes.join("\n"))))
    }

    /// The parts of an assembly each in its own colour; `None` when they share one, which is then the group's to choose, or when something is cut from them.
    fn colored(&self, members: &[Member]) -> Option<MeshData> {
        let mixed = members.iter().any(|m| m.color != members[0].color || !self.cache[&m.key].mesh.colors.is_empty());
        if !mixed || members.iter().any(|m| m.hole) {
            return None;
        }
        let mut out = MeshData::default();
        for Member { key, matrix, color, .. } in members {
            let mesh = &self.cache[key].mesh;
            let (at, faces, edges) = (out.positions.len() as u32, next(&out.faces), next(&out.edge_ids));
            let point = |p: &[f32; 3]| matrix.transform_point3(DVec3::from(p.map(f64::from))).as_vec3().to_array();
            out.positions.extend(mesh.positions.iter().map(point));
            out.normals.extend(mesh.normals.iter().map(|n| matrix.transform_vector3(DVec3::from(n.map(f64::from))).normalize_or_zero().as_vec3().to_array()));
            if mesh.colors.is_empty() {
                let [_, r, g, b] = u32::from_str_radix(&color[1..], 16).unwrap_or(0xcccccc).to_be_bytes();
                out.colors.resize(out.positions.len(), [r, g, b, 255]);
            } else {
                out.colors.extend(&mesh.colors);
            }
            out.triangles.extend(mesh.triangles.iter().map(|t| t.map(|i| i + at)));
            out.faces.extend(mesh.faces.iter().map(|f| f + faces));
            out.edges.extend(mesh.edges.iter().map(|e| e.each_ref().map(point)));
            out.edge_ids.extend(mesh.edge_ids.iter().map(|e| e + edges));
        }
        Some(out)
    }

    fn asset(&self, name: &str) -> Result<Vec<u8>> {
        if name.contains(['/', '\\']) || name.starts_with('.') {
            bail!("`{name}` is not an asset name");
        }
        std::fs::read(self.assets.join(name)).map_err(|e| Error(format!("{name}: {e}")))
    }
}

/// Sets parts printed by themselves side by side, behind what stands on the bed already: each has been put in its middle.
fn spread(parts: &mut [WorldPart], width: f64) -> Result<()> {
    const GAP: f64 = 10.0;
    let mut boxes = Vec::with_capacity(parts.len());
    for p in parts.iter() {
        boxes.push(p.body.to_manifold(body::DISPLAY)?.bounding_box().map(|b| [DVec3::from(b.min()), DVec3::from(b.max())]));
    }
    let mut row = parts.iter().zip(&boxes).filter(|(p, _)| p.moved.is_none()).filter_map(|(_, b)| Some((*b)?[1].y + GAP)).reduce(f64::max).unwrap_or(-width / 2.0);
    let (mut x, mut depth) = (-width / 2.0, 0.0f64);
    for (p, b) in parts.iter_mut().zip(&boxes) {
        let (Some(_), Some([lo, hi])) = (p.moved, b) else { continue };
        let size = *hi - *lo;
        if x > -width / 2.0 && x + size.x > width / 2.0 {
            (x, row, depth) = (-width / 2.0, row + depth + GAP, 0.0);
        }
        p.body = p.body.placed(DMat4::from_translation(DVec3::new(x - lo.x, row - lo.y, 0.0)));
        x += size.x + GAP;
        depth = depth.max(size.y);
    }
    Ok(())
}

/// The first number none of `ids` uses.
fn next(ids: &[u32]) -> u32 {
    ids.iter().max().map_or(0, |i| i + 1)
}

fn stretched(m: &MeshData, by: DVec3) -> MeshData {
    let by = by.as_vec3();
    let point = |p: [f32; 3]| (glam::Vec3::from(p) * by).into();
    let mut out = m.clone();
    out.positions.iter_mut().for_each(|p| *p = point(*p));
    out.normals.iter_mut().for_each(|n| *n = (glam::Vec3::from(*n) / by).normalize_or_zero().into());
    out.edges.iter_mut().flatten().for_each(|p| *p = point(*p));
    out
}

fn bounds(mesh: &MeshData, m: DMat4) -> Option<[DVec3; 2]> {
    let mut points = mesh.positions.iter().map(|p| m.transform_point3(DVec3::from(p.map(f64::from))));
    let first = points.next()?;
    let [lo, hi] = points.fold([first, first], |[lo, hi], p| [lo.min(p), hi.max(p)]);
    // Display triangles are single precision; hide its noise from the numbers people read.
    let round = |p: DVec3| (p * 1e4).round() / 1e4 + DVec3::ZERO;
    Some([round(lo), round(hi)])
}
