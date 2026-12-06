use super::*;

pub(super) struct AudioResource(roukaku_platform_common::cpal_audio::CpalAudioStream);

impl AudioResource {
    pub(super) fn new(
        request: AudioOutputRequest,
        audio_wake: AudioWakeRegistration,
        test_null_audio: bool,
    ) -> Result<
        (
            Self,
            roukaku_platform_common::NativeAudioProducer,
            AudioDeviceFormat,
        ),
        PlatformError,
    > {
        let (stream, producer, format) = roukaku_platform_common::cpal_audio::CpalAudioStream::open(
            "WASAPI",
            None,
            request,
            audio_wake,
            test_null_audio,
        )?;
        Ok((Self(stream), producer, format))
    }

    pub(super) fn pause(&mut self) -> Result<(), PlatformError> {
        self.0.pause()
    }

    pub(super) fn resume(&mut self) -> Result<(), PlatformError> {
        self.0.resume()
    }

    #[cfg(feature = "platform-test-driver")]
    pub(super) fn inject_device_loss(&mut self) {
        self.0.inject_device_loss();
    }
}

pub(super) struct DecodeResource {
    pub(super) requests: Option<std_mpsc::SyncSender<DecodeWork>>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) worker: Option<thread::JoinHandle<()>>,
}

pub(super) struct DecodeWork {
    pub(super) request: PlatformDecodeRequest,
    pub(super) reply: oneshot::Sender<Result<DecodeOutput, PlatformError>>,
}

pub(super) struct DecodeWorkerState {
    pub(super) kind: DecodeKind,
    pub(super) provider: roukaku_media::WindowsMediaFoundationDecodeProvider,
    pub(super) next_sequence: u64,
    pub(super) video_stream: Option<WindowsVideoStreamState>,
    pub(super) audio_stream: Option<roukaku_media::WindowsAudioStreamDecoder>,
}

pub(super) struct WindowsVideoStreamState {
    pub(super) max_frames: u64,
    pub(super) max_decoded_byte_count: u64,
    pub(super) decoder: roukaku_media::WindowsVideoStreamDecoder,
    pub(super) pending: Option<roukaku_media::DecodedVideoFrame>,
    pub(super) frame_count: u64,
    pub(super) decoded_byte_count: u64,
    pub(super) end_emitted: bool,
}

impl DecodeResource {
    pub(super) fn new(kind: DecodeKind) -> Result<Self, PlatformError> {
        let (request_tx, request_rx) = std_mpsc::sync_channel::<DecodeWork>(2);
        let (ready_tx, ready_rx) = std_mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker = thread::Builder::new()
            .name("roukaku-windows-decode".to_owned())
            .spawn(move || {
                let mut state = match DecodeWorkerState::new(kind) {
                    Ok(state) => {
                        let _ = ready_tx.send(Ok(()));
                        state
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                while !worker_stop.load(Ordering::Acquire) {
                    let Ok(work) = request_rx.recv() else {
                        return;
                    };
                    let result = state.decode(work.request);
                    let _ = work.reply.send(result);
                }
            })
            .map_err(|_| host_error("decode.open", "decode worker could not start"))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                requests: Some(request_tx),
                stop,
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                drop(request_tx);
                let _ = worker.join();
                Err(error)
            }
            Err(_) => {
                drop(request_tx);
                let _ = worker.join();
                Err(host_error(
                    "decode.open",
                    "decode worker stopped before initialization",
                ))
            }
        }
    }

    pub(super) fn submit(
        &self,
        request: PlatformDecodeRequest,
        reply: oneshot::Sender<Result<DecodeOutput, PlatformError>>,
    ) {
        let Some(requests) = self.requests.as_ref() else {
            let _ = reply.send(Err(host_error("decode.submit", "decode worker is closed")));
            return;
        };
        match requests.try_send(DecodeWork { request, reply }) {
            Ok(()) => {}
            Err(std_mpsc::TrySendError::Full(work)) => {
                let _ = work.reply.send(Err(host_error(
                    "decode.submit",
                    "decode worker queue is full",
                )));
            }
            Err(std_mpsc::TrySendError::Disconnected(work)) => {
                let _ = work
                    .reply
                    .send(Err(host_error("decode.submit", "decode worker is closed")));
            }
        }
    }
}

impl Drop for DecodeResource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Close the sender before joining so a worker waiting for the next
        // request observes channel closure immediately.
        self.requests.take();
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::error!(
                event = "platform.windows.decode.worker_panic",
                diagnostic_code = "ROUKAKU_PLATFORM_DECODE_WORKER_PANIC",
                "Windows decode worker panicked during shutdown"
            );
        }
    }
}
