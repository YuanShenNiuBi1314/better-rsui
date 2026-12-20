//! 2D painter on wgpu: instanced SDF rounded rectangles + textured glyph quads.
#![allow(unsafe_code)]

use crate::engine::text::GlyphAtlas;

#[repr(C)]
#[derive(Clone, Copy)]
struct RectInstance {
    rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    /// Auto high-contrast outline: rgb + alpha (`alpha <= 0` disables it).
    outline: [f32; 4],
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
    let p = inst.rect.xy - vec2<f32>(pad) + c * (inst.rect.zw + vec2<f32>(2.0 * pad));
    var out: RectOut;
    out.pos = vec4<f32>(p.x / globals.screen.x * 2.0 - 1.0, 1.0 - p.y / globals.screen.y * 2.0, 0.0, 1.0);
    out.color = inst.color;
    out.local = p - inst.rect.xy + vec2<f32>(pad);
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
    let p = inst.rect.xy + c * inst.rect.zw;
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

const RECT_ATTRS: [wgpu::VertexAttribute; 3] = [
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
];

const TEXT_ATTRS: [wgpu::VertexAttribute; 4] = [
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
];

fn rect_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 48,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &RECT_ATTRS,
    }
}

fn text_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &TEXT_ATTRS,
    }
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
    /// Persistent instance buffers, grown on demand (no per-frame allocation).
    rect_buffer: wgpu::Buffer,
    rect_capacity: u64,
    text_buffer: wgpu::Buffer,
    text_capacity: u64,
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
    width: f32,
    height: f32,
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
        let rect_buffer = make_instances("rsui-rect-instances", rect_capacity);
        let text_buffer = make_instances("rsui-text-instances", text_capacity);
        Self {
            rect_pipeline,
            text_pipeline,
            globals,
            rect_bind,
            text_bind,
            rects: Vec::with_capacity(1024),
            texts: Vec::with_capacity(1024),
            rect_buffer,
            rect_capacity,
            text_buffer,
            text_capacity,
            uniform_size: (0.0, 0.0),
            write_secs: 0.0,
            pass_secs: 0.0,
            submit_secs: 0.0,
            atlas_syncs: 0,
            atlas_secs: 0.0,
            atlas,
            outline: None,
            alpha: 1.0,
            width: 1.0,
            height: 1.0,
        }
    }

    /// Number of (rect, text) instances recorded in the last frame.
    pub fn last_counts(&self) -> (usize, usize) {
        (self.rects.len(), self.texts.len())
    }

    /// Starts a frame with the given logical screen size.
    pub fn begin(&mut self, queue: &wgpu::Queue, width: f32, height: f32) {
        self.width = width.max(1.0);
        self.height = height.max(1.0);
        self.rects.clear();
        self.texts.clear();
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
        self.rects.push(RectInstance {
            rect: [x, y, width, height],
            color,
            params: [radius, 0.0, 0.0, 0.0],
        });
    }

    /// Soft radial glow with smooth falloff to transparent at `radius`.
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]) {
        if radius <= 0.0 || color[3] * self.alpha <= 0.0 {
            return;
        }
        let color = self.tint(color);
        self.rects.push(RectInstance {
            rect: [cx - radius, cy - radius, radius * 2.0, radius * 2.0],
            color,
            params: [radius, 0.0, 1.0, 0.0],
        });
    }
    /// Reserves a rect slot that can be filled after its children are laid out
    /// (used by cards, whose height is known only after laying out children).
    pub fn reserve(&mut self) -> usize {
        self.rects.push(RectInstance {
            rect: [0.0; 4],
            color: [0.0; 4],
            params: [0.0; 4],
        });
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
        if let Some(instance) = self.rects.get_mut(slot) {
            *instance = RectInstance {
                rect: [x, y, width, height],
                color,
                params: [radius, 0.0, 0.0, 0.0],
            };
        }
    }

    /// Outlined rounded rectangle (`border` in px).
    pub fn stroke(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32, border: f32, color: [f32; 4]) {
        if width <= 0.0 || height <= 0.0 || color[3] * self.alpha <= 0.0 {
            return;
        }
        let color = self.tint(color);
        self.rects.push(RectInstance {
            rect: [x, y, width, height],
            color,
            params: [radius, border, 0.0, 0.0],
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
        let mut pen_x = x;
        for character in text.chars() {
            let Some(glyph) = self.atlas.glyph(character, px, bold) else {
                pen_x += px as f32 * 0.56;
                continue;
            };
            if glyph.width > 0 {
                self.texts.push(TextInstance {
                    rect: [
                        pen_x - 1.0 - pad,
                        y - pad,
                        glyph.width as f32 + pad * 2.0,
                        size + pad * 2.0,
                    ],
                    uv: [
                        (glyph.x as f32 - pad) * inv,
                        (glyph.y as f32 - pad) * inv,
                        (glyph.width as f32 + pad * 2.0) * inv,
                        (glyph.height as f32 + pad * 2.0) * inv,
                    ],
                    color,
                    outline,
                });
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
        self.push_text(x, y, text, px, bold, color, outline);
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
        if rect_bytes > 0 {
            // SAFETY: RectInstance is repr(C) POD; values are f32-only.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.rects.as_ptr().cast::<u8>(), rect_bytes)
            };
            queue.write_buffer(&self.rect_buffer, 0, bytes);
        }
        if text_bytes > 0 {
            // SAFETY: TextInstance is repr(C) POD; values are f32-only.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.texts.as_ptr().cast::<u8>(), text_bytes)
            };
            queue.write_buffer(&self.text_buffer, 0, bytes);
        }
        let t1 = std::time::Instant::now();
        self.write_secs += (t1 - t0).as_secs_f64();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rsui-frame"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rsui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: clear[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if rect_bytes > 0 {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_bind_group(0, &self.rect_bind, &[]);
                pass.set_vertex_buffer(0, self.rect_buffer.slice(0..rect_bytes as u64));
                pass.draw(0..6, 0..self.rects.len() as u32);
            }
            if text_bytes > 0 {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_bind_group(0, &self.text_bind, &[]);
                pass.set_vertex_buffer(0, self.text_buffer.slice(0..text_bytes as u64));
                pass.draw(0..6, 0..self.texts.len() as u32);
            }
        }
        let t2 = std::time::Instant::now();
        queue.submit(Some(encoder.finish()));
        let t3 = std::time::Instant::now();
        self.pass_secs += (t2 - t1).as_secs_f64();
        self.submit_secs += (t3 - t2).as_secs_f64();
    }
}