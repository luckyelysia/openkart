//! DDS/TGA readers and immutable paint/edge pixel kernels.
//! Texture leases and GPU upload stay with the platform.
use crate::Result;

fn word(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at + 4)
            .ok_or("Texture header truncated")?
            .try_into()
            .unwrap(),
    ))
}

fn size(width: usize, height: usize, channels: usize) -> Result<usize> {
    width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .filter(|n| *n > 0 && *n <= 512 * 1024 * 1024)
        .ok_or("Texture dimensions/budget invalid".into())
}

fn rgba_packet(width: usize, height: usize, pixels: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + pixels.len());
    out.extend_from_slice(&(width as u32).to_le_bytes());
    out.extend_from_slice(&(height as u32).to_le_bytes());
    out.extend(pixels);
    out
}

pub fn tga(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 18 {
        return Err("TGA header truncated".into());
    }
    let id = bytes[0] as usize;
    let cmap = bytes[1];
    let kind = bytes[2];
    let palette_first = u16::from_le_bytes([bytes[3], bytes[4]]) as usize;
    let palette_len = u16::from_le_bytes([bytes[5], bytes[6]]) as usize;
    let palette_bits = bytes[7];
    let width = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let height = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
    let bits = bytes[16];
    let origin = (bytes[17] & 48) >> 4;
    let output_len = size(width, height, 4)?;
    let indexed = kind == 1 || kind == 9;
    let grey = kind == 3 || kind == 11;
    let rle = kind == 9 || kind == 10 || kind == 11;
    if ![1, 2, 3, 9, 10, 11].contains(&kind) || ![8, 16, 24, 32].contains(&bits) {
        return Err("Unsupported TGA type/pixel size".into());
    }
    if indexed {
        if cmap != 1
            || palette_len == 0
            || palette_first + palette_len > 256
            || palette_bits != 24
            || bits != 8
        {
            return Err("Unsupported indexed TGA palette".into());
        }
    } else if cmap != 0 {
        return Err("Unexpected TGA palette".into());
    }
    if grey && bits != 8 && bits != 16 {
        return Err("Unsupported grey TGA pixel size".into());
    }
    let mut at = 18usize.checked_add(id).ok_or("TGA identifier overflow")?;
    if at > bytes.len() {
        return Err("TGA identifier truncated".into());
    }
    let palette = if indexed {
        let n = palette_len * 3;
        let p = bytes.get(at..at + n).ok_or("TGA palette truncated")?;
        at += n;
        p.as_chunks::<3>().0
    } else {
        &[]
    };
    let channels = (bits / 8) as usize;
    let count = size(width, height, channels)?;
    let mut raw = Vec::with_capacity(count);
    if rle {
        while raw.len() < count {
            let run = *bytes.get(at).ok_or("TGA RLE header truncated")?;
            at += 1;
            let n = ((run & 127) as usize + 1) * channels;
            if raw.len() + n > count {
                return Err("TGA RLE exceeds image".into());
            }
            if run & 128 != 0 {
                let pixel = bytes
                    .get(at..at + channels)
                    .ok_or("TGA RLE pixel truncated")?;
                at += channels;
                for _ in 0..n / channels {
                    raw.extend_from_slice(pixel)
                }
            } else {
                raw.extend_from_slice(bytes.get(at..at + n).ok_or("TGA raw run truncated")?);
                at += n;
            }
        }
    } else {
        raw.extend_from_slice(bytes.get(at..at + count).ok_or("TGA pixels truncated")?)
    }
    let mut out = vec![0u8; output_len];
    for (i, p) in raw.chunks_exact(channels).enumerate() {
        let x = if origin & 1 != 0 {
            width - 1 - i % width
        } else {
            i % width
        };
        let y = if origin < 2 {
            height - 1 - i / width
        } else {
            i / width
        };
        let target = (y * width + x) * 4;
        let color = if indexed {
            let &[b, g, r] = (p[0] as usize)
                .checked_sub(palette_first)
                .and_then(|index| palette.get(index))
                .ok_or("TGA palette index out of range")?;
            [r, g, b, 255]
        } else if grey {
            [p[0], p[0], p[0], if bits == 16 { p[1] } else { 255 }]
        } else {
            match bits {
                16 => {
                    let word = u16::from_le_bytes([p[0], p[1]]);
                    [
                        ((word & 31744) >> 7) as u8,
                        ((word & 992) >> 2) as u8,
                        ((word & 31) << 3) as u8,
                        if word & 32768 != 0 { 0 } else { 255 },
                    ]
                }
                24 => [p[2], p[1], p[0], 255],
                32 => [p[2], p[1], p[0], p[3]],
                _ => return Err("Unsupported TGA color pixel size".into()),
            }
        };
        out[target..target + 4].copy_from_slice(&color)
    }
    Ok(rgba_packet(width, height, out))
}

#[cfg(test)]
mod tga_tests {
    use super::tga;

    fn indexed(kind: u8, first: u16, palette: &[[u8; 3]], index: u8) -> Vec<u8> {
        let mut bytes = vec![0; 18];
        bytes[1] = 1;
        bytes[2] = kind;
        bytes[3..5].copy_from_slice(&first.to_le_bytes());
        bytes[5..7].copy_from_slice(&(palette.len() as u16).to_le_bytes());
        bytes[7] = 24;
        bytes[12] = 1;
        bytes[14] = 1;
        bytes[16] = 8;
        bytes.extend_from_slice(palette.as_flattened());
        if kind == 9 {
            bytes.push(0x80);
        }
        bytes.push(index);
        bytes
    }

    #[test]
    fn at06_single_entry_at_nonzero_first_index() {
        for kind in [1, 9] {
            for first in [1, 255] {
                let bytes = indexed(kind, first, &[[0, 0, 255]], first as u8);
                assert_eq!(
                    tga(&bytes).unwrap(),
                    [1, 0, 0, 0, 1, 0, 0, 0, 255, 0, 0, 255]
                );
            }
        }
    }

    #[test]
    fn at06_palette_endpoints() {
        let palette = [[1, 2, 3], [4, 5, 6]];
        for kind in [1, 9] {
            for (index, rgba) in [(1, [3, 2, 1, 255]), (2, [6, 5, 4, 255])] {
                let bytes = indexed(kind, 1, &palette, index);
                assert_eq!(&tga(&bytes).unwrap()[8..], &rgba);
            }
        }
    }

    #[test]
    fn at06_rejects_indices_outside_palette() {
        for kind in [1, 9] {
            for index in [0, 3] {
                assert!(tga(&indexed(kind, 1, &[[1, 2, 3]; 2], index)).is_err());
            }
        }
    }

    #[test]
    fn at06_rejects_empty_or_unaddressable_palette() {
        for kind in [1, 9] {
            assert!(tga(&indexed(kind, 0, &[], 0)).is_err());
            assert!(tga(&indexed(kind, 255, &[[1, 2, 3]; 2], 255)).is_err());
            assert!(tga(&indexed(kind, 256, &[[1, 2, 3]], 0)).is_err());
        }
    }

    #[test]
    fn at06_rejects_truncated_palette_or_pixels() {
        for kind in [1, 9] {
            let bytes = indexed(kind, 1, &[[1, 2, 3]], 1);
            for end in 18..bytes.len() {
                assert!(tga(&bytes[..end]).is_err());
            }
        }
    }

    #[test]
    fn at06_zero_based_full_palette_respects_origin_bits() {
        let mut palette = [[0; 3]; 256];
        palette[255] = [1, 2, 3];
        for kind in [1, 9] {
            let mut bytes = indexed(kind, 0, &palette, 255);
            bytes[12] = 2;
            bytes[14] = 2;
            if kind == 9 {
                bytes[18 + 256 * 3] = 3; // Four raw indices.
            }
            bytes.extend_from_slice(&[0; 3]);
            for (origin, corner) in [(0, 2), (16, 3), (32, 0), (48, 1)] {
                bytes[17] = origin;
                let mut expected = [[0, 0, 0, 255]; 4];
                expected[corner] = [3, 2, 1, 255];
                assert_eq!(&tga(&bytes).unwrap()[8..], expected.as_flattened());
            }
        }
    }
}

fn dds_take<'a>(bytes: &'a [u8], at: &mut usize, len: usize) -> Result<&'a [u8]> {
    let end = at.checked_add(len).ok_or("DDS offset overflow")?;
    let data = bytes.get(*at..end).ok_or("DDS data truncated")?;
    *at = end;
    Ok(data)
}

fn dds_packet_len(levels: usize, payload: usize) -> Result<usize> {
    levels
        .checked_mul(12)
        .and_then(|n| n.checked_add(24))
        .and_then(|n| n.checked_add(payload))
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or("DDS packet too large".into())
}

pub fn dds(bytes: &[u8]) -> Result<Vec<u8>> {
    // dwSize excludes the magic and may include extra bytes after the base header.
    let header_len = word(bytes, 4)? as usize;
    if header_len < 124 || word(bytes, 0)? != 0x20534444 {
        return Err("Invalid DDS header/magic".into());
    }
    let mut at = 4;
    dds_take(bytes, &mut at, header_len)?;
    let width = word(bytes, 16)? as usize;
    let height = word(bytes, 12)? as usize;
    size(width, height, 4)?;
    let code = word(bytes, 84)?;
    let (kind, block, channels) = match code {
        0x31545844 => (1, 8, 0),
        0x33545844 => (2, 16, 0),
        0x35545844 => (3, 16, 0),
        0x31435445 => (4, 8, 0),
        0x30315844 => {
            let dxgi = word(dds_take(bytes, &mut at, 20)?, 0)?;
            match dxgi {
                96 => (5, 16, 0),
                95 => (6, 16, 0),
                _ => return Err("Unsupported DDS DXGI format".into()),
            }
        }
        _ => {
            let bits = word(bytes, 88)?;
            let r = word(bytes, 92)?;
            let g = word(bytes, 96)?;
            let b = word(bytes, 100)?;
            let a = word(bytes, 104)?;
            if r & 0xff0000 != 0
                && g & 0xff00 != 0
                && b & 0xff != 0
                && ((bits == 32 && a & 0xff000000 != 0) || bits == 24)
            {
                (0, 0, (bits / 8) as usize)
            } else {
                return Err("Unsupported DDS FourCC/channel masks".into());
            }
        }
    };
    let count = if word(bytes, 8)? & 0x20000 != 0 {
        word(bytes, 28)?.max(1) as usize
    } else {
        1
    };
    if count > 32 {
        return Err("DDS mip count budget".into());
    }
    let caps = word(bytes, 112)?;
    let cube = caps & 512 != 0;
    if cube
        && caps & (1024 | 2048 | 4096 | 8192 | 16384 | 32768)
            != (1024 | 2048 | 4096 | 8192 | 16384 | 32768)
    {
        return Err("Incomplete DDS cubemap faces".into());
    }
    let faces = if cube { 6 } else { 1 };
    let level_count = count.checked_mul(faces).ok_or("DDS level count overflow")?;
    // Keep only borrowed slices (at most 6 * 32) until every face has been checked.
    let mut levels = Vec::with_capacity(level_count);
    let mut total = 0usize;
    for _ in 0..faces {
        let mut w = width;
        let mut h = height;
        for _ in 0..count {
            let n = if kind == 0 {
                size(w, h, channels)?
            } else {
                w.div_ceil(4)
                    .checked_mul(h.div_ceil(4))
                    .and_then(|n| n.checked_mul(block))
                    .ok_or("DDS mip overflow")?
            };
            let data = dds_take(bytes, &mut at, n)?;
            let len = if kind == 0 { size(w, h, 4)? } else { n };
            total = total.checked_add(len).ok_or("DDS payload overflow")?;
            levels.push((w as u32, h as u32, len as u32, data));
            w = (w >> 1).max(1);
            h = (h >> 1).max(1);
        }
    }
    let mut out = Vec::new();
    out.try_reserve_exact(dds_packet_len(level_count, total)?)
        .map_err(|_| "DDS packet allocation failed")?;
    for value in [
        kind,
        width as u32,
        height as u32,
        count as u32,
        faces as u32,
        levels.len() as u32,
    ] {
        out.extend_from_slice(&value.to_le_bytes())
    }
    for (w, h, len, _) in &levels {
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes())
    }
    for (_, _, _, data) in levels {
        if kind == 0 {
            for p in data.chunks_exact(channels) {
                out.extend_from_slice(&[p[2], p[1], p[0], if channels == 4 { p[3] } else { 255 }]);
            }
        } else {
            out.extend_from_slice(data);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod dds_tests {
    use super::{dds, dds_packet_len, dds_take};

    fn header(code: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..4].copy_from_slice(b"DDS ");
        bytes[4] = 124;
        bytes[12] = 1;
        bytes[16] = 1;
        bytes[76] = 32;
        bytes[84..88].copy_from_slice(&code);
        bytes
    }

    #[test]
    fn dds_rejects_pixels_inside_header_and_oversized_offsets() {
        let mut bytes = header([0; 4]);
        bytes[88] = 32;
        for i in [94, 97, 100, 107] {
            bytes[i] = 255;
        }
        bytes[124..].copy_from_slice(&[1, 2, 3, 4]);
        for len in [120u32, 123, 124, 125, u32::MAX] {
            bytes[4..8].copy_from_slice(&len.to_le_bytes());
            assert!(dds(&bytes).is_err());
        }
        bytes[4..8].copy_from_slice(&128u32.to_le_bytes());
        bytes.resize(132, 0);
        bytes.extend_from_slice(&[5, 6, 7, 8]);
        assert_eq!(&dds(&bytes).unwrap()[36..], &[7, 6, 5, 8]);
        bytes[88] = 24;
        bytes.pop();
        assert_eq!(&dds(&bytes).unwrap()[32..], &[4, 0, 0, 0, 7, 6, 5, 255]);
    }

    #[test]
    fn dds_requires_full_dx10_extension_before_blocks() {
        let mut bytes = header(*b"DX10");
        bytes.resize(148, 0);
        bytes[128] = 95;
        assert!(dds(&bytes[..147]).is_err());
        bytes.extend_from_slice(&[0xab; 16]);
        assert!(dds(&bytes[..163]).is_err());
        let packet = dds(&bytes).unwrap();
        assert_eq!(&packet[..4], &6u32.to_le_bytes());
        assert_eq!(&packet[36..], &[0xab; 16]);
    }

    #[test]
    fn dds_cube_mips_end_exactly_at_last_face() {
        let mut bytes = header(*b"DXT1");
        bytes[8..12].copy_from_slice(&0x20000u32.to_le_bytes());
        bytes[12] = 4;
        bytes[16] = 4;
        bytes[28] = 2;
        bytes[112..116].copy_from_slice(&0xfe00u32.to_le_bytes());
        bytes.extend(0..96);
        assert!(dds(&bytes[..bytes.len() - 1]).is_err());
        let mut expected = vec![1u32, 4, 4, 2, 6, 12];
        for _ in 0..6 {
            expected.extend([4, 4, 8, 2, 2, 8]);
        }
        let mut packet: Vec<_> = expected.into_iter().flat_map(u32::to_le_bytes).collect();
        packet.extend(0..96);
        assert_eq!(dds(&bytes).unwrap(), packet);
    }

    #[test]
    fn dds_bounds_offsets_and_packet_without_large_allocations() {
        let mut at = usize::MAX;
        assert!(dds_take(&[], &mut at, 1).is_err());
        assert!(dds_packet_len(usize::MAX, 0).is_err());
        assert!(dds_packet_len(usize::MAX / 12, 0).is_err());
        assert!(dds_packet_len(1, usize::MAX).is_err());
        assert!(dds_packet_len(1, isize::MAX as usize).is_err());
        let payload = 6 * 128 * 1024 * 1024;
        assert_eq!(dds_packet_len(6, payload).unwrap(), payload + 96);
    }
}

fn rgb(word: u32) -> [u16; 3] {
    [
        ((word >> 16) & 255) as u16,
        ((word >> 8) & 255) as u16,
        (word & 255) as u16,
    ]
}

fn blend(base: u16, overlay: u16, alpha: u8) -> u8 {
    let a = alpha as u16;
    ((base * (255 - a) / 255) + (overlay * a / 255)).min(255) as u8
}

fn base_color(pixel: &[u8], primary: [u16; 3], high: [u16; 3]) -> [u8; 3] {
    let bright = pixel[..3].iter().any(|v| *v > 127);
    std::array::from_fn(|i| {
        blend(
            primary[i],
            if bright { high[i] } else { pixel[i] as u16 },
            pixel[3],
        )
    })
}

pub fn compose_character(
    body: &[u8],
    high: &[u8],
    primary: u32,
    highlight: u32,
) -> Result<Vec<u8>> {
    if body.len() != high.len() || !body.len().is_multiple_of(4) {
        return Err("Character RGBA size mismatch".into());
    }
    let primary = rgb(primary);
    let highlight = rgb(highlight);
    let mut out = vec![0; body.len()];
    for ((base, overlay), pixel) in body
        .as_chunks::<4>()
        .0
        .iter()
        .zip(high.as_chunks::<4>().0)
        .zip(out.as_chunks_mut::<4>().0)
    {
        if overlay[..3] == [255, 0, 255] {
            continue;
        }
        let color = base_color(base, primary, highlight);
        for i in 0..3 {
            pixel[i] = blend(color[i] as u16, overlay[i] as u16, overlay[3])
        }
        pixel[3] = 255
    }
    Ok(out)
}

pub fn compose_kart(
    base: &[u8],
    first: &[u8],
    second: &[u8],
    primary: u32,
    high: u32,
    secondary: u32,
    secondary_high: u32,
) -> Result<Vec<u8>> {
    if base.len() != first.len() || base.len() != second.len() || !base.len().is_multiple_of(4) {
        return Err("Kart RGBA size mismatch".into());
    }
    let mut out = vec![0; base.len()];
    for (((base, first), second), pixel) in base
        .as_chunks::<4>()
        .0
        .iter()
        .zip(first.as_chunks::<4>().0)
        .zip(second.as_chunks::<4>().0)
        .zip(out.as_chunks_mut::<4>().0)
    {
        if *first == [255, 0, 255, 255] {
            continue;
        }
        let alternate = *first == [0, 255, 255, 255];
        let color = base_color(
            base,
            rgb(if alternate { secondary } else { primary }),
            rgb(if alternate { secondary_high } else { high }),
        );
        let overlay = if alternate { second } else { first };
        for i in 0..3 {
            pixel[i] = blend(color[i] as u16, overlay[i] as u16, overlay[3])
        }
        pixel[3] = 255
    }
    Ok(out)
}

pub fn prepare_effect(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    if !bytes.len().is_multiple_of(4) {
        return Err("Effect texture requires RGBA8 pixels".into());
    }
    let mut pixels = bytes.to_vec();
    let (rgba, _) = pixels.as_chunks_mut::<4>();
    let alpha = rgba.iter().any(|p| p[3] != 255);
    let black = !alpha && rgba.iter().any(|p| p[..3] == [0, 0, 0]);
    if black {
        for p in rgba {
            let value = p[..3].iter().copied().max().unwrap();
            p[3] = value;
            if value != 0 {
                for c in &mut p[..3] {
                    *c = ((2 * (*c as u32) * 255 + value as u32) / (2 * value as u32)) as u8
                }
            }
        }
    }
    let count = (width as usize)
        .checked_mul(height as usize)
        .ok_or("Effect texture size overflow")?;
    if count == 0 || count.checked_mul(4) != Some(pixels.len()) {
        return Ok(pixels);
    }
    let mut visited = vec![false; count];
    let mut queue = Vec::with_capacity(count);
    for i in 0..count {
        if pixels[i * 4 + 3] != 0 {
            visited[i] = true;
            queue.push(i)
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head];
        head += 1;
        let x = i % width as usize;
        let y = i / width as usize;
        let neighbors = [
            if x > 0 { Some(i - 1) } else { None },
            if x + 1 < width as usize {
                Some(i + 1)
            } else {
                None
            },
            if y > 0 {
                Some(i - width as usize)
            } else {
                None
            },
            if y + 1 < height as usize {
                Some(i + width as usize)
            } else {
                None
            },
        ];
        for next in neighbors.into_iter().flatten() {
            if visited[next] {
                continue;
            }
            visited[next] = true;
            if pixels[next * 4 + 3] == 0 {
                for c in 0..3 {
                    pixels[next * 4 + c] = pixels[i * 4 + c]
                }
            }
            queue.push(next)
        }
    }
    Ok(pixels)
}
// Paint bleed uses two separate integer divisions and visits neighbors in
// left/right/up/down FIFO order; transparent RGB values depend on that order.

/// Original Decoration DataTexture alpha test; bytes remain a byte ABI.
pub fn rgba_opaque(bytes: &[u8]) -> bool {
    let (pixels, tail) = bytes.as_chunks::<4>();
    !pixels.is_empty() && tail.is_empty() && pixels.iter().all(|p| p[3] == 255)
}

#[cfg(test)]
mod pixel_tests {
    use super::{compose_character, compose_kart, prepare_effect, rgba_opaque};

    #[test]
    fn aq_pixel_lengths_and_opacity() {
        let p = &[255; 4];
        let tail = &[255; 5];
        assert!(!rgba_opaque(&[]) && !rgba_opaque(tail) && rgba_opaque(p));
        assert!(compose_character(&[], &[], 0, 0).unwrap().is_empty());
        assert!(compose_kart(&[], &[], &[], 0, 0, 0, 0).unwrap().is_empty());
        assert!(compose_character(tail, tail, 0, 0).is_err());
        assert!(compose_character(p, &[], 0, 0).is_err());
        assert!(compose_kart(tail, tail, tail, 0, 0, 0, 0).is_err());
        assert!(compose_kart(p, &[], p, 0, 0, 0, 0).is_err());
        assert!(compose_kart(p, p, &[], 0, 0, 0, 0).is_err());
        assert!(prepare_effect(tail, 1, 1).is_err());
    }

    #[test]
    fn aq_pixel_masks() {
        let magenta = [255, 0, 255, 128];
        assert_eq!(compose_character(&[0; 4], &magenta, 0, 0).unwrap(), [0; 4]);
        let kart = |mask: &[u8]| compose_kart(&[0; 4], mask, &[0; 4], 0, 0, 0x123456, 0).unwrap();
        assert_eq!(kart(&magenta), [128, 0, 128, 255]);
        assert_eq!(kart(&[255, 0, 255, 255]), [0; 4]);
        assert_eq!(kart(&[0, 255, 255, 128]), [0, 128, 128, 255]);
        assert_eq!(kart(&[0, 255, 255, 255]), [0x12, 0x34, 0x56, 255]);
    }

    #[test]
    fn aq_pixel_effect_alpha_and_bleed() {
        let mixed = [0, 0, 0, 255, 10, 20, 30, 128];
        assert!(!rgba_opaque(&mixed));
        assert_eq!(prepare_effect(&mixed, 2, 1).unwrap(), mixed);
        assert_eq!(prepare_effect(&[0, 0, 0, 255], 1, 1).unwrap(), [0; 4]);
        let opaque = [10, 20, 0, 255, 0, 0, 0, 255, 0, 0, 40, 255];
        assert_eq!(
            prepare_effect(&opaque, 3, 1).unwrap(),
            [128, 255, 0, 20, 128, 255, 0, 0, 0, 0, 255, 40]
        );
    }
}
