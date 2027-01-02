//! Geometry of either kind: exact CAD solids (OpenCASCADE) or triangle solids (Manifold).

use std::collections::HashMap;
use std::sync::Arc;

use cadrum::{Boolean, Edge, Mesh, Solid, SurfaceKind, Tessellation};
use glam::{DMat4, DVec3, Vec3};
use manifold3d::{Manifold, MeshGL64};
use yard_model::{GroupOp, MeshData};

use crate::{Result, bail};

pub enum Body {
    Exact(Vec<Solid>),
    /// `look` is the imported model with its colours, while nothing has changed its shape.
    Mesh { solid: Manifold, look: Option<Arc<MeshData>> },
}

pub const DISPLAY: Tessellation = Tessellation { deflection_linear: 0.05, deflection_angular: 0.2, relative_linear: false };
pub const FINE: Tessellation = Tessellation { deflection_linear: 0.01, deflection_angular: 0.1, relative_linear: false };

impl Body {
    pub fn mesh(solid: Manifold) -> Body {
        Body::Mesh { solid, look: None }
    }

    /// Another handle on the same geometry.
    pub fn share(&self) -> Body {
        match self {
            Body::Exact(s) => Body::Exact(s.iter().map(Solid::shallow).collect()),
            Body::Mesh { solid, look } => Body::Mesh { solid: solid.clone(), look: look.clone() },
        }
    }

    pub fn is_exact(&self) -> bool {
        matches!(self, Body::Exact(_))
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Body::Exact(s) => s.is_empty(),
            Body::Mesh { solid, .. } => solid.is_empty(),
        }
    }

    pub fn volume(&self) -> f64 {
        match self {
            Body::Exact(s) => s.iter().map(Solid::volume).sum(),
            Body::Mesh { solid, .. } => solid.volume(),
        }
    }

    /// Placed by a matrix of uniform scale, rotation and translation.
    pub fn placed(&self, m: DMat4) -> Body {
        if m == DMat4::IDENTITY {
            return self.share();
        }
        match self {
            Body::Exact(solids) => {
                let (scale, rot, pos) = m.to_scale_rotation_translation();
                let (axis, angle) = rot.to_axis_angle();
                Body::Exact(
                    solids
                        .iter()
                        .map(|s| {
                            let s = if (scale.x - 1.0).abs() > 1e-12 { s.scale(DVec3::ZERO, scale.x) } else { s.shallow() };
                            let s = if angle.abs() > 1e-12 { s.rotate(DVec3::ZERO, axis, angle) } else { s };
                            s.translate(pos)
                        })
                        .collect(),
                )
            }
            Body::Mesh { solid, .. } => {
                let c = m.to_cols_array_2d();
                let t: [f64; 12] = std::array::from_fn(|i| c[i / 3][i % 3]);
                Body::mesh(solid.transform(&t))
            }
        }
    }

    /// As triangles, whatever the kind.
    pub fn to_manifold(&self, tess: Tessellation) -> Result<Manifold> {
        match self {
            Body::Mesh { solid, .. } => Ok(solid.clone()),
            Body::Exact(solids) => {
                let parts = solids.iter().map(|s| manifold_of(s, tess)).collect::<Result<Vec<_>>>()?;
                Ok(if parts.len() == 1 { parts.into_iter().next().expect("one part") } else { Manifold::batch_union(&parts) })
            }
        }
    }

    pub fn display(&self) -> Result<MeshData> {
        match self {
            Body::Mesh { look: Some(look), .. } => Ok((**look).clone()),
            Body::Mesh { solid, .. } => Ok(display_mesh(solid)),
            Body::Exact(solids) => display_exact(solids, DISPLAY),
        }
    }
}

/// Fuses or intersects `solids`, then cuts `holes` out. Answers a note when exact geometry had to become triangles.
pub fn combine(op: GroupOp, solids: Vec<Body>, holes: Vec<Body>) -> Result<(Body, Option<String>)> {
    if solids.is_empty() {
        bail!("the group has no solid object, only holes");
    }
    let mut note = None;
    if solids.iter().chain(&holes).all(Body::is_exact) {
        match combine_exact(op, &solids, &holes) {
            Ok(b) if b.is_empty() => bail!("nothing is left of the group"),
            Ok(b) => return Ok((b, None)),
            Err(e) => note = Some(format!("The CAD kernel couldn't combine these ({e}), so they were combined as triangles: fillets and STEP export don't work here.")),
        }
    }
    let mesh = |b: &Body| b.to_manifold(DISPLAY);
    let holes = Manifold::batch_union(&holes.iter().map(mesh).collect::<Result<Vec<_>>>()?);
    let solids = solids.iter().map(mesh).collect::<Result<Vec<_>>>()?;
    let solid = match op {
        GroupOp::Union => Manifold::batch_union(&solids),
        GroupOp::Intersect => solids.iter().skip(1).fold(solids[0].clone(), |a, b| a.intersection(b)),
        // Parts of an assembly that touch would fuse as triangles; as separate shells they stay apart.
        GroupOp::Assembly => Manifold::batch_union(&solids),
    };
    let solid = if holes.is_empty() { solid } else { solid.difference(&holes) };
    solid.status()?;
    if solid.is_empty() {
        bail!("nothing is left of the group");
    }
    Ok((Body::mesh(solid), note))
}

fn combine_exact(op: GroupOp, solids: &[Body], holes: &[Body]) -> Result<Body> {
    let parts = |b: &[Body]| -> Vec<Solid> {
        b.iter()
            .flat_map(|b| match b {
                Body::Exact(s) => s.iter().map(Solid::shallow).collect(),
                Body::Mesh { .. } => vec![],
            })
            .collect()
    };
    fn sum(s: &[Solid]) -> Option<Boolean<'_, Solid>> {
        s.iter().map(Boolean::from).reduce(|a, b| a + b)
    }
    let holes = parts(holes);
    let cut = |solid: Boolean<'_, Solid>| -> Result<Vec<Solid>> {
        let built = match sum(&holes) {
            Some(h) => (solid - h).build_vec()?,
            None => solid.build_vec()?,
        };
        // Joins faces the operation split, so edges are whole for fillets and drawings.
        Ok(built.into_iter().map(|s| s.clean().unwrap_or(s)).collect())
    };
    Ok(Body::Exact(match op {
        GroupOp::Union => {
            let all = parts(solids);
            if all.len() == 1 && holes.is_empty() { all } else { cut(sum(&all).expect("there is a solid"))? }
        }
        GroupOp::Assembly => {
            let mut out = Vec::new();
            for s in parts(solids) {
                if holes.is_empty() { out.push(s) } else { out.extend(cut(Boolean::from(&s))?) }
            }
            out
        }
        GroupOp::Intersect => {
            let each: Vec<Vec<Solid>> = solids.iter().map(|b| parts(std::slice::from_ref(b))).collect();
            cut(each.iter().filter_map(|s| sum(s)).reduce(|a, b| a * b).expect("there is a solid"))?
        }
    }))
}

fn manifold_of(solid: &Solid, tess: Tessellation) -> Result<Manifold> {
    let m = Solid::mesh([solid], tess)?;
    let tris: Vec<[usize; 3]> = m.indices.as_chunks::<3>().0.to_vec();
    weld(&m.vertices, &tris)
}

/// A solid from loose triangles whose corners coincide.
pub fn weld(points: &[DVec3], tris: &[[usize; 3]]) -> Result<Manifold> {
    let size = points.iter().fold(0.0f64, |m, p| m.max(p.abs().max_element()));
    let cell = (size * 1e-7).max(1e-7);
    let mut ids: HashMap<[i64; 3], u64> = HashMap::with_capacity(points.len() / 2);
    let mut props = Vec::with_capacity(points.len() * 2);
    let map: Vec<u64> = points
        .iter()
        .map(|p| {
            let next = ids.len() as u64;
            *ids.entry((*p / cell).round().to_array().map(|v| v as i64)).or_insert_with(|| {
                props.extend(p.to_array());
                next
            })
        })
        .collect();
    let idx: Vec<u64> = tris.iter().map(|t| t.map(|i| map[i])).filter(|[a, b, c]| a != b && b != c && a != c).flatten().collect();
    if idx.is_empty() {
        bail!("the mesh has no triangles");
    }
    let gl = MeshGL64::new(&props, 3, &idx)?.merge(0.0);
    let solid = Manifold::from_meshgl64(&gl)?;
    if solid.volume() >= 0.0 {
        return Ok(solid);
    }
    // Inside out.
    let flipped: Vec<u64> = idx.as_chunks::<3>().0.iter().flat_map(|[a, b, c]| [*a, *c, *b]).collect();
    Ok(Manifold::from_meshgl64(&MeshGL64::new(&props, 3, &flipped)?.merge(0.0))?)
}

/// An edge of a CAD body worth showing and picking: not a seam, a pole, or the border of a smooth transition.
pub struct Feature<'a> {
    pub edge: &'a Edge,
    pub points: Vec<DVec3>,
}

pub fn features<'a>(solid: &'a Solid, tess: Tessellation) -> Vec<Feature<'a>> {
    let mut faces: HashMap<u64, Vec<&cadrum::Face>> = HashMap::new();
    for f in solid.iter_face() {
        for e in f.iter_edge() {
            let list = faces.entry(e.id()).or_default();
            if list.last().is_none_or(|l| l.id() != f.id()) {
                list.push(f);
            }
        }
    }
    // Finding the nearest point of a face looks at all its edges. A flat one points the same way everywhere, so once is enough: else a plate full of holes takes minutes.
    let mut flat: HashMap<u64, Option<DVec3>> = HashMap::new();
    let mut normal = |f: &cadrum::Face, p: DVec3| {
        let known = flat.entry(f.id()).or_insert_with(|| matches!(f.surface()?.kind, SurfaceKind::Plane).then(|| f.project(p).1));
        known.unwrap_or_else(|| f.project(p).1)
    };
    solid
        .iter_edge()
        .filter_map(|edge| {
            let around = faces.get(&edge.id())?;
            let [a, b, ..] = around[..] else { return None };
            let points = edge.approximation_segments(tess);
            let mid = midpoint(&points)?;
            let (na, nb) = (normal(a, mid), normal(b, mid));
            (na.dot(nb) < 0.995).then_some(Feature { edge, points })
        })
        .collect()
}

/// The point halfway along a polyline; `None` when it has no length.
pub fn midpoint(points: &[DVec3]) -> Option<DVec3> {
    let total = length(points);
    if total < 1e-7 {
        return None;
    }
    let mut left = total / 2.0;
    for w in points.windows(2) {
        let len = w[0].distance(w[1]);
        if len >= left {
            return Some(w[0].lerp(w[1], left / len));
        }
        left -= len;
    }
    points.last().copied()
}

pub fn length(points: &[DVec3]) -> f64 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn f3(p: DVec3) -> [f32; 3] {
    p.as_vec3().into()
}

fn display_exact(solids: &[Solid], tess: Tessellation) -> Result<MeshData> {
    let Mesh { vertices, normals, indices, face_ids, .. } = Solid::mesh(solids, tess)?;
    let mut numbers: HashMap<u64, u32> = HashMap::new();
    let mut out = MeshData {
        positions: vertices.into_iter().map(f3).collect(),
        normals: normals.into_iter().map(f3).collect(),
        triangles: indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| i as u32)).collect(),
        faces: face_ids
            .into_iter()
            .map(|id| {
                let next = numbers.len() as u32;
                *numbers.entry(id).or_insert(next)
            })
            .collect(),
        ..Default::default()
    };
    let mut id = 0;
    for solid in solids {
        for f in features(solid, tess) {
            for w in f.points.windows(2) {
                out.edges.push([f3(w[0]), f3(w[1])]);
                out.edge_ids.push(id);
            }
            id += 1;
        }
    }
    Ok(out)
}

/// Creases sharper than this get split normals and a drawn edge.
const CREASE_DEG: f64 = 35.0;

/// Triangles as the editor draws them.
pub fn display_mesh(solid: &Manifold) -> MeshData {
    let gl = solid.calculate_normals(CREASE_DEG).to_meshgl64();
    let n = gl.num_prop();
    let props = gl.vert_properties();
    let take = |at: usize| props.chunks_exact(n).map(|v| std::array::from_fn(|i| v[at + i] as f32)).collect::<Vec<[f32; 3]>>();
    let positions = take(0);
    let normals = take(3);
    let triangles: Vec<[u32; 3]> = gl.tri_verts().as_chunks::<3>().0.iter().map(|t| t.map(|i| i as u32)).collect();
    let edges = if triangles.len() > 60_000 { vec![] } else { creases(&positions, &triangles) };
    let faces = gl.face_id().into_iter().map(|f| f as u32).collect::<Vec<_>>();
    MeshData { faces: if faces.len() == triangles.len() { faces } else { (0..triangles.len() as u32).collect() }, edge_ids: (0..edges.len() as u32).collect(), positions, normals, colors: vec![], triangles, edges }
}

pub fn creases(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[[f32; 3]; 2]> {
    let key = |i: u32| positions[i as usize].map(f32::to_bits);
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| Vec3::from(positions[i as usize]));
        (b - a).cross(c - a).normalize_or_zero()
    };
    let limit = (CREASE_DEG as f32).to_radians().cos();
    let mut open: HashMap<([u32; 3], [u32; 3]), Vec3> = HashMap::with_capacity(triangles.len());
    let mut out = Vec::new();
    for t in triangles {
        let n = normal(t);
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            match open.remove(&(key(b), key(a))) {
                Some(other) if other.dot(n) < limit => out.push([positions[a as usize], positions[b as usize]]),
                Some(_) => {}
                None => {
                    open.insert((key(a), key(b)), n);
                }
            }
        }
    }
    out
}
