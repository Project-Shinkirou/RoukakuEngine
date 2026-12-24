use super::validate_texture_metadata::sample_texture;
use super::*;

#[test]
fn aspect_fit_root_clip_uses_the_integer_viewport_edge() {
    let transform = Transform2D {
        m11: 1001.0 / 1280.0,
        m22: 1001.0 / 1280.0,
        tx: 0.0,
        ty: 107.0,
        ..Transform2D::IDENTITY
    };

    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 1001,
            height: 777,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "aspect-fit-root-clip".into(),
        })
        .unwrap();
    let frame = renderer
        .capture_frame(&[
            SceneCommand::clear([0, 0, 0, 255]),
            SceneCommand::PushClip {
                rect: RectI::new(0, 107, 1001, 563),
            },
            SceneCommand::PushTransform { transform },
            SceneCommand::rect("logical", 0, 0, 1280, 720, [255, 0, 0, 255]),
            SceneCommand::PopTransform,
            SceneCommand::PopClip,
        ])
        .unwrap();
    let pixel = |x: usize, y: usize| &frame.bytes[(y * 1001 + x) * 4..(y * 1001 + x) * 4 + 4];
    assert_eq!(pixel(0, 669), &[255, 0, 0, 255]);
    assert_eq!(pixel(0, 670), &[0, 0, 0, 255]);
}

fn cpu_renderer(width: u32, height: u32) -> HeadlessRenderer {
    CpuRendererProvider
        .create(RendererCreateRequest {
            width,
            height,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "test".into(),
        })
        .unwrap()
}

fn upload(resource_id: &str, rgba: [u8; 4]) -> SceneCommand {
    SceneCommand::UploadTexture {
        resource_id: resource_id.into(),
        frame: TextureFrame::from_vec(1, 1, rgba.to_vec()).unwrap(),
    }
}

#[test]
fn sprite_filtering_clamps_to_crop_without_changing_the_texture() {
    let mut renderer = cpu_renderer(3, 1);
    let draw = |id: &str, x, texture_filter, clamp_to_source| SceneCommand::SampledSprite {
        id: id.into(),
        texture_id: "pair".into(),
        source: Some(RectI::new(0, 0, 1, 1)),
        destination: RectI::new(x, 0, 2, 1),
        opacity: 1.0,
        blend: BlendMode::Opaque,
        texture_filter,
        clamp_to_source,
    };
    let frame = renderer
        .capture_frame(&[
            SceneCommand::UploadTexture {
                resource_id: "pair".into(),
                frame: TextureFrame::from_vec(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap(),
            },
            draw("linear", 1, TextureFilter2D::Linear, false),
            draw("clamp", 0, TextureFilter2D::Linear, true),
            draw("nearest", -1, TextureFilter2D::Nearest, false),
        ])
        .unwrap();
    assert_eq!(
        &frame.bytes[..],
        &[255, 0, 0, 255, 255, 0, 0, 255, 191, 0, 64, 255]
    );
}

#[test]
fn screen_rgb_ignores_source_coverage_and_keeps_target_alpha() {
    let mut renderer = cpu_renderer(1, 1);
    for alpha in [0, 64, 255] {
        let frame = renderer
            .capture_frame(&[
                SceneCommand::clear([20, 80, 160, 255]),
                SceneCommand::Texture {
                    id: "source".into(),
                    frame: TextureFrame::from_vec(1, 1, vec![200, 120, 40, alpha]).unwrap(),
                    destination: RectI::new(0, 0, 1, 1),
                    opacity: 0.5,
                    blend: BlendMode::ScreenRgb,
                },
            ])
            .unwrap();
        assert_eq!(&frame.bytes[..4], &[112, 121, 167, 255]);
    }
}

#[test]
fn crossfade_sprite_midpoint_weights_both_opaque_sources_equally() {
    let mut renderer = cpu_renderer(1, 1);
    let frame = renderer
        .capture_frame(&[
            upload("previous", [255, 0, 0, 255]),
            upload("current", [0, 0, 255, 255]),
            SceneCommand::clear([0, 255, 0, 255]),
            SceneCommand::CrossfadeSprite {
                id: "fade".into(),
                previous_texture_id: "previous".into(),
                current_texture_id: "current".into(),
                source: None,
                destination: RectI::new(0, 0, 1, 1),
                progress: 0.5,
                opacity: 1.0,
            },
        ])
        .unwrap();
    assert_eq!(&frame.bytes[..4], &[128, 0, 128, 255]);
}

#[test]
fn crossfade_quad_draws_the_shared_diagonal_once() {
    let mut renderer = cpu_renderer(2, 2);
    let frame = renderer
        .capture_frame(&[
            upload("white", [255, 255, 255, 255]),
            SceneCommand::clear([0, 0, 0, 255]),
            SceneCommand::CrossfadeQuad {
                id: "quad".into(),
                previous_texture_id: "white".into(),
                current_texture_id: "white".into(),
                source: None,
                positions: [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0], [2.0, 2.0]],
                progress: 0.25,
                opacity: 0.5,
            },
        ])
        .unwrap();
    assert_eq!(frame.bytes, [128, 128, 128, 255].repeat(4));
}

#[test]
fn rotated_clip_keeps_conservative_bounds_rounding() {
    let transform = Transform2D {
        m11: 0.0,
        m12: 1.0,
        m21: -1.0,
        m22: 0.0,
        tx: 10.25,
        ty: 20.25,
    };
    let clip = transformed_bounds(transform, RectI::new(0, 0, 4, 2)).unwrap();
    assert_eq!(clip, RectI::new(8, 20, 3, 5));
}

#[test]
fn fractional_non_root_clip_keeps_its_conservative_far_edge() {
    let transform = Transform2D {
        m11: 1.0,
        m22: 1.0,
        tx: 0.25,
        ty: 0.25,
        ..Transform2D::IDENTITY
    };
    let clip = transformed_bounds(transform, RectI::new(578, 656, 240, 48)).unwrap();
    assert_eq!(clip, RectI::new(578, 656, 241, 49));

    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 4,
            height: 4,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "fractional-nested-clip".into(),
        })
        .unwrap();
    let frame = renderer
        .capture_frame(&[
            SceneCommand::clear([0, 0, 0, 255]),
            SceneCommand::PushClip {
                rect: RectI::new(0, 0, 4, 4),
            },
            SceneCommand::PushTransform { transform },
            SceneCommand::PushClip {
                rect: RectI::new(0, 0, 2, 2),
            },
            SceneCommand::rect("fractional.clip", 0, 0, 4, 4, [0, 255, 0, 255]),
            SceneCommand::PopClip,
            SceneCommand::PopTransform,
            SceneCommand::PopClip,
        ])
        .unwrap();
    for y in 0..4 {
        for x in 0..4 {
            let offset = (y * 4 + x) * 4;
            let expected = if x < 3 && y < 3 {
                [0, 255, 0, 255]
            } else {
                [0, 0, 0, 255]
            };
            assert_eq!(&frame.bytes[offset..offset + 4], expected);
        }
    }
}

#[test]
fn one_pixel_root_viewport_remains_drawable() {
    let transform = Transform2D {
        m11: 1.0 / 1280.0,
        m22: 1.0 / 1280.0,
        ..Transform2D::IDENTITY
    };
    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 1,
            height: 1,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "tiny-root-clip".into(),
        })
        .unwrap();
    let frame = renderer
        .capture_frame(&[
            SceneCommand::clear([0, 0, 0, 255]),
            SceneCommand::PushClip {
                rect: RectI::new(0, 0, 1, 1),
            },
            SceneCommand::PushTransform { transform },
            SceneCommand::rect("logical", 0, 0, 1280, 720, [255, 0, 0, 255]),
            SceneCommand::PopTransform,
            SceneCommand::PopClip,
        ])
        .unwrap();
    assert_eq!(frame.bytes.as_slice(), &[255, 0, 0, 255]);
}

#[test]
fn owned_pixel_buffer_moves_the_pixel_allocation_without_copying() {
    let pixels = vec![0x11; 64 * 64 * 4];
    let pointer = pixels.as_ptr();
    let buffer = OwnedPixelBuffer::from_vec(pixels);

    assert_eq!(buffer.as_slice().as_ptr(), pointer);
    assert_eq!(buffer.len(), 64 * 64 * 4);
    assert!(!buffer.is_empty());
}

#[test]
fn texture_frame_preserves_the_buffer_allocation() {
    let pixels = vec![0x22; 8 * 4 * 4];
    let pointer = pixels.as_ptr();
    let frame = TextureFrame::from_vec(8, 4, pixels).unwrap();

    assert_eq!(frame.rgba8.as_slice().as_ptr(), pointer);
}

#[test]
fn mesh_texture_sampling_preserves_channels_and_filter_semantics() {
    let frame = TextureFrame::from_vec(2, 1, vec![100, 50, 25, 128, 200, 100, 50, 255]).unwrap();

    assert_eq!(
        sample_texture(&frame, [0.49, 0.0], TextureFilter2D::Nearest),
        [100, 50, 25, 128]
    );
    assert_eq!(
        sample_texture(&frame, [0.5, 0.0], TextureFilter2D::Linear),
        [150, 75, 38, 192]
    );
}

#[test]
fn retained_validation_tracks_owned_texture_without_pixel_mirror() {
    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 64,
            height: 64,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "live-metadata-test".into(),
        })
        .unwrap();
    let pixels = vec![0x33; 16 * 8 * 4];
    let pointer = pixels.as_ptr();
    let frame = TextureFrame::from_vec(16, 8, pixels).unwrap();
    assert_eq!(frame.rgba8.as_slice().as_ptr(), pointer);

    renderer
        .submit_frame(&[
            SceneCommand::UploadTexture {
                resource_id: "live.main".into(),
                frame,
            },
            SceneCommand::Sprite {
                id: "draw.main".into(),
                texture_id: "live.main".into(),
                source: None,
                destination: RectI::new(0, 0, 16, 8),
                opacity: 1.0,
                blend: BlendMode::Alpha,
            },
        ])
        .unwrap();

    let update = vec![0x44; 4 * 2 * 4];
    let update_pointer = update.as_ptr();
    let update = OwnedPixelBuffer::from_vec(update);
    renderer
        .submit_frame(&[SceneCommand::UpdateTextureRegion {
            resource_id: "live.main".into(),
            x: 2,
            y: 3,
            width: 4,
            height: 2,
            rgba8: update.clone(),
        }])
        .unwrap();
    assert_eq!(update.as_slice().as_ptr(), update_pointer);
}

#[test]
fn mask_reveal_submission_validates_mode_phase_and_capture_requires_gpu() {
    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 1,
            height: 1,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "mask-reveal-contract".into(),
        })
        .unwrap();
    let texture = TextureFrame::from_vec(1, 1, vec![255; 4]).unwrap();
    let command = |mode, phase| DrawCommand::MaskReveal {
        id: "reveal".into(),
        frame: texture.clone(),
        mask: texture.clone(),
        destination: RectI::new(0, 0, 1, 1),
        mode,
        phase,
        opacity: 1.0,
    };
    for (mode, maximum) in [
        (MaskRevealMode::Gradient, 512.0),
        (MaskRevealMode::Threshold, 256.0),
    ] {
        for phase in [0.0, maximum] {
            renderer.submit_frame(&[command(mode, phase)]).unwrap();
        }
        for phase in [-1.0, maximum + 0.5, f32::NAN, f32::INFINITY] {
            let error = renderer.submit_frame(&[command(mode, phase)]).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("ROUKAKU_MEDIA_MASK_REVEAL_PHASE")
            );
        }
    }
    let error = renderer
        .capture_frame(&[command(MaskRevealMode::Gradient, 512.0)])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("ROUKAKU_MEDIA_MASK_REVEAL_GPU_REQUIRED")
    );
}
