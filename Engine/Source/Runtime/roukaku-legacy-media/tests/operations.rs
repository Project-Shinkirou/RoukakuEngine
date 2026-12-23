use roukaku_legacy_media::{frames, raster_ops::*};

#[test]
fn clipped_pixels_and_alpha_modes() {
    let src = [0, 0, 0, 0, 255, 128, 32, 127];
    for (mode, expected) in [
        (BitmapBlend::Copy, [255, 128, 32, 127]),
        (BitmapBlend::Color, [126, 63, 15, 5]),
        (BitmapBlend::ConstantOpacity(127), [127, 64, 16, 5]),
        (BitmapBlend::Alpha(0), [0, 0, 0, 5]),
    ] {
        let mut dst = [0, 0, 0, 5];
        blit(&src, (2, 1), [0, 0, 2, 1], &mut dst, (1, 1), (-1, 0), mode).unwrap();
        assert_eq!(dst, expected);
    }
    let mut dst = [0; 4];
    mix(&mut dst, [8, 13, 21, 128], 255);
    assert_eq!(dst, [8, 13, 21, 128]);
    assert!(
        blit(
            &[],
            (2, 1),
            [0; 4],
            &mut dst,
            (1, 1),
            (0, 0),
            BitmapBlend::Copy
        )
        .is_err()
    );
}

#[test]
fn palette_and_channel_rules() {
    let src = [9, 1, 2, 3, 20, 4, 5, 6];
    assert_eq!(coverage_red(&src, (2, 1), (3, 1), 3).unwrap(), [9, 9, 20]);
    assert!(coverage_red(&src, (2, 1), (3, 1), 2).is_err());
    let mut d = frames::rgba_from_bgra(&src);
    assert_eq!(d, [2, 1, 9, 3, 5, 4, 20, 6]);
    multiply_alpha(&mut d, &[0, 1], &[128; 256]);
    assert_eq!(d, [2, 1, 9, 2, 5, 4, 20, 3]);
    frames::swap_red_blue(&mut d, Some(255));
    assert_eq!(d, [9, 1, 2, 255, 20, 4, 5, 255]);
}

#[test]
fn triangle_edges_and_spline() {
    let mut data = [0, 0, 0, 0, 120, 120, 120, 120, 240, 240, 240, 240];
    filter_rows(&mut data, 3, 1, 1, true, None).unwrap();
    assert_eq!(
        data,
        [40, 40, 40, 40, 120, 120, 120, 120, 200, 200, 200, 200]
    );
    let path = [[0, 0], [4, 2], [8, 0]];
    assert_eq!(spline(&path, |p| *p), [[0., 0.], [0., -1.], [0., 0.]]);
    assert!(spline(&path[..0], |p| *p).is_empty());
}
