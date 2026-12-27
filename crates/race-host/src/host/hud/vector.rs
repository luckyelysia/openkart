//! Bind the face explicitly requested by a desktop font document. The host
//! resolves local files, while NativeUI owns both text layout and painting.
use super::*;
use crate::{desktop::notice, discovery::attr};
use ab_glyph::{Font, FontVec, ScaleFont};
use openkart_native_ui::raster::VectorFace;
use std::{io::Read, path::Path, sync::Arc};

struct Face {
    font: Arc<FontVec>,
    px: f32,
    outlined: bool,
}

impl VectorFace for Face {
    fn metrics(&self, text: &str) -> Option<Value> {
        let scaled = self.font.as_scaled(self.px);
        let mut advances = BTreeMap::new();
        let mut width = 0.;
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            let advance = scaled.h_advance(id);
            width += advance;
            if id.0 == 0 || !width.is_finite() || width > 16384. {
                return None;
            }
            advances.insert(ch, advance);
        }
        Some(
            json!({"height": scaled.ascent().ceil() - scaled.descent().floor() + 2., "advances": advances}),
        )
    }

    fn rasterize(&self, text: &str, fill: [u8; 4]) -> Result<([u32; 2], Vec<u8>), String> {
        self.rasterize_with_outline(text, fill, [0; 4])
    }

    fn rasterize_with_outline(
        &self,
        text: &str,
        fill: [u8; 4],
        outline: [u8; 4],
    ) -> Result<([u32; 2], Vec<u8>), String> {
        self.metrics(text)
            .ok_or("Missing vector glyph or oversized UI text")?;
        let (size, mut rgba) = notice::line(&self.font, text, self.px);
        let outline = if self.outlined { outline } else { [0; 4] };
        paint_glyphs(size, &mut rgba, fill, outline);
        Ok((size, rgba))
    }
}

fn paint_glyphs([w, h]: [u32; 2], pixels: &mut [u8], fill: [u8; 4], outline: [u8; 4]) {
    // Dilate the original glyph coverage, before fill opacity changes it.
    let mask = (outline[3] > 0).then(|| pixels.chunks_exact(4).map(|p| p[3]).collect::<Vec<_>>());
    let width = w as usize;
    for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let fg = (u32::from(pixel[3]) * u32::from(fill[3]) + 127) / 255;
        pixel[..3].copy_from_slice(&fill[..3]);
        pixel[3] = fg as u8;

        let Some(mask) = &mask else { continue };
        let x = i % width;
        let y = i / width;
        let mut edge = 0;
        for row in y.saturating_sub(1)..=(y + 1).min(h as usize - 1) {
            for col in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                edge = edge.max(mask[row * width + col]);
            }
        }
        // Composite the fill over the one-pixel outline in line()'s margin.
        let bg = (255 - fg) * u32::from(edge) * u32::from(outline[3]) / (255 * 255);
        if bg > 0 {
            for k in 0..3 {
                pixel[k] =
                    ((fg * u32::from(fill[k]) + bg * u32::from(outline[k])) / (fg + bg)) as u8;
            }
            pixel[3] = (fg + bg) as u8;
        }
    }
}

fn external(data: &Path, name: &str) -> Result<FontVec, String> {
    // Only a sibling font explicitly named by the document. Never resolve
    // arbitrary paths or follow a link out of the installation directory.
    if !name.to_ascii_lowercase().ends_with(".ttf")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err("expected a local .ttf filename".into());
    }
    let path = data.parent().ok_or("no installation directory")?.join(name);
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("expected a regular font file up to 32 MiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("oversized font".into());
    }
    FontVec::try_from_vec(bytes).map_err(|_| "invalid TrueType font".into())
}

pub(super) fn bind(bank: &mut FontBank, xml: &Value, data: &Path, document: &str) {
    let mut faces = BTreeMap::new();
    for node in xml["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["name"] == "TtfFont")
    {
        let name = attr(node, "name").unwrap_or_default();
        // Keep a working bitmap binding when a pack declares both.
        if bank.text_metrics(name, "").is_some() {
            continue;
        }
        let file = attr(node, "faceName").unwrap_or_default();
        let Some(pt) = attr(node, "pt")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| (1.0..=96.0).contains(v) && !name.is_empty())
        else {
            eprintln!("{document}: invalid TtfFont {name:?} size or name");
            continue;
        };
        let font = faces
            .entry(file)
            .or_insert_with(|| match external(data, file) {
                Ok(font) => Some(Arc::new(font)),
                Err(error) => {
                    eprintln!(
                        "{document}: TtfFont {file:?} beside {}: {error}",
                        data.display()
                    );
                    None
                }
            });
        if let Some(font) = font {
            // The HUD scales logical pixels to the viewport after layout.
            if let Some(px) = font
                .pt_to_px_scale(pt)
                .filter(|px| (1.0..=256.).contains(&px.y))
            {
                bank.insert_vector(
                    name.into(),
                    Face {
                        font: font.clone(),
                        px: px.y,
                        outlined: false,
                    },
                );
            } else {
                eprintln!("{document}: invalid TtfFont {file:?} scale for {name:?}");
            }
        }
    }
}

// Only load the large embedded face for a race roster. Early packs
// declare a one-pixel filter on their existing desktop face instead.
pub(super) fn bind_rank(
    bank: &mut FontBank,
    xml: &Value,
    client: &mut Client<'_>,
    document: &str,
) -> Result<(), String> {
    let nodes = xml["children"].as_array().ok_or("invalid font document")?;
    let definition = |name: &str| nodes.iter().find(|n| attr(n, "name") == Some(name));
    for name in ["outline", "outline16", "outline20"] {
        if bank.text_metrics(name, "").is_some() {
            continue;
        }
        let Some(entry) = definition(name) else {
            continue;
        };
        let (font, px) = match entry["name"].as_str() {
            Some("FtFont") if attr(entry, "stroke") == Some("1") => {
                let file = attr(entry, "fileName").ok_or("missing font resource")?;
                if file.contains(['/', '\\', ':']) || !file.to_ascii_lowercase().ends_with(".otf") {
                    continue;
                }
                let (dir, _) = document.rsplit_once('/').ok_or("missing font directory")?;
                let resource = client
                    .find_exact(&format!("{dir}/{file}"))?
                    .ok_or("missing embedded font")?;
                if resource.bytes.len() > 32 * 1024 * 1024 {
                    return Err("oversized font".into());
                }
                let font =
                    FontVec::try_from_vec(resource.bytes).map_err(|_| "invalid embedded font")?;
                let size = attr(entry, "size")
                    .and_then(|v| v.parse::<f32>().ok())
                    .ok_or("missing pixel size")?;
                let px = size * font.height_unscaled()
                    / font.units_per_em().ok_or("invalid font units")?;
                (font, px)
            }
            Some("StyleFilterFont") if attr(entry, "outline") == Some("1") => {
                let Some(base) = attr(entry, "baseFontName")
                    .and_then(definition)
                    .filter(|n| n["name"] == "TtfFont")
                else {
                    continue;
                };
                let font = external(
                    client.directory(),
                    attr(base, "faceName").ok_or("missing font face")?,
                )?;
                let pt = attr(base, "pt")
                    .and_then(|v| v.parse::<f32>().ok())
                    .ok_or("missing point size")?;
                let px = font.pt_to_px_scale(pt).ok_or("invalid point size")?.y;
                (font, px)
            }
            _ => continue,
        };
        if (1.0..=256.0).contains(&px) {
            bank.insert_vector(
                name.into(),
                Face {
                    font: Arc::new(font),
                    px,
                    outlined: true,
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as08_opaque_outline_is_independent_of_fill_alpha() {
        let outline = [0, 0, 255, 255];
        for alpha in [0, 128, 255] {
            let mut pixels = [[255, 255, 255, 0]; 9];
            pixels[4][3] = 255;
            paint_glyphs(
                [3, 3],
                pixels.as_flattened_mut(),
                [255, 0, 0, alpha],
                outline,
            );
            let mut expected = [outline; 9];
            expected[4] = [alpha, 0, 255 - alpha, 255];
            assert_eq!(pixels, expected, "fill alpha {alpha}");
        }
    }

    #[test]
    fn as08_partial_coverage_scales_outline_once() {
        let mut pixels = [[255, 255, 255, 0]; 9];
        pixels[4][3] = 128;
        paint_glyphs(
            [3, 3],
            pixels.as_flattened_mut(),
            [255, 0, 0, 128],
            [0, 0, 255, 128],
        );
        assert_eq!(pixels[0], [0, 0, 255, 64]);
    }

    #[test]
    fn as08_disabled_outline_preserves_fill_and_coverage() {
        let mut pixels = [[255, 255, 255, 0], [255, 255, 255, 128], [255; 4]];
        paint_glyphs([3, 1], pixels.as_flattened_mut(), [10, 20, 30, 129], [0; 4]);
        assert_eq!(
            pixels,
            [[10, 20, 30, 0], [10, 20, 30, 65], [10, 20, 30, 129]]
        );
    }

    #[test]
    #[ignore = "requires a local TTF-backed HUD"]
    fn authored_vector_face_provides_visible_localized_pause_text() -> Result<(), String> {
        let root = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P1243_DATA").ok_or("missing fixture")?,
        );
        let mut client = Client::open_with_region(&root, crate::Region::Cn)?;
        let bank = super::load_pack_fonts(&mut client, false)?;
        for name in ["default", "bold"] {
            let text = "重新挑战";
            let metrics = bank.text_metrics(name, text).ok_or("missing metrics")?;
            assert!(metrics["advances"]["重"].as_f64().unwrap() > 0.);
            let (size, pixels) = bank
                .rasterize_text(name, text, [20, 50, 100, 200], [0; 4])?
                .unwrap();
            assert_eq!(size[1] as f64, metrics["height"].as_f64().unwrap());
            assert!(pixels
                .chunks_exact(4)
                .any(|p| p[..3] == [20, 50, 100] && p[3] > 0 && p[3] <= 200));
        }
        Ok(())
    }

    #[test]
    fn missing_desktop_face_cannot_bind_a_system_substitute() {
        let mut bank = FontBank::new();
        let xml = json!({"children":[{"name":"TtfFont","attributes":[
            {"name":"name","value":"outline"},
            {"name":"faceName","value":"missing.ttf"},
            {"name":"pt","value":"12"}
        ]}]});
        bind(&mut bank, &xml, Path::new("missing/Data"), "fixture");
        assert!(bank.text_metrics("outline", "赛车").is_none());
    }

    #[test]
    fn vector_face_cannot_select_an_arbitrary_file() {
        for name in [
            "../face.ttf",
            "x/y.ttf",
            "x\\y.ttf",
            "C:face.ttf",
            "a.bin",
            "/face.ttf",
        ] {
            assert_eq!(
                external(Path::new("root/Data"), name).unwrap_err(),
                "expected a local .ttf filename"
            );
        }
    }
}
