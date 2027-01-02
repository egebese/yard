//! Motion, load and tipping against numbers worked out by hand.

use glam::{DQuat, DVec3};
use serde_json::{Value, json};
use yard_kernel::{Kernel, Piece};
use yard_model::{Break, Doc, Error, Infill, Lasts, Layers, LoadRequest, LoadResult, Material, Op, Printing, ShakeResult, Stakes, TipRequest, Values, Verdict, apply};
use yard_physics::{simulate, tip};

fn scene(ops: Value) -> (Doc, Vec<Piece>) {
    let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
    let (mut kernel, mut doc) = (Kernel::new(std::env::temp_dir()), Doc::new("t"));
    apply(&mut doc, &ops, &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0))).unwrap();
    let pieces = kernel.pieces(&doc).unwrap();
    (doc, pieces)
}

fn cube(id: &str, size: [f64; 3], pos: [f64; 3]) -> Value {
    json!({"op": "add", "node": {"id": id, "pos": pos, "shape": {"kind": "box", "size": size}}})
}

fn about(got: f64, want: f64, share: f64) {
    assert!((got - want).abs() <= want.abs() * share, "got {got}, expected about {want}");
}

/// As sliced for strength on a 0.4 mm nozzle.
fn strong() -> Printing {
    Printing::new(6, 25, 0.4)
}

fn load(doc: &Doc, pieces: &[Piece], req: Value, printing: Printing) -> LoadResult {
    yard_physics::load(doc, pieces, &serde_json::from_value(req).unwrap(), &printing).unwrap().0
}

fn shake(doc: &Doc, pieces: &[Piece], req: Value, printing: Printing) -> ShakeResult {
    yard_physics::shake(doc, pieces, &serde_json::from_value(req).unwrap(), &printing).unwrap().0
}

/// The parts as printed with their layers stacked along `up`.
fn stacked(pieces: &[Piece], up: DVec3) -> Vec<Piece> {
    pieces.iter().cloned().map(|p| Piece { bed: Some(DQuat::from_rotation_arc(up, DVec3::Z)), ..p }).collect()
}

#[test]
fn a_drawer_stops_at_what_stands_in_its_way() {
    let (doc, pieces) = scene(json!([
        cube("tray", [100.0, 200.0, 40.0], [0.0, 0.0, 1.0]),
        cube("base", [120.0, 200.0, 5.0], [0.0, 0.0, -4.3]),
        cube("cup", [30.0, 30.0, 30.0], [0.0, -250.0, 0.0]),
        cube("pen", [5.0, 5.0, 5.0], [0.0, -190.0, 43.0]),
        // Thinner than any stride of the search.
        cube("card", [30.0, 0.4, 30.0], [40.0, -280.0, 0.0]),
        cube("lid", [100.0, 10.0, 5.0], [0.0, 95.0, 41.0]),
        {"op": "motion", "motion": {"id": "pull", "name": "Pull", "ids": ["tray"], "kind": "slide", "axis": [0, -2, 0], "from": 0, "to": 190}},
    ]));
    let s = simulate(&doc, &pieces, &Values::new()).unwrap();
    let run = &s.runs[0];
    assert_eq!(run.hits.iter().map(|h| h.with.as_str()).collect::<Vec<_>>(), ["cup", "card"]);
    about(run.free[1], 135.0, 0.001);
    about(run.hits[1].value, 179.8, 0.001);
    assert!((run.near.iter().find(|n| n.with == "base").unwrap().gap - 0.3).abs() < 0.01);
    assert!((run.near.iter().find(|n| n.with == "pen").unwrap().gap - 2.0).abs() < 0.01);
    assert!(s.overlaps.is_empty() && s.joined.is_empty());
    let pulled = simulate(&doc, &pieces, &Values::from([("pull".into(), 150.0)])).unwrap();
    assert_eq!(pulled.overlaps.iter().map(|c| c.with.as_str()).collect::<Vec<_>>(), ["cup"]);
}

#[test]
fn an_arm_turns_on_the_mast_that_carries_it() {
    let (mut doc, pieces) = scene(json!([
        cube("mast", [10.0, 10.0, 100.0], [0.0, 0.0, 0.0]),
        cube("arm", [100.0, 10.0, 10.0], [55.5, 0.0, 101.0]),
        cube("wall", [200.0, 10.0, 120.0], [0.0, 65.0, 0.0]),
        {"op": "motion", "motion": {"id": "lift", "name": "Lift", "ids": ["mast"], "kind": "slide", "axis": [0, 0, 1], "from": 0, "to": 50}},
        {"op": "motion", "motion": {"id": "swing", "name": "Swing", "ids": ["arm"], "kind": "turn", "axis": [0, 0, 1], "at": [0, 0, 0], "from": 0, "to": 90, "on": "lift"}},
    ]));
    // The corner at (105.5, 5) reaches y = 60.
    let want = (60.0f64 / 105.5f64.hypot(5.0)).asin().to_degrees() - (5.0f64 / 105.5).atan().to_degrees();
    about(simulate(&doc, &pieces, &Values::new()).unwrap().runs[1].free[1], want, 0.01);
    // Lifted by 25 it clears the wall.
    let high = simulate(&doc, &pieces, &Values::from([("lift".into(), 25.0)])).unwrap();
    assert_eq!(high.runs[1].free[1], 90.0);
    assert_eq!(high.runs[0].free, [0.0, 50.0]);
    // Edits keep motions whole.
    let run = |doc: &mut Doc, op: Value| apply(doc, &[serde_json::from_value(op).unwrap()], &mut |_, _| unreachable!()).map(|_| ());
    assert!(run(&mut doc.clone(), json!({"op": "motion", "motion": {"id": "lift", "name": "Lift", "ids": ["mast"], "kind": "slide", "axis": [0, 0, 1], "from": 0, "to": 50, "on": "swing"}})).is_err());
    assert!(run(&mut doc.clone(), json!({"op": "motion", "motion": {"id": "x", "name": "X", "ids": ["arm"], "kind": "slide", "axis": [0, 0, 1], "from": 0, "to": 5}})).is_err());
    run(&mut doc, json!({"op": "remove", "ids": ["mast"]})).unwrap();
    assert_eq!(doc.motions.len(), 2);
    run(&mut doc, json!({"op": "remove_motion", "id": "lift"})).unwrap();
    assert_eq!(doc.motions[0].on, None);
    run(&mut doc, json!({"op": "remove", "ids": ["arm"]})).unwrap();
    assert!(doc.motions.is_empty());
}

#[test]
fn a_beam_bends_as_the_textbook_says() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "beam", "material": "steel", "pos": [0, 0, 0], "shape": {"kind": "box", "size": [300, 30, 6]}}},
    ]));
    // Held at the left end, 2 kg on the right one.
    let req: LoadRequest = serde_json::from_value(json!({"ids": ["beam"], "kg": 2, "at": [150, 0, 6], "foot": 10, "hold": "left"})).unwrap();
    let (r, field) = yard_physics::load(&doc, &pieces, &req, &strong()).unwrap();
    let (force, inertia) = (2.0 * 9.81, 30.0 * 6.0f64.powi(3) / 12.0);
    about(r.sag, force * 300.0f64.powi(3) / (3.0 * 205_000.0 * inertia), 0.05);
    let used = force * 300.0 * 3.0 / inertia / (0.9 * 235.0);
    about(r.parts[0].used, used, 0.12);
    // Steel does not creep: only the safety factor is left.
    about(r.rated.unwrap(), 2.0 / r.parts[0].used * r.allowed.heat / 2.0, 1e-6);
    assert!(r.sag_at[0] > 145.0 && r.weakest_at[0] < -130.0);
    let moved = field.moved.iter().map(|m| -m[2]).fold(0.0, f32::max);
    about(moved.into(), r.sag, 0.05);
    let bends = force * 300.0 * 3.0 / inertia;
    about(r.stress, bends, 0.12);
    // On the surface it is there too: most at the wall, half as much half way out.
    let half = field.mesh.positions.iter().zip(&field.stress).filter(|(p, _)| p[0].abs() < 3.0 && p[2] > 5.9).map(|(_, s)| *s).fold(0.0, f32::max);
    about(half.into(), bends / 2.0, 0.12);
    assert_eq!(yard_model::LoadField::decode(&field.encode()).unwrap(), field);
}

#[test]
fn a_shelf_on_two_walls_sags_in_the_middle() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "shelf", "material": "birch-plywood", "pos": [0, 0, 100], "shape": {"kind": "box", "size": [800, 300, 15]}}},
        {"op": "add", "node": {"id": "a", "material": "birch-plywood", "pos": [-392.5, 0, 0], "shape": {"kind": "box", "size": [15, 300, 100]}}},
        {"op": "add", "node": {"id": "b", "material": "birch-plywood", "pos": [392.5, 0, 0], "shape": {"kind": "box", "size": [15, 300, 100]}}},
    ]));
    let r = load(&doc, &pieces, json!({"kg": 30}), strong());
    // Between a beam that only rests on its ends and one held rigidly, over 770 to 800 mm.
    let (force, stiff) = (30.0 * 9.81, 7000.0 * 300.0 * 15.0f64.powi(3) / 12.0);
    let (loose, rigid) = (5.0 * force * 800.0f64.powi(3) / (384.0 * stiff), force * 770.0f64.powi(3) / (384.0 * stiff));
    assert!(r.sag > rigid && r.sag < loose, "{} not between {rigid} and {loose}", r.sag);
    assert!(r.sag_at[0].abs() < 30.0);
    // Picked alone it still rests on just its walls.
    let board = load(&doc, &pieces, json!({"ids": ["shelf"], "kg": 30}), strong());
    assert!(board.sag > 0.95 * rigid && board.sag < r.sag, "{} not between {rigid} and {}", board.sag, r.sag);
    // With one wall gone it hangs out like a diving board.
    let one: Vec<Piece> = pieces.iter().filter(|p| p.id != "b").cloned().collect();
    assert!(load(&doc, &one, json!({"ids": ["shelf", "a"], "kg": 10}), strong()).sag > 5.0 * r.sag);
}

#[test]
fn a_box_tips_over_its_nearest_edge() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "box", "weight": 2, "pos": [0, 0, 0], "shape": {"kind": "box", "size": [100, 60, 200]}}},
        cube("tray", [20.0, 20.0, 20.0], [0.0, 0.0, 200.0]),
        {"op": "motion", "motion": {"id": "out", "name": "Out", "ids": ["tray"], "kind": "slide", "axis": [0, -1, 0], "from": 0, "to": 100}},
        {"op": "set", "id": "tray", "patch": {"weight": 1}},
    ]));
    let r = tip(&doc, &pieces, &TipRequest { ids: vec!["box".into()], ..TipRequest::default() }).unwrap();
    about(r.margin, 30.0, 1e-6);
    about(r.angle, (30.0f64 / 100.0).atan().to_degrees(), 1e-6);
    about(r.push, 2.0 * 9.81 * 30.0 / 200.0, 1e-6);
    // The tray pulled out by 90 moves the centre by 30: right over the edge.
    let out = |v: f64| tip(&doc, &pieces, &TipRequest { values: Values::from([("out".into(), v)]), ..TipRequest::default() }).unwrap();
    assert!(out(80.0).margin > 0.0 && out(80.0).toward[1] < -0.99);
    assert!(out(100.0).margin < 0.0 && out(100.0).push == 0.0);
}

#[test]
fn a_test_takes_a_drawer_no_further_than_it_opens() {
    let (mut doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "box", "weight": 2, "pos": [0, 0, 0], "shape": {"kind": "box", "size": [100, 60, 200]}}},
        cube("tray", [20.0, 20.0, 20.0], [0.0, 0.0, 200.0]),
        // Too thin for the tray to overlap it once it is past.
        cube("card", [40.0, 0.5, 40.0], [0.0, -50.25, 200.0]),
        {"op": "motion", "motion": {"id": "out", "name": "Out", "ids": ["tray"], "kind": "slide", "axis": [0, -1, 0], "from": 0, "to": 100}},
    ]));
    let ask = |doc: &Doc, v: f64| tip(doc, &pieces, &TipRequest { ids: vec!["box".into(), "tray".into()], values: Values::from([("out".into(), v)]), ..TipRequest::default() }).unwrap();
    let (at, past) = (ask(&doc, 40.0), ask(&doc, 100.0));
    assert!(at.stopped.is_empty(), "{:?}", at.stopped);
    let [stop] = &past.stopped[..] else { panic!("{:?}", past.stopped) };
    assert_eq!((stop.part.as_str(), stop.with.as_str()), ("tray", "card"));
    about(stop.value, 40.0, 0.005);
    about(past.margin, at.margin, 0.005);
    // What overlaps as modelled is taken for joined, and stops nothing.
    let sunk: Vec<Op> = serde_json::from_value(json!([{"op": "set", "id": "tray", "patch": {"pos": [0, 0, 199]}}])).unwrap();
    let mut kernel = Kernel::new(std::env::temp_dir());
    apply(&mut doc, &sunk, &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0))).unwrap();
    let pieces = kernel.pieces(&doc).unwrap();
    let past = tip(&doc, &pieces, &TipRequest { values: Values::from([("out".into(), 30.0)]), ..TipRequest::default() }).unwrap();
    assert!(past.stopped.is_empty());
}

/// Buss et al. 2026 (doi 10.3390/jmmp10010021): ISO 178 bars of PLA with two walls, printed three ways. The plastic's own strength is taken from their solid bars; the hollow ones are foretold. All 30 of them are in `STRENGTH.md`.
#[test]
fn hollow_bars_break_where_they_broke_in_the_lab() {
    let (doc, bar) = scene(json!([{"op": "add", "node": {"id": "bar", "material": "pla", "pos": [20, 0, 0], "shape": {"kind": "box", "size": [40, 10, 4]}}}]));
    let pla = *Material::find("pla").unwrap();
    let theirs = Material { strength: 25.6, spread: 0.0, layers: Some(Layers { strength: 18.0, spread: 0.0, ..pla.layers.unwrap() }), ..pla };
    let mut off = Vec::new();
    for (up, how, measured) in [
        (DVec3::Y, Break::Through, [(30, Infill::Even, 25.06), (100, Infill::Even, 43.46)]),
        (DVec3::Z, Break::Through, [(30, Infill::Triangles, 17.23), (100, Infill::Even, 37.15)]),
        (DVec3::X, Break::Layers, [(70, Infill::Even, 13.2), (100, Infill::Even, 22.57)]),
    ] {
        let pieces: Vec<Piece> = stacked(&bar, up).into_iter().map(|p| Piece { material: theirs, ..p }).collect();
        for (infill, pattern, strength) in measured {
            // Half of a bar on supports 64 mm apart: held in the middle, pushed up at its support.
            let r = load(&doc, &pieces, json!({"kg": 0.05, "at": [32, 0, 0], "toward": [0, 0, 1], "foot": 4, "hold": "left"}), Printing { walls: 2, infill, pattern, side: 0.87, top: 0.4, bottom: 0.4 });
            let got = 3.0 * 2.0 * r.breaks[0] * 9.81 * 64.0 / (2.0 * 10.0 * 16.0);
            assert_eq!(r.how, how);
            off.push(got / strength);
        }
    }
    let mean = off.iter().sum::<f64>() / off.len() as f64;
    assert!((0.85..1.1).contains(&mean) && off.iter().all(|o| (0.65..1.35).contains(o)), "{off:.2?}");
}

/// Noor 2026 (doi 10.3390/polym18192321): an L-bracket of PLA on one bolt, one wall and 15 % infill, broke at 280 N.
/// What bends it is checked against the same bracket worked out line of infill by line of infill, by another program: 3.54 mm at 98.1 N, 0.69 mm when solid.
#[test]
fn layered_parts_bend_as_another_program_says() {
    let thing = |boxes: &[([f64; 3], [f64; 3])]| {
        let parts = boxes.iter().enumerate().map(|(i, (lo, hi))| {
            let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
            json!({"op": "add", "node": {"id": format!("b{i}"), "material": "pla", "pos": [lo[0] + size[0] / 2.0, lo[1] + size[1] / 2.0, lo[2]], "shape": {"kind": "box", "size": size}}})
        });
        let one = json!({"op": "group", "id": "all", "ids": (0..boxes.len()).map(|i| format!("b{i}")).collect::<Vec<_>>()});
        scene(Value::Array(parts.chain((boxes.len() > 1).then_some(one)).collect()))
    };
    let bar = thing(&[([0.0; 3], [100.0, 10.0, 10.0])]);
    let crank = thing(&[([0.0; 3], [80.0, 10.0, 10.0]), ([70.0, 9.0, 0.0], [80.0, 50.0, 10.0])]);
    let bracket = thing(&[([0.0; 3], [8.0, 20.0, 60.0]), ([7.0, 0.0, 32.0], [64.0, 20.0, 40.0])]);
    let thick = thing(&[([0.0; 3], [100.0, 20.0, 20.0])]);
    // Held at the left end, 5 N spread over the top. mm and, within 2 mm of a point, MPa: from `gfem.cjs`.
    for ((doc, pieces), up, infill, at, sag, stress, near) in [
        (&bar, DVec3::X, 100, [50.0, 5.0, 10.0], 0.3656, 0.3212, 0.02),
        (&bar, DVec3::new(1.0, 2.0, 3.0), 100, [50.0, 5.0, 10.0], 0.3056, 0.3173, 0.02),
        (&crank, DVec3::new(1.0, 0.0, 1.0), 100, [40.0, 5.0, 10.0], 0.3891, 0.5372, 0.03),
        // A sharp inner corner comes out some percent too low.
        (&bracket, DVec3::X, 100, [8.0, 10.0, 40.0], 0.0655, 0.2508, 0.08),
        (&thick, DVec3::X, 25, [50.0, 10.0, 20.0], 0.0357, 0.0664, 0.02),
        (&thick, DVec3::Z, 25, [50.0, 10.0, 20.0], 0.0327, 0.0752, 0.02),
    ] {
        let printing = Printing { side: 2.0, top: 2.0, bottom: 2.0, ..Printing::new(4, infill, 0.4) };
        let req = serde_json::from_value(json!({"kg": 5.0 / 9.81, "hold": "left"})).unwrap();
        let (r, field) = yard_physics::load(doc, &stacked(pieces, up.normalize()), &req, &printing).unwrap();
        about(r.sag, sag, 0.01);
        let far = |p: &[f32; 3]| DVec3::from(p.map(f64::from)).distance(at.into());
        let (_, here) = field.mesh.positions.iter().zip(&field.stress).min_by(|a, b| far(a.0).total_cmp(&far(b.0))).unwrap();
        about((*here).into(), stress, near);
    }
}

#[test]
fn a_bar_swings_as_the_textbook_says() {
    let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "bar", "material": "steel", "pos": [150, 0, 0], "shape": {"kind": "box", "size": [300, 30, 6]}}}]));
    let (stiff, mass) = (205_000.0 * 30.0 * 6.0f64.powi(3) / 12.0, 300.0 * 30.0 * 6.0 * 7.85e-9);
    let free = shake(&doc, &pieces, json!({"hold": "left"}), strong());
    // Held at one end: 3.516, and 22.03 for the next. Across its width it is five times as stiff.
    let pace = |root: f64, stiff: f64| root / std::f64::consts::TAU * (stiff / (mass * 300.0f64.powi(3))).sqrt();
    for (swing, want) in free.swings.iter().zip([pace(3.516, stiff), pace(3.516, 25.0 * stiff), pace(22.03, stiff)]) {
        about(swing.hz, want, 0.01);
    }
    assert!(free.swings[0].way[2].abs() > 0.99 && free.swings[1].way[1].abs() > 0.99 && free.swings[0].share > 0.95);
    about(free.sway, 2.0 * 300.0f64.powi(3) / 3.0 / stiff, 0.02);
    assert!(free.toward[2] > 0.99 && free.at[0] == 300.0 && free.hz == free.swings[0].hz && free.still[0] < free.still[1]);
    about(free.own, mass * 1000.0, 0.01);
    // 2 kg whose centre is 40 mm beyond the end and 30 mm above it: the bar bends by the force and by its lever.
    let loaded = shake(&doc, &pieces, json!({"kg": 20, "at": [300, 0, 6], "foot": 4, "centre": [340, 0, 3], "hold": "left", "push": 5}), strong());
    let gives = (300.0f64.powi(3) / 3.0 + 300.0f64.powi(2) * 40.0 + 300.0 * 40.0f64.powi(2)) / stiff;
    about(loaded.hz, (1.0 / (0.02 * gives)).sqrt() / std::f64::consts::TAU, 0.015);
    about(loaded.sway, 5.0 * gives, 0.02);
    // Spread along it, a weight swings as if the bar were that much heavier.
    let books = shake(&doc, &pieces, json!({"kg": 3.0 * mass * 1000.0, "hold": "left"}), strong());
    about(books.hz, free.hz / 2.0, 0.01);
    about(books.own, free.own, 1e-6);
    let refused = |req: Value| yard_physics::shake(&doc, &pieces, &serde_json::from_value(req).unwrap(), &strong()).unwrap_err().0;
    assert!(refused(json!({"kg": 1, "centre": [0, 0, 9]})).contains("give both"));
    assert!(refused(json!({"kg": -1})).contains("0 or more"));
    assert!(refused(json!({"push": 0})).contains("above 0"));
    assert!(refused(json!({"kg": 1, "at": [300, 0, 200], "hold": "left"})).contains("near `at`"));
    assert!(refused(json!({"hold": "screws"})).contains("no screw holes"));
}

#[test]
fn printed_bars_swing_as_they_did_in_the_lab() {
    for (id, grams, hz) in [("pla", 7.589, [27.177, 183.364]), ("abs", 6.2837, [24.404, 173.139]), ("petg", 7.7153, [18.326, 121.075])] {
        let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "bar", "material": id, "weight": grams / 1000.0, "pos": [75, 0, 0], "shape": {"kind": "box", "size": [150, 15, 3]}}}]));
        let r = shake(&doc, &pieces, json!({"hold": "left", "kg": 0.0005, "at": [148, 0, 3], "foot": 4}), Printing::new(2, 100, 0.4));
        // Only up and down was measured. They swung slower, PETG by a quarter: one bar of each, and clamps give.
        let up: Vec<f64> = r.swings.iter().filter(|s| s.way[2].abs() > 0.5).map(|s| s.hz).collect();
        assert_eq!(up.len(), 2);
        for (got, lab) in up.iter().zip(hz) {
            assert!((1.0..1.35).contains(&(got / lab)), "{id}: {got} Hz, in the lab {lab}");
        }
    }
}

#[test]
fn a_bracket_on_a_bolt_bends_as_its_lines_do() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "l", "material": "pla", "shape": {"kind": "extrude", "sketch": {"loops": [{"type": "path", "pts": [{"x": 0, "y": 0}, {"x": 10, "y": 0}, {"x": 10, "y": 50, "r": 10}, {"x": 60, "y": 50}, {"x": 60, "y": 60}, {"x": 0, "y": 60}]}]}, "h": 40}}},
        {"op": "add", "node": {"id": "h1", "hole": true, "shape": {"kind": "cylinder", "d": 10, "h": 12}, "rot": [0, 90, 0], "pos": [-1, 20, 20]}},
        {"op": "add", "node": {"id": "h2", "hole": true, "shape": {"kind": "cylinder", "d": 10, "h": 12}, "rot": [-90, 0, 0], "pos": [40, 49, 20]}},
        {"op": "group", "ids": ["l", "h1", "h2"], "id": "b"},
        {"op": "set", "id": "b", "patch": {"rot": [90, 0, 0], "print": {"apart": [0, 0, 0]}}},
    ]));
    assert!((pieces[0].bed.unwrap().inverse() * DVec3::Z).distance(DVec3::NEG_Y) < 1e-9);
    let bolted = |hold: Value, infill| load(&doc, &pieces, json!({"kg": 0.1, "at": [40, -20, 60], "foot": 30, "hold": hold}), Printing { walls: 1, infill, pattern: Infill::Grid, side: 0.42, top: 0.6, bottom: 0.6 });
    let (sparse, solid) = (bolted(json!("screws"), 15), bolted(json!("screws"), 100));
    about(100.0 * sparse.sag, 3.54, 0.1);
    about(100.0 * solid.sag, 0.69, 0.1);
    assert!(sparse.breaks[1] * 9.81 < 280.0 && sparse.breaks[1] * 9.81 > 50.0, "{:?}", sparse.breaks);
    // One screw across the load, and all of the weight on it.
    let [screw] = &sparse.screws[..] else { panic!("{:?}", sparse.screws) };
    about(screw.side, 0.981, 0.01);
    assert!(screw.pull > 0.2);
    // The same hole given as a point, for a model that came as triangles.
    about(bolted(json!({"near": [[5, -20, 20]]}), 100).sag, solid.sag, 0.2);
}

#[test]
fn the_rating_follows_the_use() {
    let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "arm", "material": "petg", "pos": [30, 0, 0], "shape": {"kind": "box", "size": [60, 20, 8]}}}]));
    let ask = |more: Value| {
        let mut req = json!({"kg": 0.2, "at": [55, 0, 8], "foot": 8, "hold": "left"});
        req.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        load(&doc, &pieces, req, strong())
    };
    let always = ask(json!({}));
    let kg = always.rated.unwrap();
    assert!(kg < always.breaks[0] / 5.0);
    // Another use leaves another share of the strength.
    let petg = Material::find("petg").unwrap();
    let share = |lasts, warmth, stakes| petg.allowed(lasts, warmth, stakes).share();
    let now = share(Lasts::Always, 25.0, Stakes::Normal);
    about(kg, always.breaks[0] * now, 1e-9);
    for (other, times) in [
        (share(Lasts::Moments, 25.0, Stakes::Normal), 4.0),
        (share(Lasts::Always, 25.0, Stakes::High), 0.5),
        (share(Lasts::Always, 46.0, Stakes::Normal), 23.0 / 44.0),
        (share(Lasts::Always, 60.0, Stakes::Normal), 0.0),
        (share(Lasts::Moments, 80.0, Stakes::Normal), 0.0),
    ] {
        assert!((other / now - times).abs() < 1e-9, "{} not {times}", other / now);
    }
    // The trial of a day stands for years, and what is rated passes it.
    let proof = always.proof.unwrap();
    let day = petg.allowed(Lasts::Hours, 25.0, Stakes::Normal).time;
    assert!(proof.kg > 0.4 && 0.2 / always.parts[0].used * day > proof.kg);
    // What is not rated says why.
    for (more, word) in [(json!({"stakes": "people"}), "Not rated"), (json!({"warmth": 60}), "softens at 69")] {
        let r = ask(more);
        assert!(r.rated.is_none() && r.proof.is_none() && r.notes.iter().any(|n| n.contains(word)), "{:?}", r.notes);
    }
    // Too warm for PETG, but not for every plastic.
    assert!({
        let tries = ask(json!({"warmth": 70})).tries;
        tries.len() == 2 && tries.iter().all(|t| ["ASA", "PC"].contains(&t.what.as_str()) && t.rated > 0.0)
    });
    // Stacked along the arm, the load pulls the layers apart. What it offers instead does as promised.
    let req = json!({"kg": 0.5, "at": [55, 0, 8], "foot": 8, "hold": "left", "compare": true});
    let upright = load(&doc, &stacked(&pieces, DVec3::X), req.clone(), strong());
    assert_eq!(upright.how, Break::Layers);
    let better = upright.tries.iter().find(|t| t.what.starts_with("Layers")).unwrap();
    // Of the places tried.
    let least = |r: LoadResult| r.slipped.map_or(r.rated.unwrap(), |s| s.rated);
    assert!(better.rated > 1.5 * least(upright.clone()));
    let mut doc = doc.clone();
    apply(&mut doc, &better.fix, &mut |_, _| unreachable!()).unwrap();
    let laid = Kernel::new(std::env::temp_dir()).pieces(&doc).unwrap();
    about(least(load(&doc, &laid, req, strong())), better.rated, 0.15);
}

/// A place only a little worse decides too, when the weight asked lies between.
#[test]
fn a_weight_that_may_slip_is_not_simply_enough() {
    let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "arm", "material": "petg", "pos": [40, 0, 0], "shape": {"kind": "box", "size": [80, 10, 8]}}}]));
    let ask = |kg: f64| load(&doc, &pieces, json!({"kg": kg, "at": [74, 0, 8], "foot": 8, "hold": "left"}), strong());
    let r = ask(0.05);
    let (put, slid) = (r.rated.unwrap(), r.slipped.unwrap().rated);
    assert!(slid < put && slid > 0.9 * put, "{slid} of {put}");
    let between = ask((put + slid) / 2.0);
    assert_eq!((between.verdict(), between.proof), (Verdict::IfItStays, None));
    let below = ask(0.98 * slid);
    assert!(below.verdict() == Verdict::Enough && below.proof.is_some());
    let above = ask(1.02 * put);
    assert_eq!((above.verdict(), above.proof), (Verdict::Short, None));
}

/// The long arm reaches further, but the short thin one on the other side is what breaks.
#[test]
fn the_weak_arm_is_found_beside_a_longer_one() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "post", "material": "petg", "pos": [0, 0, 0], "shape": {"kind": "box", "size": [20, 20, 60]}}},
        {"op": "add", "node": {"id": "long", "material": "petg", "pos": [-40, 0, 40], "shape": {"kind": "box", "size": [60, 20, 20]}}},
        {"op": "add", "node": {"id": "thin", "material": "petg", "pos": [27.5, 0, 57], "shape": {"kind": "box", "size": [35, 20, 3]}}},
    ]));
    let r = load(&doc, &pieces, json!({"kg": 1, "at": [0, 0, 60], "foot": 10}), strong());
    let slip = r.slipped.clone().unwrap();
    assert!(slip.at[0] > 40.0 && slip.rated < 0.2 * r.rated.unwrap(), "{slip:?}");
    assert_eq!(r.verdict(), Verdict::IfItStays);
}

/// Euler: a column held at its foot bows out at π²EI / (2L)². It does so long before the plastic gives way.
#[test]
fn a_slender_column_bows_out() {
    let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "post", "material": "acrylic", "pos": [0, 0, 0], "shape": {"kind": "box", "size": [6, 3, 120]}}}]));
    let r = load(&doc, &pieces, json!({"kg": 0.2, "hold": "bottom", "lasts": "moments"}), strong());
    let euler = std::f64::consts::PI.powi(2) * 3000.0 * (6.0 * 27.0 / 12.0) / 240.0f64.powi(2) / 9.81;
    about(r.bows.unwrap(), euler, 0.05);
    assert_eq!(r.how, Break::Bows);
    about(r.rated.unwrap(), euler / 3.0, 0.06);
    // A stout one breaks first, and what is only pulled never bows.
    let (doc, pieces) = scene(json!([{"op": "add", "node": {"id": "post", "material": "acrylic", "pos": [0, 0, 0], "shape": {"kind": "box", "size": [30, 30, 60]}}}]));
    assert_ne!(load(&doc, &pieces, json!({"kg": 1, "hold": "bottom"}), strong()).how, Break::Bows);
    let hung = load(&doc, &pieces, json!({"kg": 1, "hold": "top", "toward": [0, 0, -1]}), strong());
    assert!(hung.bows.is_none_or(|kg| kg > 20.0 * hung.breaks[1]), "{:?}", hung.bows);
}

/// Held by screws it leans on the wall, which only pushes: still everything grows with the weight.
#[test]
fn a_shelf_on_screws_swings_at_its_open_side() {
    // A plate on the wall behind it, with two screws, and a board in front.
    let hole = |id: &str, x: f64| json!({"op": "add", "node": {"id": id, "hole": true, "pos": [x, 10, 30], "rot": [90, 0, 0], "shape": {"kind": "cylinder", "d": 4.4, "h": 20}}});
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "plate", "material": "petg", "pos": [0, 3, 0], "shape": {"kind": "box", "size": [80, 6, 60]}}},
        {"op": "add", "node": {"id": "board", "material": "petg", "pos": [0, -50, 0], "shape": {"kind": "box", "size": [80, 101, 6]}}},
        hole("a", -28.0), hole("b", 28.0),
        {"op": "group", "id": "shelf", "ids": ["plate", "board", "a", "b"]},
    ]));
    let req = json!({"kg": 0.5, "at": [0, -80, 6], "foot": 30, "centre": [0, -80, 46], "hold": "screws"});
    let r = shake(&doc, &pieces, req.clone(), strong());
    assert!(r.hz > 5.0 && r.hz < 60.0 && r.swings.len() == 3, "{r:?}");
    assert!(r.swings.windows(2).all(|w| w[0].hz <= w[1].hz) && r.swings.iter().map(|s| s.share).sum::<f64>() <= 1.0 + 1e-6);
    // Twice as heavy it goes slower; lower down it is steadier.
    let with = |k: &str, v: Value| { let mut r = req.clone(); r[k] = v; shake(&doc, &pieces, r, strong()) };
    about(with("kg", json!(1.0)).hz, r.hz / 2f64.sqrt(), 0.08);
    assert!(with("centre", json!([0, -80, 6])).sway < r.sway);
}

#[test]
fn another_weight_needs_no_other_test() {
    let (doc, pieces) = scene(json!([
        {"op": "add", "node": {"id": "plate", "material": "petg", "pos": [0, 0, 0], "shape": {"kind": "box", "size": [30, 8, 80]}}},
        {"op": "add", "node": {"id": "arm", "material": "petg", "pos": [0, -22, 0], "shape": {"kind": "box", "size": [30, 40, 8]}}},
        {"op": "add", "node": {"id": "up", "hole": true, "pos": [0, 0, 65], "rot": [90, 0, 0], "shape": {"kind": "cylinder", "d": 5, "h": 40}}},
        {"op": "add", "node": {"id": "low", "hole": true, "pos": [0, 0, 35], "rot": [90, 0, 0], "shape": {"kind": "cylinder", "d": 5, "h": 40}}},
        {"op": "group", "ids": ["plate", "arm", "up", "low"], "id": "all"},
    ]));
    let ask = |kg: f64| load(&doc, &pieces, json!({"kg": kg, "at": [0, -20, 8], "foot": 10, "hold": "screws"}), strong());
    let one = ask(1.0);
    for kg in [0.98 * one.slipped.as_ref().unwrap().rated, 1.5 * one.rated.unwrap()] {
        let (own, scaled) = (ask(kg), one.with_weight(kg));
        assert_eq!((own.verdict(), own.proof.is_some()), (scaled.verdict(), scaled.proof.is_some()));
        for (a, b) in [(own.stress, scaled.stress), (own.sag, scaled.sag), (own.parts[0].used, scaled.parts[0].used), (own.screws[0].side, scaled.screws[0].side)] {
            about(a, b, 1e-6);
        }
    }
}

/// An arm held at one end is far too stout for its weight: a good part of it can go, and what the edits make is still enough, in one piece and printable.
#[test]
fn an_arm_gets_lighter_and_still_holds() {
    let ops: Vec<Op> = serde_json::from_value(json!([
        {"op": "add", "node": {"id": "arm", "material": "pla", "rot": [90, 0, 0], "print": {"apart": [0, 0, 0]}, "shape": {"kind": "box", "size": [120, 40, 10]}}},
        {"op": "add", "node": {"id": "plank", "material": "steel", "pos": [0, 200, 0], "print": "never", "shape": {"kind": "box", "size": [100, 4, 40]}}},
    ]))
    .unwrap();
    let (mut kernel, mut doc) = (Kernel::new(std::env::temp_dir()), Doc::new("t"));
    apply(&mut doc, &ops, &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0))).unwrap();
    let pieces = kernel.pieces(&doc).unwrap();
    let mut look = |req: Value, watch: &mut dyn FnMut(yard_physics::Tried) -> bool| yard_physics::lighten(&mut kernel, &doc, &pieces, &serde_json::from_value(req).unwrap(), &strong(), watch);
    let ask = |ids: &str, kg: f64| json!({"load": {"ids": [ids], "kg": kg, "at": [58, 0, 20], "foot": 8, "hold": "left"}});
    // What is not printed, or too weak already, or to be stopped, is said so.
    assert!(look(ask("plank", 0.1), &mut |_| true).unwrap_err().0.contains("not printed"));
    assert!(look(ask("arm", 90.0), &mut |_| true).unwrap_err().0.contains("make it stronger first"));
    assert_eq!(look(ask("arm", 0.6), &mut |_| false).unwrap_err().0, "stopped");

    let mut shapes = Vec::new();
    let found = look(ask("arm", 0.6), &mut |t| {
        shapes.push(t.grams);
        true
    })
    .unwrap();
    let [was, now] = found.grams;
    assert!(now < 0.9 * was && shapes.len() > 5 && shapes[0] == was, "{now} of {was}");
    assert_eq!(found.load.verdict(), Verdict::Enough);
    apply(&mut doc, &found.fix, &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0))).unwrap();
    let after = kernel.pieces(&doc).unwrap();
    let light = after.iter().find(|p| p.id != "plank").unwrap();
    assert_eq!(light.solid.decompose().len(), 1);
    let r = load(&doc, &after, json!({"ids": ["arm"], "kg": 0.6, "at": [58, 0, 20], "foot": 8, "hold": "left"}), strong());
    assert_eq!(r.verdict(), Verdict::Enough);
    about(r.least(), found.load.least(), 0.01);
    let report = kernel.check(&doc).unwrap();
    assert!(!report.issues.iter().any(|i| i.code == "thin_wall" || i.code == "loose_parts"), "{:?}", report.issues);
}

#[test]
fn what_can_not_be_judged_is_refused() {
    let (doc, pieces) = scene(json!([cube("a", [20.0, 20.0, 20.0], [0.0, 0.0, 0.0])]));
    let ask = |req: Value| yard_physics::load(&doc, &pieces, &serde_json::from_value(req).unwrap(), &strong()).map(|_| ()).unwrap_err().0;
    assert!(ask(json!({"hold": "screws"})).contains("no screw holes"));
    // So many skins that boxes can't get few enough: said, not tried for ever.
    let ops: Vec<Value> = (0..200).map(|i| cube(&format!("c{i}"), [7.0, 6.0 + 0.031 * i as f64, 8.0 + 0.047 * i as f64], [(i % 20) as f64 * 7.013, (i / 20) as f64 * 13.37, 0.217 * i as f64])).collect();
    let (doc, pieces) = scene(json!(ops));
    let e = yard_physics::load(&doc, &pieces, &serde_json::from_value(json!({"kg": 1})).unwrap(), &strong()).unwrap_err().0;
    assert!(e.contains("too much detail"), "{e}");
    assert!(ask(json!({"kg": 0})).contains("above 0"));
    assert!(ask(json!({"toward": [0, 0, 0]})).contains("direction"));
    assert!(ask(json!({"warmth": 900})).contains("warmest"));
    assert!(serde_json::from_value::<LoadRequest>(json!({"lasts": "forever"})).is_err());
}
