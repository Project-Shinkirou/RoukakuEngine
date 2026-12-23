use roukaku_legacy_media::{
    composite::Raster,
    playback::{Packet, Playback},
};
use std::{
    io,
    sync::mpsc,
    time::{Duration, Instant},
};
#[test]
fn clipped_modulation_and_sprite() {
    let src = [255, 0, 0, 255, 0, 255, 0, 128];
    assert!(Raster::new(&src, usize::MAX, 2).is_none());
    let r = Raster::new(&src, 2, 1).unwrap();
    let mut out = [0, 0, 0, 17, 0, 0, 0, 18];
    r.modulated_region(&mut out, 2, (-1, 0), [0, 0, 2, 1], [255, 128, 255, 255]);
    assert_eq!(out, [0, 64, 0, 17, 0, 0, 0, 18]);
    r.sprite(&mut out, 2, [0, 0, 2, 1], [0, 0, 32, 16], [255; 4]);
    assert_eq!(out, [255, 0, 0, 17, 0, 128, 0, 18]);
    r.viewport(&mut out, 2, (0, 0), [0, 0, 32, 16], 255);
    assert_eq!(out, [255, 0, 0, 17, 0, 192, 0, 18]);
}
#[test]
fn full_queue_drop_unblocks_decoder() {
    let (ready, wait) = mpsc::channel();
    let (done, exit) = mpsc::channel();
    let player = Playback::<(), u8>::spawn("blocked", 1, move |tx, stop| {
        tx.send(Packet::Picture(Duration::ZERO, 1)).unwrap();
        ready.send(()).unwrap();
        let closed = tx.send(Packet::Picture(Duration::ZERO, 2)).is_err();
        done.send(closed && stop.load(std::sync::atomic::Ordering::Acquire))
            .unwrap();
        Ok(())
    })
    .unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(player);
    assert!(exit.try_recv().unwrap());
}
#[test]
fn clock_and_final_picture() {
    let mut player = Playback::spawn("clock", 4, |tx, _| {
        tx.send(Packet::Timeline {
            length: Duration::from_millis(1),
            frame_duration: Duration::from_millis(1),
        })
        .unwrap();
        tx.send(Packet::Audio(Duration::from_millis(120))).unwrap();
        tx.send(Packet::Picture(Duration::ZERO, 7)).unwrap();
        Ok(())
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while player.current().is_none() {
        player.poll(|duration| duration).unwrap();
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    player.pause(true);
    let at = player.elapsed();
    assert_eq!(player.length(), Some(Duration::from_millis(120)));
    assert_eq!(player.current(), Some(&7));
    assert!(!player.finished());
    player.poll(|_| unreachable!()).unwrap();
    assert_eq!(at, player.elapsed());
    player.pause(false);
    while !player.finished() {
        player.poll(|_| unreachable!()).unwrap();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(player.elapsed(), Duration::from_millis(120));
}
#[test]
fn forwards_failure() {
    let mut p =
        Playback::<(), ()>::spawn("fail", 1, |_, _| Err(io::Error::other("bad stream"))).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Err(e) = p.poll(|_| unreachable!()) {
            assert_eq!(e.to_string(), "bad stream");
            break;
        }
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
}
