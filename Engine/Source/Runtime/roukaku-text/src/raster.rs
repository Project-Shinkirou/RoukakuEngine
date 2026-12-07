use cosmic_text::{CacheKey, CacheKeyFlags, LayoutGlyph, PhysicalGlyph};
use roukaku_media_core::GlyphRasterPlacement;

use crate::TextRenderingPreset;

pub(super) fn scale_units(scale: f32) -> u16 {
    (scale * 256.0).round() as u16
}

pub(super) fn physical_glyph(
    glyph: &LayoutGlyph,
    origin: (f32, f32),
    scale: f32,
    preset: TextRenderingPreset,
) -> PhysicalGlyph {
    let mut x = (glyph.x + glyph.font_size * glyph.x_offset).mul_add(scale, origin.0 * scale);
    let mut y = (glyph.y - glyph.font_size * glyph.y_offset).mul_add(scale, origin.1 * scale);
    if preset == TextRenderingPreset::Classic {
        x = x.round();
        y = y.round();
    }
    // Swash selects outline hinting through the raster cache flags.
    let (cache_key, x, y) = CacheKey::new(
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size * scale,
        (x, y),
        glyph.font_weight,
        glyph.cache_key_flags - CacheKeyFlags::DISABLE_HINTING,
    );
    PhysicalGlyph { cache_key, x, y }
}

// ShapedGlyph is embedded directly in existing Postcard replay records.
// Read scale from the versioned bitmap identity so those records keep
// their field sequence and old resource IDs retain their 1x behavior.
pub(super) fn resource_scale_units(resource_id: &str) -> u16 {
    let scale_bits = resource_id
        .strip_prefix("glyph:modern1:")
        .or_else(|| resource_id.strip_prefix("glyph:classic1:"))
        .and_then(|key| key.split_once(':'))
        .and_then(|(bits, _)| bits.parse().ok());
    scale_bits
        .map(f32::from_bits)
        .filter(|scale| (0.5..=4.0).contains(scale))
        .map_or(256, scale_units)
}

pub(super) fn logical_placement(
    x: i32,
    y: i32,
    scale_units: u16,
) -> (i32, i32, Option<GlyphRasterPlacement>) {
    if scale_units == 256 {
        return (x, y, None);
    }
    let units = i64::from(scale_units);
    let x = i64::from(x) * 256;
    let y = i64::from(y) * 256;
    (
        x.div_euclid(units) as i32,
        y.div_euclid(units) as i32,
        Some(GlyphRasterPlacement {
            scale_units,
            x_remainder: x.rem_euclid(units) as u16,
            y_remainder: y.rem_euclid(units) as u16,
        }),
    )
}

// Perceptual stem darkening for grayscale masks. A rational shoulder lifts
// midtones while keeping both endpoints exact and avoiding platform libm.
pub(super) fn coverage(alpha: u8, preset: TextRenderingPreset) -> u8 {
    let strength = match preset {
        TextRenderingPreset::Modern => 2,
        TextRenderingPreset::Classic => 3,
    };
    let alpha = u32::from(alpha);
    let numerator = 255 * strength * alpha;
    let denominator = 255 + (strength - 1) * alpha;
    ((numerator + denominator / 2) / denominator) as u8
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CosmicTextLayoutProvider, FontBindingContext, PackagedFont, TextLayoutConfig,
        TextLayoutProvider, TextLayoutRequest, UnicodeRange,
    };
    use roukaku_core::Hash256;

    #[test]
    fn grayscale_coverage_is_monotonic_and_darkens_stems() {
        use TextRenderingPreset::{Classic, Modern};
        for preset in [Modern, Classic] {
            assert_eq!(coverage(0, preset), 0);
            assert_eq!(coverage(255, preset), 255);
            assert!((0..255).all(|alpha| coverage(alpha, preset) <= coverage(alpha + 1, preset)));
        }
        assert!(coverage(128, Classic) > coverage(128, Modern));
        assert!(coverage(128, Modern) > 128);
    }

    #[test]
    fn headless_compositor_draws_scaled_masks_in_logical_pixels() {
        use roukaku_media_core::{
            BlendMode, CpuRendererProvider, GlyphBitmap, GlyphBitmapFormat, GlyphInstance,
            RenderTargetFormat, Renderer2DProvider, RendererCreateRequest, SceneCommand,
        };

        // A six-pixel mask at 2x covers three logical pixels, starting at x = 1.5.
        let (x, y, raster_placement) = logical_placement(3, 0, 512);
        let mut renderer = CpuRendererProvider
            .create(RendererCreateRequest {
                width: 8,
                height: 2,
                format: RenderTargetFormat::Rgba8Srgb,
                profile: "test".into(),
            })
            .unwrap();
        let frame = renderer
            .capture_frame(&[
                SceneCommand::clear([0, 0, 0, 255]),
                SceneCommand::UploadGlyph {
                    resource_id: "test-glyph".into(),
                    glyph: GlyphBitmap::from_pixels(
                        6,
                        2,
                        GlyphBitmapFormat::Alpha8,
                        roukaku_media_core::OwnedPixelBuffer::from_vec(vec![255; 12]),
                    )
                    .unwrap(),
                },
                SceneCommand::GlyphRun {
                    id: "test-run".into(),
                    glyphs: vec![GlyphInstance {
                        resource_id: "test-glyph".into(),
                        x,
                        y,
                        raster_placement,
                        rotation_quadrants: 0,
                    }]
                    .into(),
                    rgba: [255; 4],
                    opacity: 1.0,
                    blend: BlendMode::Alpha,
                },
            ])
            .unwrap();
        let lit_pixels: Vec<_> = frame
            .bytes
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(index, pixel)| (pixel[0] != 0).then_some(index))
            .collect();
        assert_eq!(lit_pixels, [1, 2, 3]);
    }

    #[test]
    fn presets_and_physical_scale_produce_deterministic_layout_resources() {
        let bytes =
            include_bytes!("../../../../../Examples/NativeVN/Assets/Fonts/Poppins-Regular.ttf")
                .to_vec();
        let provider = CosmicTextLayoutProvider::new(
            FontBindingContext {
                target: "test".into(),
                profile: "test".into(),
                default_locale: "en".into(),
            },
            vec![PackagedFont {
                asset_id: "asset:/poppins.ttf".into(),
                family: "Poppins".into(),
                face_index: 0,
                hash: Hash256::from_sha256(&bytes),
                license_id: "OFL-1.1".into(),
                subset: None,
                coverage: vec![UnicodeRange {
                    start: 32,
                    end: 126,
                }],
                targets: vec!["test".into()],
                profiles: vec!["test".into()],
                bytes,
            }],
            TextLayoutConfig::production_defaults(),
        )
        .unwrap();

        let mut request: TextLayoutRequest = serde_json::from_value(serde_json::json!({
            "key": "raster",
            "runs": [{"text": "HHHHHHHH", "language": "en", "direction": "left_to_right"}],
            "constraint": {
                "max_width": 400.0, "font_size": 17.25, "line_height": 25.0,
                "wrap": "none", "overflow": "visible"
            },
            "font_families": ["Poppins"]
        }))
        .unwrap();
        assert_eq!(
            request.constraint.rendering_preset,
            TextRenderingPreset::Modern
        );
        assert_eq!(request.constraint.raster_scale, 1.0);

        let modern = provider.layout(&request).unwrap();
        assert!(
            modern.glyph_resources.len() > 1,
            "Modern keeps fractional phases"
        );
        request.constraint.rendering_preset = TextRenderingPreset::Classic;
        let classic = provider.layout(&request).unwrap();
        assert_eq!(
            classic.glyph_resources.len(),
            1,
            "Classic uses one integer phase"
        );
        assert!(
            classic
                .shaped_runs
                .iter()
                .flat_map(|run| &run.glyphs)
                .all(|glyph| glyph.advance.fract() == 0.0)
        );
        assert_ne!(
            modern.glyph_resources[0].resource_id,
            classic.glyph_resources[0].resource_id
        );

        for (preset, expected) in [
            (TextRenderingPreset::Modern, &modern),
            (TextRenderingPreset::Classic, &classic),
        ] {
            provider.clear_layout_cache().unwrap();
            request.constraint.rendering_preset = preset;
            let repeated = provider.layout(&request).unwrap();
            assert_eq!(repeated.glyph_resources, expected.glyph_resources);
            assert_eq!(repeated.shaped_runs, expected.shaped_runs);
        }

        request.constraint.rendering_preset = TextRenderingPreset::Modern;
        request.constraint.raster_scale = 2.0;
        let hidpi = provider.layout(&request).unwrap();
        assert_eq!(modern.lines, hidpi.lines);
        let bitmap = &hidpi.glyph_resources[0].bitmap;
        assert!(bitmap.width > modern.glyph_resources[0].bitmap.width);
        assert!(bitmap.height > modern.glyph_resources[0].bitmap.height);
        assert!(hidpi.glyph_resources.iter().all(|resource| {
            modern
                .glyph_resources
                .iter()
                .all(|base| resource.resource_id != base.resource_id)
        }));

        let instance = &hidpi.glyph_instances()[0];
        let bitmap = &hidpi
            .glyph_resources
            .iter()
            .find(|resource| resource.resource_id == instance.resource_id)
            .unwrap()
            .bitmap;
        let rect =
            roukaku_media_core::RectI::new(instance.x, instance.y, bitmap.width, bitmap.height);
        let [_, _, width, height] = instance
            .raster_placement
            .unwrap()
            .logical_rect(rect)
            .unwrap();
        assert_eq!(
            (width, height),
            (bitmap.width as f32 / 2.0, bitmap.height as f32 / 2.0)
        );

        request.constraint.raster_scale = 2.0001;
        assert_eq!(provider.layout(&request).unwrap(), hidpi);
        request.constraint.raster_scale = f32::NAN;
        assert!(provider.layout(&request).is_err());
    }
}
