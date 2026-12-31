//! Model files for slicers and other CAD programs.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use cadrum::Solid;
use yard_model::Doc;

use crate::body::{Body, FINE};
use crate::{Error, Result, WorldPart, bail};

type Triangles = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// Corner points and triangles of a part, in millimetres.
fn triangles(p: &WorldPart) -> Result<Triangles> {
    let (props, n, idx) = p.body.to_manifold(FINE)?.to_mesh_f64();
    let points = props.chunks_exact(n).map(|v| [v[0], v[1], v[2]]).collect();
    Ok((points, idx.as_chunks::<3>().0.iter().map(|t| t.map(|i| i as u32)).collect()))
}

pub fn stl(parts: &[WorldPart]) -> Result<Vec<u8>> {
    let mut out = vec![0u8; 84];
    out[..4].copy_from_slice(b"Yard");
    let mut count = 0u32;
    for p in parts {
        let (points, tris) = triangles(p)?;
        for t in &tris {
            let [a, b, c] = t.map(|i| glam::DVec3::from(points[i as usize]));
            let n = (b - a).cross(c - a).normalize_or_zero();
            for v in [n, a, b, c] {
                for x in v.to_array() {
                    out.extend((x as f32).to_le_bytes());
                }
            }
            out.extend([0, 0]);
            count += 1;
        }
    }
    out[80..84].copy_from_slice(&count.to_le_bytes());
    Ok(out)
}

pub fn step(parts: &[WorldPart]) -> Result<Vec<u8>> {
    let mut solids: Vec<Solid> = Vec::new();
    for p in parts {
        match &p.body {
            Body::Exact(s) => solids.extend(s.iter().map(|s| s.shallow().color(p.node.color.as_str()))),
            Body::Mesh { .. } => bail!("{} is a mesh, and STEP holds only CAD bodies: export it as 3MF or STL, or hide it", p.node.name),
        }
    }
    let mut out = Vec::new();
    Solid::write_step(&solids, &mut out, Default::default())?;
    Ok(out)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One object per part, with names and colours, moved so the bed's corner is the origin as slicers have it.
pub fn three_mf(doc: &Doc, parts: &[WorldPart]) -> Result<Vec<u8>> {
    let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">"#);
    let put = |xml: &mut String, args: std::fmt::Arguments| xml.write_fmt(args).expect("writing to a string");
    put(&mut xml, format_args!(r#"<metadata name="Title">{}</metadata><metadata name="Application">Yard</metadata><resources><basematerials id="1">"#, escape(&doc.name)));
    for p in parts {
        put(&mut xml, format_args!(r#"<base name="{}" displaycolor="{}"/>"#, escape(&p.node.name), p.node.color));
    }
    xml.push_str("</basematerials>");
    for (i, p) in parts.iter().enumerate() {
        let (points, tris) = triangles(p)?;
        put(&mut xml, format_args!(r#"<object id="{}" name="{}" type="model" pid="1" pindex="{i}"><mesh><vertices>"#, i + 2, escape(&p.node.name)));
        for [x, y, z] in points {
            put(&mut xml, format_args!(r#"<vertex x="{x:.5}" y="{y:.5}" z="{z:.5}"/>"#));
        }
        xml.push_str("</vertices><triangles>");
        for [a, b, c] in tris {
            put(&mut xml, format_args!(r#"<triangle v1="{a}" v2="{b}" v3="{c}"/>"#));
        }
        xml.push_str("</triangles></mesh></object>");
    }
    xml.push_str("</resources><build>");
    let [x, y, _] = doc.printer.bed;
    for i in 0..parts.len() {
        put(&mut xml, format_args!(r#"<item objectid="{}" transform="1 0 0 0 1 0 0 0 1 {} {} 0"/>"#, i + 2, x / 2.0, y / 2.0));
    }
    xml.push_str("</build></model>");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let files = [
        ("[Content_Types].xml", r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#),
        ("_rels/.rels", r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#),
        ("3D/3dmodel.model", &xml),
    ];
    for (name, text) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).map_err(|e| Error(e.to_string()))?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish().map_err(|e| Error(e.to_string()))?.into_inner())
}

/// A GLB in metres with Y up, one named node per part.
pub fn glb(parts: &[WorldPart]) -> Result<Vec<u8>> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut nodes, mut meshes, mut materials, mut accessors, mut views) = (vec![], vec![], vec![], vec![], vec![]);
    let mut section = |bin: &mut Vec<u8>, bytes: &[u8], target: u32| {
        views.push(serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target}));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    for (i, p) in parts.iter().enumerate() {
        let m = p.body.display()?;
        let turn = |[x, y, z]: [f32; 3], k: f32| [x * k, z * k, -y * k];
        let points: Vec<[f32; 3]> = m.positions.iter().map(|p| turn(*p, 0.001)).collect();
        let (lo, hi) = points.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| (std::array::from_fn(|i| lo[i].min(p[i])), std::array::from_fn(|i| hi[i].max(p[i]))));
        let floats = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let normals: Vec<[f32; 3]> = m.normals.iter().map(|n| turn(*n, 1.0)).collect();
        let v = section(&mut bin, &floats(&points), 34962);
        accessors.push(serde_json::json!({"bufferView": v, "componentType": 5126, "count": points.len(), "type": "VEC3", "min": lo, "max": hi}));
        let v = section(&mut bin, &floats(&normals), 34962);
        accessors.push(serde_json::json!({"bufferView": v, "componentType": 5126, "count": normals.len(), "type": "VEC3"}));
        let idx: Vec<u8> = m.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
        let v = section(&mut bin, &idx, 34963);
        accessors.push(serde_json::json!({"bufferView": v, "componentType": 5125, "count": m.triangles.len() * 3, "type": "SCALAR"}));
        let c = u32::from_str_radix(&p.node.color[1..], 16).unwrap_or(0xcccccc);
        let linear = |shift: u32| (((c >> shift) & 255) as f64 / 255.0).powf(2.2);
        materials.push(serde_json::json!({"pbrMetallicRoughness": {"baseColorFactor": [linear(16), linear(8), linear(0), 1.0], "metallicFactor": 0, "roughnessFactor": 0.6}}));
        meshes.push(serde_json::json!({"primitives": [{"attributes": {"POSITION": i * 3, "NORMAL": i * 3 + 1}, "indices": i * 3 + 2, "material": i}]}));
        nodes.push(serde_json::json!({"name": p.node.name, "mesh": i}));
    }
    let scene: Vec<usize> = (0..parts.len()).collect();
    let mut json = serde_json::to_vec(&serde_json::json!({
        "asset": {"version": "2.0", "generator": "Yard"}, "scene": 0, "scenes": [{"nodes": scene}],
        "nodes": nodes, "meshes": meshes, "materials": materials, "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": bin.len()}],
    }))
    .expect("JSON of plain values");
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = Vec::with_capacity(28 + json.len() + bin.len());
    for n in [0x46546C67, 2, 28 + json.len() as u32 + bin.len() as u32, json.len() as u32, 0x4E4F534A] {
        out.extend(n.to_le_bytes());
    }
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(0x004E4942u32.to_le_bytes());
    out.extend(bin);
    Ok(out)
}
