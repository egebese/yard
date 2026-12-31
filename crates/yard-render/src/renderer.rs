use std::collections::HashMap;

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use glam::{Mat4, Vec3, Vec4};
use wgpu as gpu;
use yard_model::{Feature, MeshData, Toolpaths};

use crate::{Error, Item, Look, Scene, Shading, Viewport};

#[path = "pipelines.rs"]
mod pipelines;
use pipelines::{DEPTH, Pipelines, SAMPLES, SHADOW};
// A design standing in a place, with all of its own that takes.
#[path = "stage.rs"]
mod stage;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Frame {
    vp: Mat4,
    eye: Vec4,
    back: Vec4,
    screen: [f32; 4],
    bed: Vec4,
    clip: Vec4,
    colors: [Vec4; 8],
    ramp: [Vec4; 7],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Object {
    model: Mat4,
    normals: Mat4,
    color: Vec4,
    flags: [f32; 4],
    field: [f32; 4],
    // Dynamic uniform offsets must be multiples of 256 bytes.
    padding: [f32; 20],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Vertex { p: [f32; 3], n: [f32; 3], color: [u8; 4] }

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Stroke { a: Vec3, b: Vec3, color: [f32; 4], width: f32 }

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Paint { p: Vec3, color: [f32; 4] }

/// One line of plastic as the GPU gets it.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Bead { from: [f32; 2], to: [f32; 2], top: f32, height: f32, width: f32, color: [u8; 4] }

/// A sliced plate on the GPU: its lines top layer first, so a view from above rejects hidden layers early
/// and any number of layers from the bottom is one run at the buffer's end.
struct Plate {
    beads: gpu::Buffer,
    /// Lines in the layers up to and including each.
    ends: Vec<u32>,
}

/// The colours of a field, from nothing to the top of its scale (sRGB).
pub const RAMP: [[u8; 3]; 7] = [[44, 62, 140], [46, 116, 222], [30, 190, 214], [104, 214, 146], [246, 218, 82], [252, 140, 48], [236, 56, 62]];

/// The colour of `value` on `RAMP`.
pub fn ramp(value: f32) -> [u8; 4] {
    let at = value.clamp(0.0, 1.0) * 6.0;
    let i = (at as usize).min(5);
    let [r, g, b] = std::array::from_fn(|c| (RAMP[i][c] as f32 + (RAMP[i + 1][c] as f32 - RAMP[i][c] as f32) * (at - i as f32)).round() as u8);
    [r, g, b, 255]
}

/// The colour the layer preview draws a kind of line in (sRGB).
pub fn feature_color(feature: Feature) -> [u8; 3] {
    match feature {
        Feature::OuterWall => [255, 122, 46],
        Feature::InnerWall => [246, 196, 84],
        Feature::Overhang => [84, 124, 255],
        Feature::Infill => [198, 70, 62],
        Feature::Solid => [184, 110, 222],
        Feature::Top => [240, 92, 122],
        Feature::Bottom => [110, 200, 204],
        Feature::Bridge => [96, 164, 255],
        Feature::Support => [86, 200, 130],
        Feature::Skirt => [150, 156, 166],
        Feature::Other => [118, 118, 118],
    }
}

struct Mesh {
    vertices: Option<gpu::Buffer>,
    edges: Option<gpu::Buffer>,
    colors: bool,
    /// Of a field: what its values are multiplied by.
    field: Option<f32>,
    center: Vec3,
    /// Half the size of its bounds.
    half: Vec3,
}

struct Sampled {
    view: gpu::TextureView,
    group: gpu::BindGroup,
}

struct Targets {
    size: gpu::Extent3d,
    color: gpu::TextureView,
    depth: gpu::TextureView,
    mask: Option<Sampled>,
}

struct Uniforms {
    objects: gpu::Buffer,
    group: gpu::BindGroup,
}

#[cfg(target_arch = "wasm32")]
struct Canvas {
    element: web_sys::HtmlCanvasElement,
    surface: gpu::Surface<'static>,
    config: gpu::SurfaceConfiguration,
}

/// The GPU side: uploaded meshes and pipelines.
pub struct Renderer {
    device: gpu::Device,
    queue: gpu::Queue,
    format: gpu::TextureFormat,
    pipelines: Pipelines,
    meshes: HashMap<String, Mesh>,
    frame: gpu::Buffer,
    uniforms: Uniforms,
    objects: Vec<Object>,
    sampler: gpu::Sampler,
    shadow: Sampled,
    blur: Sampled,
    targets: Option<Targets>,
    strokes: Vec<Stroke>,
    paint: Vec<Paint>,
    stroke_buffer: Option<gpu::Buffer>,
    paint_buffer: Option<gpu::Buffer>,
    plate: Option<Plate>,
    layers: usize,
    stage: Option<stage::Stage>,
    #[cfg(target_arch = "wasm32")]
    canvas: Canvas,
}

fn error(e: impl std::fmt::Display) -> Error { Error(e.to_string()) }

fn texture(device: &gpu::Device, format: gpu::TextureFormat, size: gpu::Extent3d, sample_count: u32, extra: gpu::TextureUsages) -> gpu::Texture {
    device.create_texture(&gpu::TextureDescriptor {
        label: None, size, mip_level_count: 1, sample_count,
        dimension: gpu::TextureDimension::D2, format, texture_binding_view_dimension: None,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | extra, view_formats: &[],
    })
}

fn sampled(device: &gpu::Device, pipelines: &Pipelines, sampler: &gpu::Sampler, size: gpu::Extent3d, format: gpu::TextureFormat) -> Sampled {
    let view = texture(device, format, size, 1, gpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
    let group = device.create_bind_group(&gpu::BindGroupDescriptor {
        label: None, layout: &pipelines.texture,
        entries: &[
            gpu::BindGroupEntry { binding: 0, resource: gpu::BindingResource::TextureView(&view) },
            gpu::BindGroupEntry { binding: 1, resource: gpu::BindingResource::Sampler(sampler) },
        ],
    });
    Sampled { view, group }
}

fn uniform_buffer(device: &gpu::Device, size: usize) -> gpu::Buffer {
    device.create_buffer(&gpu::BufferDescriptor {
        label: None, size: size as u64, mapped_at_creation: false,
        usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
    })
}

fn uniforms(device: &gpu::Device, pipelines: &Pipelines, frame: &gpu::Buffer, count: usize) -> Uniforms {
    let objects = uniform_buffer(device, size_of::<Object>() * count);
    let group = device.create_bind_group(&gpu::BindGroupDescriptor {
        label: None, layout: &pipelines.uniforms,
        entries: &[
            gpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() },
            gpu::BindGroupEntry { binding: 1, resource: gpu::BindingResource::Buffer(gpu::BufferBinding {
                buffer: &objects, offset: 0, size: gpu::BufferSize::new(size_of::<Object>() as u64),
            }) },
        ],
    });
    Uniforms { objects, group }
}

fn pass<'a>(encoder: &'a mut gpu::CommandEncoder, target: &gpu::TextureView, resolve: Option<&gpu::TextureView>, depth: Option<&gpu::TextureView>) -> gpu::RenderPass<'a> {
    encoder.begin_render_pass(&gpu::RenderPassDescriptor {
        color_attachments: &[Some(gpu::RenderPassColorAttachment {
            view: target, depth_slice: None, resolve_target: resolve,
            ops: gpu::Operations {
                load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                store: if resolve.is_some() { gpu::StoreOp::Discard } else { gpu::StoreOp::Store },
            },
        })],
        depth_stencil_attachment: depth.map(|view| gpu::RenderPassDepthStencilAttachment {
            view, depth_ops: Some(gpu::Operations { load: gpu::LoadOp::Clear(1.0), store: gpu::StoreOp::Discard }), stencil_ops: None,
        }),
        ..Default::default()
    })
}

/// The multisampled colour and depth a frame of this size is drawn into.
fn targets<'a>(targets: &'a mut Option<Targets>, device: &gpu::Device, format: gpu::TextureFormat, size: gpu::Extent3d) -> &'a mut Targets {
    if targets.as_ref().is_none_or(|t| t.size != size) {
        let attachment = |format| texture(device,format,size,SAMPLES,gpu::TextureUsages::empty()).create_view(&Default::default());
        *targets = Some(Targets { size, color: attachment(format), depth: attachment(DEPTH), mask: None });
    }
    targets.as_mut().unwrap()
}

fn stream(device: &gpu::Device, queue: &gpu::Queue, buffer: &mut Option<gpu::Buffer>, bytes: &[u8]) {
    if bytes.is_empty() { return; }
    if buffer.as_ref().is_none_or(|b| b.size() < bytes.len() as u64) {
        *buffer = Some(device.create_buffer(&gpu::BufferDescriptor {
            label: None, size: bytes.len().next_power_of_two() as u64, mapped_at_creation: false,
            usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST,
        }));
    }
    queue.write_buffer(buffer.as_ref().unwrap(), 0, bytes);
}

struct Draw<'a> {
    mesh: &'a Mesh,
    item: &'a Item<'a>,
    offset: u32,
    depth: f32,
}

impl Draw<'_> {
    fn highlighted(&self) -> bool { self.item.selected || self.item.hovered || self.item.flash > 0.0 }

    fn faces(&self, pass: &mut gpu::RenderPass, group: &gpu::BindGroup) {
        if let Some(vertices) = &self.mesh.vertices {
            pass.set_bind_group(0, group, &[self.offset]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..(vertices.size() as u32 / size_of::<Vertex>() as u32), 0..1);
        }
    }

    fn edges(&self, pass: &mut gpu::RenderPass, group: &gpu::BindGroup) {
        if let Some(edges) = &self.mesh.edges {
            pass.set_bind_group(0, group, &[self.offset]);
            pass.set_vertex_buffer(0, edges.slice(..));
            pass.draw(0..4, 0..(edges.size() as u32 / 24));
        }
    }
}

impl Renderer {
    /// Draws on a canvas, with WebGPU or else WebGL2.
    #[cfg(target_arch = "wasm32")]
    pub async fn for_canvas(canvas: web_sys::HtmlCanvasElement) -> Result<Renderer, Error> {
        let instance = gpu::util::new_instance_with_webgpu_detection(gpu::InstanceDescriptor::new_without_display_handle()).await;
        let surface = instance.create_surface(gpu::SurfaceTarget::Canvas(canvas.clone())).map_err(error)?;
        let adapter = instance.request_adapter(&gpu::RequestAdapterOptions {
            compatible_surface: Some(&surface), ..Default::default()
        }).await.map_err(error)?;
        let mut config = surface.get_default_config(&adapter, 1, 1).ok_or_else(|| Error("Unsupported canvas surface".into()))?;
        config.format = surface.get_capabilities(&adapter).formats.into_iter().find(|f| matches!(f, gpu::TextureFormat::Bgra8Unorm | gpu::TextureFormat::Rgba8Unorm))
            .ok_or_else(|| Error("Canvas has no unorm surface format".into()))?;
        Self::new(adapter, config.format, Canvas { element: canvas, surface, config }).await
    }

    /// Draws into memory only.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn headless() -> Result<Renderer, Error> {
        let adapter = gpu::Instance::default().request_adapter(&Default::default()).await.map_err(error)?;
        Self::new(adapter, gpu::TextureFormat::Rgba8Unorm).await
    }

    async fn new(adapter: gpu::Adapter, format: gpu::TextureFormat, #[cfg(target_arch = "wasm32")] canvas: Canvas) -> Result<Self, Error> {
        let (device, queue) = adapter.request_device(&gpu::DeviceDescriptor {
            required_limits: gpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }).await.map_err(error)?;
        let pipelines = Pipelines::new(&device, format);
        let sampler = device.create_sampler(&gpu::SamplerDescriptor {
            mag_filter: gpu::FilterMode::Linear, min_filter: gpu::FilterMode::Linear, ..Default::default()
        });
        let size = gpu::Extent3d { width: 512, height: 512, depth_or_array_layers: 1 };
        let shadow = sampled(&device, &pipelines, &sampler, size, SHADOW);
        let blur = sampled(&device, &pipelines, &sampler, size, SHADOW);
        let frame = uniform_buffer(&device, size_of::<Frame>());
        let uniforms = uniforms(&device, &pipelines, &frame, 16);
        Ok(Self {
            device, queue, format, pipelines, meshes: HashMap::new(), frame, uniforms, sampler, shadow, blur,
            targets: None, objects: Vec::new(), strokes: Vec::new(), paint: Vec::new(), stroke_buffer: None, paint_buffer: None, plate: None, layers: 0, stage: None,
            #[cfg(target_arch = "wasm32")] canvas,
        })
    }

    /// Keeps `mesh` under `key`; does nothing when it is already there.
    pub fn upload(&mut self, key: &str, mesh: &MeshData) {
        if self.has(key) { return; }
        let colors = !mesh.colors.is_empty();
        // Written through the queue, not mapped at creation: WebKit's WebGPU leaves buffers filled that way empty.
        let buffer = |size: usize| self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some(key), size: size as u64, usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        // Non-indexed triangles make barycentric wireframe portable to WebGL2. They go in
        // batches so a second expanded mesh never lives in wasm memory.
        let vertices = (!mesh.triangles.is_empty()).then(|| {
            const BATCH: usize = 16384;
            let buffer = buffer(mesh.triangles.len() * 3 * size_of::<Vertex>());
            let mut batch = Vec::with_capacity(mesh.triangles.len().min(BATCH) * 3);
            for (n, chunk) in mesh.triangles.chunks(BATCH).enumerate() {
                batch.clear();
                for tri in chunk {
                    batch.extend(tri.map(|i| {
                        let i = i as usize;
                        Vertex { p: mesh.positions[i], n: mesh.normals[i], color: if colors { mesh.colors[i] } else { [255; 4] } }
                    }));
                }
                self.queue.write_buffer(&buffer, (n * BATCH * 3 * size_of::<Vertex>()) as u64, cast_slice(&batch));
            }
            buffer
        });
        let edges = (!mesh.edges.is_empty()).then(|| {
            let bytes = cast_slice(&mesh.edges);
            let buffer = buffer(bytes.len());
            self.queue.write_buffer(&buffer, 0, bytes);
            buffer
        });
        let (center, half) = mesh.bounds().map_or((Vec3::ZERO, Vec3::ZERO), |[a,b]| ((Vec3::from(a) + Vec3::from(b)) * 0.5, (Vec3::from(b) - Vec3::from(a)) * 0.5));
        self.meshes.insert(key.into(), Mesh { vertices, edges, colors, field: None, center, half });
    }

    /// Keeps `mesh` under `key`, to be drawn in the colours of `RAMP` by a value from 0 to 1 at each vertex, with lines of equal value.
    pub fn upload_field(&mut self, key: &str, mesh: &mut MeshData, values: &[f32]) {
        mesh.colors.clear();
        mesh.colors.extend(values.iter().map(|v| {
            let [hi, lo] = ((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes();
            [hi, lo, 0, 255]
        }));
        self.upload(key, mesh);
        self.tone_field(key, 1.0);
    }

    /// Multiplies the values of a field by `by` as it is drawn: 1 is the top of the scale.
    pub fn tone_field(&mut self, key: &str, by: f32) {
        if let Some(mesh) = self.meshes.get_mut(key) { mesh.field = Some(by); }
    }

    /// The most pixels a picture can be wide or high.
    pub fn largest(&self) -> u32 { self.device.limits().max_texture_dimension_2d }

    /// Whether `key` is resident on the GPU.
    pub fn has(&self, key: &str) -> bool { self.meshes.contains_key(key) }

    /// Frees every mesh `keep` refuses.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) { self.meshes.retain(|key,_| keep(key)); }

    /// Puts the lines of a sliced plate on the GPU in place of the plate before; `None` frees them.
    /// `show_layers` then says how much of it frames draw.
    pub fn set_toolpaths(&mut self, paths: Option<&Toolpaths>) {
        self.layers = 0;
        self.plate = None;
        let Some(paths) = paths else { return };
        // Lines past the last layer belong to none.
        let total = paths.layers.last().map_or(0, |l| (l.end as usize).min(paths.lines.len()));
        if total == 0 { return; }
        const BATCH: usize = 32768;
        let beads = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Toolpaths"), size: (total * size_of::<Bead>()) as u64,
            usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        // Written in batches from the top layer down, so the expanded lines never all sit in memory.
        let mut batch = Vec::with_capacity(total.min(BATCH));
        let mut written = 0;
        let mut flush = |batch: &mut Vec<Bead>| {
            self.queue.write_buffer(&beads, (written * size_of::<Bead>()) as u64, cast_slice(batch));
            written += batch.len();
            batch.clear();
        };
        let mut end = total;
        for (i, layer) in paths.layers.iter().enumerate().rev() {
            let start = if i == 0 { 0 } else { (paths.layers[i - 1].end as usize).min(end) };
            for line in paths.lines[start..end].iter().rev() {
                let [r, g, b] = feature_color(line.feature);
                batch.push(Bead { from: line.from, to: line.to, top: layer.z, height: layer.height, width: line.width, color: [r, g, b, 255] });
                if batch.len() == BATCH { flush(&mut batch); }
            }
            end = start;
        }
        if !batch.is_empty() { flush(&mut batch); }
        self.plate = Some(Plate { beads, ends: paths.layers.iter().map(|l| l.end.min(total as u32)).collect() });
    }

    /// How many layers of the plate frames draw, counted from the bed; 0 draws none. Nothing is uploaded again.
    pub fn show_layers(&mut self, layers: usize) { self.layers = layers; }

    fn size(&self, vp: Viewport) -> Result<gpu::Extent3d, Error> {
        let pixels = (vp.size * vp.dpr).round();
        let limit = self.device.limits().max_texture_dimension_2d;
        if pixels.max_element() > limit as f32 { return Err(Error(format!("Image exceeds the {limit} px device limit"))); }
        Ok(gpu::Extent3d { width: pixels.x as u32, height: pixels.y as u32, depth_or_array_layers: 1 })
    }

    /// Draws a frame on the canvas, resizing its backing store to `vp`. Items whose mesh is not uploaded are skipped.
    #[cfg(target_arch = "wasm32")]
    pub fn render(&mut self, scene: &Scene<'_>, vp: Viewport) -> Result<(), Error> {
        use gpu::CurrentSurfaceTexture::*;
        let size = self.size(vp)?;
        let canvas = &mut self.canvas;
        if size.width == 0 || size.height == 0 { return Ok(()); }
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            canvas.element.set_width(size.width);
            canvas.element.set_height(size.height);
            canvas.config.width = size.width;
            canvas.config.height = size.height;
            canvas.surface.configure(&self.device, &canvas.config);
        }
        let mut next = canvas.surface.get_current_texture();
        if matches!(next, Outdated) {
            canvas.surface.configure(&self.device, &canvas.config);
            next = canvas.surface.get_current_texture();
        }
        let frame = match next {
            Success(frame) | Suboptimal(frame) => frame,
            Timeout | Occluded => return Ok(()),
            other => return Err(Error(format!("Canvas unavailable: {other:?}"))),
        };
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw(scene, vp, size, &view, &mut encoder);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(())
    }

    /// Draws a frame and reads it back as tightly packed RGBA8 rows, top first.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn image(&mut self, scene: &Scene<'_>, vp: Viewport) -> Result<Vec<u8>, Error> {
        let size = self.size(vp)?;
        if size.width == 0 || size.height == 0 { return Ok(Vec::new()); }
        let row = size.width * 4;
        let stride = row.next_multiple_of(gpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let bytes = stride as u64 * size.height as u64;
        if bytes > self.device.limits().max_buffer_size { return Err(Error("Image exceeds readback buffer limit".into())); }
        let output = texture(&self.device, self.format, size, 1, gpu::TextureUsages::COPY_SRC);
        let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Readback"), size: bytes, usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw(scene, vp, size, &output.create_view(&Default::default()), &mut encoder);
        encoder.copy_texture_to_buffer(output.as_image_copy(), gpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: gpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
        }, size);
        self.queue.submit([encoder.finish()]);
        let (tx,rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(gpu::MapMode::Read, move |result| { let _ = tx.send(result); });
        self.device.poll(gpu::PollType::wait_indefinitely()).map_err(error)?;
        rx.recv().map_err(error)?.map_err(error)?;
        let mapped = buffer.slice(..).get_mapped_range().map_err(error)?;
        let mut image = Vec::with_capacity(row as usize * size.height as usize);
        for line in mapped.chunks_exact(stride as usize) { image.extend_from_slice(&line[..row as usize]); }
        Ok(image)
    }

    fn prepare_overlay(&mut self, scene: &Scene<'_>) -> usize {
        let lines = &mut self.strokes;
        lines.clear();
        if scene.show_grid {
            for x in [-0.5,0.5] {
                for y in [-0.5,0.5] {
                    let a = scene.bed * Vec3::new(x,y,0.0);
                    let color = Vec3::from(scene.theme.grid).extend(0.48).to_array();
                    lines.push(Stroke { a, b: a + Vec3::Z * scene.bed.z, color, width: 0.95 });
                }
            }
        }
        let overlay = scene.overlay;
        let mut add = |top| {
            lines.extend(overlay.lines.iter().filter(|l| l.on_top == top).map(|l| Stroke { a:l.a, b:l.b, color:l.color, width:l.width }));
            lines.len()
        };
        let depth_count = add(false);
        add(true);
        lines.extend(overlay.dots.iter().map(|&(p,r,color)| Stroke { a:p, b:p, color, width:2.0*r }));
        self.paint.clear();
        for &(points,color) in &overlay.triangles {
            self.paint.extend(points.map(|p| Paint { p,color }));
        }
        stream(&self.device,&self.queue,&mut self.stroke_buffer,cast_slice(lines));
        stream(&self.device,&self.queue,&mut self.paint_buffer,cast_slice(&self.paint));
        depth_count
    }

    fn draw(&mut self, scene: &Scene<'_>, vp: Viewport, size: gpu::Extent3d, output: &gpu::TextureView, encoder: &mut gpu::CommandEncoder) {
        if let Some(staged) = &scene.place {
            return self.draw_staged(scene, staged, vp, size, output, encoder);
        }
        let depth_count = self.prepare_overlay(scene);
        let p = &self.pipelines;
        let wire = scene.shading == Shading::Wireframe;
        let camera = scene.camera;
        let back = camera.frame()[2];
        let eye = camera.eye();
        let mut draws = Vec::with_capacity(scene.items.len());
        self.objects.clear();
        let mut highlighted = false;
        let mut glow = false;
        for item in scene.items {
            let Some(mesh) = self.meshes.get(item.mesh) else { continue; };
            let offset = (self.objects.len() * size_of::<Object>()) as u32;
            let use_color = mesh.colors && matches!(scene.shading, Shading::Shaded | Shading::Smooth);
            self.objects.push(Object {
                model: item.matrix, normals: item.matrix.inverse().transpose(),
                color: Vec3::from(item.color).extend(item.look as u8 as f32),
                flags: [item.selected as u8 as f32,item.hovered as u8 as f32,item.flash,if mesh.field.is_some() { 2.0 } else { use_color as u8 as f32 }],
                field: [mesh.field.unwrap_or(0.0),0.0,0.0,0.0],
                padding: [0.0;20],
            });
            let depth = (eye - item.matrix.transform_point3(mesh.center)).dot(back);
            let draw = Draw { mesh, item, offset, depth };
            highlighted |= draw.highlighted();
            glow |= item.flash > 0.0;
            draws.push(draw);
        }
        draws.sort_unstable_by(|a,b| {
            let solid = |d: &Draw| d.item.look == Look::Solid;
            solid(b).cmp(&solid(a)).then_with(|| if solid(a) { a.depth.total_cmp(&b.depth) } else { b.depth.total_cmp(&a.depth) })
        });
        let (opaque, translucent) = draws.split_at(draws.partition_point(|d| d.item.look == Look::Solid));
        let t = scene.theme;
        let overhang = match scene.shading { Shading::Overhang(deg) => -deg.to_radians().sin(), _ => -2.0 };
        let frame = Frame {
            vp: camera.view_proj(vp), eye: eye.extend(camera.ortho as u8 as f32), back: back.extend(glow as u8 as f32),
            screen: [size.width as f32, size.height as f32, vp.dpr, overhang], bed: scene.bed.extend(wire as u8 as f32),
            clip: scene.clip.map_or(Vec4::W, |(n,d)| n.extend(d)),
            colors: [t.background_top,t.background_bottom,t.plate,t.grid,t.edge,t.accent,t.agent,t.warning].map(|rgb| Vec3::from(rgb).extend(1.0)),
            ramp: RAMP.map(|rgb| (Vec3::from(rgb.map(f32::from)) / 255.0).extend(1.0)),
        };
        self.queue.write_buffer(&self.frame,0,bytes_of(&frame));
        let bytes = cast_slice(&self.objects);
        if self.uniforms.objects.size() < bytes.len() as u64 {
            self.uniforms = uniforms(&self.device,p,&self.frame,self.objects.len().next_power_of_two());
        }
        if !bytes.is_empty() { self.queue.write_buffer(&self.uniforms.objects,0,bytes); }
        let group = &self.uniforms.group;
        let targets = targets(&mut self.targets,&self.device,self.format,size);
        if highlighted {
            let mask = targets.mask.get_or_insert_with(|| sampled(&self.device,p,&self.sampler,size,self.format));
            let mut rp = pass(encoder,&targets.color,Some(&mask.view),None);
            rp.set_pipeline(&p.mask);
            for d in draws.iter().filter(|d| d.highlighted()) { d.faces(&mut rp,group); }
        }
        if scene.show_grid && eye.z >= 0.0 && !wire {
            {
                let mut rp = pass(encoder,&self.shadow.view,None,None);
                rp.set_pipeline(&p.shadow);
                for d in opaque { d.faces(&mut rp,group); }
            }
            if !opaque.is_empty() {
                for (pipeline,source,dest) in [(&p.blur_x,&self.shadow,&self.blur),(&p.blur_y,&self.blur,&self.shadow)] {
                    let mut rp = pass(encoder,&dest.view,None,None);
                    rp.set_pipeline(pipeline);
                    rp.set_bind_group(0,group,&[0]);
                    rp.set_bind_group(1,&source.group,&[]);
                    rp.draw(0..3,0..1);
                }
            }
        }
        let mut rp = pass(encoder,&targets.color,Some(output),Some(&targets.depth));
        rp.set_pipeline(&p.background);
        rp.set_bind_group(0,group,&[0]);
        rp.draw(0..3,0..1);
        let bed = |rp: &mut gpu::RenderPass| {
            rp.set_pipeline(&p.bed);
            rp.set_bind_group(0,group,&[0]);
            rp.set_bind_group(1,&self.shadow.group,&[]);
            rp.draw(0..4,0..1);
        };
        if scene.show_grid && eye.z >= 0.0 { bed(&mut rp); }
        let edges = !matches!(scene.shading,Shading::Smooth);
        for (layer, transparent) in [(opaque,wire),(translucent,true)] {
            if layer.is_empty() { continue; }
            if transparent {
                rp.set_pipeline(&p.transparent);
            } else if scene.clip.is_some() {
                rp.set_pipeline(&p.cut_front);
                for d in layer { d.faces(&mut rp,group); }
                rp.set_pipeline(&p.cut_inside);
            } else {
                rp.set_pipeline(&p.solid);
            }
            for d in layer { d.faces(&mut rp,group); }
            if edges {
                rp.set_pipeline(&p.edge);
                for d in layer { d.edges(&mut rp,group); }
            }
        }
        if let Some(plate) = &self.plate
            && let Some(&count) = plate.ends.get(self.layers.min(plate.ends.len()).wrapping_sub(1))
            && count > 0
        {
            let total = plate.beads.size() / size_of::<Bead>() as u64;
            rp.set_pipeline(&p.bead);
            rp.set_bind_group(0,group,&[0]);
            // The layers shown are the last `count` lines; starting the buffer there keeps instances from 0, which WebGL2 needs.
            rp.set_vertex_buffer(0,plate.beads.slice((total - count as u64) * size_of::<Bead>() as u64..));
            rp.draw(0..10,0..count);
        }
        if scene.show_grid && eye.z < 0.0 { bed(&mut rp); }
        let lines = |rp: &mut gpu::RenderPass, pipeline: &gpu::RenderPipeline, start: usize, end: usize| {
            if start == end { return; }
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0,group,&[0]);
            rp.set_vertex_buffer(0,self.stroke_buffer.as_ref().unwrap().slice((start * size_of::<Stroke>()) as u64..));
            rp.draw(0..4,0..(end-start) as u32);
        };
        lines(&mut rp,&p.line,0,depth_count);
        if highlighted {
            rp.set_pipeline(&p.outline);
            rp.set_bind_group(0,group,&[0]);
            rp.set_bind_group(1,&targets.mask.as_ref().unwrap().group,&[]);
            rp.draw(0..3,0..1);
        }
        if !self.paint.is_empty() {
            rp.set_pipeline(&p.paint);
            rp.set_bind_group(0,group,&[0]);
            rp.set_vertex_buffer(0,self.paint_buffer.as_ref().unwrap().slice(..));
            rp.draw(0..self.paint.len() as u32,0..1);
        }
        lines(&mut rp,&p.top_line,depth_count,self.strokes.len());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{Camera, Overlay, Theme};
    use glam::Vec2;
    use yard_model::{Layer, Toolpath, View};

    #[test]
    fn layers_draw_from_the_bed_up_without_another_upload() {
        // No GPU here: nothing to check.
        let Ok(mut renderer) = pollster::block_on(Renderer::headless()) else { return };
        let line = |from, to, feature| Toolpath { from, to, width: 6.0, feature };
        renderer.set_toolpaths(Some(&Toolpaths {
            layers: vec![Layer { z: 0.2, height: 0.2, end: 1 }, Layer { z: 0.4, height: 0.2, end: 2 }],
            lines: vec![line([-30.0, 0.0], [30.0, 0.0], Feature::Bottom), line([0.0, -30.0], [0.0, 30.0], Feature::Infill)],
        }));
        let mut camera = Camera { target: Vec3::ZERO, distance: 150.0, ortho: true, ..Default::default() };
        camera.look(View::Top);
        let vp = Viewport { size: Vec2::splat(240.0), dpr: 1.0 };
        let overlay = Overlay::default();
        let scene = Scene { camera: &camera, items: &[], bed: Vec3::splat(200.0), show_grid: false, shading: Shading::Shaded, clip: None, overlay: &overlay, theme: Theme::default(), place: None };
        let pixel = |renderer: &mut Renderer, layers, at: Vec3| {
            renderer.show_layers(layers);
            let image = renderer.image(&scene, vp).unwrap();
            let p = camera.project(at, vp).unwrap();
            let i = (p.y as usize * 240 + p.x as usize) * 4;
            [image[i], image[i + 1], image[i + 2]]
        };
        // Which of two colours a lit pixel is nearer to.
        let is = |rgb: [u8; 3], feature| {
            let near = |f| feature_color(f).iter().zip(rgb).map(|(a, b)| (*a as i32 - b as i32).pow(2)).sum::<i32>();
            near(feature) < near(if feature == Feature::Bottom { Feature::Infill } else { Feature::Bottom })
        };
        let (middle, arm) = (Vec3::ZERO, Vec3::X * 20.0);
        let empty = pixel(&mut renderer, 0, middle);
        assert_ne!(pixel(&mut renderer, 1, middle), empty);
        assert!(is(pixel(&mut renderer, 1, middle), Feature::Bottom));
        assert!(is(pixel(&mut renderer, 2, middle), Feature::Infill));
        assert!(is(pixel(&mut renderer, 2, arm), Feature::Bottom));
        // More layers than there are shows them all; none again shows none.
        assert!(is(pixel(&mut renderer, 9, middle), Feature::Infill));
        assert_eq!(pixel(&mut renderer, 0, middle), empty);
        renderer.set_toolpaths(None);
        assert_eq!(pixel(&mut renderer, 2, middle), empty);
    }

    /// What the legend says of a colour has to be so on the part.
    #[test]
    fn a_field_has_the_colours_of_its_legend() {
        let Ok(mut renderer) = pollster::block_on(Renderer::headless()) else { return };
        // A square lying face up, from nothing at its left to the most at its right.
        let mut mesh = MeshData {
            positions: vec![[-50.0, -50.0, 0.0], [50.0, -50.0, 0.0], [50.0, 50.0, 0.0], [-50.0, 50.0, 0.0]], normals: vec![[0.0, 0.0, 1.0]; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]], ..Default::default()
        };
        renderer.upload_field("field", &mut mesh, &[0.0, 1.0, 1.0, 0.0]);
        let mut camera = Camera { target: Vec3::ZERO, distance: 150.0, ortho: true, ..Default::default() };
        camera.look(View::Top);
        let vp = Viewport { size: Vec2::splat(400.0), dpr: 1.0 };
        let item = Item { mesh: "field", matrix: Mat4::from_translation(Vec3::Z * 20.0), color: [1.0; 3], look: Look::Solid, selected: false, hovered: false, flash: 0.0 };
        let scene = Scene { camera: &camera, items: &[item], bed: Vec3::splat(200.0), show_grid: false, shading: Shading::Shaded, clip: None, overlay: &Overlay::default(), theme: Theme::default(), place: None };
        for tone in [1.0, 0.5] {
            renderer.tone_field("field", tone);
            let image = renderer.image(&scene, vp).unwrap();
            // Between the lines, that are at every tenth.
            for tenth in [0.5, 2.5, 4.5, 6.5, 8.5].map(|t| t / 10.0).into_iter().filter(|v| *v < tone) {
                let at = camera.project(Vec3::new(100.0 * tenth / tone - 50.0, 7.0, 20.0), vp).unwrap();
                let i = (at.y as usize * 400 + at.x as usize) * 4;
                let off = |v: f32| ramp(v).iter().zip(&image[i..i + 3]).map(|(a, b)| (*a as i32 - *b as i32).pow(2)).sum::<i32>();
                let read = (0..=100).map(|v| v as f32 / 100.0).min_by_key(|v| off(*v)).unwrap();
                assert!((read - tenth).abs() < 0.05, "{tenth} of the scale reads as {read}");
            }
        }
    }
}
