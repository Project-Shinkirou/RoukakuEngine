use roukaku_legacy_media::{cri, gim, psmf, sampling::*};
use std::sync::atomic::AtomicBool;
#[test]
fn swizzled_padding() {
    let mut b = vec![0u8; 208];
    b[..11].copy_from_slice(b"MIG.00.1PSP");
    b[16] = 4;
    b[20] = 192;
    b[24] = 192;
    b[28] = 16;
    b[36] = 3;
    b[38] = 1;
    b[40] = 1;
    b[42] = 1;
    b[60] = 48;
    b[64] = 176;
    b[80..84].copy_from_slice(&[1, 2, 3, 4]);
    assert_eq!(gim::gim(&b).unwrap().pixels, [1, 2, 3, 4]);
    assert_eq!(gim::gim_bitmap(&b, true).unwrap().height, 8);
    assert_eq!(gim::address(16, 0, 32), 128);
    assert_eq!(gim::address(0, 8, 32), 256);
    assert!(gim::gim(&b[..207]).is_err());
}
#[test]
fn fixed_point() {
    let a = Axis::new(1., 2);
    let y = Axis::new(0.5, 1);
    assert_eq!(
        interpolate(&[0, 1, 2, 3, 255, 2, 3, 4], 2, a, y),
        [128, 2, 3, 4]
    );
}
#[test]
fn mono_adx() {
    let mut d = [0; 42];
    d[..8].copy_from_slice(&[128, 0, 0, 20, 3, 18, 4, 1]);
    d[8..12].copy_from_slice(&44100u32.to_be_bytes());
    d[15] = 1;
    d[26] = 0x70;
    let cri::Audio::Pcm { frames, .. } = cri::decode(&d, &AtomicBool::new(false)).unwrap() else {
        panic!()
    };
    assert_eq!(frames, [[7. / 32768.; 2]]);
    assert!(cri::decode(&d, &AtomicBool::new(true)).is_err());
    assert!(cri::decode(&d[..41], &AtomicBool::new(false)).is_err());
}
#[test]
fn ahx_packets() {
    let mut d = vec![128, 0, 0, 20, 17, 0, 0, 1];
    d.extend(22050u32.to_be_bytes());
    d.extend(100u32.to_be_bytes());
    d.resize(24, 0);
    d.extend([255, 245, 224, 192, 1, 2, 3]);
    let cri::Audio::Ahx {
        packets, samples, ..
    } = cri::decode(&d, &AtomicBool::new(false)).unwrap()
    else {
        panic!()
    };
    assert_eq!(samples, 100);
    assert_eq!(packets.len(), 1044);
    assert_eq!(packets[6], 3);
}
#[test]
fn video_only() {
    let mut d = b"PSMF0000".to_vec();
    d.extend(16u32.to_be_bytes());
    d.extend(13u32.to_be_bytes());
    d.extend([0, 0, 1, 224, 0, 7, 128, 0, 0, 0, 0, 1, 9]);
    let s = psmf::split(&d, &AtomicBool::new(false)).unwrap();
    assert_eq!(s.avc, [0, 0, 1, 9]);
    assert!(s.oma.is_empty());
    assert_eq!(s.timing.at(30).as_millis(), 1001);
    assert!(psmf::split(&d, &AtomicBool::new(true)).is_err());
    assert!(psmf::split(&d[..28], &AtomicBool::new(false)).is_err());
}
