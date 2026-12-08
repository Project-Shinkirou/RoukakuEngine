use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use roukaku_platform::{AudioOutputLane, AudioWakeRegistration, PlatformError, PlatformErrorCode};
use rtrb::{Consumer, Producer, RingBuffer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioQueueTelemetry {
    pub queued_samples: u64,
    pub consumed_samples: u64,
    pub underflow_count: u64,
}

#[derive(Default)]
struct SharedTelemetry {
    queued_samples: AtomicU64,
    consumed_samples: AtomicU64,
    underflow_count: AtomicU64,
    output_latency_samples: AtomicU64,
}

#[derive(Clone)]
pub struct AudioQueueTelemetryReader {
    shared: Arc<SharedTelemetry>,
}

impl AudioQueueTelemetryReader {
    pub fn snapshot(&self) -> AudioQueueTelemetry {
        AudioQueueTelemetry {
            queued_samples: self.shared.queued_samples.load(Ordering::Acquire),
            consumed_samples: self.shared.consumed_samples.load(Ordering::Acquire),
            underflow_count: self.shared.underflow_count.load(Ordering::Relaxed),
        }
    }
}

pub struct NativeAudioProducer {
    ready: Producer<Vec<f32>>,
    recycled: Consumer<Vec<f32>>,
    chunk_samples: usize,
    wake: AudioWakeRegistration,
    observed_wake: u64,
    telemetry: Arc<SharedTelemetry>,
}

impl NativeAudioProducer {
    pub fn try_submit_owned(&mut self, samples: Vec<f32>) -> Result<Vec<f32>, PlatformError> {
        if samples.len() != self.chunk_samples || self.ready.slots() == 0 {
            return Err(queue_overflow(
                "audio output lane has no capacity for the chunk",
            ));
        }
        // Reserve the replacement allocation and account for these samples
        // before the callback can consume and recycle the submitted chunk.
        let replacement = self
            .recycled
            .pop()
            .map_err(|_| queue_overflow("audio output lane has no recycled allocation"))?;
        self.telemetry
            .queued_samples
            .fetch_add(samples.len() as u64, Ordering::Release);
        self.ready
            .push(samples)
            .expect("the sole producer checked ready queue capacity");
        Ok(replacement)
    }
}

impl AudioOutputLane for NativeAudioProducer {
    fn wait_for_capacity(
        &mut self,
        requested_samples: usize,
        stop: &AtomicBool,
    ) -> Result<(), PlatformError> {
        if requested_samples != self.chunk_samples {
            return Err(PlatformError::new(
                PlatformErrorCode::IntegrityMismatch,
                "audio.lane.wait",
                "mixer chunk size does not match the opened output lane",
            ));
        }
        while self.ready.slots() == 0 || self.recycled.slots() == 0 {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Some(sequence) = self
                .wake
                .wait_timeout(self.observed_wake, std::time::Duration::from_millis(20))
            {
                self.observed_wake = sequence;
            }
        }
        Ok(())
    }

    fn submit(&mut self, samples: Vec<f32>) -> Result<Vec<f32>, PlatformError> {
        self.try_submit_owned(samples)
    }

    fn consumed_samples(&self) -> u64 {
        self.telemetry.consumed_samples.load(Ordering::Acquire)
    }

    fn output_latency_samples(&self) -> u64 {
        self.telemetry
            .output_latency_samples
            .load(Ordering::Acquire)
    }

    fn underflow_count(&self) -> u64 {
        self.telemetry.underflow_count.load(Ordering::Relaxed)
    }
}

const MIN_UNDERFLOW_RAMP_FRAMES: usize = 32;
const UNDERFLOW_RAMP_FRAMES: usize = 64;

struct CurrentChunk {
    samples: Vec<f32>,
    offset: usize,
}

pub struct NativeAudioConsumer {
    ready: Consumer<Vec<f32>>,
    recycled: Producer<Vec<f32>>,
    current: Option<CurrentChunk>,
    last_frame: Vec<f32>,
    ramp_origin: Vec<f32>,
    fade_out_frames: usize,
    fade_out_remaining: usize,
    channel_cursor: usize,
    in_underflow: bool,
    fade_in_remaining: usize,
    telemetry: Arc<SharedTelemetry>,
}

impl NativeAudioConsumer {
    pub fn record_output_latency(
        &self,
        latency: std::time::Duration,
        sample_rate: u32,
        channels: u16,
        callback_samples: usize,
    ) {
        let samples = latency
            .as_nanos()
            .saturating_mul(u128::from(sample_rate))
            .saturating_mul(u128::from(channels))
            / 1_000_000_000;
        self.telemetry.output_latency_samples.store(
            (samples.min(u128::from(u64::MAX)) as u64).saturating_add(callback_samples as u64),
            Ordering::Release,
        );
    }

    /// Copies only into the final device callback buffer. Source chunks remain owned and are
    /// returned whole to the mixer after the last sample is consumed.
    pub fn pop_samples(&mut self, target: &mut [f32]) -> usize {
        let mut written = 0;
        while written < target.len() {
            if self.current.is_none() {
                let Ok(samples) = self.ready.pop() else {
                    break;
                };
                self.current = Some(CurrentChunk { samples, offset: 0 });
            }
            let current = self.current.as_mut().expect("current chunk exists");
            let available = current.samples.len() - current.offset;
            let count = available.min(target.len() - written);
            target[written..written + count]
                .copy_from_slice(&current.samples[current.offset..current.offset + count]);
            current.offset += count;
            written += count;
            if current.offset == current.samples.len() {
                let chunk = self.current.take().expect("completed chunk exists").samples;
                self.recycled
                    .push(chunk)
                    .expect("recycle queue capacity invariant must hold");
            }
        }
        if written != 0 {
            self.telemetry
                .queued_samples
                .fetch_sub(written as u64, Ordering::Release);
            self.telemetry
                .consumed_samples
                .fetch_add(written as u64, Ordering::Release);
        }
        written
    }

    pub fn pop_sample(&mut self) -> Option<f32> {
        let mut sample = [0.0];
        (self.pop_samples(&mut sample) == 1).then_some(sample[0])
    }

    pub fn record_underflow(&self) {
        self.telemetry
            .underflow_count
            .fetch_add(1, Ordering::Relaxed);
    }

    /// Fills a device callback, smoothing and recording any queue underflow.
    pub fn fill_output_f32(&mut self, output: &mut [f32]) -> bool {
        let filled = self.pop_samples(output);
        self.track_ready_samples(&mut output[..filled]);
        self.fill_underflow(output.len() - filled, |index, sample| {
            output[filled + index] = sample
        })
    }

    pub fn fill_output_i16(&mut self, output: &mut [i16]) -> bool {
        self.fill_converted(output, |sample| {
            (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
        })
    }

    pub fn fill_output_u16(&mut self, output: &mut [u16]) -> bool {
        self.fill_converted(output, |sample| {
            ((sample.clamp(-1.0, 1.0) * 0.5 + 0.5) * f32::from(u16::MAX)) as u16
        })
    }

    fn fill_converted<T>(&mut self, output: &mut [T], convert: impl Fn(f32) -> T) -> bool {
        let mut scratch = [0.0_f32; 1024];
        let mut written = 0;
        while written < output.len() {
            let requested = scratch.len().min(output.len() - written);
            let filled = self.pop_samples(&mut scratch[..requested]);
            self.track_ready_samples(&mut scratch[..filled]);
            for (target, &sample) in output[written..written + filled].iter_mut().zip(&scratch) {
                *target = convert(sample);
            }
            written += filled;
            if filled != requested {
                break;
            }
        }
        self.fill_underflow(output.len() - written, |index, sample| {
            output[written + index] = convert(sample)
        })
    }

    /// Fills a stereo device callback that exposes PCM as pairs.
    pub fn fill_output_stereo_f32(&mut self, output: &mut [(f32, f32)]) -> bool {
        let mut scratch = [0.0; 1024];
        let mut written = 0;
        while written < output.len() {
            let requested = (output.len() - written).min(scratch.len() / 2) * 2;
            let filled = self.pop_samples(&mut scratch[..requested]);
            self.track_ready_samples(&mut scratch[..filled]);
            let frames = scratch[..filled].as_chunks::<2>().0;
            for (target, &[left, right]) in output[written..].iter_mut().zip(frames) {
                *target = (left, right);
            }
            written += frames.len();
            if filled != requested {
                break;
            }
        }
        self.fill_underflow((output.len() - written) * 2, |index, sample| {
            let target = &mut output[written + index / 2];
            if index % 2 == 0 {
                target.0 = sample;
            } else {
                target.1 = sample;
            }
        })
    }

    fn track_ready_samples(&mut self, mut samples: &mut [f32]) {
        if samples.is_empty() {
            return;
        }
        if self.in_underflow {
            self.in_underflow = false;
            self.ramp_origin.copy_from_slice(&self.last_frame);
            self.fade_in_remaining = UNDERFLOW_RAMP_FRAMES;
        }
        let channels = self.last_frame.len();
        while self.fade_in_remaining > 0 && !samples.is_empty() {
            let count = (channels - self.channel_cursor).min(samples.len());
            let gain = (UNDERFLOW_RAMP_FRAMES - self.fade_in_remaining) as f32
                / (UNDERFLOW_RAMP_FRAMES - 1) as f32;
            for (channel, sample) in samples[..count].iter_mut().enumerate() {
                let origin = self.ramp_origin[self.channel_cursor + channel];
                *sample = origin * (1.0 - gain) + *sample * gain;
            }
            self.remember_samples(&samples[..count]);
            if self.channel_cursor == 0 {
                self.fade_in_remaining -= 1;
            }
            samples = &mut samples[count..];
        }
        self.remember_samples(samples);
    }

    fn remember_samples(&mut self, samples: &[f32]) {
        let channels = self.last_frame.len();
        let end = (self.channel_cursor + samples.len()) % channels;
        let tail = &samples[samples.len().saturating_sub(channels)..];
        let start = (end + channels - tail.len()) % channels;
        let first = tail.len().min(channels - start);
        self.last_frame[start..start + first].copy_from_slice(&tail[..first]);
        self.last_frame[..tail.len() - first].copy_from_slice(&tail[first..]);
        self.channel_cursor = end;
    }

    fn fill_underflow(&mut self, sample_count: usize, mut write: impl FnMut(usize, f32)) -> bool {
        if sample_count == 0 {
            return false;
        }
        let channels = self.last_frame.len();
        if !self.in_underflow {
            self.ramp_origin.copy_from_slice(&self.last_frame);
            // Keep a useful ramp when the callback runs out just before its end.
            self.fade_out_frames = sample_count
                .div_ceil(channels)
                .clamp(MIN_UNDERFLOW_RAMP_FRAMES, UNDERFLOW_RAMP_FRAMES);
            self.fade_out_remaining = self.fade_out_frames;
        }
        let ramp_samples = (self.fade_out_remaining * channels)
            .saturating_sub(self.channel_cursor)
            .min(sample_count);
        for index in 0..ramp_samples {
            let position = self.channel_cursor + index;
            let channel = position % channels;
            let gain = (self.fade_out_remaining - 1 - position / channels) as f32
                / self.fade_out_frames as f32;
            let sample = if gain == 0.0 {
                0.0
            } else {
                self.ramp_origin[channel] * gain
            };
            self.last_frame[channel] = sample;
            write(index, sample);
        }
        self.fade_out_remaining -= (self.channel_cursor + ramp_samples) / channels;
        for index in ramp_samples..sample_count {
            write(index, 0.0);
        }
        self.channel_cursor = (self.channel_cursor + sample_count) % channels;
        self.in_underflow = true;
        self.record_underflow();
        true
    }
}

pub struct NativeAudioQueue;

impl NativeAudioQueue {
    /// Computes the device queue capacity, including mobile scheduling headroom.
    pub fn device_chunk_capacity(request: &roukaku_platform::AudioOutputRequest) -> usize {
        let buffered_frames = if cfg!(any(
            target_os = "android",
            target_os = "ios",
            target_env = "ohos"
        )) {
            let minimum = (u64::from(request.sample_rate) * 150).div_ceil(1000) as usize;
            request.max_buffered_frames.max(minimum)
        } else {
            request.max_buffered_frames
        };
        buffered_frames.div_ceil(request.chunk_frames)
    }

    /// Creates a mono queue. Use create_interleaved for multichannel output.
    pub fn create(
        chunk_capacity: usize,
        chunk_samples: usize,
        wake: AudioWakeRegistration,
    ) -> Result<
        (
            NativeAudioProducer,
            NativeAudioConsumer,
            AudioQueueTelemetryReader,
        ),
        PlatformError,
    > {
        Self::create_interleaved(chunk_capacity, chunk_samples, 1, wake)
    }

    /// Creates a queue for interleaved PCM with the given channel count.
    pub fn create_interleaved(
        chunk_capacity: usize,
        chunk_samples: usize,
        channels: usize,
        wake: AudioWakeRegistration,
    ) -> Result<
        (
            NativeAudioProducer,
            NativeAudioConsumer,
            AudioQueueTelemetryReader,
        ),
        PlatformError,
    > {
        if chunk_capacity == 0
            || chunk_samples == 0
            || channels == 0
            || !chunk_samples.is_multiple_of(channels)
        {
            return Err(PlatformError::new(
                PlatformErrorCode::InvalidState,
                "audio.queue.create",
                "audio output capacity, chunk size, or channel count is invalid",
            ));
        }
        let (ready_producer, ready_consumer) = RingBuffer::new(chunk_capacity);
        let (mut recycle_producer, recycle_consumer) = RingBuffer::new(chunk_capacity);
        for _ in 0..chunk_capacity {
            recycle_producer
                .push(vec![0.0; chunk_samples])
                .expect("new recycle queue has declared capacity");
        }
        let telemetry = Arc::new(SharedTelemetry::default());
        Ok((
            NativeAudioProducer {
                ready: ready_producer,
                recycled: recycle_consumer,
                chunk_samples,
                wake,
                observed_wake: 0,
                telemetry: Arc::clone(&telemetry),
            },
            NativeAudioConsumer {
                ready: ready_consumer,
                recycled: recycle_producer,
                current: None,
                last_frame: vec![0.0; channels],
                ramp_origin: vec![0.0; channels],
                fade_out_frames: 0,
                fade_out_remaining: 0,
                channel_cursor: 0,
                in_underflow: false,
                fade_in_remaining: 0,
                telemetry: Arc::clone(&telemetry),
            },
            AudioQueueTelemetryReader { shared: telemetry },
        ))
    }
}

fn queue_overflow(message: &'static str) -> PlatformError {
    PlatformError::new(PlatformErrorCode::QueueOverflow, "audio.submit", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_without_a_recycled_chunk_leaves_ready_queue_unchanged() {
        let (mut producer, mut consumer, telemetry) =
            NativeAudioQueue::create(1, 2, AudioWakeRegistration::default()).unwrap();
        producer.try_submit_owned(vec![1.0, 2.0]).unwrap();
        assert_eq!(consumer.pop_sample(), Some(1.0));
        assert!(producer.try_submit_owned(vec![3.0, 4.0]).is_err());
        assert_eq!(consumer.pop_sample(), Some(2.0));
        assert_eq!(consumer.pop_sample(), None);
        assert_eq!(telemetry.snapshot().queued_samples, 0);

        producer.try_submit_owned(vec![5.0, 6.0]).unwrap();
        assert_eq!(consumer.pop_sample(), Some(5.0));
        assert_eq!(consumer.pop_sample(), Some(6.0));
        assert_eq!(telemetry.snapshot().consumed_samples, 4);
    }

    #[test]
    fn device_audio_is_bit_exact_before_starvation() {
        let (mut producer, mut consumer, _) =
            NativeAudioQueue::create_interleaved(2, 6, 2, AudioWakeRegistration::default())
                .unwrap();
        let samples = [-0.0_f32, 0.0, -0.9123, 0.15, f32::MIN_POSITIVE, 0.9231];
        producer.try_submit_owned(samples.to_vec()).unwrap();
        let mut first = [0.0; 2];
        let mut second = [0.0; 4];
        assert!(!consumer.fill_output_f32(&mut first));
        assert!(!consumer.fill_output_f32(&mut second));
        assert!(
            first
                .into_iter()
                .chain(second)
                .zip(samples)
                .all(|(actual, expected)| { actual.to_bits() == expected.to_bits() })
        );
    }

    #[test]
    fn stereo_starvation_and_recovery_ramp_without_full_scale_steps() {
        let (mut producer, mut consumer, telemetry) =
            NativeAudioQueue::create_interleaved(2, 128, 2, AudioWakeRegistration::default())
                .unwrap();
        producer.try_submit_owned([1.0, -0.5].repeat(64)).unwrap();
        let mut gap = [(0.0, 0.0); 104];
        assert!(consumer.fill_output_stereo_f32(&mut gap));
        assert_eq!(gap[63], (1.0, -0.5));
        assert_eq!(gap[103], (0.0, -0.0));
        assert!(gap[63..].windows(2).all(|pair| {
            (0.0..=0.026).contains(&(pair[0].0 - pair[1].0)) && pair[1].1 == -0.5 * pair[1].0
        }));
        let mut silent = [1_i16; 16];
        assert!(consumer.fill_output_i16(&mut silent));
        assert_eq!(silent, [0; 16]);

        producer.try_submit_owned([1.0, -0.5].repeat(64)).unwrap();
        let mut first = [0.0; 12];
        let mut second = [0.0; 116];
        assert!(!consumer.fill_output_f32(&mut first));
        assert!(!consumer.fill_output_f32(&mut second));
        let recovery = [first.as_slice(), second.as_slice()].concat();
        assert_eq!(&recovery[..2], &[0.0, -0.0]);
        assert_eq!(&recovery[126..], &[1.0, -0.5]);
        assert!(recovery.windows(4).step_by(2).all(|pair| {
            (0.0..=0.017).contains(&(pair[2] - pair[0])) && pair[3] == -0.5 * pair[2]
        }));
        assert_eq!(telemetry.snapshot().underflow_count, 2);
        assert_eq!(telemetry.snapshot().consumed_samples, 256);
    }
    #[test]
    fn short_gap_recovery_starts_at_the_last_ramp_sample() {
        let (mut producer, mut consumer, _) =
            NativeAudioQueue::create(2, 2, AudioWakeRegistration::default()).unwrap();
        producer.try_submit_owned(vec![1.0, 1.0]).unwrap();
        let mut first = [0.0; 3];
        assert!(consumer.fill_output_f32(&mut first));
        assert!(first[2] > 0.96);

        producer.try_submit_owned(vec![-1.0, -1.0]).unwrap();
        let mut next = [0.0; 2];
        assert!(!consumer.fill_output_f32(&mut next));
        assert_eq!(next[0], first[2]);
        assert!((next[1] - next[0]).abs() < 0.04);
    }
}
