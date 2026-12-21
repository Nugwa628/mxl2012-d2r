//! `--snapshot FILE`: render the start-up state offscreen to PNG (spec 11.2).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use launcher_core::error::{Error, Result};

use crate::host::backends;
use crate::painter::{clear_color, PaintTarget, Painter};
use crate::UiApp;

/// Frames laid out before the one that is painted, so fonts and sizes settle.
const SETTLE_FRAMES: u32 = 3;
const MAX_FRAMES: u32 = 8;
const FRAME_STEP_SECONDS: f64 = 0.1;
/// Not an sRGB format: the painter then writes egui's gamma values, which is what a PNG holds.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn gfx_error(what: &str, err: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("snapshot {what}: {err}"))
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Gpu {
    fn new() -> Result<Self> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends();
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| gfx_error("graphics adapter", e))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("launcher snapshot"),
            ..Default::default()
        }))
        .map_err(|e| gfx_error("graphics device", e))?;
        Ok(Self { device, queue })
    }
}

/// Row pitch wgpu requires for texture-to-buffer copies.
fn padded_row_bytes(width: u32) -> u32 {
    let unpadded = width * 4;
    unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// Drop the row padding of a mapped copy buffer.
fn unpad_rows(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    let pitch = padded_row_bytes(width) as usize;
    let row = width as usize * 4;
    let mut rgba = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        rgba.extend_from_slice(&data[y * pitch..y * pitch + row]);
    }
    rgba
}

fn write_png(path: &Path, rgba: &[u8], width: u32, height: u32) -> Result<()> {
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| gfx_error("png header", e))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| gfx_error("png data", e))?;
    writer.finish().map_err(|e| gfx_error("png finish", e))
}

pub fn render_snapshot(app: &mut dyn UiApp, out: &Path) -> Result<()> {
    let (width, height) = app.initial_size();
    let (width, height) = (width.max(1), height.max(1));
    let gpu = Gpu::new()?;
    let mut painter = Painter::new(&gpu.device, TARGET_FORMAT);
    let ctx = egui::Context::default();
    let screen =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));

    let mut last = None;
    for frame in 0..MAX_FRAMES {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(f64::from(frame) * FRAME_STEP_SECONDS),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| app.update(ui.ctx()));
        painter.set_textures(&gpu.device, &gpu.queue, &mut output.textures_delta);
        let settled = frame + 1 >= SETTLE_FRAMES
            && output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_none_or(|v| !v.repaint_delay.is_zero());
        let paint_now = settled || frame + 1 == MAX_FRAMES;
        if paint_now {
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            last = Some((primitives, output.textures_delta));
            break;
        }
        painter.free_textures(&mut output.textures_delta);
    }
    let Some((primitives, mut textures_delta)) = last else {
        return Err(gfx_error("frame", "no frame was produced"));
    };

    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("launcher snapshot target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let pitch = padded_row_bytes(width);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("launcher snapshot readback"),
        size: u64::from(pitch) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("launcher snapshot"),
        });
    let clear = clear_color(ctx.global_style().visuals.panel_fill, TARGET_FORMAT);
    let paint_target = PaintTarget {
        view: &view,
        size_px: [width, height],
        pixels_per_point: 1.0,
        clear,
    };
    painter.paint(
        &gpu.device,
        &gpu.queue,
        &mut encoder,
        &paint_target,
        &primitives,
    );
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    painter.free_textures(&mut textures_delta);

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| gfx_error("readback wait", e))?;
    rx.recv()
        .map_err(|e| gfx_error("readback", e))?
        .map_err(|e| gfx_error("readback map", e))?;
    let rgba = {
        let data = slice
            .get_mapped_range()
            .map_err(|e| gfx_error("readback range", e))?;
        unpad_rows(&data, width, height)
    };
    readback.unmap();
    write_png(out, &rgba, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_pitch_is_padded_to_the_copy_alignment() {
        assert_eq!(padded_row_bytes(64), 256);
        assert_eq!(padded_row_bytes(65), 512);
        assert_eq!(padded_row_bytes(960), 3840);
        assert_eq!(padded_row_bytes(1), 256);
    }

    #[test]
    fn unpadding_keeps_only_the_pixel_bytes_of_each_row() {
        let pitch = padded_row_bytes(2) as usize;
        let mut data = vec![0u8; pitch * 2];
        data[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        data[pitch..pitch + 8].copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(unpad_rows(&data, 2, 2), (1..=16).collect::<Vec<u8>>());
    }

    #[test]
    fn png_round_trips_the_rgba_bytes() {
        let dir = std::env::temp_dir().join(format!("launcher-gui-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.png");
        let rgba: Vec<u8> = (0..2 * 3 * 4).map(|i| i as u8).collect();
        write_png(&path, &rgba, 2, 3).unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (2, 3, png::ColorType::Rgba)
        );
        assert_eq!(&buf[..info.buffer_size()], &rgba[..]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct Label;

    impl UiApp for Label {
        fn title(&self) -> String {
            "t".into()
        }

        fn update(&mut self, ctx: &egui::Context) {
            egui::Area::new(egui::Id::new("t")).show(ctx, |ui| {
                ui.heading("snapshot");
            });
        }

        fn is_busy(&self) -> bool {
            false
        }

        fn wants_close(&self) -> bool {
            false
        }

        fn initial_size(&self) -> (u32, u32) {
            (320, 180)
        }
    }

    #[test]
    fn snapshot_renders_a_png_when_an_adapter_exists() {
        if Gpu::new().is_err() {
            eprintln!("no graphics adapter here: snapshot render skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("launcher-gui-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("snap.png");
        render_snapshot(&mut Label, &path).unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (320, 180));
        let pixels = &buf[..info.buffer_size()];
        assert!(
            pixels.chunks(4).all(|p| p[3] == 255),
            "snapshot has transparent pixels"
        );
        assert!(
            pixels.chunks(4).any(|p| p[..3] != pixels[..3]),
            "snapshot is one flat color: nothing was painted"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
