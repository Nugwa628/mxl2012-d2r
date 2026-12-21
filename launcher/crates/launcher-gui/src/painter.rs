//! egui paint pass on wgpu with `painter.wgsl` (spec 11.2).

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use egui::epaint::{ImageData, ImageDelta, Primitive, Vertex};
use egui::{
    ClippedPrimitive, TextureFilter, TextureId, TextureOptions, TextureWrapMode, TexturesDelta,
};

const SHADER: &str = include_str!("painter.wgsl");
const TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const MIN_BUFFER_BYTES: u64 = 16 * 1024;

/// One vertex as the shader reads it: points, normalized uv, sRGB premultiplied RGBA.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VertexPod {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

impl From<&Vertex> for VertexPod {
    fn from(v: &Vertex) -> Self {
        Self {
            pos: [v.pos.x, v.pos.y],
            uv: [v.uv.x, v.uv.y],
            color: v.color.to_array(),
        }
    }
}

/// The screen size in points, padded to the 16 bytes a uniform block needs.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ScreenUniform {
    pub size_points: [f32; 2],
    pub pad: [f32; 2],
}

impl ScreenUniform {
    pub fn new(size_px: [u32; 2], pixels_per_point: f32) -> Self {
        Self {
            size_points: [
                size_px[0] as f32 / pixels_per_point,
                size_px[1] as f32 / pixels_per_point,
            ],
            pad: [0.0; 2],
        }
    }
}

/// A scissor rectangle in physical pixels, always inside the surface and never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScissorRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Clamp an egui clip rectangle (points) to the surface; `None` when nothing of it is visible.
pub fn scissor_rect(
    clip: egui::Rect,
    pixels_per_point: f32,
    size_px: [u32; 2],
) -> Option<ScissorRect> {
    let clamp = |v: f32, max: u32| -> u32 {
        let px = (v * pixels_per_point).round();
        if px.is_nan() {
            0
        } else {
            px.clamp(0.0, max as f32) as u32
        }
    };
    let min_x = clamp(clip.min.x, size_px[0]);
    let min_y = clamp(clip.min.y, size_px[1]);
    let max_x = clamp(clip.max.x, size_px[0]);
    let max_y = clamp(clip.max.y, size_px[1]);
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some(ScissorRect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

/// The clear color for `fill` on a target of `format`; sRGB targets take linear values.
pub fn clear_color(fill: egui::Color32, format: wgpu::TextureFormat) -> wgpu::Color {
    let channel = |v: u8| {
        let gamma = f64::from(v) / 255.0;
        if !format.is_srgb() {
            gamma
        } else if gamma <= 0.04045 {
            gamma / 12.92
        } else {
            ((gamma + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, a] = fill.to_array();
    wgpu::Color {
        r: channel(r),
        g: channel(g),
        b: channel(b),
        a: f64::from(a) / 255.0,
    }
}

/// Smallest power-of-two capacity (at least `MIN_BUFFER_BYTES`) that holds `needed` bytes.
fn grown_capacity(needed: u64) -> u64 {
    needed.max(MIN_BUFFER_BYTES).next_power_of_two()
}

/// RGBA bytes of an egui image, row by row.
fn rgba_bytes(image: &ImageData) -> Vec<u8> {
    match image {
        ImageData::Color(color) => color.pixels.iter().flat_map(|p| p.to_array()).collect(),
    }
}

fn filter_mode(filter: TextureFilter) -> wgpu::FilterMode {
    match filter {
        TextureFilter::Nearest => wgpu::FilterMode::Nearest,
        TextureFilter::Linear => wgpu::FilterMode::Linear,
    }
}

fn address_mode(wrap: TextureWrapMode) -> wgpu::AddressMode {
    match wrap {
        TextureWrapMode::ClampToEdge => wgpu::AddressMode::ClampToEdge,
        TextureWrapMode::Repeat => wgpu::AddressMode::Repeat,
        TextureWrapMode::MirroredRepeat => wgpu::AddressMode::MirrorRepeat,
    }
}

struct GrowBuffer {
    buffer: wgpu::Buffer,
    capacity: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowBuffer {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        Self {
            buffer: Self::create(device, label, usage, MIN_BUFFER_BYTES),
            capacity: MIN_BUFFER_BYTES,
            usage,
            label,
        }
    }

    fn create(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        size: u64,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        let needed = bytes.len() as u64;
        if needed > self.capacity {
            self.capacity = grown_capacity(needed);
            self.buffer = Self::create(device, self.label, self.usage, self.capacity);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytes);
        }
    }
}

struct TextureSlot {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: [u32; 2],
}

/// Where and how one frame is painted.
#[derive(Clone, Copy)]
pub struct PaintTarget<'a> {
    pub view: &'a wgpu::TextureView,
    pub size_px: [u32; 2],
    pub pixels_per_point: f32,
    pub clear: wgpu::Color,
}

/// Owns the pipeline, buffers and per-texture bind groups.
pub struct Painter {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    textures: HashMap<TextureId, TextureSlot>,
    vertices: GrowBuffer,
    indices: GrowBuffer,
    scratch_vertices: Vec<VertexPod>,
    scratch_indices: Vec<u32>,
}

impl Painter {
    /// `target_format` is the surface (or offscreen) format; an sRGB format makes the shader emit linear values.
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("launcher painter"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("launcher painter screen"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<ScreenUniform>() as u64
                    ),
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("launcher painter texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("launcher painter"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
        let premultiplied = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let fragment_entry = if target_format.is_srgb() {
            "fs_linear"
        } else {
            "fs_gamma"
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("launcher painter"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<VertexPod>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(premultiplied),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("launcher painter screen"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("launcher painter screen"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            uniform,
            uniform_group,
            texture_layout,
            textures: HashMap::new(),
            vertices: GrowBuffer::new(
                device,
                "launcher painter vertices",
                wgpu::BufferUsages::VERTEX,
            ),
            indices: GrowBuffer::new(
                device,
                "launcher painter indices",
                wgpu::BufferUsages::INDEX,
            ),
            scratch_vertices: Vec::new(),
            scratch_indices: Vec::new(),
        }
    }

    /// Number of egui textures currently alive on the GPU.
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Apply and drain `delta.set` (call before painting).
    pub fn set_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        delta: &mut TexturesDelta,
    ) {
        for (id, deltas) in delta.set.drain() {
            for image_delta in &deltas {
                self.set_texture(device, queue, id, image_delta);
            }
        }
    }

    /// Apply and drain `delta.free` (call after painting).
    pub fn free_textures(&mut self, delta: &mut TexturesDelta) {
        for id in delta.free.drain() {
            self.textures.remove(&id);
        }
    }

    fn set_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        let [width, height] = delta.image.size();
        let (width, height) = (width as u32, height as u32);
        if width == 0 || height == 0 {
            return;
        }
        let bytes = rgba_bytes(&delta.image);
        let origin = match delta.pos {
            None => {
                self.textures.insert(
                    id,
                    self.create_slot(device, [width, height], &delta.options),
                );
                [0, 0]
            }
            Some([x, y]) => {
                let fits = self.textures.get(&id).is_some_and(|slot| {
                    x as u32 + width <= slot.size[0] && y as u32 + height <= slot.size[1]
                });
                // A patch for a texture egui never created, or one past its edge, cannot be applied; egui resends the full image.
                if !fits {
                    return;
                }
                [x as u32, y as u32]
            }
        };
        let Some(slot) = self.textures.get(&id) else {
            return;
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &slot.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: origin[0],
                    y: origin[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn create_slot(
        &self,
        device: &wgpu::Device,
        size: [u32; 2],
        options: &TextureOptions,
    ) -> TextureSlot {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("launcher egui texture"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("launcher egui sampler"),
            address_mode_u: address_mode(options.wrap_mode),
            address_mode_v: address_mode(options.wrap_mode),
            mag_filter: filter_mode(options.magnification),
            min_filter: filter_mode(options.minification),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("launcher egui texture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        TextureSlot {
            texture,
            bind_group,
            size,
        }
    }

    /// Record one render pass over `target`: clear to `clear`, then every mesh in `primitives`.
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &PaintTarget,
        primitives: &[ClippedPrimitive],
    ) {
        let PaintTarget {
            view,
            size_px,
            pixels_per_point,
            clear,
        } = *target;
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&ScreenUniform::new(size_px, pixels_per_point)),
        );

        struct Draw {
            scissor: ScissorRect,
            texture: TextureId,
            first_index: u32,
            index_count: u32,
            base_vertex: i32,
        }
        self.scratch_vertices.clear();
        self.scratch_indices.clear();
        let mut draws = Vec::new();
        for primitive in primitives {
            // Paint callbacks target other backends; the launcher has none.
            let Primitive::Mesh(mesh) = &primitive.primitive else {
                continue;
            };
            if mesh.indices.is_empty()
                || mesh.vertices.is_empty()
                || !self.textures.contains_key(&mesh.texture_id)
            {
                continue;
            }
            let Some(scissor) = scissor_rect(primitive.clip_rect, pixels_per_point, size_px) else {
                continue;
            };
            draws.push(Draw {
                scissor,
                texture: mesh.texture_id,
                first_index: self.scratch_indices.len() as u32,
                index_count: mesh.indices.len() as u32,
                base_vertex: self.scratch_vertices.len() as i32,
            });
            self.scratch_vertices
                .extend(mesh.vertices.iter().map(VertexPod::from));
            self.scratch_indices.extend_from_slice(&mesh.indices);
        }
        self.vertices
            .write(device, queue, bytemuck::cast_slice(&self.scratch_vertices));
        self.indices
            .write(device, queue, bytemuck::cast_slice(&self.scratch_indices));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("launcher painter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.buffer.slice(..));
        pass.set_index_buffer(self.indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
        for draw in &draws {
            let Some(slot) = self.textures.get(&draw.texture) else {
                continue;
            };
            pass.set_scissor_rect(
                draw.scissor.x,
                draw.scissor.y,
                draw.scissor.width,
                draw.scissor.height,
            );
            pass.set_bind_group(1, &slot.bind_group, &[]);
            pass.draw_indexed(
                draw.first_index..draw.first_index + draw.index_count,
                draw.base_vertex,
                0..1,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use egui::epaint::Color32;
    use egui::{pos2, Rect};

    use super::*;

    #[test]
    fn vertex_pod_layout_matches_the_shader_attributes() {
        assert_eq!(size_of::<VertexPod>(), 20);
        assert_eq!(offset_of!(VertexPod, pos), 0);
        assert_eq!(offset_of!(VertexPod, uv), 8);
        assert_eq!(offset_of!(VertexPod, color), 16);
        assert_eq!(size_of::<VertexPod>(), size_of::<Vertex>());
    }

    #[test]
    fn screen_uniform_is_one_16_byte_block() {
        assert_eq!(size_of::<ScreenUniform>(), 16);
        assert_eq!(offset_of!(ScreenUniform, size_points), 0);
        let uniform = ScreenUniform::new([1920, 1080], 2.0);
        assert_eq!(uniform.size_points, [960.0, 540.0]);
        assert_eq!(bytemuck::bytes_of(&uniform).len(), 16);
    }

    #[test]
    fn vertex_conversion_keeps_position_uv_and_premultiplied_color() {
        let vertex = Vertex {
            pos: pos2(1.5, 2.5),
            uv: pos2(0.25, 0.75),
            color: Color32::from_rgba_premultiplied(10, 20, 30, 40),
        };
        let pod = VertexPod::from(&vertex);
        assert_eq!(
            pod,
            VertexPod {
                pos: [1.5, 2.5],
                uv: [0.25, 0.75],
                color: [10, 20, 30, 40]
            }
        );
        assert_eq!(bytemuck::bytes_of(&pod)[16..], [10, 20, 30, 40]);
    }

    #[test]
    fn scissor_inside_the_surface_scales_by_pixels_per_point() {
        let clip = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 70.0));
        assert_eq!(
            scissor_rect(clip, 2.0, [800, 600]),
            Some(ScissorRect {
                x: 20,
                y: 40,
                width: 200,
                height: 100
            })
        );
    }

    #[test]
    fn scissor_is_clamped_to_the_surface() {
        let clip = Rect::from_min_max(pos2(-50.0, -10.0), pos2(5000.0, 3000.0));
        assert_eq!(
            scissor_rect(clip, 1.0, [800, 600]),
            Some(ScissorRect {
                x: 0,
                y: 0,
                width: 800,
                height: 600
            })
        );
        let right_edge = Rect::from_min_max(pos2(790.0, 590.0), pos2(900.0, 700.0));
        assert_eq!(
            scissor_rect(right_edge, 1.0, [800, 600]),
            Some(ScissorRect {
                x: 790,
                y: 590,
                width: 10,
                height: 10
            })
        );
    }

    #[test]
    fn scissor_with_no_visible_area_is_skipped() {
        let off_screen = Rect::from_min_max(pos2(900.0, 10.0), pos2(1000.0, 50.0));
        assert_eq!(scissor_rect(off_screen, 1.0, [800, 600]), None);
        let empty = Rect::from_min_max(pos2(30.0, 30.0), pos2(30.0, 90.0));
        assert_eq!(scissor_rect(empty, 1.0, [800, 600]), None);
        let inverted = Rect::from_min_max(pos2(100.0, 100.0), pos2(50.0, 50.0));
        assert_eq!(scissor_rect(inverted, 1.0, [800, 600]), None);
        let nan = Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(f32::NAN, 10.0));
        assert_eq!(scissor_rect(nan, 1.0, [800, 600]), None);
        assert_eq!(scissor_rect(Rect::EVERYTHING, 1.0, [0, 0]), None);
    }

    #[test]
    fn sub_pixel_clip_rects_round_to_whole_pixels() {
        let clip = Rect::from_min_max(pos2(0.4, 0.4), pos2(10.6, 10.6));
        assert_eq!(
            scissor_rect(clip, 1.0, [100, 100]),
            Some(ScissorRect {
                x: 0,
                y: 0,
                width: 11,
                height: 11
            })
        );
    }

    #[test]
    fn clear_color_is_gamma_on_unorm_and_linear_on_srgb_targets() {
        let fill = Color32::from_rgb(255, 0, 128);
        let gamma = clear_color(fill, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!((gamma.r, gamma.g, gamma.a), (1.0, 0.0, 1.0));
        assert!((gamma.b - 128.0 / 255.0).abs() < 1e-9);
        let linear = clear_color(fill, wgpu::TextureFormat::Bgra8UnormSrgb);
        assert_eq!((linear.r, linear.g, linear.a), (1.0, 0.0, 1.0));
        assert!((linear.b - 0.2158605).abs() < 1e-6, "{}", linear.b);
    }

    #[test]
    fn buffer_capacity_grows_in_powers_of_two() {
        assert_eq!(grown_capacity(0), MIN_BUFFER_BYTES);
        assert_eq!(grown_capacity(MIN_BUFFER_BYTES), MIN_BUFFER_BYTES);
        assert_eq!(grown_capacity(MIN_BUFFER_BYTES + 1), MIN_BUFFER_BYTES * 2);
        assert_eq!(grown_capacity(1_000_000), 1 << 20);
    }

    #[test]
    fn image_bytes_are_rgba_in_row_order() {
        let image = egui::ColorImage::new(
            [2, 1],
            vec![
                Color32::from_rgba_premultiplied(1, 2, 3, 4),
                Color32::from_rgba_premultiplied(5, 6, 7, 8),
            ],
        );
        assert_eq!(
            rgba_bytes(&ImageData::Color(image.into())),
            vec![1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn texture_options_map_to_sampler_modes() {
        assert_eq!(
            filter_mode(TextureFilter::Nearest),
            wgpu::FilterMode::Nearest
        );
        assert_eq!(filter_mode(TextureFilter::Linear), wgpu::FilterMode::Linear);
        assert_eq!(
            address_mode(TextureWrapMode::Repeat),
            wgpu::AddressMode::Repeat
        );
        assert_eq!(
            address_mode(TextureWrapMode::ClampToEdge),
            wgpu::AddressMode::ClampToEdge
        );
        assert_eq!(
            address_mode(TextureWrapMode::MirroredRepeat),
            wgpu::AddressMode::MirrorRepeat
        );
    }
}
