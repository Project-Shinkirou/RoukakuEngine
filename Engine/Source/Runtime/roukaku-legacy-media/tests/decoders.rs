use roukaku_legacy_media::{
    avi,
    frames::{bgrx, pcm16},
    tim2,
};
use std::time::Duration;
#[test]
fn mono_stereo_and_alignment() {
    let mono = [0, 128, 0, 64];
    assert_eq!(
        pcm16(&mono, 1, 1, 3).unwrap().collect::<Vec<_>>(),
        [[0., 0.], [-1., -1.], [0.5, 0.5]]
    );
    assert_eq!(
        pcm16(&mono, 1, -1, 2).unwrap().collect::<Vec<_>>(),
        [[0.5, 0.5]]
    );
    assert_eq!(pcm16(&mono, 2, 0, 1).unwrap().next(), Some([-1., 0.5]));
    for (channels, offset) in [
        (0, 0),
        (3, 0),
        (2, 1),
        (2, -1),
        (1, i64::MIN),
        (1, i64::MAX),
    ] {
        assert!(pcm16(&mono, channels, offset, 1).is_err());
    }
    assert!(pcm16(&mono[..3], 2, 0, 2).is_err());
}
#[test]
fn stride_and_padding() {
    let src = [1, 2, 3, 0, 7, 8, 4, 5, 6, 0, 7, 8];
    let mut dst = [0; 8];
    bgrx(&src, 1, 2, 6, &mut dst).unwrap();
    assert_eq!(dst, [3, 2, 1, 255, 6, 5, 4, 255]);
    bgrx(&src, 1, 2, -6, &mut dst).unwrap();
    assert_eq!(dst, [6, 5, 4, 255, 3, 2, 1, 255]);
    assert!(bgrx(&src[..11], 1, 2, -6, &mut dst).is_err());
    assert!(bgrx(&src, usize::MAX, 2, 6, &mut dst).is_err());
}
#[test]
fn texture_layouts() {
    for (align, offset) in [(0, 16), (1, 128)] {
        let mut data = vec![0; offset + 1073];
        data[..4].copy_from_slice(b"TIM2");
        data[5] = align;
        data[6] = 1;
        let p = &mut data[offset..];
        p[..4].copy_from_slice(&1073u32.to_le_bytes());
        p[4..8].copy_from_slice(&1024u32.to_le_bytes());
        p[8] = 1;
        p[12] = 48;
        p[15] = 1;
        p[18] = 3;
        p[19] = 5;
        p[20] = 1;
        p[22] = 1;
        p[48] = 8;
        p[81..85].copy_from_slice(&[1, 2, 3, 128]);
        p[113..117].copy_from_slice(&[4, 5, 6, 80]);
        assert_eq!(tim2::decode(&data).unwrap().pixels, [4, 5, 6, 160]);
        data[offset + 18] |= 128;
        assert_eq!(tim2::decode(&data).unwrap().pixels, [1, 2, 3, 255]);
        assert!(tim2::decode(&data[..data.len() - 1]).is_err());
    }
}
fn chunk(tag: &[u8], data: &[u8]) -> Vec<u8> {
    let mut b = tag.to_vec();
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    if data.len() % 2 == 1 {
        b.push(0)
    }
    b
}
fn list(name: &[u8], payload: Vec<u8>) -> Vec<u8> {
    chunk(b"LIST", &[name, &payload].concat())
}
fn stream(tag: &[u8], rate: u32, count: u32) -> Vec<u8> {
    let mut h = [0; 36];
    h[..4].copy_from_slice(tag);
    h[4..8].copy_from_slice(b"H264");
    h[20] = 1;
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[32..].copy_from_slice(&count.to_le_bytes());
    list(b"strl", chunk(b"strh", &h))
}
#[test]
fn open_dml_and_longer_audio() {
    let build = |rate, audio| {
        let mut header = chunk(b"JUNK", &[42]);
        header.extend(stream(b"vids", rate, 1));
        header.extend(list(b"odml", chunk(b"dmlh", &75u32.to_le_bytes())));
        header.extend(stream(b"auds", 44100, audio));
        let mut riff = b"AVI ".to_vec();
        riff.extend(list(b"hdrl", header));
        chunk(b"RIFF", &riff)
    };
    let d = build(25, 44100);
    let t = avi::timeline(&d).unwrap();
    assert!(t.audio && t.h264);
    assert_eq!(t.length, Duration::from_secs(3));
    assert_eq!(t.at(1), Duration::from_millis(40));
    assert_eq!(
        avi::timeline(&build(25, 44100 * 4)).unwrap().length,
        Duration::from_secs(4)
    );
    assert!(avi::timeline(&build(0, 1)).is_none());
    for end in 0..d.len() {
        assert!(avi::timeline(&d[..end]).is_none());
    }
}
