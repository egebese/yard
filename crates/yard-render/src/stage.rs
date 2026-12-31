//! Draws a design standing in a place: the set around it, the sun's shadow in two maps, and the darkening where it stands.
//! Nothing here exists until a place is first shown; the look is `stage.wgsl`.

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{Mat4, Vec3, Vec4};
use wgpu as gpu;

use super::{DEPTH, Renderer, SAMPLES, SHADOW, Sampled, pass, sampled, stream, texture, uniform_buffer};
use crate::{
    Look, Place, Scene, Staged, Viewport,
    sets::{self, Inst, V},
};

/// Side of one shadow map; the two lie beside each other in one texture.
const MAP: u32 = 2048;
const CONTACT: u32 = 256;
const SUN: gpu::TextureFormat = gpu::TextureFormat::Depth32Float;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Frame {
    vp: Mat4,
    light: [Mat4; 2],
    contact: Mat4,
    eye: Vec4,
    sun: Vec4,
    sun_color: Vec4,
    sky: Vec4,
    ground: Vec4,
    haze: Vec4,
    plane: Vec4,
    misc: Vec4,
    unproject: Mat4,
    nook: Vec4,
    bias: Vec4,
}

/// The picture's depth, drawn once before the picture itself so that every point can see what stands around it.
struct Seen {
    size: gpu::Extent3d,
    view: gpu::TextureView,
    group: gpu::BindGroup,
}

struct Shape {
    vertices: gpu::Buffer,
    count: u32,
}

struct Run {
    mesh: usize,
    first: u64,
    count: u32,
    casts: bool,
    decal: bool,
    person: bool,
}

/// A set on the GPU, around the design it was built for.
struct Built {
    place: Place,
    anchor: [Vec3; 2],
    shapes: Vec<Shape>,
    instances: gpu::Buffer,
    runs: Vec<Run>,
    bounds: [Vec3; 2],
}

pub(super) struct Stage {
    frame: gpu::Buffer,
    group: gpu::BindGroup,
    textures: gpu::BindGroup,
    sun: gpu::TextureView,
    contact: Sampled,
    smeared: Sampled,
    seeing: gpu::BindGroupLayout,
    seen: Option<Seen>,
    eye: gpu::RenderPipeline,
    near: gpu::RenderPipeline,
    far: gpu::RenderPipeline,
    touch: gpu::RenderPipeline,
    smear_x: gpu::RenderPipeline,
    smear_y: gpu::RenderPipeline,
    back: gpu::RenderPipeline,
    solid: gpu::RenderPipeline,
    decal: gpu::RenderPipeline,
    set: Option<Built>,
    person: Option<Shape>,
    design: Option<gpu::Buffer>,
    placed: Vec<Inst>,
}

fn shape(device: &gpu::Device, queue: &gpu::Queue, vertices: &[V]) -> Shape {
    let bytes = cast_slice(vertices);
    // Written through the queue, as the design's meshes are: WebKit leaves buffers mapped at creation empty.
    let buffer = device.create_buffer(&gpu::BufferDescriptor { label: None, size: bytes.len() as u64, usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    queue.write_buffer(&buffer, 0, bytes);
    Shape { vertices: buffer, count: vertices.len() as u32 }
}

impl Built {
    fn new(device: &gpu::Device, queue: &gpu::Queue, staged: &Staged) -> Built {
        // The figure is always built in; leaving it out is a matter of not drawing it.
        let set = sets::build(&Staged { person: true, ..*staged });
        let shapes = set.meshes.iter().map(|m| shape(device, queue, m)).collect();
        let mut all = Vec::new();
        let mut runs = Vec::new();
        for b in &set.batches {
            runs.push(Run { mesh: b.mesh, first: all.len() as u64, count: b.instances.len() as u32, casts: b.casts, decal: b.decal, person: b.person });
            all.extend_from_slice(&b.instances);
        }
        let mut instances = None;
        stream(device, queue, &mut instances, cast_slice(&all));
        Built { place: staged.place, anchor: staged.anchor, shapes, instances: instances.expect("a set is never empty"), runs, bounds: set.bounds }
    }
}

fn corners([lo, hi]: [Vec3; 2]) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |i| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }))
}

/// A view along `dir` from `eye`: x to the right, y up, z towards the eye.
fn looking(eye: Vec3, dir: Vec3) -> Mat4 {
    let right = dir.cross(if dir.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z }).normalize();
    let up = right.cross(dir);
    Mat4::from_rows(right.extend(-right.dot(eye)), up.extend(-up.dot(eye)), (-dir).extend(dir.dot(eye)), Vec4::W)
}

/// Such a view to clip space without perspective: a square of `half` around `middle`, depth 0 at `near` and 1 at `far` before the eye.
fn square(middle: glam::Vec2, half: f32, near: f32, far: f32) -> Mat4 {
    let deep = far - near;
    Mat4::from_rows(Vec4::new(1.0 / half, 0.0, 0.0, -middle.x / half), Vec4::new(0.0, 1.0 / half, 0.0, -middle.y / half), Vec4::new(0.0, 0.0, -1.0 / deep, -near / deep), Vec4::W)
}

/// The sun's view of these points, as a square that holds them `pad` times over, with the square's side and the depth it spans in millimetres.
/// What stands up to `depth` before or behind them is in it too: it may shade them, or be shaded.
fn sunward(dir: Vec3, points: impl Iterator<Item = Vec3>, pad: f32, depth: f32) -> (Mat4, f32, f32) {
    let view = looking(Vec3::ZERO, -dir);
    let (lo, hi) = points.map(|p| view.transform_point3(p)).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let middle = (lo + hi) / 2.0;
    let half = ((hi - lo).truncate().max_element() / 2.0 * pad).max(1.0);
    (square(middle.truncate(), half, -(hi.z + depth), -(lo.z - depth)) * view, 2.0 * half, hi.z - lo.z + 2.0 * depth)
}

impl Stage {
    fn new(device: &gpu::Device, queue: &gpu::Queue, pipelines: &super::Pipelines, sampler: &gpu::Sampler, output: gpu::TextureFormat) -> Stage {
        use gpu::*;
        let uniforms = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Place"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: BufferSize::new(size_of::<Frame>() as u64) },
                count: None,
            }],
        });
        let image = |binding, sample_type| BindGroupLayoutEntry { binding, visibility: ShaderStages::FRAGMENT, ty: BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false }, count: None };
        let sampling = |binding, kind| BindGroupLayoutEntry { binding, visibility: ShaderStages::FRAGMENT, ty: BindingType::Sampler(kind), count: None };
        let maps = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Place maps"),
            entries: &[
                image(0, TextureSampleType::Float { filterable: true }),
                sampling(1, SamplerBindingType::Filtering),
                image(2, TextureSampleType::Depth),
                sampling(3, SamplerBindingType::Comparison),
                image(4, TextureSampleType::Float { filterable: true }),
                sampling(5, SamplerBindingType::Filtering),
            ],
        });
        let seeing = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("Place depth"), entries: &[image(0, TextureSampleType::Depth)] });
        let alone = device.create_pipeline_layout(&PipelineLayoutDescriptor { bind_group_layouts: &[Some(&uniforms)], ..Default::default() });
        let smearing = device.create_pipeline_layout(&PipelineLayoutDescriptor { bind_group_layouts: &[Some(&uniforms), Some(&pipelines.texture)], ..Default::default() });
        let lit = device.create_pipeline_layout(&PipelineLayoutDescriptor { bind_group_layouts: &[Some(&uniforms), Some(&maps), Some(&seeing)], ..Default::default() });
        let shader = device.create_shader_module(include_wgsl!("stage.wgsl"));
        const CORNER: [VertexAttribute; 3] = vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4];
        const PLACING: [VertexAttribute; 5] = vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4];
        let meshes = [
            Some(VertexBufferLayout { array_stride: size_of::<V>() as u64, step_mode: VertexStepMode::Vertex, attributes: &CORNER }),
            Some(VertexBufferLayout { array_stride: size_of::<Inst>() as u64, step_mode: VertexStepMode::Instance, attributes: &PLACING }),
        ];
        // Depth: compare, whether to write, and a bias in the map's or the picture's favour.
        let depth = |format, compare, write, constant, slope_scale| {
            Some(DepthStencilState { format, depth_write_enabled: Some(write), depth_compare: Some(compare), stencil: Default::default(), bias: DepthBiasState { constant, slope_scale, clamp: 0.0 } })
        };
        let make = |layout: &PipelineLayout, vs: &str, fs: Option<&str>, mesh: bool, target: Option<ColorTargetState>, depth_stencil, samples| {
            let targets = [target];
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(fs.unwrap_or(vs)),
                layout: Some(layout),
                vertex: VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: if mesh { &meshes } else { &[] } },
                primitive: Default::default(),
                depth_stencil,
                multisample: MultisampleState { count: samples, ..Default::default() },
                fragment: fs.map(|fs| FragmentState { module: &shader, entry_point: Some(fs), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        let color = |format, blend| Some(ColorTargetState { format, blend, write_mask: ColorWrites::ALL });
        let most = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Max };
        let less = CompareFunction::LessEqual;
        let eye = make(&alone, "eye_vs", None, true, None, depth(SUN, less, true, 0, 0.0), 1);
        let near = make(&alone, "near_vs", None, true, None, depth(SUN, less, true, 2, 1.5), 1);
        let far = make(&alone, "far_vs", None, true, None, depth(SUN, less, true, 2, 1.5), 1);
        let touch = make(&alone, "contact_vs", Some("contact_fs"), true, color(SHADOW, Some(BlendState { color: most, alpha: most })), None, 1);
        let smear_x = make(&smearing, "screen_vs", Some("smear_x_fs"), false, color(SHADOW, None), None, 1);
        let smear_y = make(&smearing, "screen_vs", Some("smear_y_fs"), false, color(SHADOW, None), None, 1);
        let back = make(&alone, "screen_vs", Some("back_fs"), false, color(output, None), depth(DEPTH, CompareFunction::Always, false, 0, 0.0), SAMPLES);
        let solid = make(&lit, "mesh_vs", Some("mesh_fs"), true, color(output, None), depth(DEPTH, less, true, 0, 0.0), SAMPLES);
        // Lines and soft shadows lie on the floor itself: drawn after it and a little nearer.
        let decal = make(&lit, "mesh_vs", Some("mesh_fs"), true, color(output, Some(BlendState::ALPHA_BLENDING)), depth(DEPTH, less, false, -6, -2.0), SAMPLES);

        let frame = uniform_buffer(device, size_of::<Frame>());
        let group = device.create_bind_group(&BindGroupDescriptor { label: None, layout: &uniforms, entries: &[BindGroupEntry { binding: 0, resource: frame.as_entire_binding() }] });
        let sun = texture(device, SUN, Extent3d { width: 2 * MAP, height: MAP, depth_or_array_layers: 1 }, 1, TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
        let small = Extent3d { width: CONTACT, height: CONTACT, depth_or_array_layers: 1 };
        let contact = sampled(device, pipelines, sampler, small, SHADOW);
        let smeared = sampled(device, pipelines, sampler, small, SHADOW);
        let levels = sets::detail();
        let side = (levels[0].len() as f32 / 4.0).sqrt() as u32;
        let detail = device.create_texture(&TextureDescriptor {
            label: Some("Detail"),
            size: Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            texture_binding_view_dimension: None,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, pixels) in levels.iter().enumerate() {
            let side = side >> level;
            queue.write_texture(
                TexelCopyTextureInfo { texture: &detail, mip_level: level as u32, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                pixels,
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * side), rows_per_image: None },
                Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
        }
        let compare = device.create_sampler(&SamplerDescriptor { mag_filter: FilterMode::Linear, min_filter: FilterMode::Linear, compare: Some(less), ..Default::default() });
        let tile = device.create_sampler(&SamplerDescriptor {
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            // Floors are seen at a low angle.
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let textures = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &maps,
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&contact.view) },
                BindGroupEntry { binding: 1, resource: BindingResource::Sampler(sampler) },
                BindGroupEntry { binding: 2, resource: BindingResource::TextureView(&sun) },
                BindGroupEntry { binding: 3, resource: BindingResource::Sampler(&compare) },
                BindGroupEntry { binding: 4, resource: BindingResource::TextureView(&detail.create_view(&Default::default())) },
                BindGroupEntry { binding: 5, resource: BindingResource::Sampler(&tile) },
            ],
        });
        Stage { frame, group, textures, sun, contact, smeared, seeing, seen: None, eye, near, far, touch, smear_x, smear_y, back, solid, decal, set: None, person: None, design: None, placed: Vec::new() }
    }
}

impl Renderer {
    /// Draws the solid items of `scene` in the place they are staged in.
    pub(super) fn draw_staged(&mut self, scene: &Scene<'_>, staged: &Staged, vp: Viewport, size: gpu::Extent3d, output: &gpu::TextureView, encoder: &mut gpu::CommandEncoder) {
        let (device, queue) = (&self.device, &self.queue);
        let mut stage = self.stage.take().unwrap_or_else(|| Stage::new(device, queue, &self.pipelines, &self.sampler, self.format));
        if stage.set.as_ref().is_none_or(|s| s.place != staged.place || s.anchor != staged.anchor) {
            stage.set = Some(Built::new(device, queue, staged));
        }
        let set = stage.set.as_ref().expect("built above");
        let shown = |run: &&Run| !run.person || staged.person;
        if stage.person.is_none() && set.runs.iter().any(|r| r.mesh == sets::PERSON && shown(&r)) {
            stage.person = Some(shape(device, queue, &sets::person()));
        }

        // The design, in its own colours, and where it is now.
        stage.placed.clear();
        let mut design = Vec::with_capacity(scene.items.len());
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for item in scene.items.iter().filter(|i| i.look == Look::Solid) {
            let Some(mesh) = self.meshes.get(item.mesh) else { continue };
            let Some(vertices) = &mesh.vertices else { continue };
            stage.placed.push(Inst::new(item.matrix, sets::plastic(if mesh.colors { [1.0; 3] } else { item.color }), 0.0));
            design.push(vertices);
            for corner in corners([mesh.center - mesh.half, mesh.center + mesh.half]) {
                let p = item.matrix.transform_point3(corner);
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
        if design.is_empty() {
            [lo, hi] = staged.anchor;
        }
        stream(device, queue, &mut stage.design, cast_slice(&stage.placed));

        let l = staged.layout();
        let light = &l.light;
        let extent = (hi - lo).max_element().max(1.0);
        let whole = [set.bounds[0].min(lo), set.bounds[1].max(hi)];
        let depth = (whole[1] - whole[0]).length();
        let focus = corners([lo, hi]).chain(staged.person().into_iter().flat_map(corners));
        let (near, near_side, near_deep) = sunward(light.dir, focus, 1.15, depth);
        let (far, far_side, far_deep) = sunward(light.dir, corners(whole), 1.02, depth);
        // The contact map looks down on the plane the design stands on, or at the wall it hangs on.
        let (normal, offset) = l.plane;
        let reach = (extent * 0.6).clamp(30.0, 600.0);
        let fall = (extent * 0.05).clamp(3.0, 60.0);
        let down = looking(normal * (offset + reach), -normal);
        let (a, b) = corners([lo, hi]).map(|p| down.transform_point3(p)).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), p| (a.min(p), b.max(p)));
        let (middle, half) = ((a + b) / 2.0, (b - a).truncate().max_element() / 2.0 + (extent * 0.45).max(fall * 8.0));
        let contact = square(middle.truncate(), half, 0.0, reach) * down;

        let camera = scene.camera;
        let room = (l.room[1] - l.room[0]).length();
        let texel = [near_side, far_side].map(|side| side / MAP as f32);
        let view = camera.view_proj_within(vp, (camera.distance * 0.02).clamp(0.5, 150.0), room * 1.6);
        // A shadow is held back by a texel's worth of depth and follows surfaces up to four in one steep; both in the maps' own measure.
        let held = |texel: f32, deep: f32| (0.4 + 0.8 * texel) / deep;
        let steep = |side: f32, deep: f32| 4.0 * side / 2.0 / deep;
        if stage.seen.as_ref().is_none_or(|s| s.size != size) {
            let view = texture(device, SUN, size, 1, gpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
            let group = device.create_bind_group(&gpu::BindGroupDescriptor { label: None, layout: &stage.seeing, entries: &[gpu::BindGroupEntry { binding: 0, resource: gpu::BindingResource::TextureView(&view) }] });
            stage.seen = Some(Seen { size, view, group });
        }
        let seen = stage.seen.as_ref().expect("made above");
        let frame = Frame {
            vp: view,
            light: [near, far],
            contact,
            eye: camera.eye().extend(0.0),
            sun: light.dir.extend(light.soft[0] / near_side),
            sun_color: light.color.extend(light.soft[1] / far_side),
            sky: light.sky.extend(light.exposure),
            ground: light.ground.extend(light.density),
            haze: light.haze.extend(reach),
            plane: normal.extend(offset),
            misc: Vec4::new(fall, texel[0], texel[1], camera.distance * 1.15 + extent),
            unproject: view.inverse(),
            nook: Vec4::new(light.nook, crate::camera::pixel_angle(vp) / vp.dpr, 1.5, 0.0),
            bias: Vec4::new(held(texel[0], near_deep), steep(near_side, near_deep), held(texel[1], far_deep), steep(far_side, far_deep)),
        };
        queue.write_buffer(&stage.frame, 0, bytes_of(&frame));

        let draw = |rp: &mut gpu::RenderPass, vertices: &gpu::Buffer, count: u32, instances: &gpu::Buffer, first: u64, times: u32| {
            rp.set_vertex_buffer(0, vertices.slice(..));
            // Starting the buffer at the first placing keeps instances from 0, which WebGL2 needs.
            rp.set_vertex_buffer(1, instances.slice(first * size_of::<Inst>() as u64..));
            rp.draw(0..count, 0..times);
        };
        let runs = |rp: &mut gpu::RenderPass, wanted: &dyn Fn(&Run) -> bool| {
            for run in set.runs.iter().filter(shown).filter(|r| wanted(r)) {
                let Some(shape) = (if run.mesh == sets::PERSON { stage.person.as_ref() } else { set.shapes.get(run.mesh) }) else { continue };
                draw(rp, &shape.vertices, shape.count, &set.instances, run.first, run.count);
            }
        };
        let designs = |rp: &mut gpu::RenderPass| {
            let Some(placed) = &stage.design else { return };
            for (i, vertices) in design.iter().enumerate() {
                draw(rp, vertices, (vertices.size() / size_of::<V>() as u64) as u32, placed, i as u64, 1);
            }
        };
        {
            let mut rp = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[],
                depth_stencil_attachment: Some(gpu::RenderPassDepthStencilAttachment { view: &stage.sun, depth_ops: Some(gpu::Operations { load: gpu::LoadOp::Clear(1.0), store: gpu::StoreOp::Store }), stencil_ops: None }),
                ..Default::default()
            });
            rp.set_bind_group(0, &stage.group, &[]);
            for (i, pipeline) in [&stage.near, &stage.far].into_iter().enumerate() {
                rp.set_viewport((i as u32 * MAP) as f32, 0.0, MAP as f32, MAP as f32, 0.0, 1.0);
                rp.set_pipeline(pipeline);
                runs(&mut rp, &|r| r.casts);
                designs(&mut rp);
            }
        }
        {
            let mut rp = pass(encoder, &stage.contact.view, None, None);
            rp.set_pipeline(&stage.touch);
            rp.set_bind_group(0, &stage.group, &[]);
            designs(&mut rp);
        }
        for (pipeline, from, to) in [(&stage.smear_x, &stage.contact, &stage.smeared), (&stage.smear_y, &stage.smeared, &stage.contact)].into_iter().cycle().take(6) {
            let mut rp = pass(encoder, &to.view, None, None);
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, &stage.group, &[]);
            rp.set_bind_group(1, &from.group, &[]);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[],
                depth_stencil_attachment: Some(gpu::RenderPassDepthStencilAttachment { view: &seen.view, depth_ops: Some(gpu::Operations { load: gpu::LoadOp::Clear(1.0), store: gpu::StoreOp::Store }), stencil_ops: None }),
                ..Default::default()
            });
            rp.set_bind_group(0, &stage.group, &[]);
            rp.set_pipeline(&stage.eye);
            runs(&mut rp, &|r| !r.decal);
            designs(&mut rp);
        }
        let targets = super::targets(&mut self.targets, device, self.format, size);
        {
            let mut rp = pass(encoder, &targets.color, Some(output), Some(&targets.depth));
            rp.set_bind_group(2, &seen.group, &[]);
            rp.set_bind_group(0, &stage.group, &[]);
            rp.set_pipeline(&stage.back);
            rp.draw(0..3, 0..1);
            rp.set_bind_group(1, &stage.textures, &[]);
            rp.set_pipeline(&stage.solid);
            runs(&mut rp, &|r| !r.decal);
            designs(&mut rp);
            rp.set_pipeline(&stage.decal);
            runs(&mut rp, &|r| r.decal);
        }
        self.stage = Some(stage);
    }
}
