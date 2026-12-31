//! The shapes on the shelf: what each adds, and a stand-in mesh to show under the pointer while it is dragged in.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use yard_model::{MeshData, Num, Shape};

use crate::icons;

/// Kind, name and icon, in shelf order.
pub const SHAPES: [(&str, &str, &str); 10] = [
    ("box", "Box", icons::SHAPE_BOX),
    ("cylinder", "Cylinder", icons::SHAPE_CYLINDER),
    ("cone", "Cone", icons::SHAPE_CONE),
    ("tube", "Tube", icons::SHAPE_TUBE),
    ("sphere", "Sphere", icons::SHAPE_SPHERE),
    ("torus", "Torus", icons::SHAPE_TORUS),
    ("prism", "Hex prism", icons::SHAPE_PRISM),
    ("wedge", "Wedge", icons::SHAPE_WEDGE),
    ("text", "Text", icons::TYPE),
    ("thread", "Thread", icons::SHAPE_THREAD),
];

fn n(v: f64) -> Num {
    Num::Val(v)
}

/// The shape a shelf entry adds.
pub fn default_shape(kind: &str) -> Shape {
    match kind {
        "cylinder" => Shape::Cylinder { d: n(20.0), h: n(20.0) },
        "cone" => Shape::Cone { d1: n(20.0), d2: n(0.0), h: n(20.0) },
        "tube" => Shape::Tube { od: n(20.0), id: n(14.0), h: n(20.0) },
        "sphere" => Shape::Sphere { d: n(20.0) },
        "torus" => Shape::Torus { d: n(24.0), t: n(6.0) },
        "prism" => Shape::Prism { sides: 6, flats: n(20.0), h: n(10.0) },
        "wedge" => Shape::Wedge { size: [n(20.0), n(20.0), n(20.0)] },
        "text" => Shape::Text { text: "Text".into(), size: n(10.0), h: n(2.0), font: String::new() },
        "thread" => Shape::Thread { d: n(8.0), pitch: n(1.25), h: n(16.0), clearance: n(0.0) },
        _ => Shape::Box { size: [n(20.0), n(20.0), n(20.0)], r: n(0.0) },
    }
}

#[derive(Default)]
struct Build(MeshData);

impl Build {
    fn quad(&mut self, p: [Vec3; 4], normals: [Vec3; 4]) {
        let at = self.0.positions.len() as u32;
        self.0.positions.extend(p.map(|v| v.to_array()));
        self.0.normals.extend(normals.map(|v| v.to_array()));
        self.0.triangles.extend([[at, at + 1, at + 2], [at, at + 2, at + 3]]);
        self.0.faces.extend([0, 0]);
    }

    fn flat(&mut self, p: [Vec3; 4]) {
        let normal = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        self.quad(p, [normal; 4]);
    }

    /// Turns a profile of (radius, height) points about Z.
    fn lathe(&mut self, profile: &[Vec2]) {
        const STEPS: usize = 40;
        let spin = |p: Vec2, i: usize| {
            let (s, c) = (TAU * i as f32 / STEPS as f32).sin_cos();
            Vec3::new(p.x * c, p.x * s, p.y)
        };
        for pair in profile.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let out = Vec2::new(b.y - a.y, a.x - b.x).normalize_or_zero();
            for i in 0..STEPS {
                let (n0, n1) = (spin(out, i), spin(out, i + 1));
                self.quad([spin(a, i), spin(a, i + 1), spin(b, i + 1), spin(b, i)], [n0, n1, n1, n0]);
            }
        }
    }

    /// Pushes a counter-clockwise polygon up from z = 0.
    fn extrude(&mut self, poly: &[Vec2], h: f32) {
        let centre = poly.iter().sum::<Vec2>() / poly.len() as f32;
        for (i, a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            self.flat([a.extend(0.0), b.extend(0.0), b.extend(h), a.extend(h)]);
            self.flat([centre.extend(h), a.extend(h), b.extend(h), centre.extend(h)]);
            self.flat([centre.extend(0.0), b.extend(0.0), a.extend(0.0), centre.extend(0.0)]);
        }
    }
}

fn rect(w: f32, d: f32) -> [Vec2; 4] {
    [Vec2::new(-w, -d), Vec2::new(w, -d), Vec2::new(w, d), Vec2::new(-w, d)].map(|p| p / 2.0)
}

/// The stand-in for a shelf entry, by its key `ghost:<kind>`, at the size `default_shape` makes.
pub fn mesh(key: &str) -> MeshData {
    let mut b = Build::default();
    let v = Vec2::new;
    match key.trim_start_matches("ghost:") {
        "cylinder" => b.lathe(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 20.0), v(0.0, 20.0)]),
        "thread" => b.lathe(&[v(0.0, 0.0), v(4.0, 0.0), v(4.0, 16.0), v(0.0, 16.0)]),
        "cone" => b.lathe(&[v(0.0, 0.0), v(10.0, 0.0), v(0.0, 20.0)]),
        "tube" => b.lathe(&[v(7.0, 0.0), v(10.0, 0.0), v(10.0, 20.0), v(7.0, 20.0), v(7.0, 0.0)]),
        "sphere" => b.lathe(&(0..=20).map(|i| (PI * i as f32 / 20.0).sin_cos()).map(|(s, c)| v(10.0 * s, 10.0 - 10.0 * c)).collect::<Vec<_>>()),
        "torus" => b.lathe(&(0..=24).map(|i| (TAU * i as f32 / 24.0).sin_cos()).map(|(s, c)| v(12.0 + 3.0 * c, 3.0 + 3.0 * s)).collect::<Vec<_>>()),
        "prism" => {
            let radius = 10.0 / (PI / 6.0).cos();
            b.extrude(&(0..6).map(|i| Vec2::from_angle(TAU * i as f32 / 6.0) * radius).collect::<Vec<_>>(), 10.0);
        }
        "wedge" => {
            let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
            b.flat([p(-10.0, -10.0, 0.0), p(-10.0, 10.0, 0.0), p(10.0, 10.0, 0.0), p(10.0, -10.0, 0.0)]);
            b.flat([p(-10.0, -10.0, 0.0), p(10.0, -10.0, 0.0), p(10.0, -10.0, 20.0), p(-10.0, -10.0, 20.0)]);
            b.flat([p(-10.0, -10.0, 20.0), p(10.0, -10.0, 20.0), p(10.0, 10.0, 0.0), p(-10.0, 10.0, 0.0)]);
            b.flat([p(-10.0, -10.0, 0.0), p(-10.0, -10.0, 20.0), p(-10.0, 10.0, 0.0), p(-10.0, -10.0, 0.0)]);
            b.flat([p(10.0, -10.0, 0.0), p(10.0, 10.0, 0.0), p(10.0, -10.0, 20.0), p(10.0, -10.0, 0.0)]);
        }
        "text" => b.extrude(&rect(34.0, 10.0), 2.0),
        _ => b.extrude(&rect(20.0, 20.0), 20.0),
    }
    b.0
}
