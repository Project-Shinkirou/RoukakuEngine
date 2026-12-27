use roukaku_legacy_media::composite::Raster;

#[test]
fn clipped_viewport_matches_full_scan() {
    let src: Vec<_> = (0..5 * 3 * 4).map(|n| (n * 37) as u8).collect();
    let raster = Raster::new(&src, 5, 3).unwrap();
    let compare = |stride: usize, (x, y): (i32, i32), [sx, sy, w, h]: [i32; 4], opacity: u8| {
        // Include an incomplete row and three trailing bytes.
        let mut expected: Vec<_> = (0..(7 * 5 + 2) * 4 + 3).map(|n| (n * 71) as u8).collect();
        let mut actual = expected.clone();
        raster.viewport(&mut actual, stride, (x, y), [sx, sy, w, h], opacity);
        if stride != 0 {
            for (j, dst) in expected.chunks_exact_mut(4).enumerate() {
                let dx = ((j % stride) as i64 - i64::from(x)) * 16 + i64::from(sx);
                let dy = ((j / stride) as i64 - i64::from(y)) * 16 + i64::from(sy);
                if !(0..i64::from(w)).contains(&dx) || !(0..i64::from(h)).contains(&dy) {
                    continue;
                }
                let pos = ((dy * 3 / i64::from(h)) * 5 + dx * 5 / i64::from(w)) as usize * 4;
                let a = (u32::from(src[pos + 3]) * u32::from(opacity) + 127) / 255;
                for c in 0..3 {
                    dst[c] = ((u32::from(src[pos + c]) * a + u32::from(dst[c]) * (255 - a) + 127)
                        / 255) as u8;
                }
            }
        }
        assert_eq!(
            actual, expected,
            "{stride} ({x}, {y}) [{sx}, {sy}, {w}, {h}] {opacity}"
        );
    };
    for stride in [0, 1, 7, usize::MAX] {
        compare(stride, (0, 0), [0, 0, 112, 96], 255);
        compare(
            stride,
            (i32::MAX, i32::MIN),
            [i32::MIN, i32::MAX, i32::MAX, 1],
            201,
        );
        compare(stride, (-1, -2), [-16, 0, 0, -1], 255);
    }
    for sx in -17..=17 {
        for sy in -17..=17 {
            for opacity in [0, 1, 201, 255] {
                compare(7, (-1, 1), [sx, sy, 81, 71], opacity);
                compare(7, (6, 5), [sx, sy, 17, 17], opacity);
            }
        }
    }
}
