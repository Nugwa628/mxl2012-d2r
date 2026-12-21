//! Compile-time embedded brand assets, PNG/ICO decoding and lazy egui texture upload.

use std::io::Cursor;

include!(concat!(env!("OUT_DIR"), "/embedded_brand_assets.rs"));

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const MAX_PNG_DIM: u32 = 8192;
const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;

pub fn active_embedded_assets(product_id: &str) -> EmbeddedBrandAssets {
    if product_id == EMBEDDED_BRAND_ASSETS.product_id {
        EMBEDDED_BRAND_ASSETS
    } else {
        EmbeddedBrandAssets::default()
    }
}

pub fn decode_png_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if bytes.is_empty() {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width == 0 || info.height == 0 || info.width > MAX_PNG_DIM || info.height > MAX_PNG_DIM
    {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    if buf_size == 0 || buf_size > MAX_PNG_BYTES {
        return None;
    }
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.width == 0 || info.height == 0 {
        return None;
    }
    let data = &buf[..info.buffer_size()];
    let pixel_count = (info.width as usize).checked_mul(info.height as usize)?;
    let expected_rgba = pixel_count.checked_mul(4)?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let (chunks, rem) = data.as_chunks::<3>();
            if !rem.is_empty() || chunks.len() != pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(expected_rgba);
            for &[r, g, b] in chunks {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if data.len() != pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(expected_rgba);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let (chunks, rem) = data.as_chunks::<2>();
            if !rem.is_empty() || chunks.len() != pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(expected_rgba);
            for &[g, a] in chunks {
                out.extend_from_slice(&[g, g, g, a]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };
    if rgba.len() != expected_rgba {
        return None;
    }
    Some((rgba, info.width, info.height))
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(bytes: &[u8], offset: usize) -> Option<i32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_ico_dib_rgba(payload: &[u8], entry_w: u32, entry_h: u32) -> Option<(Vec<u8>, u32, u32)> {
    let header_size = read_u32_le(payload, 0)? as usize;
    if header_size < 40 || header_size > payload.len() {
        return None;
    }
    let bi_width = read_i32_le(payload, 4)?;
    let bi_height = read_i32_le(payload, 8)?;
    let bit_count = read_u16_le(payload, 14)?;
    let compression = read_u32_le(payload, 16)?;
    let clr_used = read_u32_le(payload, 32)? as usize;

    if compression != 0 || (bit_count != 32 && bit_count != 24) {
        return None;
    }
    let width = if bi_width > 0 {
        bi_width as u32
    } else {
        entry_w
    };
    let top_down = bi_height < 0;
    let raw_h = bi_height.unsigned_abs();
    // ICO DIBs store twice the icon height to account for the XOR color mask plus AND mask.
    let height = if raw_h == entry_h.saturating_mul(2) {
        entry_h
    } else if raw_h >= 2 && raw_h.is_multiple_of(2) {
        raw_h / 2
    } else {
        raw_h
    };
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }

    let palette_bytes = clr_used.checked_mul(4)?;
    let pixel_offset = header_size.checked_add(palette_bytes)?;
    let bpp = usize::from(bit_count / 8);
    let xor_stride = (width as usize).checked_mul(bpp)?.div_ceil(4).checked_mul(4)?;
    let xor_bytes = xor_stride.checked_mul(height as usize)?;
    let xor_end = pixel_offset.checked_add(xor_bytes)?;
    if xor_end > payload.len() {
        return None;
    }
    let xor_data = &payload[pixel_offset..xor_end];

    let and_stride = (width as usize).div_ceil(32).checked_mul(4)?;
    let and_bytes = and_stride.checked_mul(height as usize)?;
    let and_data = xor_end
        .checked_add(and_bytes)
        .filter(|&end| end <= payload.len())
        .map(|end| &payload[xor_end..end]);

    let all_alpha_zero = bit_count == 32
        && (0..height as usize).all(|row| {
            let start = row * xor_stride;
            (0..width as usize).all(|x| xor_data[start + x * 4 + 3] == 0)
        });

    let mut rgba = vec![0u8; (width as usize).checked_mul(height as usize)?.checked_mul(4)?];
    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let src_row = &xor_data[src_y * xor_stride..src_y * xor_stride + xor_stride];
        let and_row = and_data.map(|a| &a[src_y * and_stride..src_y * and_stride + and_stride]);
        let dst_row = &mut rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
        for x in 0..width as usize {
            let masked = and_row.is_some_and(|row| ((row[x / 8] >> (7 - (x % 8))) & 1) != 0);
            let dst = &mut dst_row[x * 4..x * 4 + 4];
            if bit_count == 32 {
                let b = src_row[x * 4];
                let g = src_row[x * 4 + 1];
                let r = src_row[x * 4 + 2];
                let a = if all_alpha_zero && and_row.is_some() {
                    if masked { 0 } else { 255 }
                } else {
                    src_row[x * 4 + 3]
                };
                dst.copy_from_slice(&[r, g, b, a]);
            } else {
                let b = src_row[x * 3];
                let g = src_row[x * 3 + 1];
                let r = src_row[x * 3 + 2];
                let a = if masked { 0 } else { 255 };
                dst.copy_from_slice(&[r, g, b, a]);
            }
        }
    }
    Some((rgba, width, height))
}

pub fn decode_ico_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if bytes.len() < 6 {
        return None;
    }
    let reserved = read_u16_le(bytes, 0)?;
    let image_type = read_u16_le(bytes, 2)?;
    let count = usize::from(read_u16_le(bytes, 4)?);
    if reserved != 0 || image_type != 1 || count == 0 {
        return None;
    }
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if dir_end > bytes.len() {
        return None;
    }

    struct Entry<'a> {
        width: u32,
        height: u32,
        bit_count: u16,
        is_png: bool,
        payload: &'a [u8],
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 6 + i * 16;
        let width = match bytes[base] {
            0 => 256,
            v => u32::from(v),
        };
        let height = match bytes[base + 1] {
            0 => 256,
            v => u32::from(v),
        };
        let bit_count = read_u16_le(bytes, base + 6)?;
        let size = read_u32_le(bytes, base + 8)? as usize;
        let offset = read_u32_le(bytes, base + 12)? as usize;
        let Some(end) = offset.checked_add(size) else {
            continue;
        };
        let Some(payload) = bytes.get(offset..end) else {
            continue;
        };
        let is_png = payload.starts_with(&PNG_MAGIC);
        entries.push(Entry {
            width,
            height,
            bit_count,
            is_png,
            payload,
        });
    }

    entries.sort_by(|a, b| {
        let area_a = a.width.saturating_mul(a.height);
        let area_b = b.width.saturating_mul(b.height);
        (area_b, b.is_png, b.bit_count).cmp(&(area_a, a.is_png, a.bit_count))
    });

    for entry in entries {
        let decoded = if entry.is_png {
            decode_png_rgba(entry.payload)
        } else {
            decode_ico_dib_rgba(entry.payload, entry.width, entry.height)
        };
        if decoded.is_some() {
            return decoded;
        }
    }
    None
}

#[derive(Default)]
pub struct BrandTextures {
    pub background: Option<egui::TextureHandle>,
    pub panel: Option<egui::TextureHandle>,
    loaded: bool,
}

impl BrandTextures {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ensure_loaded(&mut self, ctx: &egui::Context, assets: &EmbeddedBrandAssets) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if let Some(bytes) = assets.background_png {
            if let Some((rgba, w, h)) = decode_png_rgba(bytes) {
                let image =
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.background = Some(ctx.load_texture(
                    "brand_background",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        if let Some(bytes) = assets.panel_png {
            if let Some((rgba, w, h)) = decode_png_rgba(bytes) {
                let image =
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.panel =
                    Some(ctx.load_texture("brand_panel", image, egui::TextureOptions::LINEAR));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(color: png::ColorType, width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(pixels).unwrap();
        }
        out
    }

    fn build_ico(entries: &[(u8, u8, u16, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let mut offset = 6 + entries.len() * 16;
        for &(w, h, bpp, payload) in entries {
            out.push(w);
            out.push(h);
            out.push(0);
            out.push(0);
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&bpp.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += payload.len();
        }
        for &(_, _, _, payload) in entries {
            out.extend_from_slice(payload);
        }
        out
    }

    #[test]
    fn decodes_rgb_and_rgba_pngs() {
        let rgb_png = encode_png(png::ColorType::Rgb, 2, 1, &[10, 20, 30, 40, 50, 60]);
        let (rgba, w, h) = decode_png_rgba(&rgb_png).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, vec![10, 20, 30, 255, 40, 50, 60, 255]);

        let rgba_png = encode_png(
            png::ColorType::Rgba,
            1,
            2,
            &[1, 2, 3, 128, 4, 5, 6, 200],
        );
        let (rgba, w, h) = decode_png_rgba(&rgba_png).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(rgba, vec![1, 2, 3, 128, 4, 5, 6, 200]);
    }

    #[test]
    fn decodes_ico_with_embedded_png_entry() {
        let small_png = encode_png(png::ColorType::Rgba, 1, 1, &[9, 9, 9, 255]);
        let big_png = encode_png(
            png::ColorType::Rgba,
            2,
            2,
            &[
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 128,
            ],
        );
        let ico = build_ico(&[(1, 1, 32, &small_png), (2, 2, 32, &big_png)]);
        let (rgba, w, h) = decode_ico_rgba(&ico).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(
            rgba,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 128
            ]
        );
    }

    #[test]
    fn decodes_ico_with_32bpp_dib_entry() {
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&4i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&16u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        // Bottom row (y = 1) first in BGRA, then top row (y = 0).
        dib.extend_from_slice(&[3, 2, 1, 200, 6, 5, 4, 210]);
        dib.extend_from_slice(&[9, 8, 7, 220, 12, 11, 10, 230]);
        let ico = build_ico(&[(2, 2, 32, &dib)]);

        let (rgba, w, h) = decode_ico_rgba(&ico).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(
            rgba,
            vec![7, 8, 9, 220, 10, 11, 12, 230, 1, 2, 3, 200, 4, 5, 6, 210]
        );
    }

    #[test]
    fn empty_and_corrupt_bytes_return_none() {
        assert!(decode_png_rgba(&[]).is_none());
        assert!(decode_png_rgba(b"not a png").is_none());
        assert!(decode_ico_rgba(&[]).is_none());
        assert!(decode_ico_rgba(&[0, 0, 1, 0, 1, 0, 16, 16]).is_none());
        assert!(decode_ico_rgba(b"garbage bytes for ico").is_none());
    }

    #[test]
    fn decodes_grayscale_pngs_and_24bpp_ico_with_and_mask() {
        let gray = encode_png(png::ColorType::Grayscale, 2, 1, &[42, 200]);
        let (rgba, w, h) = decode_png_rgba(&gray).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, vec![42, 42, 42, 255, 200, 200, 200, 255]);

        let ga = encode_png(png::ColorType::GrayscaleAlpha, 1, 1, &[90, 120]);
        let (rgba, w, h) = decode_png_rgba(&ga).unwrap();
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![90, 90, 90, 120]);

        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&8u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        // 2x1 24bpp BGR row padded to 8 bytes: pixel 0 = (R=10, G=20, B=30), pixel 1 = (R=40, G=50, B=60).
        dib.extend_from_slice(&[30, 20, 10, 60, 50, 40, 0, 0]);
        // AND mask: pixel 0 opaque (0), pixel 1 transparent (1) -> 0b0100_0000 = 0x40.
        dib.extend_from_slice(&[0x40, 0, 0, 0]);
        let ico = build_ico(&[(2, 1, 24, &dib)]);

        let (rgba, w, h) = decode_ico_rgba(&ico).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, vec![10, 20, 30, 255, 40, 50, 60, 0]);
    }

    #[test]
    fn brand_textures_load_once_from_embedded_pngs() {
        let bg_png = Box::leak(encode_png(png::ColorType::Rgb, 2, 2, &[12; 12]).into_boxed_slice());
        let panel_png =
            Box::leak(encode_png(png::ColorType::Rgba, 1, 1, &[5, 6, 7, 255]).into_boxed_slice());
        let assets = EmbeddedBrandAssets {
            product_id: "example-mod",
            background_png: Some(bg_png),
            panel_png: Some(panel_png),
            title_font: None,
            body_font: None,
            icon_ico: None,
        };
        let ctx = egui::Context::default();
        let mut textures = BrandTextures::new();
        textures.ensure_loaded(&ctx, &assets);
        assert_eq!(textures.background.as_ref().unwrap().size(), [2, 2]);
        assert_eq!(textures.panel.as_ref().unwrap().size(), [1, 1]);
    }

    fn crc32_ieee(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let crc_start = out.len();
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        let crc = crc32_ieee(&out[crc_start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    fn crafted_png_header(width: u32, height: u32) -> Vec<u8> {
        let mut out = PNG_MAGIC.to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        push_png_chunk(&mut out, b"IHDR", &ihdr);
        push_png_chunk(&mut out, b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        push_png_chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn oversized_png_headers_return_none_without_allocating() {
        let giant_dim = crafted_png_header(1_000_000, 1_000_000);
        let reader = png::Decoder::new(Cursor::new(&giant_dim))
            .read_info()
            .expect("crafted IHDR should parse cleanly");
        assert_eq!((reader.info().width, reader.info().height), (1_000_000, 1_000_000));
        assert!(decode_png_rgba(&giant_dim).is_none());

        let over_byte_cap = crafted_png_header(5000, 5000);
        assert!(decode_png_rgba(&over_byte_cap).is_none());
    }

    #[test]
    fn active_assets_match_embedded_product_id() {
        let active = active_embedded_assets(EMBEDDED_BRAND_ASSETS.product_id);
        assert_eq!(active.product_id, EMBEDDED_BRAND_ASSETS.product_id);
        let other = active_embedded_assets("some-other-product-id");
        assert!(other.product_id.is_empty());
        assert!(other.background_png.is_none());
        assert!(other.panel_png.is_none());
        assert!(other.title_font.is_none());
        assert!(other.body_font.is_none());
        assert!(other.icon_ico.is_none());
    }
}
