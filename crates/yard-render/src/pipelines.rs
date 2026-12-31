use wgpu::*;

pub(super) const DEPTH: TextureFormat = TextureFormat::Depth24Plus;
pub(super) const SAMPLES: u32 = 4;
pub(super) const SHADOW: TextureFormat = TextureFormat::Rgba8Unorm;

pub(super) struct Pipelines {
    pub uniforms: BindGroupLayout,
    pub texture: BindGroupLayout,
    pub shadow: RenderPipeline,
    pub blur_x: RenderPipeline,
    pub blur_y: RenderPipeline,
    pub mask: RenderPipeline,
    pub background: RenderPipeline,
    pub bed: RenderPipeline,
    pub solid: RenderPipeline,
    pub cut_front: RenderPipeline,
    pub cut_inside: RenderPipeline,
    pub transparent: RenderPipeline,
    pub bead: RenderPipeline,
    pub edge: RenderPipeline,
    pub line: RenderPipeline,
    pub top_line: RenderPipeline,
    pub paint: RenderPipeline,
    pub outline: RenderPipeline,
}

#[derive(Clone,Copy,PartialEq)]
enum Depth { None, Write, Front, Inside, Test, Always }

impl Pipelines {
    pub fn new(device: &Device, output: TextureFormat) -> Self {
        let uniform = |binding, size| BindGroupLayoutEntry {
            binding, visibility: ShaderStages::VERTEX_FRAGMENT,
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: binding == 1,
                min_binding_size: BufferSize::new(size),
            },
            count: None,
        };
        let uniforms = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Scene and item"),
            entries: &[uniform(0, size_of::<super::Frame>() as u64), uniform(1, size_of::<super::Object>() as u64)],
        });
        let texture = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Sampled image"),
            entries: &[
                BindGroupLayoutEntry { binding: 0, visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture { sample_type: TextureSampleType::Float { filterable: true }, view_dimension: TextureViewDimension::D2, multisampled: false }, count: None },
                BindGroupLayoutEntry { binding: 1, visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering), count: None },
            ],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&uniforms)], ..Default::default()
        });
        let sampled = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&uniforms),Some(&texture)], ..Default::default()
        });
        let shader = device.create_shader_module(include_wgsl!("yard.wgsl"));
        let make = |vs: &str, fs: &str, input: Option<VertexBufferLayout>, topology, depth: Depth, blend, reads_texture, samples| {
            let buffers = [input];
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(fs), layout: Some(if reads_texture { &sampled } else { &layout }),
                vertex: VertexState {
                    module: &shader, entry_point: Some(vs), compilation_options: Default::default(),
                    buffers: if buffers[0].is_some() { &buffers } else { &[] },
                },
                primitive: PrimitiveState {
                    topology,
                    cull_mode: match depth {
                        Depth::Front => Some(Face::Back),
                        Depth::Inside => Some(Face::Front),
                        _ => None,
                    },
                    ..Default::default()
                },
                depth_stencil: (depth != Depth::None).then_some(DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(matches!(depth, Depth::Write | Depth::Inside | Depth::Front)),
                    depth_compare: Some(if depth == Depth::Always { CompareFunction::Always } else { CompareFunction::LessEqual }),
                    stencil: Default::default(),
                    // Adjacent solids often share a coplanar face. At a cut the real
                    // exterior must consistently win over the exposed inside.
                    bias: DepthBiasState { constant: if depth == Depth::Inside { 8 } else { 0 }, ..Default::default() },
                }),
                multisample: MultisampleState { count: samples, ..Default::default() },
                fragment: Some(FragmentState {
                    module: &shader, entry_point: Some(fs), compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState { format: if samples == 1 { SHADOW } else { output }, blend, write_mask: ColorWrites::ALL })],
                }),
                multiview_mask: None, cache: None,
            })
        };
        let input = |stride, step_mode, attributes: &'static [VertexAttribute]| Some(VertexBufferLayout {
            array_stride: stride as u64, step_mode, attributes,
        });
        const MESH: [VertexAttribute; 3] = vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4];
        const LINE: [VertexAttribute; 4] = vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32];
        const PAINT: [VertexAttribute; 2] = vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        const BEAD: [VertexAttribute; 3] = vertex_attr_array![0 => Float32x4, 1 => Float32x3, 2 => Unorm8x4];
        let mesh = input(size_of::<super::Vertex>(), VertexStepMode::Vertex, &MESH);
        let position = input(size_of::<super::Vertex>(), VertexStepMode::Vertex, &MESH[..1]);
        let edge = input(24, VertexStepMode::Instance, &LINE[..2]);
        let line = input(size_of::<super::Stroke>(), VertexStepMode::Instance, &LINE);
        let paint = input(size_of::<super::Paint>(), VertexStepMode::Vertex, &PAINT);
        let bead = input(size_of::<super::Bead>(), VertexStepMode::Instance, &BEAD);
        let max = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Max };
        let union = Some(BlendState { color: max, alpha: max });
        let alpha = Some(BlendState::ALPHA_BLENDING);
        use PrimitiveTopology::{TriangleList as List, TriangleStrip as Strip};
        use Depth::{Always, Test, Write};
        Self {
            shadow: make("shadow_vs", "shadow_fs", position.clone(), List, Depth::None, union, false, 1),
            blur_x: make("screen_vs", "blur_x_fs", None, List, Depth::None, None, true, 1),
            blur_y: make("screen_vs", "blur_y_fs", None, List, Depth::None, None, true, 1),
            mask: make("mask_vs", "mask_fs", position, List, Depth::None, union, false, SAMPLES),
            background: make("screen_vs", "background_fs", None, List, Always, None, false, SAMPLES),
            bed: make("bed_vs", "bed_fs", None, Strip, Test, alpha, true, SAMPLES),
            solid: make("mesh_vs", "mesh_fs", mesh.clone(), List, Write, None, false, SAMPLES),
            cut_front: make("mesh_vs", "mesh_fs", mesh.clone(), List, Depth::Front, None, false, SAMPLES),
            cut_inside: make("mesh_vs", "mesh_fs", mesh.clone(), List, Depth::Inside, None, false, SAMPLES),
            transparent: make("mesh_vs", "mesh_fs", mesh, List, Test, alpha, false, SAMPLES),
            bead: make("bead_vs", "bead_fs", bead, Strip, Write, None, false, SAMPLES),
            edge: make("edge_vs", "stroke_fs", edge, Strip, Test, alpha, false, SAMPLES),
            line: make("line_vs", "stroke_fs", line.clone(), Strip, Test, alpha, false, SAMPLES),
            top_line: make("line_vs", "stroke_fs", line, Strip, Always, alpha, false, SAMPLES),
            paint: make("paint_vs", "paint_fs", paint, List, Always, alpha, false, SAMPLES),
            outline: make("screen_vs", "outline_fs", None, List, Always, alpha, true, SAMPLES),
            uniforms, texture,
        }
    }
}
