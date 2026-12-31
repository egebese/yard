//! Stand-in designs in the three places. Run with `cargo run -p yard-render --example place -- <output directory>`.

use std::{f32::consts::TAU, fs::File, io::BufWriter, path::PathBuf, time::Instant};

use glam::{Mat4, Vec2, Vec3};
use yard_model::MeshData;
use yard_render::{Camera, Item, Look, Overlay, Place, Renderer, Scene, Shading, Staged, Theme, Viewport};

fn quad(mesh: &mut MeshData, p: [Vec3; 4], n: [Vec3; 4]) {
    let i = mesh.positions.len() as u32;
    mesh.positions.extend(p.map(|v| v.to_array()));
    mesh.normals.extend(n.map(|v| v.to_array()));
    mesh.triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
    mesh.faces.extend([i / 4; 2]);
}

/// A box standing on z = 0 around the origin.
fn block(size: Vec3) -> MeshData {
    let mut m = MeshData::default();
    for i in 0..3 {
        let [n, u, v] = std::array::from_fn(|j| Vec3::AXES[(i + j) % 3]);
        for sign in [-1.0, 1.0] {
            let n = n * sign;
            quad(&mut m, [n - u - v * sign, n + u - v * sign, n + u + v * sign, n - u + v * sign].map(|p| (p + Vec3::Z) * size * 0.5), [n; 4]);
        }
    }
    m
}

fn cylinder(radius: f32, height: f32) -> MeshData {
    let mut m = MeshData::default();
    let z = Vec3::Z * height;
    for i in 0..64 {
        let [u, v] = [i, i + 1].map(|j| Vec2::from_angle(TAU * j as f32 / 64.0).extend(0.0));
        quad(&mut m, [u * radius, v * radius, v * radius + z, u * radius + z], [u, v, v, u]);
        quad(&mut m, [z, u * radius + z, v * radius + z, z], [Vec3::Z; 4]);
    }
    m
}

fn item(mesh: &str, at: Vec3, color: [f32; 3]) -> Item<'_> {
    Item { mesh, matrix: Mat4::from_translation(at), color, look: Look::Solid, selected: false, hovered: false, flash: 0.0 }
}

/// A picture: its name, the place, what stands there within which bounds, and how far the view is turned, tilted and moved away.
/// With a point, the view looks at it from that far instead: at the figure, which stands at the same place for every large design here.
type Shot<'a> = (&'a str, Place, &'a [Item<'a>], [Vec3; 2], f32, f32, f32, Option<Vec3>);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).map_or_else(|| PathBuf::from("."), PathBuf::from);
    std::fs::create_dir_all(&path)?;
    let mut renderer = pollster::block_on(Renderer::headless())?;
    renderer.upload("box", &block(Vec3::new(90.0, 60.0, 45.0)));
    renderer.upload("post", &cylinder(14.0, 70.0));
    renderer.upload("plate", &block(Vec3::new(40.0, 8.0, 90.0)));
    renderer.upload("arm", &block(Vec3::new(20.0, 40.0, 8.0)));
    renderer.upload("frame", &block(Vec3::new(1500.0, 700.0, 90.0)));
    renderer.upload("tower", &block(Vec3::new(300.0, 300.0, 900.0)));
    renderer.upload("drum", &cylinder(220.0, 500.0));
    renderer.upload("tiny", &block(Vec3::splat(20.0)));
    renderer.upload("tall", &block(Vec3::new(120.0, 120.0, 400.0)));
    renderer.upload("shelf", &block(Vec3::new(300.0, 150.0, 400.0)));
    let (grey, orange, blue) = ([0.79, 0.80, 0.82], [1.0, 0.42, 0.12], [0.24, 0.50, 0.86]);
    let small = [item("box", Vec3::ZERO, grey), item("post", Vec3::new(20.0, 0.0, 45.0), orange)];
    let hook = [item("plate", Vec3::new(0.0, -4.0, 0.0), grey), item("arm", Vec3::new(0.0, -28.0, 0.0), grey)];
    let large = [item("frame", Vec3::ZERO, grey), item("tower", Vec3::new(-400.0, 0.0, 90.0), blue), item("drum", Vec3::new(350.0, 0.0, 90.0), orange)];
    let tiny = [item("tiny", Vec3::ZERO, orange)];
    let tall = [item("tall", Vec3::ZERO, blue)];
    let shelf = [item("shelf", Vec3::new(0.0, -75.0, 0.0), grey)];
    let vp = Viewport { size: Vec2::new(1200.0, 800.0), dpr: 1.0 };
    let overlay = Overlay::default();
    let (small_at, hook_at, large_at) = ([Vec3::new(-45.0, -30.0, 0.0), Vec3::new(45.0, 30.0, 115.0)], [Vec3::new(-20.0, -48.0, 0.0), Vec3::new(20.0, 0.0, 90.0)], [Vec3::new(-750.0, -350.0, 0.0), Vec3::new(750.0, 350.0, 990.0)]);
    let figure = Vec3::new(750.0 + 620.0, -87.5, 900.0);
    let shots: [Shot; 14] = [
        ("desk", Place::Desk, &small, small_at, 0.0, 0.0, 1.0, None),
        ("desk-far", Place::Desk, &small, small_at, -70.0, 8.0, 4.0, None),
        ("desk-low", Place::Desk, &small, small_at, -20.0, -19.0, 1.6, None),
        ("desk-tiny", Place::Desk, &tiny, [Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)], 0.0, 0.0, 1.0, None),
        ("desk-tall", Place::Desk, &tall, [Vec3::new(-60.0, -60.0, 0.0), Vec3::new(60.0, 60.0, 400.0)], 0.0, 0.0, 1.0, None),
        ("wall", Place::Wall, &hook, hook_at, 0.0, 0.0, 1.0, None),
        ("wall-far", Place::Wall, &hook, hook_at, -40.0, 6.0, 6.0, None),
        ("wall-tall", Place::Wall, &shelf, [Vec3::new(-150.0, -150.0, 0.0), Vec3::new(150.0, 0.0, 400.0)], 0.0, 0.0, 1.0, None),
        ("warehouse", Place::Warehouse, &large, large_at, 0.0, 0.0, 1.0, None),
        ("warehouse-far", Place::Warehouse, &large, large_at, 14.0, 4.0, 2.4, None),
        ("warehouse-back", Place::Warehouse, &large, large_at, 160.0, 10.0, 1.6, None),
        ("figure", Place::Warehouse, &large, large_at, -14.0, -6.0, 2900.0, Some(figure)),
        ("figure-side", Place::Warehouse, &large, large_at, 50.0, -4.0, 2900.0, Some(figure)),
        ("figure-head", Place::Warehouse, &large, large_at, -30.0, -8.0, 900.0, Some(figure + Vec3::Z * 620.0)),
    ];
    for (name, place, items, anchor, turn, tilt, away, at) in shots {
        let staged = Staged { place, person: true, anchor };
        let mut camera: Camera = staged.camera(vp);
        camera.yaw += turn;
        camera.pitch += tilt;
        match at {
            Some(at) => (camera.target, camera.distance) = (at, away),
            None => camera.distance *= away,
        }
        staged.confine(&mut camera);
        let scene = Scene { camera: &camera, items, bed: Vec3::splat(256.0), show_grid: false, shading: Shading::Shaded, clip: None, overlay: &overlay, theme: Theme::default(), place: Some(staged) };
        let start = Instant::now();
        let pixels = renderer.image(&scene, vp)?;
        let first = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            renderer.image(&scene, vp)?;
        }
        println!("{name}: first {first:.0?}, then {:.1?} a frame with its readback", start.elapsed() / 20);
        let mut encoder = png::Encoder::new(BufWriter::new(File::create(path.join(format!("{name}.png")))?), vp.size.x as u32, vp.size.y as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
        // A large window on a display of twice the pixels.
        if name == "warehouse" || name == "desk" {
            let vp = Viewport { size: Vec2::new(1440.0, 900.0), dpr: 2.0 };
            renderer.image(&scene, vp)?;
            let start = Instant::now();
            for _ in 0..20 {
                renderer.image(&scene, vp)?;
            }
            println!("{name} at 2880 × 1800: {:.1?} a frame with its readback", start.elapsed() / 20);
        }
    }
    Ok(())
}
