//! Bounded decoder and timestamp-driven video presentation. The first audio
//! packet establishes the playback origin. Dropping the receiver unblocks send.
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
pub enum Packet<A, I> {
    Timeline {
        length: Duration,
        frame_duration: Duration,
    },
    Audio(A),
    Picture(Duration, I),
    Failed(String),
}
pub struct Playback<A, I> {
    stop: Arc<AtomicBool>,
    rx: Option<Receiver<Packet<A, I>>>,
    worker: Option<JoinHandle<()>>,
    started: Option<Instant>,
    paused: Option<Instant>,
    current: Option<I>,
    pending: Option<(Duration, I)>,

    frame_time: Duration,
    frame_duration: Duration,
    audio_end: Duration,
    finished: bool,
    length: Option<Duration>,
}
impl<A, I> Drop for Playback<A, I> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.rx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl<A: Send + 'static, I: Send + 'static> Playback<A, I> {
    pub fn spawn(
        name: &str,
        capacity: usize,
        decode: impl FnOnce(&SyncSender<Packet<A, I>>, &AtomicBool) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let (tx, rx) = sync_channel(capacity);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let worker = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(&tx, &cancel)))
                        .unwrap_or_else(|_| Err(io::Error::other("decoder panicked")));
                if let Err(e) = result {
                    let _ = tx.send(Packet::Failed(e.to_string()));
                }
            })?;
        Ok(Self {
            stop,
            rx: Some(rx),
            worker: Some(worker),
            started: None,
            paused: None,
            current: None,
            pending: None,

            frame_time: Duration::ZERO,
            audio_end: Duration::ZERO,
            frame_duration: Duration::from_millis(33),
            finished: false,
            length: None,
        })
    }
    pub fn pause(&mut self, value: bool) {
        if value {
            self.paused.get_or_insert_with(Instant::now);
        } else if let Some(at) = self.paused.take()
            && let Some(begin) = &mut self.started
        {
            *begin += at.elapsed();
        }
    }
    pub fn elapsed(&self) -> Duration {
        self.started.map_or(Duration::ZERO, |start| {
            let elapsed = self
                .paused
                .unwrap_or_else(Instant::now)
                .saturating_duration_since(start);
            elapsed.min(self.length.unwrap_or(Duration::MAX))
        })
    }

    pub fn current(&self) -> Option<&I> {
        self.current.as_ref()
    }
    pub fn finished(&self) -> bool {
        self.finished
    }
    pub fn length(&self) -> Option<Duration> {
        self.length
    }
    /// Submit audio and return its actual duration, including any initial alignment.
    pub fn poll(&mut self, mut audio: impl FnMut(A) -> Duration) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        let rx = self.rx.as_ref().expect("receiver lives until drop");
        while self.paused.is_none() {
            if let Some((due, _)) = &self.pending {
                if self.started.get_or_insert_with(Instant::now).elapsed() < *due {
                    break;
                }
                if *due > self.frame_time {
                    self.frame_duration = *due - self.frame_time
                }
                self.frame_time = *due;
                self.current = self.pending.take().map(|v| v.1);
            }
            match rx.try_recv() {
                Ok(Packet::Timeline {
                    length,
                    frame_duration,
                }) => {
                    self.length = Some(length);
                    self.frame_duration = frame_duration;
                }
                Ok(Packet::Audio(pcm)) => {
                    self.audio_end = audio(pcm);
                    if let Some(length) = self.length.as_mut() {
                        *length = (*length).max(self.audio_end);
                    }
                    self.started = Some(Instant::now());
                }
                Ok(Packet::Picture(at, img)) => self.pending = Some((at, img)),
                Ok(Packet::Failed(msg)) => return Err(io::Error::other(msg)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // Keep the final picture until both
                    // the video cadence and aligned PCM have ended.
                    let end = self.length.unwrap_or_else(|| {
                        self.frame_time
                            .saturating_add(self.frame_duration)
                            .max(self.audio_end)
                    });
                    if self.started.is_none_or(|start| start.elapsed() >= end) {
                        self.finished = true;
                        return Ok(());
                    }
                    break;
                }
            }
        }
        Ok(())
    }
}
