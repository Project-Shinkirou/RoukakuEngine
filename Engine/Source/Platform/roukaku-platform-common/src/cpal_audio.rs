use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use roukaku_platform::{
    AudioDeviceFormat, AudioOutputRequest, AudioWakeRegistration, PlatformError, PlatformErrorCode,
};

use crate::{NativeAudioConsumer, NativeAudioProducer, NativeAudioQueue, NullAudioDevice};

enum AudioBackendStream {
    Device(cpal::Stream),
    TestNull(NullAudioDevice),
}

pub struct CpalAudioStream {
    backend_name: &'static str,
    stream: AudioBackendStream,
    #[cfg(feature = "platform-test-driver")]
    stream_error: Arc<AtomicBool>,
    paused: bool,
}

impl CpalAudioStream {
    pub fn open(
        backend_name: &'static str,
        host_id: Option<cpal::HostId>,
        request: AudioOutputRequest,
        audio_wake: AudioWakeRegistration,
        test_null_audio: bool,
    ) -> Result<(Self, NativeAudioProducer, AudioDeviceFormat), PlatformError> {
        if request.sample_rate == 0
            || request.channels == 0
            || request.max_buffered_frames == 0
            || request.chunk_frames == 0
        {
            return Err(PlatformError::new(
                PlatformErrorCode::InvalidState,
                "audio.open",
                "audio output format and queue capacity must be non-zero",
            ));
        }
        let format = AudioDeviceFormat {
            sample_rate: request.sample_rate,
            channels: request.channels,
        };
        if test_null_audio {
            let paused = request.start_paused;
            let (stream, producer) = NullAudioDevice::open(request, audio_wake)?;
            return Ok((
                Self {
                    backend_name,
                    stream: AudioBackendStream::TestNull(stream),
                    #[cfg(feature = "platform-test-driver")]
                    stream_error: Arc::new(AtomicBool::new(false)),
                    paused,
                },
                producer,
                format,
            ));
        }
        let host = match host_id {
            Some(id) => cpal::host_from_id(id).map_err(|_| {
                unavailable("audio.open", format!("{backend_name} host is unavailable"))
            })?,
            None => cpal::default_host(),
        };
        let device = host.default_output_device().ok_or_else(|| {
            unavailable(
                "audio.open",
                format!("{backend_name} default output device is unavailable"),
            )
        })?;
        let requested_rate = request.sample_rate;
        let supported = device
            .supported_output_configs()
            .map_err(|_| {
                unavailable(
                    "audio.open",
                    format!("{backend_name} output format enumeration failed"),
                )
            })?
            .filter(|range| {
                range.channels() == request.channels
                    && range.min_sample_rate() <= requested_rate
                    && range.max_sample_rate() >= requested_rate
                    && sample_format_rank(range.sample_format()).is_some()
            })
            .map(|range| range.with_sample_rate(requested_rate))
            .min_by_key(|config| sample_format_rank(config.sample_format()))
            .ok_or_else(|| {
                unavailable(
                    "audio.open",
                    format!(
                        "{backend_name} has no exact supported format for the requested rate and channels"
                    ),
                )
            })?;
        let config: cpal::StreamConfig = supported.into();
        let chunk_samples = request
            .chunk_frames
            .checked_mul(usize::from(request.channels))
            .ok_or_else(|| {
                PlatformError::new(
                    PlatformErrorCode::InvalidState,
                    "audio.open",
                    "audio output queue capacity overflows",
                )
            })?;
        let chunk_capacity = NativeAudioQueue::device_chunk_capacity(&request);
        let (producer, consumer, _queue_telemetry) = NativeAudioQueue::create_interleaved(
            chunk_capacity,
            chunk_samples,
            usize::from(request.channels),
            audio_wake.clone(),
        )?;
        let stream_error = Arc::new(AtomicBool::new(false));
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => build_typed_stream::<f32, _>(
                &device,
                config,
                consumer,
                &stream_error,
                &audio_wake,
                request.sample_rate,
                request.channels,
                NativeAudioConsumer::fill_output_f32,
            ),
            cpal::SampleFormat::I16 => build_typed_stream::<i16, _>(
                &device,
                config,
                consumer,
                &stream_error,
                &audio_wake,
                request.sample_rate,
                request.channels,
                NativeAudioConsumer::fill_output_i16,
            ),
            cpal::SampleFormat::U16 => build_typed_stream::<u16, _>(
                &device,
                config,
                consumer,
                &stream_error,
                &audio_wake,
                request.sample_rate,
                request.channels,
                NativeAudioConsumer::fill_output_u16,
            ),
            _ => {
                return Err(unavailable(
                    "audio.open",
                    format!("{backend_name} sample format is unsupported"),
                ));
            }
        }
        .map_err(|_| {
            unavailable(
                "audio.open",
                format!("{backend_name} output stream creation failed"),
            )
        })?;
        if !request.start_paused {
            stream.play().map_err(|_| {
                unavailable(
                    "audio.open",
                    format!("{backend_name} output stream could not start"),
                )
            })?;
        }
        Ok((
            Self {
                backend_name,
                stream: AudioBackendStream::Device(stream),
                #[cfg(feature = "platform-test-driver")]
                stream_error,
                paused: request.start_paused,
            },
            producer,
            format,
        ))
    }

    pub fn pause(&mut self) -> Result<(), PlatformError> {
        if self.paused {
            return Err(PlatformError::new(
                PlatformErrorCode::InvalidState,
                "audio.pause",
                format!("{} output is already paused", self.backend_name),
            ));
        }
        match &self.stream {
            AudioBackendStream::Device(stream) => stream.pause().map_err(|_| {
                unavailable(
                    "audio.pause",
                    format!("{} output could not pause", self.backend_name),
                )
            })?,
            AudioBackendStream::TestNull(stream) => stream.pause()?,
        }
        self.paused = true;
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), PlatformError> {
        if !self.paused {
            return Err(PlatformError::new(
                PlatformErrorCode::InvalidState,
                "audio.resume",
                format!("{} output is not paused", self.backend_name),
            ));
        }
        match &self.stream {
            AudioBackendStream::Device(stream) => stream.play().map_err(|_| {
                unavailable(
                    "audio.resume",
                    format!("{} output could not resume", self.backend_name),
                )
            })?,
            AudioBackendStream::TestNull(stream) => stream.resume()?,
        }
        self.paused = false;
        Ok(())
    }

    #[cfg(feature = "platform-test-driver")]
    pub fn inject_device_loss(&mut self) {
        self.stream_error.store(true, Ordering::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_typed_stream<T, F>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut consumer: NativeAudioConsumer,
    stream_error: &Arc<AtomicBool>,
    audio_wake: &AudioWakeRegistration,
    sample_rate: u32,
    channels: u16,
    fill: F,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    F: FnMut(&mut NativeAudioConsumer, &mut [T]) -> bool + Send + 'static,
{
    let error = Arc::clone(stream_error);
    let wake = audio_wake.clone();
    let error_wake = audio_wake.clone();
    let mut fill = fill;
    device.build_output_stream(
        config,
        move |output: &mut [T], info| {
            let time = info.timestamp();
            consumer.record_output_latency(
                time.playback.duration_since(time.callback),
                sample_rate,
                channels,
                output.len(),
            );
            let _ = fill(&mut consumer, output);
            wake.notify();
        },
        move |_stream_error_value| {
            error.store(true, Ordering::Release);
            error_wake.notify();
        },
        None,
    )
}

fn sample_format_rank(format: cpal::SampleFormat) -> Option<u8> {
    match format {
        cpal::SampleFormat::F32 => Some(0),
        cpal::SampleFormat::I16 => Some(1),
        cpal::SampleFormat::U16 => Some(2),
        _ => None,
    }
}

fn unavailable(operation: &'static str, message: String) -> PlatformError {
    PlatformError::new(PlatformErrorCode::ProviderUnavailable, operation, message)
}
