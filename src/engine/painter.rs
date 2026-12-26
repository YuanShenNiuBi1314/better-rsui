//! 2D painter on wgpu: instanced SDF rounded rectangles + textured glyph quads.
#![allow(unsafe_code)]

use crate::engine::cache::CacheCommand;
use crate::engine::media::RgbaImage;
use crate::engine::text::GlyphAtlas;

#[repr(C)]
#[derive(Clone, Copy)]
struct RectInstance {
    rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
    /// Affine linear part `[a, b, c, d]` applied to the element-local offset.
    xf0: [f32; 4],
    /// Affine translation compensation `[e, f]` so identity is `[0, 0]`.
    xf1: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    /// Auto high-contrast outline: rgb + alpha (`alpha <= 0` disables it).
    outline: [f32; 4],
    /// Affine linear part `[a, b, c, d]` applied to the glyph-local offset.
    xf0: [f32; 4],
    xf1: [f32; 2],
}

/// Padding (px) added around every glyph quad when the GPU outline is active.
const OUTLINE_PAD: f32 = 2.0;

const GLSL_RECTS: &str = r#"
struct Globals { screen: vec4<f32> };

@group(0) @binding(0) var<uniform> globals: Globals;

struct RectIn {
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) params: vec4<f32>,
    @location(3) xf0: vec4<f32>,
    @location(4) xf1: vec2<f32>,
};

struct RectOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) local: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) params: vec4<f32>,
};

@vertex
fn vs_rect(@builtin(vertex_index) vi: u32, inst: RectIn) -> RectOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[vi];
    let pad = 1.0;
    let span = inst.rect.zw + vec2<f32>(2.0 * pad);
    // Element-local offset from the rect's top-left (identity: c*span - pad).
    let base = c * span - vec2<f32>(pad);
    let linear = vec2<f32>(
        inst.xf0.x * base.x + inst.xf0.y * base.y,
        inst.xf0.z * base.x + inst.xf0.w * base.y,
    );
    let p = inst.rect.xy + linear + inst.xf1;
    var out: RectOut;
    out.pos = vec4<f32>(p.x / globals.screen.x * 2.0 - 1.0, 1.0 - p.y / globals.screen.y * 2.0, 0.0, 1.0);
    out.color = inst.color;
    out.local = c * span;
    out.size = inst.rect.zw + vec2<f32>(2.0 * pad);
    out.params = inst.params;
    return out;
}

fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_rect(in: RectOut) -> @location(0) vec4<f32> {
    let half = in.size * 0.5;
    let center = in.local - half;
    let radius = clamp(in.params.x, 0.0, min(half.x, half.y));
    let d = sd_round_box(center, half, radius);
    let aa = 1.0 - smoothstep(-0.5, 0.5, d);
    if (in.params.z > 0.5) {
        // Soft radial glow: alpha falls off smoothly to zero at the edge.
        let d = length(center) / max(half.x, 1.0);
        let falloff = 1.0 - smoothstep(0.0, 1.0, d);
        return vec4<f32>(in.color.rgb, in.color.a * falloff * falloff);
    }
    let border = in.params.y;
    var alpha = aa;
    if (border > 0.0) {
        let inner = sd_round_box(center, max(half - vec2<f32>(border), vec2<f32>(0.0)), max(radius - border, 0.0));
        let ring = 1.0 - smoothstep(-0.5, 0.5, inner);
        alpha = aa * (1.0 - ring);
    }
    return vec4<f32>(in.color.rgb, in.color.a * alpha);
}
"#;

const GLSL_TEXT: &str = r#"
struct Globals { screen: vec4<f32> };

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct TextIn {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) outline: vec4<f32>,
    @location(4) xf0: vec4<f32>,
    @location(5) xf1: vec2<f32>,
};

struct TextOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) outline: vec4<f32>,
};

@vertex
fn vs_text(@builtin(vertex_index) vi: u32, inst: TextIn) -> TextOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[vi];
    let base = c * inst.rect.zw;
    let linear = vec2<f32>(
        inst.xf0.x * base.x + inst.xf0.y * base.y,
        inst.xf0.z * base.x + inst.xf0.w * base.y,
    );
    let p = inst.rect.xy + linear + inst.xf1;
    var out: TextOut;
    out.pos = vec4<f32>(p.x / globals.screen.x * 2.0 - 1.0, 1.0 - p.y / globals.screen.y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(inst.uv.x + c.x * inst.uv.z, inst.uv.y + c.y * inst.uv.w);
    out.color = inst.color;
    out.outline = inst.outline;
    return out;
}

@fragment
fn fs_text(in: TextOut) -> @location(0) vec4<f32> {
    let coverage = textureSample(atlas, atlas_sampler, in.uv).r;
    var halo = 0.0;
    if (in.outline.a > 0.0) {
        // High-contrast outline computed on the GPU: sample the same glyph
        // shifted by two texels in 8 directions (one quad per glyph, no CPU
        // copies). The atlas keeps a clear margin around every cell.
        let d = 2.0 / vec2<f32>(textureDimensions(atlas));
        let dx = vec2<f32>(d.x, 0.0);
        let dy = vec2<f32>(0.0, d.y);
        let dg = vec2<f32>(d.x, d.y) * 0.72;
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv + dx).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv - dx).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv + dy).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv - dy).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv + dg).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv - dg).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv + vec2<f32>(dg.x, -dg.y)).r);
        halo = max(halo, textureSample(atlas, atlas_sampler, in.uv + vec2<f32>(-dg.x, dg.y)).r);
    }
    let c = in.color.a * coverage;
    let o = in.outline.a * halo;
    let out_a = c + o * (1.0 - c);
    if (out_a <= 0.0001) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let rgb = (in.color.rgb * c + in.outline.rgb * o * (1.0 - c)) / out_a;
    return vec4<f32>(rgb, out_a);
}
"#;

const GLSL_IMAGE: &str = r#"
struct Globals { screen: vec4<f32> };

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var img: texture_2d<f32>;
@group(0) @binding(2) var img_sampler: sampler;

struct ImgIn {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) xf0: vec4<f32>,
    @location(5) xf1: vec2<f32>,
};

struct ImgOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) local: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) tint: vec4<f32>,
};

@vertex
fn vs_img(@builtin(vertex_index) vi: u32, inst: ImgIn) -> ImgOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[vi];
    let base = c * inst.rect.zw;
    let linear = vec2<f32>(
        inst.xf0.x * base.x + inst.xf0.y * base.y,
        inst.xf0.z * base.x + inst.xf0.w * base.y,
    );
    let p = inst.rect.xy + linear + inst.xf1;
    var out: ImgOut;
    out.pos = vec4<f32>(p.x / globals.screen.x * 2.0 - 1.0, 1.0 - p.y / globals.screen.y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(inst.uv.x + c.x * inst.uv.z, inst.uv.y + c.y * inst.uv.w);
    out.local = base;
    out.size = inst.rect.zw;
    out.params = inst.params;
    out.tint = inst.tint;
    return out;
}

fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_img(in: ImgOut) -> @location(0) vec4<f32> {
    let half = in.size * 0.5;
    let center = in.local - half;
    let radius = clamp(in.params.x, 0.0, min(half.x, half.y));
    let d = sd_round_box(center, half, radius);
    let aa = 1.0 - smoothstep(-0.5, 0.5, d);
    let sample = textureSample(img, img_sampler, in.uv);
    let color = sample * in.tint;
    let alpha = sample.a * in.tint.a * aa;
    if (alpha <= 0.0001) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return vec4<f32>(color.rgb, alpha);
}
"#;

const RECT_ATTRS: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 16,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 64,
        shader_location: 4,
    },
];

const TEXT_ATTRS: [wgpu::VertexAttribute; 6] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 16,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 64,
        shader_location: 4,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 80,
        shader_location: 5,
    },
];

const IMG_ATTRS: [wgpu::VertexAttribute; 6] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 16,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 80,
        shader_location: 4,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 96,
        shader_location: 5,
    },
];

fn rect_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 72,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &RECT_ATTRS,
    }
}

fn text_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 88,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &TEXT_ATTRS,
    }
}

fn img_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 104,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &IMG_ATTRS,
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ImgInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    tint: [f32; 4],
    params: [f32; 4],
    /// Index into `Painter::img_textures`.
    tex: u32,
    _pad: [u32; 3],
    xf0: [f32; 4],
    xf1: [f32; 2],
}

struct ImgTexture {
    #[allow(dead_code)]
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
}

/// Draw list recorder; call `begin`, issue draws, then `finish` inside a frame.
pub struct Painter {
    rect_pipeline: wgpu::RenderPipeline,
    text_pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    rect_bind: wgpu::BindGroup,
    text_bind: wgpu::BindGroup,
    rects: Vec<RectInstance>,
    texts: Vec<TextInstance>,
    /// Recorded draw commands for the frame, mirrored from `rects`/`texts` so
    /// the page cache can snapshot and replay the list without re-walking the
    /// widget tree. Cleared by [`begin`](Self::begin).
    commands: Vec<CacheCommand>,
    /// For deferred card slots: maps the `rects` slot index to the index of the
    /// placeholder command in [`commands`](Self::commands).
    reserved: Vec<usize>,
    /// Persistent instance buffers, grown on demand (no per-frame allocation).
    rect_buffer: wgpu::Buffer,
    rect_capacity: u64,
    text_buffer: wgpu::Buffer,
    text_capacity: u64,
    /// Textured image pipeline: RGBA8 textures with per-quad UV + rounded mask.
    img_pipeline: wgpu::RenderPipeline,
    img_layout: wgpu::BindGroupLayout,
    img_sampler: wgpu::Sampler,
    img_textures: Vec<ImgTexture>,
    img_instances: Vec<ImgInstance>,
    img_buffer: wgpu::Buffer,
    img_capacity: u64,
    /// Reused double-buffered staging slots. wgpu 30 validation requires a
    /// buffer to be unmapped before it is referenced by a submitted command
    /// buffer, so each slot is mapped, written, unmapped and then copied into
    /// the persistent vertex buffers; the buffers themselves stay allocated
    /// forever (no per-frame staging allocation).
    upload: [Option<wgpu::Buffer>; 2],
    /// Bytes per ring slot (rect region followed by text region), padded to a
    /// copy-aligned multiple.
    upload_stride: u64,
    /// Whether each slot currently holds a write mapping.
    upload_mapped: [bool; 2],
    /// Double-buffer slot parity for the current frame.
    frame_slot: u32,
    /// True when this frame's background painted an opaque full-screen quad;
    /// the render pass can then reuse the previous pixels (`LoadOp::Load`)
    /// instead of clearing the whole target.
    pub covers_screen: bool,
    /// Last logical screen size written to the `globals` uniform.
    uniform_size: (f32, f32),
    /// Cumulative seconds spent in each `finish` phase (diagnostics).
    pub write_secs: f64,
    pub pass_secs: f64,
    pub submit_secs: f64,
    pub atlas_syncs: u32,
    pub atlas_secs: f64,
    pub atlas: GlyphAtlas,
    /// Optional thin outline drawn behind every glyph (auto high-contrast).
    pub outline: Option<[f32; 4]>,
    /// Global alpha multiplier applied to every primitive pushed this frame.
    pub alpha: f32,
    /// Active 2D affine (`[a, b, c, d]`, translation) applied to primitives
    /// pushed this frame; identity outside page transitions.
    xf: [f32; 4],
    xf_t: [f32; 2],
    width: f32,
    height: f32,
    /// Stack of active clip rectangles in logical px (intersected on push).
    clip_stack: Vec<[f32; 4]>,
    /// Hardware scissor rect recorded for every rect / glyph instance.
    rect_clip: Vec<[u32; 4]>,
    text_clip: Vec<[u32; 4]>,
}

impl Painter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rsui-globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let rect_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rsui-rect-layout"),
            entries: &[uniform_entry],
        });
        let text_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rsui-text-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas = GlyphAtlas::new(device);
        let rect_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rsui-rect-bind"),
            layout: &rect_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let text_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rsui-text-bind"),
            layout: &text_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas.sampler),
                },
            ],
        });
        let rect_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rsui-rect-pipeline-layout"),
            bind_group_layouts: &[Some(&rect_layout)],
            immediate_size: 0,
        });
        let text_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rsui-text-pipeline-layout"),
            bind_group_layouts: &[Some(&text_layout)],
            immediate_size: 0,
        });
        let rect_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rsui-rect-shader"),
            source: wgpu::ShaderSource::Wgsl(GLSL_RECTS.into()),
        });
        let text_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rsui-text-shader"),
            source: wgpu::ShaderSource::Wgsl(GLSL_TEXT.into()),
        });
        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rsui-rect-pipeline"),
            layout: Some(&rect_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &rect_module,
                entry_point: Some("vs_rect"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(rect_instance_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &rect_module,
                entry_point: Some("fs_rect"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rsui-text-pipeline"),
            layout: Some(&text_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &text_module,
                entry_point: Some("vs_text"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(text_instance_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &text_module,
                entry_point: Some("fs_text"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let img_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rsui-image-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let img_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rsui-image-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let img_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rsui-image-pipeline-layout"),
            bind_group_layouts: &[Some(&img_layout)],
            immediate_size: 0,
        });
        let img_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rsui-image-shader"),
            source: wgpu::ShaderSource::Wgsl(GLSL_IMAGE.into()),
        });
        let img_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rsui-image-pipeline"),
            layout: Some(&img_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &img_module,
                entry_point: Some("vs_img"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(img_instance_layout())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &img_module,
                entry_point: Some("fs_img"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let make_instances = |label: &str, capacity: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let rect_capacity = 1024 * std::mem::size_of::<RectInstance>() as u64;
        let text_capacity = 1024 * std::mem::size_of::<TextInstance>() as u64;
        let img_capacity = 1024 * std::mem::size_of::<ImgInstance>() as u64;
        let rect_buffer = make_instances("rsui-rect-instances", rect_capacity);
        let text_buffer = make_instances("rsui-text-instances", text_capacity);
        let img_buffer = make_instances("rsui-image-instances", img_capacity);
        let upload_stride = (rect_capacity + text_capacity)
            .next_multiple_of(256)
            .max(256);
        let make_slot = |label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: upload_stride,
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            })
        };
        Self {
            rect_pipeline,
            text_pipeline,
            globals,
            rect_bind,
            text_bind,
            rects: Vec::with_capacity(1024),
            texts: Vec::with_capacity(1024),
            commands: Vec::with_capacity(1024),
            reserved: Vec::with_capacity(16),
            rect_buffer,
            rect_capacity,
            text_buffer,
            text_capacity,
            img_pipeline,
            img_layout,
            img_sampler,
            img_textures: Vec::new(),
            img_instances: Vec::with_capacity(16),
            img_buffer,
            img_capacity,
            upload: [Some(make_slot("rsui-upload-a")), Some(make_slot("rsui-upload-b"))],
            upload_stride,
            upload_mapped: [true, true],
            frame_slot: 0,
            covers_screen: false,
            uniform_size: (0.0, 0.0),
            write_secs: 0.0,
            pass_secs: 0.0,
            submit_secs: 0.0,
            atlas_syncs: 0,
            atlas_secs: 0.0,
            atlas,
            outline: None,
            alpha: 1.0,
            xf: [1.0, 0.0, 0.0, 1.0],
            xf_t: [0.0, 0.0],
            width: 1.0,
            height: 1.0,
            clip_stack: Vec::new(),
            rect_clip: Vec::with_capacity(1024),
            text_clip: Vec::with_capacity(1024),
        }
    }

    /// Number of (rect, text) instances recorded in the last frame.
    pub fn last_counts(&self) -> (usize, usize) {
        (self.rects.len(), self.texts.len())
    }

    /// Axis-aligned bounds of every rect recorded in the current frame
    /// (diagnostics / tests).
    pub fn rect_bounds(&self) -> Vec<[f32; 4]> {
        self.rects.iter().map(|instance| instance.rect).collect()
    }

    /// Bounds of every glyph quad recorded in the current frame (diagnostics / tests).
    pub fn text_bounds(&self) -> Vec<[f32; 4]> {
        self.texts.iter().map(|instance| instance.rect).collect()
    }

    /// Scissor rect recorded for each rect instance (diagnostics / tests).
    pub fn rect_scissors(&self) -> &[[u32; 4]] {
        &self.rect_clip
    }

    /// Scissor rect recorded for each glyph quad (diagnostics / tests).
    pub fn text_scissors(&self) -> &[[u32; 4]] {
        &self.text_clip
    }

    /// Clip rectangle currently in effect, in logical px.
    fn current_clip(&self) -> [f32; 4] {
        match self.clip_stack.last() {
            Some(clip) => *clip,
            None => [0.0, 0.0, self.width, self.height],
        }
    }

    /// Current scissor rect in physical px, clamped to the surface. A zero
    /// width or height means everything is clipped away.
    fn current_scissor(&self) -> [u32; 4] {
        let [x, y, w, h] = self.current_clip();
        let x0 = x.floor().max(0.0).min(self.width);
        let y0 = y.floor().max(0.0).min(self.height);
        let x1 = (x + w).ceil().min(self.width).max(0.0);
        let y1 = (y + h).ceil().min(self.height).max(0.0);
        if x1 <= x0 || y1 <= y0 {
            [0, 0, 0, 0]
        } else {
            [
                x0 as u32,
                y0 as u32,
                (x1 - x0) as u32,
                (y1 - y0) as u32,
            ]
        }
    }

    /// Intersects `(x, y, width, height)` with the current clip and pushes it
    /// as the clip for all subsequently recorded rects and glyphs (hardware
    /// scissor rects — SDF rects and glyph quads are both clipped). Balanced
    /// by [`Painter::pop_clip`].
    pub fn push_clip(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let current = self.current_clip();
        let x0 = x.max(current[0]);
        let y0 = y.max(current[1]);
        let x1 = (x + width).min(current[0] + current[2]);
        let y1 = (y + height).min(current[1] + current[3]);
        self.clip_stack
            .push([x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]);
    }

    /// Pops the clip pushed by the matching [`Painter::push_clip`].
    pub fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    /// Number of nested clip rects currently active.
    pub fn clip_depth(&self) -> usize {
        self.clip_stack.len()
    }

    /// Recorded draw commands for the current frame (mirrored from the instance
    /// buffers), used by the page cache to snapshot the display list.
    #[must_use]
    pub fn recorded_commands(&self) -> &[CacheCommand] {
        &self.commands
    }

    /// Takes the recorded draw commands, leaving the painter empty for the next
    /// frame. Called after a live render to store the snapshot.
    pub fn take_commands(&mut self) -> Vec<CacheCommand> {
        std::mem::take(&mut self.commands)
    }

    /// Replays a stored display list onto the painter, in paint order.
    pub fn replay_commands(&mut self, commands: &[CacheCommand]) {
        for command in commands {
            command.apply(self);
        }
    }

    /// Starts a frame with the given logical screen size.
    pub fn begin(&mut self, queue: &wgpu::Queue, width: f32, height: f32) {
        self.width = width.max(1.0);
        self.height = height.max(1.0);
        self.xf = [1.0, 0.0, 0.0, 1.0];
        self.xf_t = [0.0, 0.0];
        self.rects.clear();
        self.texts.clear();
        self.clip_stack.clear();
        self.rect_clip.clear();
        self.text_clip.clear();
        self.commands.clear();
        self.reserved.clear();
        self.img_instances.clear();
        if self.uniform_size != (self.width, self.height) {
            self.uniform_size = (self.width, self.height);
            let globals = [self.width, self.height, 0.0, 0.0];
            let mut bytes = [0u8; 16];
            for (index, value) in globals.iter().enumerate() {
                bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            queue.write_buffer(&self.globals, 0, &bytes);
        }
    }

    /// Sets the page-transition affine: each logical point `p` is drawn at
    /// `M * p + (dx, dy)` where `M = scale * R(rotation) * K(skew)` (rotation
    /// counter-clockwise in screen space, skew shears x by y). Identity is
    /// restored by [`clear_transform`](Self::clear_transform) or `begin`.
    pub fn set_transform(&mut self, scale: f32, rotation: f32, skew: f32, dx: f32, dy: f32) {
        let (sin, cos) = rotation.sin_cos();
        // K = [[1, skew], [0, 1]]; R = [[cos, -sin], [sin, cos]]; M = scale * R * K.
        let a = scale * cos;
        let b = scale * (cos * skew - sin);
        let c = scale * sin;
        let d = scale * (sin * skew + cos);
        self.xf = [a, b, c, d];
        self.xf_t = [dx, dy];
    }

    /// Restores the identity transform.
    pub fn clear_transform(&mut self) {
        self.xf = [1.0, 0.0, 0.0, 1.0];
        self.xf_t = [0.0, 0.0];
    }

    /// Whether a non-identity transition transform is active.
    #[must_use]
    pub fn has_transform(&self) -> bool {
        self.xf != [1.0, 0.0, 0.0, 1.0] || self.xf_t != [0.0, 0.0]
    }

    /// Linear part + translation compensation for an element whose local
    /// origin sits at `(x, y)` on the untransformed page.
    fn xf_for(&self, x: f32, y: f32) -> ([f32; 4], [f32; 2]) {
        let [a, b, c, d] = self.xf;
        if a == 1.0 && b == 0.0 && c == 0.0 && d == 1.0 && self.xf_t == [0.0, 0.0] {
            return ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
        }
        let e = a * x + b * y + self.xf_t[0] - x;
        let f = c * x + d * y + self.xf_t[1] - y;
        (self.xf, [e, f])
    }

    /// Applies the frame's global alpha to a colour.
    fn tint(&self, color: [f32; 4]) -> [f32; 4] {
        [color[0], color[1], color[2], color[3] * self.alpha]
    }

    /// Filled rounded rectangle (`radius` in px).
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32, color: [f32; 4]) {
        if width <= 0.0 || height <= 0.0 || color[3] * self.alpha <= 0.0 {
            return;
        }
        let color = self.tint(color);
        let scissor = self.current_scissor();
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let (xf0, xf1) = self.xf_for(x, y);
        self.rects.push(RectInstance {
            rect: [x, y, width, height],
            color,
            params: [radius, 0.0, 0.0, 0.0],
            xf0,
            xf1,
        });
        self.rect_clip.push(scissor);
        self.commands.push(CacheCommand::Rect {
            x,
            y,
            w: width,
            h: height,
            radius,
            color,
        });
    }

    /// Pushes one rect instance together with the active clip rect.
    fn push_rect(&mut self, instance: RectInstance) {
        self.rects.push(instance);
        self.rect_clip.push(self.current_scissor());
    }

    /// Soft radial glow with smooth falloff to transparent at `radius`.
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]) {
        if radius <= 0.0 || color[3] * self.alpha <= 0.0 {
            return;
        }
        let scissor = self.current_scissor();
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let color = self.tint(color);
        let (xf0, xf1) = self.xf_for(cx - radius, cy - radius);
        self.push_rect(RectInstance {
            rect: [cx - radius, cy - radius, radius * 2.0, radius * 2.0],
            color,
            params: [radius, 0.0, 1.0, 0.0],
            xf0,
            xf1,
        });
        self.commands.push(CacheCommand::Glow {
            cx,
            cy,
            radius,
            color,
        });
    }
    /// Reserves a rect slot that can be filled after its children are laid out
    /// (used by cards, whose height is known only after laying out children).
    pub fn reserve(&mut self) -> usize {
        self.push_rect(RectInstance {
            rect: [0.0; 4],
            color: [0.0; 4],
            params: [0.0; 4],
            xf0: [1.0, 0.0, 0.0, 1.0],
            xf1: [0.0; 2],
        });
        self.commands.push(CacheCommand::Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            radius: 0.0,
            color: [0.0; 4],
        });
        self.reserved.push(self.commands.len() - 1);
        self.rects.len() - 1
    }

    /// Fills (or replaces) a previously reserved rect slot.
    pub fn fill_reserved(
        &mut self,
        slot: usize,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: [f32; 4],
    ) {
        let color = self.tint(color);
        let (xf0, xf1) = self.xf_for(x, y);
        if let Some(instance) = self.rects.get_mut(slot) {
            *instance = RectInstance {
                rect: [x, y, width, height],
                color,
                params: [radius, 0.0, 0.0, 0.0],
                xf0,
                xf1,
            };
        }
        if let Some(&command_slot) = self.reserved.get(slot) {
            if let Some(command) = self.commands.get_mut(command_slot) {
                *command = CacheCommand::Rect {
                    x,
                    y,
                    w: width,
                    h: height,
                    radius,
                    color,
                };
            }
        }
    }

    /// Outlined rounded rectangle (`border` in px).
    pub fn stroke(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32, border: f32, color: [f32; 4]) {
        if width <= 0.0 || height <= 0.0 || color[3] * self.alpha <= 0.0 {
            return;
        }
        let scissor = self.current_scissor();
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let color = self.tint(color);
        let (xf0, xf1) = self.xf_for(x, y);
        self.push_rect(RectInstance {
            rect: [x, y, width, height],
            color,
            params: [radius, border, 0.0, 0.0],
            xf0,
            xf1,
        });
        self.commands.push(CacheCommand::Stroke {
            x,
            y,
            w: width,
            h: height,
            radius,
            border,
            color,
        });
    }

    /// Width of `text` in pixels (rasterises missing glyphs on demand).
    pub fn text_width(&mut self, text: &str, px: u32, bold: bool) -> f32 {
        let px = px.clamp(6, 160);
        let mut width = 0.0;
        for character in text.chars() {
            // Single pass: one cache probe per character, no second map walk.
            if let Some(glyph) = self.atlas.glyph(character, px, bold) {
                width += glyph.advance;
            } else {
                width += px as f32 * 0.56;
            }
        }
        width
    }

    /// Pushes one line of glyph quads with top-left at `(x, y)`. When
    /// `outline[3] > 0`, the quad is expanded by [`OUTLINE_PAD`] and the
    /// outline itself is sampled in the fragment shader (one quad per glyph).
    fn push_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        px: u32,
        bold: bool,
        color: [f32; 4],
        outline: [f32; 4],
    ) {
        let size = (px as f32 * 1.5).ceil();
        let pad = if outline[3] > 0.0 { OUTLINE_PAD } else { 0.0 };
        let inv = 1.0 / crate::engine::text::ATLAS_SIZE as f32;
        let scissor = self.current_scissor();
        if scissor[2] == 0 || scissor[3] == 0 {
            return;
        }
        let mut pen_x = x;
        for character in text.chars() {
            let Some(glyph) = self.atlas.glyph(character, px, bold) else {
                pen_x += px as f32 * 0.56;
                continue;
            };
            if glyph.width > 0 {
                let rect = [
                    pen_x - 1.0 - pad,
                    y - pad,
                    glyph.width as f32 + pad * 2.0,
                    size + pad * 2.0,
                ];
                // Skip glyphs entirely outside the active clip rect.
                let clip = self.current_clip();
                let visible = rect[0] + rect[2] > clip[0]
                    && rect[0] < clip[0] + clip[2]
                    && rect[1] + rect[3] > clip[1]
                    && rect[1] < clip[1] + clip[3];
                if visible {
                    let (xf0, xf1) = self.xf_for(rect[0], rect[1]);
                    self.texts.push(TextInstance {
                        rect,
                        uv: [
                            (glyph.x as f32 - pad) * inv,
                            (glyph.y as f32 - pad) * inv,
                            (glyph.width as f32 + pad * 2.0) * inv,
                            (glyph.height as f32 + pad * 2.0) * inv,
                        ],
                        color,
                        outline,
                        xf0,
                        xf1,
                    });
                    self.text_clip.push(scissor);
                }
            }
            pen_x += glyph.advance;
        }
    }

    /// Draws one line of text with its top-left corner at `(x, y)`.
    /// When `self.outline` is set, a thin inverse-coloured halo is composited
    /// behind the glyphs by the GPU (auto high-contrast mode).
    pub fn text(&mut self, x: f32, y: f32, text: &str, px: u32, bold: bool, color: [f32; 4]) {
        let outline = if self.outline.is_some() {
            // Outline is always the inverse of the text lightness so light text
            // gets a dark halo and dark text a light halo, whatever the background.
            let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
            let base = if luma > 0.5 {
                [0.02, 0.03, 0.06, 0.72]
            } else {
                [1.0, 0.99, 0.96, 0.72]
            };
            self.tint(base)
        } else {
            [0.0; 4]
        };
        let color = self.tint(color);
        self.commands.push(CacheCommand::Text {
            x,
            y,
            text: text.to_owned(),
            px,
            bold,
            color,
        });
        self.push_text(x, y, text, px, bold, color, outline);
    }

    /// Uploads an RGBA8 image to the GPU and returns its texture index.
    /// The image is kept for the lifetime of the painter; re-upload a changed
    /// frame only when its contents actually change.
    pub fn upload_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &RgbaImage,
    ) -> u32 {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rsui-image"),
            size: wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rsui-image-bind"),
            layout: &self.img_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.img_sampler),
                },
            ],
        });
        self.img_textures.push(ImgTexture { texture, bind });
        (self.img_textures.len() - 1) as u32
    }

    /// Pushes one textured quad.
    ///
    /// * `uv` = `[u, v, w, h]` in texel coordinates `0..1`.
    /// * `tint` multiplies the sampled colour (its alpha multiplies source alpha).
    /// * `radius` rounds the crop mask in px (`0` = square corners).
    pub fn image(
        &mut self,
        tex: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        uv: [f32; 4],
        tint: [f32; 4],
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tex as usize >= self.img_textures.len() {
            return;
        }
        let tint = self.tint(tint);
        let (xf0, xf1) = self.xf_for(x, y);
        self.img_instances.push(ImgInstance {
            rect: [x, y, w, h],
            uv,
            tint,
            params: [radius, 0.0, 0.0, 0.0],
            tex,
            _pad: [0; 3],
            xf0,
            xf1,
        });
    }

    /// Number of textured quads recorded in the last frame.
    pub fn last_image_count(&self) -> usize {
        self.img_instances.len()
    }

    /// Number of uploaded GPU textures.
    pub fn texture_count(&self) -> usize {
        self.img_textures.len()
    }

    /// Blocks until `slot` holds a write mapping, remapping it after the GPU
    /// has finished any previous copy from it. The two slots alternate, so a
    /// slot is remapped no sooner than one frame after its last use; `map_async`
    /// defers the callback until the fence that uses the slot has completed.
    fn ensure_slot_mapped(&mut self, device: &wgpu::Device, slot: usize, ring: &wgpu::Buffer) {
        if self.upload_mapped[slot] {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        ring.map_async(wgpu::MapMode::Write, 0..ring.size(), move |_| {
            let _ = tx.send(());
        });
        while rx.try_recv().is_err() {
            let _ = device.poll(wgpu::PollType::Poll);
            std::thread::yield_now();
        }
        self.upload_mapped[slot] = true;
    }

    /// Uploads the atlas, records the passes and submits them to `view`.
    /// Instance buffers are reused across frames and only re-created when a
    /// frame needs more capacity than before.
    pub fn finish(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, clear: [f64; 4]) {
        let t0 = std::time::Instant::now();
        if self.atlas.dirty {
            self.atlas_syncs += 1;
        }
        self.atlas.sync(queue);
        self.atlas_secs += t0.elapsed().as_secs_f64();
        let rect_bytes = self.rects.len() * std::mem::size_of::<RectInstance>();
        if rect_bytes as u64 > self.rect_capacity {
            self.rect_capacity = (rect_bytes as u64).next_power_of_two().max(64 * 1024);
            self.rect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rsui-rect-instances"),
                size: self.rect_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let text_bytes = self.texts.len() * std::mem::size_of::<TextInstance>();
        if text_bytes as u64 > self.text_capacity {
            self.text_capacity = (text_bytes as u64).next_power_of_two().max(64 * 1024);
            self.text_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rsui-text-instances"),
                size: self.text_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let img_bytes = self.img_instances.len() * std::mem::size_of::<ImgInstance>();
        if img_bytes as u64 > self.img_capacity {
            self.img_capacity = (img_bytes as u64).next_power_of_two().max(64 * 1024);
            self.img_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rsui-image-instances"),
                size: self.img_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        // SAFETY: RectInstance / TextInstance are repr(C) POD with f32-only
        // fields; the byte slices below are copied immediately into the ring.
        let rect_raw = unsafe {
            std::slice::from_raw_parts(self.rects.as_ptr().cast::<u8>(), rect_bytes)
        };
        let text_raw = unsafe {
            std::slice::from_raw_parts(self.texts.as_ptr().cast::<u8>(), text_bytes)
        };
        let slot = (self.frame_slot & 1) as usize;
        self.frame_slot = self.frame_slot.wrapping_add(1);
        // Grow both reused slots if a later frame outgrew the vertex buffers.
        let needed = rect_bytes as u64 + text_bytes as u64;
        if needed > self.upload_stride {
            self.upload_stride = needed.next_multiple_of(256).max(256);
            for (index, slot_buf) in self.upload.iter_mut().enumerate() {
                *slot_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(if index == 0 { "rsui-upload-a" } else { "rsui-upload-b" }),
                    size: self.upload_stride,
                    usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: true,
                }));
            }
            self.upload_mapped = [true, true];
        }
        let ring = self.upload[slot].clone();
        if let Some(ring) = ring {
            self.ensure_slot_mapped(device, slot, &ring);
            {
                let mut view = ring
                    .slice(0..self.upload_stride)
                    .get_mapped_range_mut()
                    .expect("map upload slot");
                if rect_bytes > 0 {
                    view.slice(..rect_bytes).copy_from_slice(rect_raw);
                }
                if text_bytes > 0 {
                    view.slice(rect_bytes..rect_bytes + text_bytes)
                        .copy_from_slice(text_raw);
                }
            }
            // wgpu 30: the buffer must be unmapped before the encoder records
            // a copy from it and the command buffer is submitted.
            ring.unmap();
            self.upload_mapped[slot] = false;
        } else {
            // Fallback: a slot could not be created; stage through the queue
            // directly (the pre-optimisation path).
            if rect_bytes > 0 {
                queue.write_buffer(&self.rect_buffer, 0, rect_raw);
            }
            if text_bytes > 0 {
                queue.write_buffer(&self.text_buffer, 0, text_raw);
            }
        }
        if img_bytes > 0 {
            // SAFETY: ImgInstance is repr(C) POD; f32-only plus a u32 index.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.img_instances.as_ptr().cast::<u8>(), img_bytes)
            };
            queue.write_buffer(&self.img_buffer, 0, bytes);
        }
        let t1 = std::time::Instant::now();
        self.write_secs += (t1 - t0).as_secs_f64();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rsui-frame"),
        });
        if let Some(ring) = &self.upload[slot] {
            if rect_bytes > 0 {
                encoder.copy_buffer_to_buffer(ring, 0, &self.rect_buffer, 0, rect_bytes as u64);
            }
            if text_bytes > 0 {
                encoder.copy_buffer_to_buffer(
                    ring,
                    rect_bytes as u64,
                    &self.text_buffer,
                    0,
                    text_bytes as u64,
                );
            }
        }
        {
            let load = if self.covers_screen {
                wgpu::LoadOp::Load
            } else {
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: clear[0],
                    g: clear[1],
                    b: clear[2],
                    a: clear[3],
                })
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rsui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // Image quads are background layers (wallpaper/image/video/GIF
            // backgrounds): they must be drawn BEFORE the UI rect/text passes
            // so the page is not covered by a full-screen background image.
            if img_bytes > 0 {
                pass.set_pipeline(&self.img_pipeline);
                pass.set_vertex_buffer(0, self.img_buffer.slice(0..img_bytes as u64));
                for (index, instance) in self.img_instances.iter().enumerate() {
                    let bind = &self.img_textures[instance.tex as usize].bind;
                    pass.set_bind_group(0, bind, &[]);
                    pass.draw(0..6, index as u32..(index + 1) as u32);
                }
            }
            if rect_bytes > 0 {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_bind_group(0, &self.rect_bind, &[]);
                pass.set_vertex_buffer(0, self.rect_buffer.slice(0..rect_bytes as u64));
                // Consecutive instances sharing a scissor rect go into one
                // draw call; clip changes start a new one with a new scissor.
                let len = self.rects.len();
                let mut start = 0usize;
                while start < len {
                    let scissor = self.rect_clip.get(start).copied().unwrap_or([0; 4]);
                    let mut end = start + 1;
                    while end < len && self.rect_clip.get(end).copied().unwrap_or([0; 4]) == scissor {
                        end += 1;
                    }
                    if scissor[2] > 0 && scissor[3] > 0 {
                        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                        pass.draw(0..6, start as u32..end as u32);
                    }
                    start = end;
                }
            }
            if text_bytes > 0 {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_bind_group(0, &self.text_bind, &[]);
                pass.set_vertex_buffer(0, self.text_buffer.slice(0..text_bytes as u64));
                let len = self.texts.len();
                let mut start = 0usize;
                while start < len {
                    let scissor = self.text_clip.get(start).copied().unwrap_or([0; 4]);
                    let mut end = start + 1;
                    while end < len && self.text_clip.get(end).copied().unwrap_or([0; 4]) == scissor {
                        end += 1;
                    }
                    if scissor[2] > 0 && scissor[3] > 0 {
                        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                        pass.draw(0..6, start as u32..end as u32);
                    }
                    start = end;
                }
            }
        }
        let t2 = std::time::Instant::now();
        queue.submit(Some(encoder.finish()));
        let t3 = std::time::Instant::now();
        self.pass_secs += (t2 - t1).as_secs_f64();
        self.submit_secs += (t3 - t2).as_secs_f64();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ring_stride_and_slot_parity() {
        let stride = (1024u64 * 48 + 1024 * 64).next_multiple_of(256).max(256);
        assert!(stride.is_multiple_of(256));
        let mut frame_slot = 0u32;
        let s0 = frame_slot & 1;
        frame_slot = frame_slot.wrapping_add(1);
        let s1 = frame_slot & 1;
        frame_slot = frame_slot.wrapping_add(1);
        let s2 = frame_slot & 1;
        assert_eq!((s0, s1, s2), (0, 1, 0));
    }
}