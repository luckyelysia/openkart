use crate::Result;

pub fn decode_dxt(bytes: &[u8], width: usize, height: usize, format: &str) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err("DXT dimensions must be positive".into());
    }
    let block = if format == "DXT1" { 8 } else { 16 };
    let expected = width
        .div_ceil(4)
        .checked_mul(height.div_ceil(4))
        .and_then(|n| n.checked_mul(block))
        .ok_or("DXT dimensions overflow")?;
    if bytes.len() != expected {
        return Err("DXT mip length mismatch".into());
    }
    let size = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n <= 512 * 1024 * 1024)
        .ok_or("DXT decoded size limit")?;
    let mut out = vec![0; size];
    let mut offset = 0;
    for y in (0..height).step_by(4) {
        for x in (0..width).step_by(4) {
            let c = offset + block - 8;
            let a = u16::from_le_bytes([bytes[c], bytes[c + 1]]);
            let b = u16::from_le_bytes([bytes[c + 2], bytes[c + 3]]);
            let mut colors = [[0u8; 4]; 4];
            for (i, value) in [a, b].into_iter().enumerate() {
                let r = (value >> 11) as u8;
                let g = ((value >> 5) & 63) as u8;
                let blue = (value & 31) as u8;
                colors[i] = [
                    (r << 3) | (r >> 2),
                    (g << 2) | (g >> 4),
                    (blue << 3) | (blue >> 2),
                    255,
                ]
            }
            let transparent = format == "DXT1" && a <= b;
            let divisor = if transparent { 2 } else { 3 };
            let [first, second, ..] = colors;
            for (i, &channel) in first[..3].iter().enumerate() {
                let left = channel as u16;
                let right = second[i] as u16;
                colors[2][i] = (((divisor - 1) * left + right) / divisor) as u8;
                colors[3][i] = if transparent {
                    0
                } else {
                    ((left + 2 * right) / 3) as u8
                }
            }
            colors[2][3] = 255;
            colors[3][3] = if transparent { 0 } else { 255 };
            let mut alpha = [255u8; 16];
            if format != "DXT1" {
                if format == "DXT3" {
                    for i in 0..16 {
                        alpha[i] = ((bytes[offset + i / 2] >> ((i & 1) * 4)) & 15) * 17
                    }
                } else {
                    let a = bytes[offset] as u16;
                    let b = bytes[offset + 1] as u16;
                    let steps = if a > b { 7 } else { 5 };
                    let mut palette = [0u8; 8];
                    palette[0] = a as u8;
                    palette[1] = b as u8;
                    palette[7] = 255;
                    for i in 1..steps {
                        palette[i + 1] =
                            (((steps - i) as u16 * a + i as u16 * b) / steps as u16) as u8
                    }
                    for half in 0..2 {
                        let start = offset + 2 + half * 3;
                        let mut bits = bytes[start] as u32
                            | ((bytes[start + 1] as u32) << 8)
                            | ((bytes[start + 2] as u32) << 16);
                        for i in 0..8 {
                            alpha[half * 8 + i] = palette[(bits & 7) as usize];
                            bits >>= 3
                        }
                    }
                }
            }
            let indices = u32::from_le_bytes(bytes[c + 4..c + 8].try_into().unwrap());
            for row in 0..4.min(height - y) {
                for col in 0..4.min(width - x) {
                    let pixel = row * 4 + col;
                    let color = colors[((indices >> (pixel * 2)) & 3) as usize];
                    let target = ((y + row) * width + x + col) * 4;
                    out[target..target + 3].copy_from_slice(&color[..3]);
                    out[target + 3] = color[3] & alpha[pixel]
                }
            }
            offset += block;
        }
    }
    Ok(out)
}

fn png_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0xffffffffu32;
    for b in bytes {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 }
        }
    }
    crc ^ 0xffffffff
}

fn png_pass(
    data: &[u8],
    offset: &mut usize,
    width: usize,
    height: usize,
    channels: usize,
) -> Result<Vec<u8>> {
    let stride = width.checked_mul(channels).ok_or("PNG stride overflow")?;
    let length = (stride + 1)
        .checked_mul(height)
        .ok_or("PNG pass overflow")?;
    let stop = offset.checked_add(length).ok_or("PNG offset overflow")?;
    if stop > data.len() {
        return Err("PNG inflated pass truncated".into());
    }
    let mut pixels = vec![0u8; stride * height];
    for y in 0..height {
        let row = *offset + y * (stride + 1);
        let filter = data[row];
        if filter > 4 {
            return Err("unsupported PNG filter".into());
        }
        for x in 0..stride {
            let i = y * stride + x;
            let left = if x >= channels {
                pixels[i - channels] as i32
            } else {
                0
            };
            let up = if y > 0 { pixels[i - stride] as i32 } else { 0 };
            let corner = if y > 0 && x >= channels {
                pixels[i - stride - channels] as i32
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                _ => {
                    let p = left + up - corner;
                    let a = (p - left).abs();
                    let b = (p - up).abs();
                    let c = (p - corner).abs();
                    if a <= b && a <= c {
                        left
                    } else if b <= c {
                        up
                    } else {
                        corner
                    }
                }
            };
            pixels[i] = (data[row + 1 + x] as i32 + predictor) as u8
        }
    }
    *offset = stop;
    Ok(pixels)
}

pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    use std::io::Read;
    if bytes.len() < 33 || !bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return Err("resource is not PNG".into());
    }
    let mut offset = 8usize;
    let mut width = 0;
    let mut height = 0;
    let mut color = 0;
    let mut interlace = 0;
    let mut header = false;
    let mut transparent_rgb = None;
    let mut saw_idat = false;
    let mut end = false;
    let mut chunks = Vec::new();
    while offset + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let stop = offset
            .checked_add(8)
            .and_then(|n| n.checked_add(len))
            .ok_or("PNG chunk overflow")?;
        if stop + 4 > bytes.len() {
            return Err("PNG chunk truncated".into());
        }
        let kind = &bytes[offset + 4..offset + 8];
        let data = &bytes[offset + 8..stop];
        let crc = u32::from_be_bytes(bytes[stop..stop + 4].try_into().unwrap());
        if png_crc(&bytes[offset + 4..stop]) != crc {
            return Err("PNG CRC mismatch".into());
        }
        match kind {
            b"IHDR" => {
                if header || len != 13 {
                    return Err("invalid PNG IHDR".into());
                }
                width = u32::from_be_bytes(data[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
                color = data[9];
                interlace = data[12];
                if width == 0
                    || height == 0
                    || data[8] != 8
                    || (color != 2 && color != 6)
                    || data[10] != 0
                    || data[11] != 0
                    || interlace > 1
                {
                    return Err("PNG must be RGB8/RGBA8 none/Adam7".into());
                }
                header = true
            }
            b"tRNS" => {
                if color != 2 || transparent_rgb.is_some() || saw_idat {
                    return Err("unexpected PNG tRNS".into());
                }
                // Each RGB8 sample occupies a big-endian 16-bit field.
                let [0, r, 0, g, 0, b] = data else {
                    return Err("invalid PNG RGB8 tRNS".into());
                };
                transparent_rgb = Some([*r, *g, *b]);
            }
            b"IDAT" => {
                if !header {
                    return Err("PNG IDAT before IHDR".into());
                }
                saw_idat = true;
                chunks.extend_from_slice(data)
            }
            b"IEND" => {
                end = true;
                break;
            }
            _ => (),
        };
        offset = stop + 4
    }
    if !header || !end || chunks.is_empty() {
        return Err("PNG missing IHDR/IDAT/IEND".into());
    }
    let channels = if color == 6 { 4 } else { 3 };
    let pixel_count = width.checked_mul(height).ok_or("PNG decoded size limit")?;
    let source_size = pixel_count
        .checked_mul(channels)
        .ok_or("PNG decoded size limit")?;
    let rgba_size = pixel_count
        .checked_mul(4)
        .filter(|n| *n <= 512 * 1024 * 1024)
        .ok_or("PNG decoded size limit")?;
    let max_inflated = source_size
        .checked_add(height * 7)
        .and_then(|n| n.checked_add(1))
        .ok_or("PNG inflated limit")?;
    let mut inflated = Vec::new();
    flate2::read::ZlibDecoder::new(chunks.as_slice())
        .take(max_inflated as u64)
        .read_to_end(&mut inflated)
        .map_err(|e| format!("PNG inflate: {e}"))?;
    let mut cursor = 0;
    let pixels = if interlace == 0 {
        png_pass(&inflated, &mut cursor, width, height, channels)?
    } else {
        let mut pixels = vec![0; source_size];
        for (x0, y0, dx, dy) in [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ] {
            let w = if x0 >= width {
                0
            } else {
                (width - x0).div_ceil(dx)
            };
            let h = if y0 >= height {
                0
            } else {
                (height - y0).div_ceil(dy)
            };
            if w == 0 || h == 0 {
                continue;
            }
            let pass = png_pass(&inflated, &mut cursor, w, h, channels)?;
            for y in 0..h {
                for x in 0..w {
                    let source = (y * w + x) * channels;
                    let target = ((y0 + y * dy) * width + x0 + x * dx) * channels;
                    pixels[target..target + channels]
                        .copy_from_slice(&pass[source..source + channels])
                }
            }
        }
        pixels
    };
    if cursor != inflated.len() {
        return Err("PNG inflated size mismatch".into());
    }
    if channels == 3 {
        let mut rgba = Vec::with_capacity(rgba_size);
        for &[r, g, b] in pixels.as_chunks::<3>().0 {
            let alpha = if transparent_rgb == Some([r, g, b]) {
                0
            } else {
                255
            };
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
        return Ok((width as u32, height as u32, rgba));
    }
    Ok((width as u32, height as u32, pixels))
}

#[test]
fn aq_pixel_dxt1_interpolation() {
    // Select palette entries 2 and 3 with the same endpoints in both orders.
    let transparent = [0x1f, 0, 0x20, 0xf8, 0x0e, 0, 0, 0];
    let opaque = [0x20, 0xf8, 0x1f, 0, 0x0e, 0, 0, 0];
    assert_eq!(
        decode_dxt(&transparent, 2, 1, "DXT1").unwrap(),
        [127, 2, 127, 255, 0, 0, 0, 0]
    );
    assert_eq!(
        decode_dxt(&opaque, 2, 1, "DXT1").unwrap(),
        [170, 2, 85, 255, 85, 1, 170, 255]
    );
}

#[cfg(test)]
mod png_tests {
    use super::{decode_png, png_crc};
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;

    const KEY: &[u8] = &[0, 17, 0, 128, 0, 255];
    const RGB: &[u8] = &[0, 17, 128, 255, 17, 128, 254];

    fn compress(rows: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(rows).unwrap();
        encoder.finish().unwrap()
    }

    fn png(
        width: u32,
        height: u32,
        color: u8,
        interlace: u8,
        chunks: &[(&[u8; 4], &[u8])],
    ) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = bytes.len();
            bytes.extend_from_slice(kind);
            bytes.extend_from_slice(data);
            bytes.extend_from_slice(&png_crc(&bytes[start..]).to_be_bytes());
        };
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, color, 0, 0, interlace]);
        chunk(b"IHDR", &header);
        for (kind, data) in chunks {
            chunk(kind, data);
        }
        chunk(b"IEND", &[]);
        bytes
    }

    #[test]
    fn at07_rgb_checks_rgba_budget_before_inflate() {
        // 432 MiB RGB becomes 576 MiB RGBA. Invalid zlib data must never be read.
        let bytes = png(12288, 12288, 2, 0, &[(b"IDAT", &[0, 0])]);
        assert_eq!(decode_png(&bytes).unwrap_err(), "PNG decoded size limit");
    }

    #[test]
    fn at07_rgb_transparency_matches_all_three_channels() {
        let bytes = png(2, 1, 2, 0, &[(b"tRNS", KEY), (b"IDAT", &compress(RGB))]);
        assert_eq!(
            decode_png(&bytes).unwrap().2,
            [17, 128, 255, 0, 17, 128, 254, 255]
        );
    }

    #[test]
    fn at07_adam7_rgb_applies_transparency_across_passes() {
        // A 2x1 image has one pixel each in passes 1 and 6.
        let idat = compress(&[0, 17, 129, 255, 0, 17, 128, 255]);
        let bytes = png(2, 1, 2, 1, &[(b"tRNS", KEY), (b"IDAT", &idat)]);
        assert_eq!(
            decode_png(&bytes).unwrap().2,
            [17, 129, 255, 255, 17, 128, 255, 0]
        );
    }

    #[test]
    fn at07_without_trns_rgb_is_opaque_and_rgba_keeps_alpha() {
        let rgb = png(2, 1, 2, 0, &[(b"IDAT", &compress(RGB))]);
        assert_eq!(
            decode_png(&rgb).unwrap().2,
            [17, 128, 255, 255, 17, 128, 254, 255]
        );
        let rows = [0, 17, 128, 255, 31, 17, 128, 254, 0];
        let rgba = png(2, 1, 6, 0, &[(b"IDAT", &compress(&rows))]);
        assert_eq!(decode_png(&rgba).unwrap().2, &rows[1..]);
    }

    #[test]
    fn at07_rejects_invalid_rgb_transparency_samples() {
        let idat = compress(RGB);
        for key in [&KEY[..5], &[0; 7], &[1, 17, 0, 128, 0, 255]] {
            let bytes = png(2, 1, 2, 0, &[(b"tRNS", key), (b"IDAT", &idat)]);
            assert!(decode_png(&bytes).is_err(), "accepted {key:?}");
        }
    }

    #[test]
    fn at07_rejects_duplicate_trns() {
        let bytes = png(
            2,
            1,
            2,
            0,
            &[(b"tRNS", KEY), (b"tRNS", KEY), (b"IDAT", &compress(RGB))],
        );
        assert!(decode_png(&bytes).is_err());
    }

    #[test]
    fn at07_rejects_trns_after_any_idat() {
        let idat = compress(RGB);
        for split in [0, idat.len()] {
            let bytes = png(
                2,
                1,
                2,
                0,
                &[
                    (b"IDAT", &idat[..split]),
                    (b"tRNS", KEY),
                    (b"IDAT", &idat[split..]),
                ],
            );
            assert!(decode_png(&bytes).is_err(), "accepted at split {split}");
        }
    }

    #[test]
    fn at07_rejects_trns_on_rgba() {
        let bytes = png(
            1,
            1,
            6,
            0,
            &[(b"tRNS", KEY), (b"IDAT", &compress(&[0, 17, 128, 255, 31]))],
        );
        assert!(decode_png(&bytes).is_err());
    }
}
