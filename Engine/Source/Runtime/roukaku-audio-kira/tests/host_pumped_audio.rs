use roukaku_audio_kira::{
    AudioAssetRevision, AudioServiceCommand, AudioServiceConfig, AudioServiceSession,
    RoukakuChunkBackendSettings,
};
use roukaku_platform::{AudioOutputLane, PlatformError};
use std::sync::atomic::AtomicBool;

#[derive(Default)]
struct ImmediateLane(u64);

impl AudioOutputLane for ImmediateLane {
    fn wait_for_capacity(&mut self, samples: usize, _: &AtomicBool) -> Result<(), PlatformError> {
        assert_eq!(samples, 800);
        Ok(())
    }

    fn submit(&mut self, samples: Vec<f32>) -> Result<Vec<f32>, PlatformError> {
        assert_eq!(samples.len(), 800);
        assert!(samples.iter().all(|s| s.is_finite()));
        assert!(samples.iter().any(|s| s.abs() > 0.01));
        self.0 += samples.len() as u64;
        Ok(samples)
    }

    fn consumed_samples(&self) -> u64 {
        self.0
    }
    fn underflow_count(&self) -> u64 {
        0
    }
}

#[test]
fn mixer_only_advances_on_host_ticks() {
    let mut mixer = AudioServiceSession::new(
        AudioServiceConfig {
            max_voices: 4,
            max_buses: 4,
            max_events: 32,
            pcm_cache_bytes: 65536,
        },
        RoukakuChunkBackendSettings {
            sample_rate: 48000,
            channels: 2,
            chunk_frames: 400,
            endpoint: Box::<ImmediateLane>::default(),
            deterministic_fixed_tick_hz: Some(60),
        },
    )
    .unwrap();
    let asset = AudioAssetRevision {
        package_id: "sample".into(),
        uri: "tone".into(),
        revision: "generated".into(),
        byte_len: 3200 * 4,
    };
    mixer
        .prepare_pcm(asset.clone(), 48000, 2, vec![0.25; 3200])
        .unwrap();
    mixer
        .apply(AudioServiceCommand::Play {
            voice_id: "cue".into(),
            bus: "main".into(),
            asset,
            start_frame: 0,
            looping: false,
        })
        .unwrap();
    assert_eq!(mixer.telemetry().submitted_samples, 0);
    mixer.poll_fixed_tick().unwrap();
    assert_eq!(mixer.telemetry().submitted_samples, 1600);
    assert_eq!(mixer.telemetry().consumed_samples, 1600);
}
