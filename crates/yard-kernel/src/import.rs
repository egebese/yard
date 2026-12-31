//! Model files to bodies, and drawings to sketches.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use glam::{DMat4, DVec2, DVec3, Vec3};
use manifold3d::Manifold;
use yard_model::{Loop, MeshData, Num, Pt, Sketch};

use crate::body::{Body, creases, weld};
use crate::{Error, Result, bail};

#[derive(Default)]
struct Loaded {
    points: Vec<DVec3>,
    /// As many as points, or none.
    normals: Vec<Vec3>,
    colors: Vec<[u8; 4]>,
    tris: Vec<[usize; 3]>,
}

pub struct Imported {
    pub body: Body,
    /// Set when the file's surface was no solid and had to be rebuilt: the size of the smallest detail kept, in the file's millimetres.
    pub rebuilt: Option<f64>,
}

/// Reads an STL, OBJ, 3MF or GLB, centred on x = y = 0 and standing on z = 0.
pub fn mesh(name: &str, bytes: &[u8]) -> Result<Imported> {
    let mut m = match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("stl") => stl(bytes)?,
        Some("obj") => obj(bytes)?,
        Some("3mf") => three_mf(bytes)?,
        Some("glb") => glb(bytes)?,
        _ => bail!("{name} is not an STL, OBJ, 3MF or GLB file"),
    };
    m.tris.retain(|t| t.iter().all(|i| *i < m.points.len()));
    if m.tris.is_empty() {
        bail!("{name} has no triangles");
    }
    if m.points.iter().any(|p| !p.is_finite()) {
        bail!("{name} has broken coordinates");
    }
    let (lo, hi) = extent(&m.points);
    let offset = DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z);
    m.points.iter_mut().for_each(|p| *p -= offset);
    let look = Arc::new(look(&m));
    match weld(&m.points, &m.tris) {
        Ok(solid) => Ok(Imported { body: Body::Mesh { solid, look: Some(look) }, rebuilt: None }),
        Err(_) => {
            let (solid, detail) = rebuild(&m.points, &m.tris)?;
            Ok(Imported { body: Body::Mesh { solid, look: Some(look) }, rebuilt: Some(detail) })
        }
    }
}

pub fn step(bytes: &[u8]) -> Result<Imported> {
    let solids = cadrum::Solid::read_step(&mut Cursor::new(bytes), Default::default())?;
    if solids.is_empty() {
        bail!("the STEP file has no solids");
    }
    Ok(Imported { body: Body::Exact(solids), rebuilt: None })
}

fn extent(points: &[DVec3]) -> (DVec3, DVec3) {
    points.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

fn look(m: &Loaded) -> MeshData {
    let mut out = MeshData { faces: (0..m.tris.len() as u32).collect(), ..Default::default() };
    if m.normals.len() == m.points.len() {
        out.positions = m.points.iter().map(|p| p.as_vec3().into()).collect();
        out.normals = m.normals.iter().map(|n| (*n).into()).collect();
        out.colors = m.colors.clone();
        out.triangles = m.tris.iter().map(|t| t.map(|i| i as u32)).collect();
    } else {
        // Flat shading: an STL says nothing about which edges are smooth.
        for (i, t) in m.tris.iter().enumerate() {
            let [a, b, c] = t.map(|i| m.points[i]);
            let n = (b - a).cross(c - a).normalize_or_zero().as_vec3().into();
            for (k, p) in [a, b, c].into_iter().enumerate() {
                out.positions.push(p.as_vec3().into());
                out.normals.push(n);
                if let Some(color) = m.colors.get(t[k]) {
                    out.colors.push(*color);
                }
            }
            out.triangles.push([0, 1, 2].map(|k| (i * 3 + k) as u32));
        }
    }
    if m.colors.is_empty() && out.triangles.len() < 20_000 {
        out.edges = creases(&out.positions, &out.triangles);
        out.edge_ids = (0..out.edges.len() as u32).collect();
    }
    out
}

/// A closed solid from any triangles: columns through the model along each axis vote on what is inside, and a surface is laid around that.
fn rebuild(points: &[DVec3], tris: &[[usize; 3]]) -> Result<(Manifold, f64)> {
    const CELLS: f64 = 220.0;
    let (lo, hi) = extent(points);
    let cell = (hi - lo).max_element() / CELLS;
    if cell <= 0.0 {
        bail!("the model has no size");
    }
    let origin = lo - DVec3::splat(cell * 2.0);
    let dims: [usize; 3] = (((hi - lo) / cell).ceil() + 5.0).to_array().map(|v| v as usize);
    let at = |p: [usize; 3]| p[0] + dims[0] * (p[1] + dims[1] * p[2]);
    let mut votes = vec![0i8; dims[0] * dims[1] * dims[2]];
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut columns: Vec<Vec<(f64, i32)>> = vec![Vec::new(); dims[u] * dims[v]];
        for t in tris {
            // Cell centres, nudged so no column runs exactly along an edge.
            let p = t.map(|i| (points[i] - origin) / cell - DVec3::new(0.5 + 1.3e-5, 0.5 + 2.7e-5, 0.5 + 0.9e-5));
            let q = p.map(|p| DVec2::new(p[u], p[v]));
            let area = (q[1] - q[0]).perp_dot(q[2] - q[0]);
            if area.abs() < 1e-12 {
                continue;
            }
            let (min, max) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
            for i in min.x.ceil().max(0.0) as usize..=max.x.floor().max(-1.0) as usize {
                for j in min.y.ceil().max(0.0) as usize..=max.y.floor().max(-1.0) as usize {
                    let c = DVec2::new(i as f64, j as f64);
                    let w = [(q[2] - q[1]).perp_dot(c - q[1]) / area, (q[0] - q[2]).perp_dot(c - q[2]) / area, (q[1] - q[0]).perp_dot(c - q[0]) / area];
                    if w.iter().all(|w| *w >= 0.0) && i < dims[u] && j < dims[v] {
                        columns[i + dims[u] * j].push((p[0][axis] * w[0] + p[1][axis] * w[1] + p[2][axis] * w[2], if area > 0.0 { 1 } else { -1 }));
                    }
                }
            }
        }
        for (n, hits) in columns.iter_mut().enumerate() {
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Trust orientation where the column closes, else count crossings; an odd count can't vote.
            let closes = hits.iter().map(|h| h.1).sum::<i32>() == 0;
            if !closes && hits.len() % 2 == 1 {
                continue;
            }
            let (mut k, mut winding) = (0, 0i32);
            for w in 0..dims[axis] {
                while k < hits.len() && hits[k].0 <= w as f64 {
                    winding += if closes { hits[k].1 } else { 1 - 2 * (k as i32 % 2) };
                    k += 1;
                }
                let mut p = [0; 3];
                (p[axis], p[u], p[v]) = (w, n % dims[u], n / dims[u]);
                votes[at(p)] += if winding != 0 { 1 } else { -1 };
            }
        }
    }
    // Softening the yes/no field over neighbouring cells rounds the stairs away.
    let full: Vec<f32> = votes.iter().map(|v| if *v > 0 { 1.0 } else { -1.0 }).collect();
    let mut soft = full;
    for stride in [1, dims[0], dims[0] * dims[1]] {
        let src = soft.clone();
        for i in stride..src.len() - stride {
            soft[i] = 0.25 * src[i - stride] + 0.5 * src[i] + 0.25 * src[i + stride];
        }
    }
    let field = |x: f64, y: f64, z: f64| {
        let g = (DVec3::new(x, y, z) - origin) / cell - 0.5;
        let g = g.clamp(DVec3::ZERO, DVec3::from(dims.map(|d| d as f64 - 1.001)));
        let (b, f) = (g.floor(), g.fract());
        let b = b.to_array().map(|v| v as usize);
        let s = |dx: usize, dy: usize, dz: usize| soft[at([b[0] + dx, b[1] + dy, b[2] + dz])] as f64;
        let x = |dy, dz| s(0, dy, dz) * (1.0 - f.x) + s(1, dy, dz) * f.x;
        let y = |dz| x(0, dz) * (1.0 - f.y) + x(1, dz) * f.y;
        y(0) * (1.0 - f.z) + y(1) * f.z
    };
    let end = origin + DVec3::from(dims.map(|d| d as f64)) * cell;
    let solid = Manifold::from_sdf(field, (origin.into(), end.into()), cell, 0.0, cell * 0.05).simplify(cell * 0.1);
    solid.status()?;
    // Crumbs come from stray surfaces.
    let whole = solid.volume();
    let parts: Vec<Manifold> = solid.decompose().into_iter().filter(|p| p.volume() > whole * 1e-4).collect();
    if parts.is_empty() {
        bail!("the model has no inside: its surface is too open to make a solid from");
    }
    Ok((Manifold::batch_union(&parts), cell))
}

fn stl(bytes: &[u8]) -> Result<Loaded> {
    let mut out = Loaded::default();
    let mut push = |t: [DVec3; 3]| {
        let n = out.points.len();
        out.points.extend(t);
        out.tris.push([n, n + 1, n + 2]);
    };
    let count = bytes.get(80..84).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if let Some(count) = count.filter(|c| bytes.len() >= 84 + c * 50 && *c > 0) {
        for t in bytes[84..84 + count * 50].as_chunks::<50>().0 {
            let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]) as f64;
            push([12, 24, 36].map(|i| DVec3::new(f(i), f(i + 4), f(i + 8))));
        }
        return Ok(out);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error("the STL file is damaged".into()))?;
    let numbers: Vec<DVec3> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("vertex"))
        .filter_map(|l| {
            let mut n = l.split_whitespace().map(str::parse::<f64>);
            Some(DVec3::new(n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?))
        })
        .collect();
    numbers.as_chunks::<3>().0.iter().for_each(|t| push(*t));
    Ok(out)
}

fn obj(bytes: &[u8]) -> Result<Loaded> {
    let opts = tobj::LoadOptions { triangulate: true, single_index: true, ..Default::default() };
    let (models, _) = tobj::load_obj_buf(&mut Cursor::new(bytes), &opts, |_| Ok(Default::default())).map_err(|e| Error(format!("OBJ: {e}")))?;
    let mut out = Loaded::default();
    for m in models {
        let base = out.points.len();
        out.points.extend(m.mesh.positions.as_chunks::<3>().0.iter().map(|p| DVec3::from(p.map(f64::from))));
        out.tris.extend(m.mesh.indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| base + i as usize)));
        out.normals.extend(m.mesh.normals.as_chunks::<3>().0.iter().map(|n| Vec3::from(*n)));
        out.colors.extend(m.mesh.vertex_color.as_chunks::<3>().0.iter().map(|c| { let [r, g, b] = c.map(|c| (c * 255.0) as u8); [r, g, b, 255] }));
    }
    if out.colors.len() != out.points.len() {
        out.colors.clear();
    }
    Ok(out)
}

/// glTF is in metres with Y up.
fn glb(bytes: &[u8]) -> Result<Loaded> {
    let bad = |e: gltf::Error| Error(format!("GLB: {e}"));
    // Not validated: that refuses every file that needs an extension, and `attribute` reads quantized meshes itself.
    let gltf::Gltf { document: doc, blob } = gltf::Gltf::from_slice_without_validation(bytes).map_err(bad)?;
    if let Some(e) = doc.extensions_required().find(|e| !["KHR_mesh_quantization", "KHR_texture_transform"].contains(e) && !e.starts_with("KHR_materials_")) {
        bail!("GLB: the file is packed with {e}, which Yard can't read; export it without compression");
    }
    let buffers = gltf::import_buffers(&doc, None, blob).map_err(bad)?;
    let images = gltf::import_images(&doc, None, &buffers).map_err(bad)?;
    let mut out = Loaded::default();
    let up = DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2) * DMat4::from_scale(DVec3::splat(1000.0));
    let scene = doc.default_scene().or_else(|| doc.scenes().next()).ok_or_else(|| Error("the GLB has no scene".into()))?;
    let mut stack: Vec<(gltf::Node, DMat4)> = scene.nodes().map(|n| (n, up)).collect();
    let mut colored = false;
    while let Some((node, outer)) = stack.pop() {
        let m = outer * DMat4::from_cols_array_2d(&node.transform().matrix().map(|c| c.map(f64::from)));
        stack.extend(node.children().map(|c| (c, m)));
        let turn = glam::DMat3::from_mat4(m).inverse().transpose();
        for prim in node.mesh().iter().flat_map(|mesh| mesh.primitives().collect::<Vec<_>>()) {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
            let read = |s: gltf::Semantic| prim.get(&s).and_then(|a| attribute(&a, &buffers));
            let Some(positions) = read(gltf::Semantic::Positions) else { continue };
            let base = out.points.len();
            let added = positions.len();
            out.points.extend(positions.into_iter().map(|p| m.transform_point3(p)));
            if let Some(n) = read(gltf::Semantic::Normals) {
                out.normals.extend(n.into_iter().map(|n| (turn * n).normalize_or_zero().as_vec3()));
            }
            let idx: Vec<usize> = match reader.read_indices() {
                Some(i) => i.into_u32().map(|i| base + i as usize).collect(),
                None => (base..base + added).collect(),
            };
            let flip = glam::DMat3::from_mat4(m).determinant() < 0.0;
            out.tris.extend(idx.as_chunks::<3>().0.iter().map(|[a, b, c]| if flip { [*a, *c, *b] } else { [*a, *b, *c] }));
            let pbr = prim.material().pbr_metallic_roughness();
            let tint = pbr.base_color_factor();
            let texture = pbr.base_color_texture().and_then(|t| Some((images.get(t.texture().source().index())?, read(gltf::Semantic::TexCoords(t.tex_coord()))?)));
            let srgb = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8;
            match texture.and_then(|(img, uv)| Some((channels(img.format)?, img, uv))) {
                Some((step, img, uv)) => {
                    colored = true;
                    out.colors.extend(uv.into_iter().map(|uv| {
                        let px = |t: f64, n: u32| ((t.rem_euclid(1.0) * n as f64) as u32).min(n - 1) as usize;
                        let i = (px(uv.x, img.width) + px(uv.y, img.height) * img.width as usize) * step;
                        let c = |k: usize| (img.pixels[i + k.min(step - 1)] as f32 * tint[k].powf(1.0 / 2.2)) as u8;
                        [c(0), c(1), c(2), 255]
                    }));
                }
                None => {
                    colored |= tint[..3].iter().any(|c| *c < 0.99);
                    out.colors.extend(std::iter::repeat_n([srgb(tint[0]), srgb(tint[1]), srgb(tint[2]), 255], added));
                }
            }
        }
    }
    if !colored || out.colors.len() != out.points.len() {
        out.colors.clear();
    }
    Ok(out)
}

/// Up to three components of an accessor of any number type, as `KHR_mesh_quantization` allows them. `None` when it runs past its buffer.
fn attribute(a: &gltf::Accessor, buffers: &[gltf::buffer::Data]) -> Option<Vec<DVec3>> {
    use gltf::accessor::DataType;
    let view = a.view()?;
    let data = &buffers.get(view.buffer().index())?.0;
    let start = view.offset() + a.offset();
    let stride = view.stride().unwrap_or(a.size());
    let (width, parts) = (a.data_type().size(), a.dimensions().multiplicity().min(3));
    let normalized = a.normalized();
    let scaled = |v: f64, max: f64| if normalized { (v / max).max(-1.0) } else { v };
    (0..a.count())
        .map(|i| {
            let item = data.get(start + i * stride..)?.get(..width * parts)?;
            let mut out = DVec3::ZERO;
            for (k, b) in item.chunks(width).enumerate() {
                out[k] = match a.data_type() {
                    DataType::I8 => scaled(b[0] as i8 as f64, 127.0),
                    DataType::U8 => scaled(b[0] as f64, 255.0),
                    DataType::I16 => scaled(i16::from_le_bytes([b[0], b[1]]) as f64, 32767.0),
                    DataType::U16 => scaled(u16::from_le_bytes([b[0], b[1]]) as f64, 65535.0),
                    DataType::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    DataType::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                };
            }
            Some(out)
        })
        .collect()
}

fn channels(f: gltf::image::Format) -> Option<usize> {
    match f {
        gltf::image::Format::R8G8B8 => Some(3),
        gltf::image::Format::R8G8B8A8 => Some(4),
        _ => None,
    }
}

/// One object of a 3MF package: its own mesh, or placed parts.
#[derive(Default)]
struct Object {
    points: Vec<DVec3>,
    tris: Vec<[usize; 3]>,
    parts: Vec<(String, u32, DMat4)>,
}

fn three_mf(bytes: &[u8]) -> Result<Loaded> {
    use quick_xml::events::Event;
    let bad = |e: &dyn std::fmt::Display| Error(format!("3MF: {e}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad(&e))?;
    let names: Vec<String> = zip.file_names().flatten().filter(|n| n.ends_with(".model")).map(|n| n.into_owned()).collect();
    let mut objects: HashMap<(String, u32), Object> = HashMap::new();
    let mut items: Vec<(String, u32, DMat4)> = Vec::new();
    let mut unit = 1.0;
    for name in names {
        let mut xml = String::new();
        zip.by_name(&name).map_err(|e| bad(&e))?.read_to_string(&mut xml).map_err(|e| bad(&e))?;
        let path = format!("/{}", name.trim_start_matches('/'));
        let mut reader = quick_xml::Reader::from_str(&xml);
        let mut current = (path.clone(), 0);
        loop {
            let e = match reader.read_event().map_err(|e| bad(&e))? {
                Event::Eof => break,
                Event::Start(e) | Event::Empty(e) => e,
                _ => continue,
            };
            let attr = |key: &str| e.attributes().flatten().find(|a| a.key.local_name().as_ref() == key).map(|a| a.value.into_owned());
            let num = |key: &str| attr(key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let id = |key: &str| attr(key).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            match e.local_name().as_ref() {
                "model" => {
                    unit = match attr("unit").as_deref() {
                        Some("micron") => 0.001,
                        Some("centimeter") => 10.0,
                        Some("inch") => 25.4,
                        Some("foot") => 304.8,
                        Some("meter") => 1000.0,
                        _ => 1.0,
                    }
                }
                "object" => {
                    current.1 = id("id");
                    objects.insert(current.clone(), Object::default());
                }
                "vertex" => objects.entry(current.clone()).or_default().points.push(DVec3::new(num("x"), num("y"), num("z"))),
                "triangle" => objects.entry(current.clone()).or_default().tris.push([id("v1") as usize, id("v2") as usize, id("v3") as usize]),
                "component" => {
                    let part = (attr("path").unwrap_or_else(|| path.clone()), id("objectid"), placement(attr("transform")));
                    objects.entry(current.clone()).or_default().parts.push(part);
                }
                "item" => items.push((attr("path").unwrap_or_else(|| path.clone()), id("objectid"), placement(attr("transform")))),
                _ => {}
            }
        }
    }
    let mut out = Loaded::default();
    let mut stack: Vec<(String, u32, DMat4, u32)> = items.into_iter().map(|(p, i, m)| (p, i, DMat4::from_scale(DVec3::splat(unit)) * m, 0)).collect();
    while let Some((path, id, m, depth)) = stack.pop() {
        let Some(o) = objects.get(&(path, id)).filter(|_| depth < 16) else { continue };
        let base = out.points.len();
        out.points.extend(o.points.iter().map(|p| m.transform_point3(*p)));
        out.tris.extend(o.tris.iter().map(|t| t.map(|i| base + i)));
        stack.extend(o.parts.iter().map(|(p, i, t)| (p.clone(), *i, m * *t, depth + 1)));
    }
    Ok(out)
}

fn placement(text: Option<String>) -> DMat4 {
    let n: Vec<f64> = text.iter().flat_map(|t| t.split_whitespace()).filter_map(|v| v.parse().ok()).collect();
    let [a, b, c, d, e, f, g, h, i, x, y, z] = n[..] else { return DMat4::IDENTITY };
    DMat4::from_cols_array(&[a, b, c, 0.0, d, e, f, 0.0, g, h, i, 0.0, x, y, z, 1.0])
}

/// A piece of a drawing: from, to, and a point between them when it is an arc.
type Piece = (DVec2, DVec2, Option<DVec2>);

/// Reads the closed outlines of a DXF or SVG, in mm and centred on the origin.
pub fn sketch(name: &str, bytes: &[u8]) -> Result<Sketch> {
    let (mut loops, pieces) = if name.to_ascii_lowercase().ends_with(".svg") { svg(bytes)? } else { dxf(bytes)? };
    loops.extend(join(pieces));
    if loops.is_empty() {
        bail!("{name} has no closed outlines");
    }
    let sketch = Sketch { loops };
    let mut lo = DVec2::INFINITY;
    let mut hi = DVec2::NEG_INFINITY;
    for l in &sketch.loops {
        for p in crate::sketch::Outline::new(l)?.polygon() {
            (lo, hi) = (lo.min(p), hi.max(p));
        }
    }
    Ok(shifted(sketch, -(lo + hi) / 2.0))
}

fn shifted(mut s: Sketch, by: DVec2) -> Sketch {
    let add = |p: &mut [Num; 2]| {
        p[0] = p[0].plus(by.x);
        p[1] = p[1].plus(by.y);
    };
    for l in &mut s.loops {
        match l {
            Loop::Rect { at, .. } | Loop::Circle { at, .. } | Loop::Polygon { at, .. } | Loop::Slot { at, .. } => add(at),
            Loop::Path { pts } => {
                for p in pts {
                    p.x = p.x.plus(by.x);
                    p.y = p.y.plus(by.y);
                    if let Some(via) = &mut p.via {
                        add(via);
                    }
                }
            }
        }
    }
    s
}

fn nums(p: DVec2) -> [Num; 2] {
    [Num::Val(yard_model::tidy(p.x)), Num::Val(yard_model::tidy(p.y))]
}

/// Chains loose lines and arcs that meet end to end; chains that don't close are left out.
fn join(mut pieces: Vec<Piece>) -> Vec<Loop> {
    let size = pieces.iter().fold(1.0f64, |m, p| m.max(p.0.abs().max_element()));
    let near = |a: DVec2, b: DVec2| a.distance(b) < size * 1e-5 + 1e-3;
    pieces.retain(|p| !near(p.0, p.1) || p.2.is_some());
    let mut out = Vec::new();
    while let Some(first) = pieces.pop() {
        let mut chain = vec![first];
        loop {
            let (start, end) = (chain[0].0, chain[chain.len() - 1].1);
            if near(start, end) {
                let pts = chain.iter().map(|(_, to, via)| { let [x, y] = nums(*to); Pt { x, y, r: None, via: via.map(nums) } }).collect::<Vec<_>>();
                if pts.len() > 2 || chain.iter().any(|c| c.2.is_some()) {
                    out.push(Loop::Path { pts });
                }
                break;
            }
            let Some(i) = pieces.iter().position(|p| near(p.0, end) || near(p.1, end)) else { break };
            let (a, b, via) = pieces.swap_remove(i);
            chain.push(if near(a, end) { (a, b, via) } else { (b, a, via) });
        }
    }
    out
}

fn dxf(bytes: &[u8]) -> Result<(Vec<Loop>, Vec<Piece>)> {
    use dxf::entities::EntityType;
    let d = dxf::Drawing::load(&mut Cursor::new(bytes)).map_err(|e| Error(format!("DXF: {e}")))?;
    let k = match d.header.default_drawing_units {
        dxf::enums::Units::Inches => 25.4,
        dxf::enums::Units::Feet => 304.8,
        dxf::enums::Units::Centimeters => 10.0,
        dxf::enums::Units::Meters => 1000.0,
        _ => 1.0,
    };
    let v = |x: f64, y: f64| DVec2::new(x, y) * k;
    let bulged = |a: DVec2, b: DVec2, bulge: f64| -> Piece {
        let via = (bulge.abs() > 1e-9).then(|| (a + b) / 2.0 - (b - a).perp() * bulge / 2.0);
        (a, b, via)
    };
    let (mut loops, mut pieces) = (Vec::new(), Vec::new());
    let mut chain = |pts: Vec<(DVec2, f64)>, closed: bool| {
        let n = pts.len();
        for i in 0..if closed { n } else { n.saturating_sub(1) } {
            pieces.push(bulged(pts[i].0, pts[(i + 1) % n].0, pts[i].1));
        }
    };
    for e in d.entities() {
        match &e.specific {
            EntityType::Line(l) => chain(vec![(v(l.p1.x, l.p1.y), 0.0), (v(l.p2.x, l.p2.y), 0.0)], false),
            EntityType::Circle(c) => loops.push(Loop::Circle { at: nums(v(c.center.x, c.center.y)), d: Num::Val(yard_model::tidy(c.radius * 2.0 * k)) }),
            EntityType::Arc(a) => {
                let sweep = (a.end_angle - a.start_angle).rem_euclid(360.0);
                let p = |deg: f64| v(a.center.x, a.center.y) + DVec2::from_angle(deg.to_radians()) * a.radius * k;
                pieces_push(&mut chain, p(a.start_angle), p(a.start_angle + sweep / 2.0), p(a.start_angle + sweep));
            }
            EntityType::LwPolyline(l) => chain(l.vertices.iter().map(|p| (v(p.x, p.y), p.bulge)).collect(), l.is_closed()),
            EntityType::Polyline(l) => chain(l.vertices().map(|p| (v(p.location.x, p.location.y), p.bulge)).collect(), l.is_closed()),
            EntityType::Ellipse(c) => {
                let (centre, major) = (v(c.center.x, c.center.y), v(c.major_axis.x, c.major_axis.y));
                let minor = major.perp() * c.minor_axis_ratio;
                let (a, mut b) = (c.start_parameter, c.end_parameter);
                if b <= a {
                    b += std::f64::consts::TAU;
                }
                let closed = b - a > std::f64::consts::TAU - 1e-6;
                let pts = (0..=64).map(|i| a + (b - a) * i as f64 / 64.0).map(|t| (centre + major * t.cos() + minor * t.sin(), 0.0)).take(if closed { 64 } else { 65 }).collect();
                chain(pts, closed);
            }
            EntityType::Spline(s) => {
                let control: Vec<DVec3> = s.control_points.iter().enumerate().map(|(i, p)| v(p.x, p.y).extend(1.0) * s.weight_values.get(i).copied().unwrap_or(1.0)).collect();
                let pts = b_spline(s.degree_of_curve.max(1) as usize, &s.knot_values, &control);
                chain(pts.into_iter().map(|p| (p, 0.0)).collect(), false);
            }
            _ => {}
        }
    }
    Ok((loops, pieces))
}

/// An arc as a bulged pair of points, so it goes the same way as polylines.
fn pieces_push(chain: &mut impl FnMut(Vec<(DVec2, f64)>, bool), a: DVec2, via: DVec2, b: DVec2) {
    let chord = b - a;
    let sagitta = (a + b) / 2.0 - via;
    chain(vec![(a, 2.0 * sagitta.dot(chord.perp()) / chord.length_squared()), (b, 0.0)], false);
}

/// Points along a (rational) B-spline, by de Boor's algorithm.
fn b_spline(p: usize, knots: &[f64], control: &[DVec3]) -> Vec<DVec2> {
    let n = control.len();
    if n <= p || knots.len() < n + p + 1 {
        return vec![];
    }
    let (from, to) = (knots[p], knots[n]);
    let steps = (n * 8).min(400);
    (0..=steps)
        .map(|i| {
            let t = from + (to - from) * i as f64 / steps as f64;
            let k = (p..n).rev().find(|k| knots[*k] <= t && knots[*k] < knots[k + 1]).unwrap_or(p);
            let mut d: Vec<DVec3> = (0..=p).map(|j| control[j + k - p]).collect();
            for r in 1..=p {
                for j in (r..=p).rev() {
                    let (a, b) = (knots[j + k - p], knots[j + 1 + k - r]);
                    let w = if b > a { (t - a) / (b - a) } else { 0.0 };
                    d[j] = d[j - 1].lerp(d[j], w);
                }
            }
            d[p].truncate() / d[p].z
        })
        .collect()
}

fn svg(bytes: &[u8]) -> Result<(Vec<Loop>, Vec<Piece>)> {
    use usvg::tiny_skia_path::PathSegment;
    let tree = usvg::Tree::from_data(bytes, &Default::default()).map_err(|e| Error(format!("SVG: {e}")))?;
    let mut loops = Vec::new();
    // CSS pixels, y down.
    let k = 25.4 / 96.0;
    fn walk(g: &usvg::Group, f: &mut dyn FnMut(&usvg::Path)) {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => walk(g, f),
                usvg::Node::Path(p) => f(p),
                _ => {}
            }
        }
    }
    walk(tree.root(), &mut |path| {
        let Some(data) = path.data().clone().transform(path.abs_transform()) else { return };
        let mut pts: Vec<DVec2> = Vec::new();
        let v = |p: usvg::tiny_skia_path::Point| DVec2::new(p.x as f64, -p.y as f64) * k;
        let mut finish = |pts: &mut Vec<DVec2>| {
            pts.dedup_by(|a, b| a.distance(*b) < 1e-4);
            if pts.len() > 1 && pts[0].distance(pts[pts.len() - 1]) < 1e-3 {
                pts.pop();
            }
            if pts.len() > 2 {
                loops.push(Loop::Path { pts: pts.iter().map(|p| { let [x, y] = nums(*p); Pt { x, y, r: None, via: None } }).collect() });
            }
            pts.clear();
        };
        for s in data.segments() {
            let last = pts.last().copied().unwrap_or_default();
            match s {
                PathSegment::MoveTo(p) => {
                    finish(&mut pts);
                    pts.push(v(p));
                }
                PathSegment::LineTo(p) => pts.push(v(p)),
                PathSegment::QuadTo(b, c) => pts.extend((1..=10).map(|i| i as f64 / 10.0).map(|t| last.lerp(v(b), t).lerp(v(b).lerp(v(c), t), t))),
                PathSegment::CubicTo(b, c, d) => pts.extend((1..=14).map(|i| i as f64 / 14.0).map(|t| {
                    let (ab, bc, cd) = (last.lerp(v(b), t), v(b).lerp(v(c), t), v(c).lerp(v(d), t));
                    ab.lerp(bc, t).lerp(bc.lerp(cd, t), t)
                })),
                PathSegment::Close => finish(&mut pts),
            }
        }
        finish(&mut pts);
    });
    Ok((loops, vec![]))
}
