//! End to end: documents in, measured geometry and files out.

use std::path::PathBuf;

use serde_json::{Value, json};
use yard_kernel::Kernel;
use yard_model::{AdviceKind, Doc, DrawingOptions, Format, Level, NodeEval, Op, apply};

struct Project {
    kernel: Kernel,
    doc: Doc,
    assets: PathBuf,
}

impl Project {
    fn new(name: &str, ops: Value) -> Project {
        let assets = std::env::temp_dir().join(format!("yard-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&assets).unwrap();
        let mut p = Project { kernel: Kernel::new(assets.clone()), doc: Doc::new(name), assets };
        p.run(ops);
        p
    }
    fn run(&mut self, ops: Value) {
        let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
        let kernel = &mut self.kernel;
        apply(&mut self.doc, &ops, &mut |d, id| kernel.bounds(d, id).map_err(|e| yard_model::Error::Invalid(e.0))).unwrap();
    }
    fn eval(&mut self, id: &str) -> NodeEval {
        self.kernel.evaluate(&self.doc).unwrap()[id].clone()
    }
    fn export(&mut self, format: Format) -> Vec<u8> {
        self.kernel.export(&self.doc, &[], format, &DrawingOptions::default()).unwrap()
    }
    fn codes(&mut self) -> Vec<(Level, String)> {
        self.kernel.check(&self.doc).unwrap().issues.into_iter().map(|i| (i.level, i.code)).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.assets);
    }
}

fn add(id: &str, shape: Value, more: Value) -> Value {
    let mut node = json!({"id": id, "shape": shape});
    node.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"op": "add", "node": node})
}

fn near(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} is not {b} ± {tolerance}");
}

/// A 40 × 30 × 5 plate with four 4 mm holes and rounded corners.
fn plate() -> Value {
    json!([
        add("base", json!({"kind": "box", "size": [40, 30, 5]}), json!({})),
        add("bore", json!({"kind": "cylinder", "d": 4, "h": 20}), json!({"hole": true, "pos": [-15, -10, -5], "mods": [
            {"type": "array", "count": 2, "step": [30, 0, 0]}, {"type": "array", "count": 2, "step": [0, 20, 0]}]})),
        {"op": "group", "ids": ["base", "bore"], "id": "plate", "name": "Plate"},
        {"op": "set", "id": "plate", "patch": {"mods": [{"type": "fillet", "r": 3, "edges": "vertical"}]}},
    ])
}

const PI: f64 = std::f64::consts::PI;

#[test]
fn holes_cut_and_fillets_round_exactly() {
    let mut p = Project::new("plate", plate());
    let e = p.eval("plate");
    assert_eq!(e.error, None);
    assert!(e.exact);
    let corners = (4.0 - PI) * 9.0 * 5.0;
    near(e.volume, 6000.0 - corners - 4.0 * PI * 4.0 * 5.0, 1e-3);
    assert_eq!((e.min, e.max), ([-20.0, -15.0, 0.0], [20.0, 15.0, 5.0]));
}

#[test]
fn every_shape_builds_with_its_size() {
    let sketch = json!({"loops": [{"type": "rect", "size": [20, 10], "r": 2}, {"type": "circle", "d": 4}]});
    let cases = [
        (json!({"kind": "box", "size": [10, 20, 30], "r": 2}), [10.0, 20.0, 30.0]),
        (json!({"kind": "cone", "d1": 10, "d2": 0, "h": 8}), [10.0, 10.0, 8.0]),
        (json!({"kind": "tube", "od": 12, "id": 8, "h": 6}), [12.0, 12.0, 6.0]),
        (json!({"kind": "sphere", "d": 14}), [14.0; 3]),
        (json!({"kind": "torus", "d": 20, "t": 4}), [24.0, 24.0, 4.0]),
        (json!({"kind": "prism", "sides": 6, "flats": 10, "h": 4}), [10.0 / (PI / 6.0).cos(), 10.0, 4.0]),
        (json!({"kind": "wedge", "size": [10, 20, 5]}), [10.0, 20.0, 5.0]),
        (json!({"kind": "extrude", "sketch": sketch, "h": 3}), [20.0, 10.0, 3.0]),
        (json!({"kind": "revolve", "sketch": {"loops": [{"type": "rect", "at": [10, 5], "size": [4, 10]}]}}), [24.0, 24.0, 10.0]),
        (json!({"kind": "sweep", "sketch": {"loops": [{"type": "circle", "d": 4}]}, "path": [[0, 0, 0], [0, 0, 30], [20, 0, 30]], "bend": 6}), [22.0, 4.0, 32.0]),
        (json!({"kind": "loft", "ruled": true, "sections": [{"z": 0, "sketch": {"loops": [{"type": "rect", "size": [20, 20]}]}}, {"z": 10, "sketch": {"loops": [{"type": "rect", "size": [10, 10]}]}}]}), [20.0, 20.0, 10.0]),
        (json!({"kind": "thread", "d": 8, "pitch": 1.25, "h": 10}), [8.0, 8.0, 10.0]),
    ];
    let mut p = Project::new("shapes", json!([]));
    for (shape, size) in cases {
        p.doc.nodes.clear();
        p.run(json!([add("a", shape.clone(), json!({}))]));
        let e = p.eval("a");
        assert_eq!(e.error, None, "{shape}");
        for ((lo, hi), size) in e.min.iter().zip(e.max).zip(size) {
            assert!((hi - lo - size).abs() < 0.12, "{shape}: {:?} to {:?}", e.min, e.max);
        }
        near(e.min[2], 0.0, 0.01);
        assert!(e.volume > 0.0);
    }
}

#[test]
fn text_is_solid_letters_of_the_asked_height() {
    let mut p = Project::new("text", json!([add("t", json!({"kind": "text", "text": "HIĞ8", "size": 10, "h": 1.2}), json!({}))]));
    let e = p.eval("t");
    assert_eq!(e.error, None);
    near(e.max[2], 1.2, 1e-6);
    near((e.min[0] + e.max[0]) / 2.0, 0.0, 1.0);
    // The breve reaches above the capitals.
    assert!(e.max[1] - e.min[1] > 10.5 && e.max[1] - e.min[1] < 14.0);
}

#[test]
fn a_change_that_fails_keeps_the_shape_and_says_why() {
    let mut p = Project::new("fail", json!([add("a", json!({"kind": "box", "size": [10, 10, 10]}), json!({"mods": [{"type": "fillet", "r": 20, "edges": "all"}]}))]));
    let e = p.eval("a");
    near(e.volume, 1000.0, 1e-6);
    assert!(e.error.unwrap().contains("20 mm fillet"));
}

#[test]
fn picked_edges_and_open_faces() {
    let mut p = Project::new("picks", json!([
        add("one", json!({"kind": "box", "size": [10, 10, 10]}), json!({"mods": [{"type": "chamfer", "d": 1, "edges": {"near": [[5, 0, 10]]}}]})),
        add("cup", json!({"kind": "box", "size": [20, 20, 20]}), json!({"mods": [{"type": "shell", "t": 2, "open": "top"}]})),
    ]));
    near(p.eval("one").volume, 1000.0 - 5.0, 1e-6);
    near(p.eval("cup").volume, 8000.0 - 16.0 * 16.0 * 18.0, 1e-3);
}

#[test]
fn exports_come_back_the_same() {
    let mut p = Project::new("roundtrip", plate());
    let volume = p.eval("plate").volume;
    for (format, name, kind) in [(Format::Stl, "a.stl", "mesh"), (Format::ThreeMf, "a.3mf", "mesh"), (Format::Glb, "a.glb", "mesh"), (Format::Step, "a.step", "step")] {
        let bytes = p.export(format);
        std::fs::write(p.assets.join(name), bytes).unwrap();
        p.run(json!([add("back", json!({"kind": kind, "asset": name}), json!({}))]));
        let e = p.eval("back");
        assert_eq!(e.error, None, "{name}");
        near(e.volume, volume, volume * 0.002);
        near(e.max[2] - e.min[2], 5.0, 1e-3);
        p.run(json!([{"op": "remove", "ids": ["back"]}]));
    }
}

#[test]
fn a_quantized_glb_imports_at_its_size() {
    // A tetrahedron with 16-bit corners, as Tripo and gltfpack write them.
    let mut bin: Vec<u8> = Vec::new();
    for p in [[0i16, 0, 0], [32767, 0, 0], [0, 32767, 0], [0, 0, 32767]] {
        p.iter().chain(&[0]).for_each(|v| bin.extend(v.to_le_bytes()));
    }
    bin.extend([0u8, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]);
    let mut json = json!({"asset": {"version": "2.0"}, "extensionsRequired": ["KHR_mesh_quantization"], "extensionsUsed": ["KHR_mesh_quantization"],
        "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "scale": [0.03, 0.03, 0.03]}], "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
        "accessors": [{"bufferView": 0, "componentType": 5122, "normalized": true, "count": 4, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 1]}, {"bufferView": 1, "componentType": 5121, "count": 12, "type": "SCALAR"}],
        "bufferViews": [{"buffer": 0, "byteLength": 32, "byteStride": 8}, {"buffer": 0, "byteOffset": 32, "byteLength": 12}], "buffers": [{"byteLength": 44}]}).to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut glb: Vec<u8> = [0x46546C67u32, 2, 28 + json.len() as u32 + 44, json.len() as u32, 0x4E4F534A].iter().flat_map(|n| n.to_le_bytes()).collect();
    glb.extend(json);
    glb.extend([44u32, 0x004E4942].iter().flat_map(|n| n.to_le_bytes()));
    glb.extend(bin);
    let mut p = Project::new("quantized", json!([]));
    std::fs::write(p.assets.join("t.glb"), glb).unwrap();
    p.run(json!([add("t", json!({"kind": "mesh", "asset": "t.glb"}), json!({}))]));
    let e = p.eval("t");
    assert_eq!(e.error, None);
    near(e.volume, 4500.0, 1.0);
    near(e.max[2], 30.0, 0.01);
}

#[test]
fn an_open_mesh_becomes_a_solid() {
    // A cube without its lid, as an ASCII STL.
    let c = |x: i32, y: i32, z: i32| format!("vertex {} {} {}\n", x * 20, y * 20, z * 20);
    let quads = [[[0, 0, 0], [0, 1, 0], [1, 1, 0], [1, 0, 0]], [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]], [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]], [[1, 1, 0], [0, 1, 0], [0, 1, 1], [1, 1, 1]], [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]]];
    let mut stl = String::from("solid open\n");
    for q in quads {
        for t in [[0, 1, 2], [0, 2, 3]] {
            stl += "facet normal 0 0 0\nouter loop\n";
            t.iter().for_each(|i| stl += &c(q[*i][0], q[*i][1], q[*i][2]));
            stl += "endloop\nendfacet\n";
        }
    }
    let mut p = Project::new("open", json!([]));
    std::fs::write(p.assets.join("open.stl"), stl).unwrap();
    p.run(json!([
        add("m", json!({"kind": "mesh", "asset": "open.stl"}), json!({})),
        add("bore", json!({"kind": "cylinder", "d": 10, "h": 40}), json!({"hole": true, "pos": [0, 0, -5]})),
        {"op": "group", "ids": ["m", "bore"], "id": "g"},
    ]));
    let m = p.eval("m");
    assert!(m.error.unwrap().contains("rebuilt"));
    near(m.volume, 8000.0, 300.0);
    near(p.eval("g").volume, m.volume - PI * 25.0 * 20.0, 120.0);
}

#[test]
fn the_check_finds_what_would_fail() {
    let mut p = Project::new("check", json!([
        add("floating", json!({"kind": "box", "size": [10, 10, 10]}), json!({"pos": [0, 0, 3]})),
        add("thin", json!({"kind": "box", "size": [20, 0.3, 10]}), json!({"pos": [0, 40, 0]})),
        add("table", json!({"kind": "extrude", "h": 20, "sketch": {"loops": [{"type": "path", "pts": [{"x": -2, "y": 0}, {"x": 2, "y": 0}, {"x": 2, "y": 18}, {"x": 20, "y": 18}, {"x": 20, "y": 20}, {"x": -20, "y": 20}, {"x": -20, "y": 18}, {"x": -2, "y": 18}]}]}}), json!({"rot": [90, 0, 0], "pos": [0, -40, 0]})),
        add("huge", json!({"kind": "box", "size": [300, 10, 10]}), json!({"pos": [0, 80, 0]})),
    ]));
    let codes = p.codes();
    let has = |l: Level, c: &str| codes.iter().any(|x| x == &(l, c.to_owned()));
    assert!(has(Level::Error, "floating") && has(Level::Error, "thin_wall") && has(Level::Warning, "overhang") && has(Level::Error, "too_big"), "{codes:?}");

    // Its own fixes solve what they can.
    p.run(json!([{"op": "remove", "ids": ["thin", "huge"]}]));
    for _ in 0..2 {
        let fixes: Vec<Op> = p.kernel.check(&p.doc).unwrap().issues.into_iter().flat_map(|i| i.fix).collect();
        p.run(serde_json::to_value(fixes).unwrap());
    }
    assert_eq!(p.codes(), []);
}

#[test]
fn a_part_resting_on_another_is_joined_not_dropped() {
    let mut p = Project::new("resting", json!([
        add("plate", json!({"kind": "box", "size": [30, 20, 4]}), json!({})),
        add("knob", json!({"kind": "cylinder", "d": 10, "h": 5}), json!({"pos": [0, 0, 4]})),
    ]));
    assert_eq!(p.codes(), [(Level::Warning, "unjoined".to_owned())]);
    let fix = p.kernel.check(&p.doc).unwrap().issues.remove(0).fix;
    p.run(serde_json::to_value(fix).unwrap());
    assert_eq!(p.codes(), []);
    near(p.eval("group-1").volume, 2400.0 + PI * 25.0 * 5.0, 1e-3);
}

#[test]
fn a_good_part_has_no_complaints() {
    let mut p = Project::new("good", plate());
    assert_eq!(p.codes(), []);
    let part = p.kernel.check(&p.doc).unwrap().parts.remove(0);
    near(part.min_wall.unwrap(), 3.0, 0.05);
    near(part.grams, part.volume_cm3 * 1.24, 0.1);
}

#[test]
fn the_drawing_has_true_circles_and_sizes() {
    let mut p = Project::new("drawing", plate());
    let svg = String::from_utf8(p.export(Format::Svg)).unwrap();
    for text in [">40<", ">30<", ">5<", ">4× Ø4<", "Plate<"] {
        assert!(svg.contains(text), "{text}");
    }
    let dxf = p.export(Format::Dxf);
    // It reads back at true size: four circles of radius 2 among the visible lines.
    let d = dxf_circles(&dxf);
    assert_eq!(d.iter().filter(|r| (**r - 2.0).abs() < 1e-3).count(), 4);
    assert!(p.export(Format::Pdf).starts_with(b"%PDF"));
}

fn dxf_circles(bytes: &[u8]) -> Vec<f64> {
    let d = dxf::Drawing::load(&mut std::io::Cursor::new(bytes)).unwrap();
    d.entities().filter_map(|e| if let dxf::entities::EntityType::Circle(c) = &e.specific { Some(c.radius) } else { None }).collect()
}

#[test]
fn drawings_import_as_outlines() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96"><path d="M0 0H96V96H0Z"/><circle cx="48" cy="48" r="24"/></svg>"#;
    let dxf = b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n30\n21\n0\n0\nLINE\n8\n0\n10\n30\n20\n0\n11\n30\n21\n20\n0\nARC\n8\n0\n10\n15\n20\n20\n40\n15\n50\n0\n51\n180\n0\nLINE\n8\n0\n10\n0\n20\n20\n11\n0\n21\n0\n0\nCIRCLE\n8\n0\n10\n15\n20\n10\n40\n4\n0\nENDSEC\n0\nEOF\n";
    let mut p = Project::new("sketch", json!([]));
    for (name, bytes, volume) in [("a.svg", &svg[..], 25.4 * 25.4 - PI * 6.35 * 6.35), ("a.dxf", &dxf[..], 600.0 + PI * 112.5 - PI * 16.0)] {
        let sketch = Kernel::read_sketch(name, bytes).unwrap();
        p.doc.nodes.clear();
        p.run(json!([add("s", json!({"kind": "extrude", "sketch": sketch, "h": 1}), json!({}))]));
        let e = p.eval("s");
        assert_eq!(e.error, None, "{name}");
        near(e.volume, volume, volume * 0.01);
    }
}

#[test]
fn parts_of_an_assembly_keep_their_colors() {
    let cube = |id: &str, x: f64, color: &str| json!({"op":"add","node":{"id":id,"color":color,"pos":[x,0,0],"shape":{"kind":"box","size":[10,10,10]}}});
    let mut p = Project::new("colors", json!([cube("a", 0.0, "#ff0000"), cube("b", 30.0, "#0000ff"), {"op":"group","ids":["a","b"],"id":"g","mode":"assembly"}, {"op":"group","ids":["g"],"id":"outer","mode":"assembly"}]));
    let mut seen = |id: &str| {
        let mesh = p.eval(id).mesh.unwrap();
        let mesh = p.kernel.mesh(&mesh).unwrap();
        mesh.positions.iter().zip(&mesh.colors).map(|(p, c)| (p[0] > 15.0, *c)).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    };
    let both = vec![(false, [255, 0, 0, 255]), (true, [0, 0, 255, 255])];
    assert_eq!(seen("g"), both);
    assert_eq!(seen("outer"), both);
    // One colour throughout leaves the choice to the group.
    p.run(json!([{"op":"set","id":"b","patch":{"color":"#ff0000"}}]));
    let mesh = p.eval("g").mesh.unwrap();
    assert!(p.kernel.mesh(&mesh).unwrap().colors.is_empty());
}

#[test]
fn an_assembly_is_checked_and_exported_the_way_it_prints() {
    // A tray upside down in the air, on a bought post longer than the printer, both far off the bed.
    let shell = json!({"mods": [{"type": "shell", "t": 3, "open": "bottom"}], "pos": [900, 0, 300], "rot": [0, 0, 90]});
    let mut p = Project::new("apart", json!([
        add("tray", json!({"kind": "box", "size": [60, 40, 20]}), shell),
        add("post", json!({"kind": "box", "size": [20, 20, 300]}), json!({"pos": [900, 0, 0]})),
    ]));
    assert!(!p.codes().is_empty());
    p.run(json!([{"op": "set", "id": "post", "patch": {"print": "never"}}, {"op": "set", "id": "tray", "patch": {"print": {"apart": [0, 0, 0]}}}]));
    // Open side down it would bridge: the check offers to turn it, in how it prints and not in the scene.
    let report = p.kernel.check(&p.doc).unwrap();
    let [issue] = &report.issues[..] else { panic!("{:?}", report.issues) };
    assert_eq!((issue.code.as_str(), report.parts.len()), ("overhang", 1));
    assert!(issue.at.unwrap()[0] > 800.0 && issue.at.unwrap()[2] > 300.0, "{:?}", issue.at);
    let fix = serde_json::to_value(&issue.fix).unwrap();
    p.run(fix);
    assert_eq!(p.codes(), []);
    let e = p.eval("tray");
    assert_eq!((e.min[2], e.max[2]), (300.0, 320.0));

    let low = |stl: &[u8]| stl[84..].chunks(50).flat_map(|t| t[12..48].chunks(12)).map(|v| [0, 8].map(|i| f32::from_le_bytes(v[i..i + 4].try_into().unwrap()))).fold([f32::MAX; 2], |a, b| [a[0].min(b[0]), a[1].min(b[1])]);
    let [x, z] = low(&p.export(Format::Stl));
    assert!((x + 30.0).abs() < 1e-3 && z.abs() < 1e-3, "{x} {z}");
}

#[test]
fn the_slicer_is_told_what_parts_need_as_they_print() {
    let mut p = Project::new("advice", json!([
        add("plate", json!({"kind": "box", "size": [60, 40, 5]}), json!({})),
        add("pole", json!({"kind": "box", "size": [15, 15, 120]}), json!({"pos": [60, 0, 0]})),
        add("tray", json!({"kind": "box", "size": [60, 40, 20]}), json!({"mods": [{"type": "shell", "t": 3, "open": "bottom"}], "pos": [0, 80, 0]})),
    ]));
    let needs = |p: &mut Project, id: &str| p.kernel.advise(&p.doc, &[id.to_owned()]).unwrap();
    assert_eq!(needs(&mut p, "plate"), []);
    let pole = needs(&mut p, "pole");
    assert!(matches!(&pole[..], [a] if a.about == AdviceKind::Brim && a.node.as_deref() == Some("pole")), "{pole:?}");
    // Upside down it needs supports; the edits that come with the advice do away with them.
    let tray = needs(&mut p, "tray");
    let [a] = &tray[..] else { panic!("{tray:?}") };
    assert_eq!(a.about, AdviceKind::Supports);
    p.run(serde_json::to_value(&a.fix).unwrap());
    assert_eq!(needs(&mut p, "tray"), []);
}

#[test]
fn short_bridges_need_no_supports_but_ledges_do() {
    let table = |wide: f64| json!({"kind": "extrude", "h": 30, "sketch": {"loops": [{"type": "path", "pts": [{"x": 0, "y": 0}, {"x": 5, "y": 0}, {"x": 5, "y": 10}, {"x": 5.0 + wide, "y": 10}, {"x": 5.0 + wide, "y": 0}, {"x": 10.0 + wide, "y": 0}, {"x": 10.0 + wide, "y": 15}, {"x": 0, "y": 15}]}]}});
    let turned = json!({"rot": [90, 0, 0], "pos": [0, 15, 0]});
    for (shape, complains) in [
        (table(20.0), false),
        (table(40.0), true),
        // A long rod with its bottom edges rounded.
        (json!({"kind": "extrude", "h": 100, "sketch": {"loops": [{"type": "rect", "at": [15, 10], "size": [30, 20], "r": 1}]}}), false),
        // Held on one side only.
        (json!({"kind": "extrude", "h": 30, "sketch": {"loops": [{"type": "path", "pts": [{"x": 0, "y": 0}, {"x": 15, "y": 0}, {"x": 15, "y": 10}, {"x": 23, "y": 10}, {"x": 23, "y": 15}, {"x": 0, "y": 15}]}]}}), true),
    ] {
        let mut p = Project::new("bridges", json!([add("part", shape.clone(), turned.clone())]));
        assert_eq!(p.codes().iter().any(|c| c.1 == "overhang"), complains, "{shape}");
    }
}
