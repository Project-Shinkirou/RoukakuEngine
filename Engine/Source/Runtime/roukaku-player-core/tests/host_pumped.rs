//! A Worker supplies monotonic time and bounded bytes. No window, device or file
//! handle is required to advance a timeline and produce CPU pixels and PCM.
use roukaku_byte_source::{BoundedByteSource, ByteRange, ByteSourceError, MemoryByteSource};
use roukaku_media::{CANONICAL_CHANNELS, CANONICAL_SAMPLE_RATE, PcmAsset, PlayerDecodedAudio};
use roukaku_media_core::{
    CpuRendererProvider, DrawCommand, RenderTargetFormat, Renderer2DProvider, RendererCreateRequest,
};
use roukaku_player_core::{PlayerTimelineScheduler, PlayerTimelineTask, PlayerTimelineTaskAction};

#[test]
fn host_pumped_output() {
    let mut timeline = PlayerTimelineScheduler::new(1);
    timeline
        .schedule(
            PlayerTimelineTask {
                schema: "roukaku.player_timeline_task.v1".into(),
                task_id: "cue".into(),
                target: Some("scene".into()),
                action: PlayerTimelineTaskAction::Start,
                duration_ms: Some(16),
                fence: None,
            },
            100,
        )
        .unwrap();
    assert!(timeline.poll(115).unwrap().is_empty());
    let mut timeline = PlayerTimelineScheduler::restore(timeline.snapshot()).unwrap();
    assert_eq!(timeline.poll(116).unwrap()[0].task_id, "cue");
    assert!(timeline.poll(116).unwrap().is_empty());
    assert!(timeline.poll(115).is_err());

    let source = MemoryByteSource::new(vec![0, 12, 34, 56, 255, 0]);
    let revision = source.stat().unwrap().revision;
    let range = ByteRange { offset: 1, len: 4 };
    assert!(matches!(
        source.read_range(revision, range, 3),
        Err(ByteSourceError::RangeLimit)
    ));
    let color = source.read_range(revision, range, 4).unwrap();
    let mut renderer = CpuRendererProvider
        .create(RendererCreateRequest {
            width: 2,
            height: 1,
            format: RenderTargetFormat::Rgba8Srgb,
            profile: "cpu".into(),
        })
        .unwrap();
    let frame = renderer
        .capture_frame(&[
            DrawCommand::clear([0, 0, 0, 255]),
            DrawCommand::rect(
                "pixel",
                1,
                0,
                1,
                1,
                color.bytes.as_slice().try_into().unwrap(),
            ),
        ])
        .unwrap();
    assert_eq!(frame.bytes, [0, 0, 0, 255, 12, 34, 56, 255]);

    let mono = PlayerDecodedAudio::from_i16(48_000, 1, vec![i16::MIN, i16::MAX], 2).unwrap();
    let stereo = mono
        .convert_to(CANONICAL_SAMPLE_RATE, CANONICAL_CHANNELS, 4)
        .unwrap();
    let pcm = PcmAsset::from_canonical_samples("cue", stereo.samples).unwrap();
    assert_eq!(pcm.frame_count(), 2);
    assert_eq!(pcm.samples.as_slice(), &[-1.0, -1.0, 1.0, 1.0]);
}
