use roukaku_legacy_media::{glyph::PairBitmap, transition::*};
#[test]
fn packed_pairs_and_padding() {
    let data = [0b1011_0100, 0xff, 0b0001_1110, 0xff];
    let levels = [0, 80, 160, 240];
    let a = PairBitmap::new(&data, 2, 2, 2, false, levels).unwrap();
    let b = PairBitmap::new(&data, 2, 2, 2, true, levels).unwrap();
    assert_eq!(a.nearest(2, 2).unwrap().pixels, [0, 240, 160, 80]);
    assert_eq!(b.linear(4096).unwrap().pixels, [80, 160, 240, 0]);
    assert_eq!(a.linear(2048).unwrap().pixels, [120]);
    assert_eq!(b.nearest(1, 2).unwrap().pixels, [80, 240]);
    assert!(a.linear(0).is_none());
    assert!(a.nearest(1, usize::MAX).is_none());
    assert!(PairBitmap::new(&data, 3, 2, 1, false, levels).is_none());
    assert!(PairBitmap::new(&data, 2, 2, usize::MAX, false, levels).is_none());
}
#[test]
fn endpoint_and_quantization() {
    let mut out = [0; 5];
    let src = [0, 1, 2, 3, 4];
    Threshold::default().apply(&src, &mut out, 1, 3);
    assert_eq!(out, [0, 0, 127, 255, 255]);
    Threshold {
        inclusive: true,
        extended: true,
        four_bit: true,
    }
    .apply(&src, &mut out, 1, 3);
    assert_eq!(out, [0, 119, 255, 255, 255]);
    Threshold::default().apply(&src, &mut out, 2, 2);
    assert_eq!(out, [0, 0, 0, 255, 255]);
}
#[test]
fn center_sampling_and_alpha() {
    let mut d = [0, 0, 0, 8, 0, 0, 0, 9, 0, 0, 0, 10];
    assert!(!overlay(&mut d, (3, 1), &[0], (2, 1), [255; 3]));
    assert!(overlay(&mut d, (3, 1), &[0, 255], (2, 1), [255; 3]));
    assert_eq!(d, [0, 0, 0, 8, 255, 255, 255, 9, 255, 255, 255, 10]);
    solid(&mut d, [0; 3], 128);
    assert_eq!(d[4..8], [127, 127, 127, 9]);
    replace_alpha(&mut d, &[1, 2, 3]);
    assert_eq!(d[4..8], [127, 127, 127, 2]);
}
#[test]
fn gradients_and_bands() {
    assert_eq!(gradient(0, 480, 1, 128), 64);
    assert_eq!(gradient(1, 480, 1, 128), 0);
    let mut frame = [0, 0, 0, 1, 0, 0, 0, 2];
    blend_columns(&mut frame, &[255; 8], &[128, 64]);
    assert_eq!(frame, [255, 255, 255, 1, 127, 127, 127, 2]);
    let mut mask = [0; 8];
    bands(&mut mask, 4, 2, true, 4, 2);
    assert_eq!(mask, [0, 0, 127, 255, 0, 0, 127, 255]);
}
