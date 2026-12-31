//! Run with `cargo run -p yard-render --example shot -- <output directory>`.

use std::{f32::consts::{FRAC_PI_2, PI, TAU}, fs::File, io::BufWriter, path::PathBuf};
use glam::{Mat4, Quat, Vec2, Vec3};
use yard_model::MeshData;
use yard_render::{Camera, Gizmo, GizmoMode, Item, Look, Overlay, Renderer, Scene, Shading, Theme, Viewport};

fn triangle(mesh: &mut MeshData, p: [Vec3;3], n: [Vec3;3]) {
    let i = mesh.positions.len() as u32;
    mesh.positions.extend(p.map(|v| v.to_array()));
    mesh.normals.extend(n.map(|v| v.to_array()));
    mesh.triangles.push([i,i+1,i+2]);
    mesh.faces.push(i/3);
}

fn edge(mesh: &mut MeshData, a: Vec3, b: Vec3) {
    mesh.edges.push([a.into(), b.into()]);
    mesh.edge_ids.push(mesh.edge_ids.len() as u32);
}

fn block(size: Vec3) -> MeshData {
    let mut m = MeshData::default();
    for i in 0..3 {
        let [n,u,v] = std::array::from_fn(|j| Vec3::AXES[(i+j)%3]);
        for sign in [-1.0,1.0] {
            let normal = n * sign;
            let [a,b,c,d] = [normal-u-v*sign,normal+u-v*sign,normal+u+v*sign,normal-u+v*sign]
                .map(|p| (p+Vec3::Z)*size*0.5);
            triangle(&mut m,[a,b,c],[normal;3]);
            triangle(&mut m,[a,c,d],[normal;3]);
            edge(&mut m,a,b);
            edge(&mut m,c,d);
        }
    }
    m
}

fn radial(i: usize, segments: usize) -> Vec3 {
    let (s,c) = (TAU * i as f32 / segments as f32).sin_cos();
    Vec3::new(c,s,0.0)
}

fn cylinder(radius: f32, height: f32) -> MeshData {
    let mut m = MeshData::default();
    let z = Vec3::Z * height;
    for i in 0..64 {
        let [u,v] = [i,i+1].map(|j| radial(j,64));
        let [a,b] = [u,v].map(|n| n*radius);
        triangle(&mut m,[a,b,b+z],[u,v,v]);
        triangle(&mut m,[a,b+z,a+z],[u,v,u]);
        triangle(&mut m,[z,a+z,b+z],[Vec3::Z;3]);
        triangle(&mut m,[Vec3::ZERO,b,a],[-Vec3::Z;3]);
        edge(&mut m,a,b);
        edge(&mut m,a+z,b+z);
    }
    m
}

fn sphere(radius: f32) -> MeshData {
    let mut m = MeshData::default();
    for i in 0..48 {
        for j in 0..24 {
            let [a,b,c,d] = [(i,j),(i+1,j),(i+1,j+1),(i,j+1)].map(|(x,y)| {
                let (s,c) = (PI * y as f32/24.0 - FRAC_PI_2).sin_cos();
                radial(x,48)*c + Vec3::Z*s
            });
            for normals in [[a,b,c],[a,c,d]] {
                triangle(&mut m,normals.map(|n| (n+Vec3::Z)*radius),normals);
            }
        }
    }
    m.colors = m.normals.iter().map(|n| [42,(168.0 + n[2]*46.0) as u8,174,255]).collect();
    m
}

fn item(mesh: &str, x: f32, y: f32, z: f32, color: [f32;3]) -> Item<'_> {
    Item { mesh, matrix: Mat4::from_translation(Vec3::new(x,y,z)), color, look: Look::Solid, selected:false, hovered:false, flash:0.0 }
}

fn main() -> Result<(),Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).map_or_else(|| PathBuf::from("."),PathBuf::from);
    std::fs::create_dir_all(&path)?;
    let mut renderer = pollster::block_on(Renderer::headless())?;
    renderer.upload("block", &block(Vec3::new(54.,42.,31.)));
    renderer.upload("plinth", &block(Vec3::new(92.,56.,7.)));
    renderer.upload("post", &cylinder(15.,42.));
    renderer.upload("bore", &cylinder(8.,46.));
    renderer.upload("sphere", &sphere(21.));
    let vp = Viewport { size: Vec2::new(960.,660.), dpr:1.0 };
    let camera = Camera { distance:244.,yaw:29.,pitch:29.,..Default::default() };
    let grey = [0.77,0.81,0.87];
    let blue = [0.24,0.54,0.93];
    let main = [
        item("plinth",-22.,0.,0.,grey),
        item("block",-37.,0.,7.,blue),
        item("post",5.,0.,7.,[1.0,0.65,0.17]),
        item("sphere",53.,7.,0.,[0.17,0.76,0.65]),
        Item { look:Look::Hole, ..item("bore",-44.,-2.,10.,grey) },
        Item { look:Look::Ghost, ..item("post",6.,-53.,0.,[0.64,0.72,1.0]) },
    ];
    for name in ["shaded","overhang","wireframe","clip","gizmo","smooth","below"] {
        let mut camera = camera.clone();
        let mut overlay = Overlay::default();
        let mut items: Vec<_> = main.iter().map(|i| Item { ..*i }).collect();
        let mut shading = Shading::Shaded;
        let mut clip = None;
        if name != "shaded" { items.truncate(4); }
        match name {
            "shaded" => { items[1].selected = true; items[3].hovered = true; }
            "overhang" => { shading = Shading::Overhang(35.0); camera.pitch = 10.; }
            "wireframe" => shading = Shading::Wireframe,
            "clip" => clip = Some((-Vec3::Y,0.)),
            "gizmo" => {
                items[1].selected = true;
                items[2].flash = 0.85;
                for (mode,origin) in [(GizmoMode::Move,Vec3::new(-37.,0.,38.)),(GizmoMode::Rotate,Vec3::new(53.,7.,21.))] {
                    Gizmo { mode,origin,rotation:Quat::IDENTITY,min:Vec3::splat(-21.),max:Vec3::splat(21.) }.draw(&camera,vp,None,false,&mut overlay);
                }
            }
            "smooth" => shading = Shading::Smooth,
            "below" => camera.pitch = -26.,
            _ => unreachable!(),
        }
        let scene = Scene { camera:&camera, items:&items, bed:Vec3::splat(192.), show_grid:true, shading, clip, overlay:&overlay, theme:Theme::default(), place:None };
        let pixels = renderer.image(&scene,vp)?;
        let file = File::create(path.join(format!("{name}.png")))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file),vp.size.x as u32,vp.size.y as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    Ok(())
}
