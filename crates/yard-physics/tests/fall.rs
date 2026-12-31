use glam::{DQuat, DVec3};
use serde_json::{Value, json};
use yard_kernel::{Kernel, Piece};
use yard_model::{Doc, Ended, FallRequest, Frames, Op, apply};
use yard_physics::fall;

fn scene(ops: Value) -> (Doc, Vec<Piece>) {
    let mut kernel = Kernel::new(std::env::temp_dir());
    let mut doc = Doc::new("fall");
    let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
    apply(&mut doc, &ops, &mut |d, id| kernel.bounds(d, id).map_err(|e| yard_model::Error::Invalid(e.0))).unwrap();
    let pieces = kernel.pieces(&doc).unwrap();
    (doc, pieces)
}

fn block(id: &str, size: [i32; 3], pos: [i32; 3]) -> Value {
    json!({"op":"add", "node":{"id":id, "shape":{"kind":"box", "size":size}, "pos":pos, "weight":1}})
}

fn request(value: Value) -> FallRequest {
    serde_json::from_value(value).unwrap()
}

fn at(frames: &Frames, frame: usize, index: usize, point: [f64; 3]) -> DVec3 {
    let [x, y, z, i, j, k, w] = frames.poses[frame * frames.bodies + index].map(f64::from);
    DVec3::new(x, y, z) + DQuat::from_xyzw(i, j, k, w) * DVec3::from(point)
}

fn near(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} is not {b} ± {tolerance}");
}

#[test]
fn drop_hits_at_free_fall_speed() {
    let (doc, pieces) = scene(json!([block("cube", [40; 3], [170, 20, 0])]));
    let (result, frames) = fall(&doc, &pieces, &request(json!({"lift":100, "seconds":1}))).unwrap();
    assert_eq!((frames.rate, frames.len()), (60.0, 61));
    near(at(&frames, 0, 0, [170., 20., 0.]).z, 100., 0.01);
    near(at(&frames, 6, 0, [170., 20., 0.]).z, 51., 1.);
    near(at(&frames, 60, 0, [170., 20., 0.]).z, 0., 0.2);
    let cube = &result.bodies[0];
    near(cube.hit, 1.4, 0.06);
    assert_eq!(cube.hit_with, None);
    near(cube.moved, 100., 0.3);
    near(cube.turned, 0., 0.5);
}

#[test]
fn a_small_fast_part_lands_on_a_thin_shelf() {
    let (doc, pieces) = scene(json!([block("shelf", [200, 200, 1], [0, 0, 100]), block("pin", [4; 3], [0, 0, 101])]));
    let req = request(json!({"ids":["pin"], "lift":1000}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    let pin = &result.bodies[0];
    near(pin.hit, 4.43, 0.08);
    assert_eq!(pin.hit_with.as_deref(), Some("shelf"));
    near(at(&frames, frames.len() - 1, 0, [0., 0., 103.]).z, 103., 0.3);
}

#[test]
fn column_tips_past_the_edge_of_its_base() {
    let (doc, pieces) = scene(json!([
        block("column", [20, 20, 200], [0, 0, 15]),
        block("base", [600, 600, 15], [0; 3]),
        block("roof", [600, 600, 15], [0, 0, 250]),
        {"op":"group", "ids":["base", "roof"], "id":"stand"}
    ]));
    // At atan(10/100) the centre of gravity is directly over the edge.
    for (angle, expected, height) in [(4, 4., 115.), (8, 82., 25.)] {
        let (result, frames) = fall(&doc, &pieces, &request(json!({"ids":["column"], "lean":[0, angle]}))).unwrap();
        near(at(&frames, 0, 0, [10., 0., 15.]).z, 15., 0.1);
        near(at(&frames, frames.len() - 1, 0, [0., 0., 115.]).z, height, 0.5);
        near(result.bodies[0].turned, expected, 1.);
        if angle == 8 {
            assert_eq!(result.bodies[0].ended, Ended::Toppled);
            assert_eq!(result.bodies[0].hit_with.as_deref(), Some("stand"));
        }
    }
}

#[test]
fn push_must_overcome_friction() {
    let (doc, pieces) = scene(json!([block("sled", [100, 100, 10], [0; 3])]));
    for (force, travel) in [(3, 0.), (6, 43.)] {
        // At 6 N the 1 kg sled accelerates at 1.59 m/s² for 0.2 s, then coasts a further 11 mm.
        let req = request(json!({"push":{"toward":[1, 0, 0], "newtons":force, "seconds":0.2, "at":[0, 0, 5]}}));
        let (result, frames) = fall(&doc, &pieces, &req).unwrap();
        near(at(&frames, frames.len() - 1, 0, [0., 0., 5.]).x, travel, 1.);
        assert_eq!(result.bodies[0].ended, if force == 3 { Ended::Stayed } else { Ended::Moved });
    }
}

#[test]
fn picked_drawer_stops_at_the_end_of_its_rail() {
    let (doc, pieces) = scene(json!([
        block("drawer", [100, 100, 40], [0, 0, 60]),
        block("cabinet", [150, 150, 40], [0; 3]),
        {"op":"motion", "motion":{"id":"rail", "name":"Drawer", "ids":["drawer"], "kind":"slide", "axis":[0, -1, 0], "from":0, "to":80}}
    ]));
    let req = request(json!({"ids":["drawer"], "values":{"rail":25}, "push":{"newtons":4, "toward":[0, -1, 0]}}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    near(at(&frames, 0, 0, [0., 0., 60.]).y, -25., 0.01);
    let end = at(&frames, frames.len() - 1, 0, [0., 0., 60.]);
    near(end.y, -80., 0.5);
    near(end.z, 60., 0.3);
    near(result.bodies[0].moved, 55., 0.5);
}

#[test]
fn lid_falls_shut_against_its_hinge_limit() {
    for limit in [110, 720] {
        let (doc, pieces) = scene(json!([
            block("lid", [200, 100, 6], [100, 10, 100]),
            {"op":"motion", "motion":{"id":"hinge", "name":"Open", "ids":["lid"], "kind":"turn", "axis":[0, -1, 0], "at":[0, 0, 100], "from":0, "to":limit}}
        ]));
        let (result, frames) = fall(&doc, &pieces, &request(json!({"values":{"hinge":60}}))).unwrap();
        near(at(&frames, 0, 0, [200., 0., 100.]).z, 273.2, 0.1);
        near(at(&frames, frames.len() - 1, 0, [200., 0., 100.]).z, 100., 0.7);
        near(result.bodies[0].turned, 60., 0.3);
    }
}

#[test]
fn joined_pieces_share_a_pose_but_report_their_own_travel() {
    let (doc, pieces) = scene(json!([block("base", [200, 200, 50], [0; 3]), block("mast", [10, 10, 300], [0, 0, 50])]));
    let req = request(json!({"lean":[0, 10]}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    let base = result.bodies.iter().find(|b| b.id == "base").unwrap();
    let mast = result.bodies.iter().find(|b| b.id == "mast").unwrap();
    near(base.turned, 10., 0.5);
    assert!(mast.moved > base.moved + 15.);
    for [a, b] in frames.poses.as_chunks::<2>().0 {
        assert_eq!(a, b);
    }
}

#[test]
fn short_recordings_show_a_drop_still_in_progress() {
    let (doc, pieces) = scene(json!([block("cube", [30; 3], [0; 3])]));
    let req = request(json!({"seconds":0.1, "lift":1000}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    assert_eq!(result.seconds, 0.2);
    assert_eq!(frames.len(), 13);
    assert_eq!(result.bodies[0].ended, Ended::Moving);
    near(result.bodies[0].moved, 196.2, 1.);
    assert!(fall(&doc, &pieces, &FallRequest { lift: f64::NAN, ..req }).is_err());
}

#[test]
fn ten_stacks_of_three_stay_put() {
    let ops = (0..30).map(|i| block(&format!("block{i}"), [40; 3], [80 * (i / 3), 0, 40 * (i % 3)])).collect();
    let (doc, pieces) = scene(Value::Array(ops));
    let (result, frames) = fall(&doc, &pieces, &request(json!({"joined":false}))).unwrap();
    assert_eq!(frames.bodies, 30);
    for (i, part) in result.bodies.iter().enumerate() {
        assert_eq!(frames.poses[i], [0., 0., 0., 0., 0., 0., 1.]);
        assert_eq!(part.ended, Ended::Stayed, "{part:?}");
        near(part.moved, 0., 0.5);
    }
}

#[test]
fn loose_parts_already_interlocked_do_not_push_apart() {
    let (doc, pieces) = scene(json!([block("left", [40; 3], [0; 3]), block("right", [40; 3], [30, 0, 0])]));
    let (result, _) = fall(&doc, &pieces, &request(json!({"joined":false}))).unwrap();
    for part in result.bodies {
        near(part.moved, 0., 0.5);
    }
}

#[test]
fn a_detailed_ring_drops_around_a_post() {
    let (doc, pieces) = scene(json!([
        block("post", [30, 30, 300], [0; 3]),
        {"op":"add", "node":{"id":"ring", "shape":{"kind":"torus", "d":300, "t":20}}}
    ]));
    let (result, _) = fall(&doc, &pieces, &request(json!({"ids":["ring"], "lift":50}))).unwrap();
    near(result.bodies[0].moved, 50., 1.);
    near(result.bodies[0].hit, 0.99, 0.08);
}

#[test]
fn thin_table_legs_land_on_the_floor() {
    let (doc, pieces) = scene(json!([
        block("top", [600, 400, 20], [0, 0, 450]),
        block("a", [12, 12, 450], [-270, -170, 0]),
        block("b", [12, 12, 450], [-270, 170, 0]),
        block("c", [12, 12, 450], [270, -170, 0]),
        block("d", [12, 12, 450], [270, 170, 0]),
        {"op":"group", "ids":["top", "a", "b", "c", "d"], "id":"table"}
    ]));
    let (result, frames) = fall(&doc, &pieces, &request(json!({"lift":40}))).unwrap();
    near(at(&frames, frames.len() - 1, 0, [0., 0., 450.]).z, 450., 0.5);
    near(result.bodies[0].turned, 0., 0.5);
}

#[test]
fn a_slide_follows_the_carrier_on_the_way_down() {
    let (doc, pieces) = scene(json!([
        block("rail", [40, 40, 40], [0, 0, 100]),
        block("drawer", [40, 40, 40], [60, 0, 100]),
        {"op":"motion", "motion":{"id":"mast", "name":"Raise", "ids":["rail"], "kind":"slide", "axis":[0, 0, 1], "from":-50, "to":30}},
        {"op":"motion", "motion":{"id":"slide", "name":"Open", "ids":["drawer"], "kind":"slide", "axis":[1, 0, 0], "from":0, "to":80, "on":"mast"}}
    ]));
    let req = request(json!({"values":{"mast":20, "slide":30}}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    for (i, part) in result.bodies.iter().enumerate() {
        let end = at(&frames, frames.len() - 1, i, [0., 0., 100.]);
        near(end.z, 50., 0.5);
        near(end.x, if part.id == "rail" { 0. } else { 30. }, 0.5);
        near(part.moved, 70., 0.5);
    }
}

fn tray(cube: Value) -> (Doc, Vec<Piece>) {
    scene(json!([
        block("base", [252, 230, 48], [0; 3]),
        {"op":"add", "node":{"id":"inside", "shape":{"kind":"box", "size":[248, 226, 50]}, "pos":[0, 0, 2], "hole":true}},
        {"op":"group", "ids":["base", "inside"], "id":"tray", "name":"Tray"},
        cube
    ]))
}

#[test]
fn loose_cube_lands_inside_a_thin_walled_tray() {
    let (doc, pieces) = tray(block("cube", [20; 3], [30, 0, 30]));
    let (result, frames) = fall(&doc, &pieces, &request(json!({"joined":false}))).unwrap();
    let i = result.bodies.iter().position(|p| p.id == "cube").unwrap();
    assert_eq!(result.bodies[i].hit_with.as_deref(), Some("tray"));
    near(at(&frames, frames.len() - 1, i, [30., 0., 30.]).z, 2., 0.6);
}

#[test]
fn a_sliding_part_stops_at_the_wall_of_its_tray() {
    let mut cube = block("cube", [20; 3], [30, 0, 2]);
    cube["node"]["weight"] = json!(0.02);
    let (doc, pieces) = tray(cube);
    let req = request(json!({"joined":false, "push":{"newtons":0.4, "toward":[1, 0, 0], "seconds":0.08, "at":[30, 0, 12]}}));
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    let cube = result.bodies.iter().position(|p| p.id == "cube").unwrap();
    let end = at(&frames, frames.len() - 1, cube, [30., 0., 12.]);
    let origin = at(&frames, frames.len() - 1, 1 - cube, [0.; 3]);
    near(end.z - origin.z, 12., 1.);
    near(end.x - origin.x, 114., 12.);
}

#[test]
fn a_held_arm_stays_up_where_a_loose_one_drops() {
    let arm = |held: bool| {
        scene(json!([
            block("base", [100, 100, 10], [0; 3]),
            block("mast", [10, 10, 100], [0, 0, 10]),
            block("arm", [80, 10, 10], [50, 0, 90]),
            {"op":"motion", "motion":{"id":"lift", "name":"Lift", "ids":["mast"], "kind":"slide", "axis":[0, 0, 1], "from":0, "to":50, "held":true}},
            {"op":"motion", "motion":{"id":"swing", "name":"Swing", "ids":["arm"], "kind":"turn", "axis":[0, 1, 0], "at":[0, 0, 95], "from":-45, "to":90, "on":"lift", "held":held}},
        ]))
    };
    // Raised and tilted up, it starts where it was put and stays there.
    let req = request(json!({"ids":["base", "mast", "arm"], "values":{"lift":20, "swing":-30}, "seconds":2}));
    let (doc, pieces) = arm(true);
    let (result, frames) = fall(&doc, &pieces, &req).unwrap();
    let tip = DVec3::new(0., 0., 115.) + DQuat::from_rotation_y((-30f64).to_radians()) * DVec3::new(80., 0., 0.);
    let index = result.bodies.iter().position(|b| b.id == "arm").unwrap();
    for frame in [0, frames.len() - 1] {
        near(at(&frames, frame, index, [80., 0., 95.]).distance(tip), 0., 0.5);
    }
    assert!(result.bodies.iter().all(|b| b.ended == Ended::Stayed), "{:?}", result.bodies);
    let (doc, pieces) = arm(false);
    let loose = fall(&doc, &pieces, &req).unwrap().0;
    assert!(loose.bodies[index].turned > 60.0, "{:?}", loose.bodies);
}
