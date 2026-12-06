use super::*;

impl AudioResource {
    pub(super) fn new(
        request: AudioOutputRequest,
        audio_wake: AudioWakeRegistration,
    ) -> Result<
        (
            Self,
            roukaku_platform_common::NativeAudioProducer,
            AudioDeviceFormat,
        ),
        PlatformError,
    > {
        let (stream, producer, format) = roukaku_platform_common::cpal_audio::CpalAudioStream::open(
            "CoreAudio",
            None,
            request,
            audio_wake,
            false,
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
    pub(super) kind: DecodeKind,
    pub(super) next_sequence: u64,
    video: Option<video_stream::VideoStream>,
}

impl DecodeResource {
    pub(super) fn new(kind: DecodeKind) -> Result<Self, PlatformError> {
        Ok(Self {
            kind,
            next_sequence: 1,
            video: None,
        })
    }

    pub(super) fn decode(
        &mut self,
        request: PlatformDecodeRequest,
    ) -> Result<DecodeOutput, PlatformError> {
        if request.sequence != self.next_sequence
            || request.kind != self.kind
            || (request.bytes.is_empty()
                != (request.stream_action == roukaku_platform::DecodeStreamAction::Next))
            || (request.stream_action != roukaku_platform::DecodeStreamAction::Next
                && !supported_codec(request.kind, &request.codec))
            || !request.description.is_empty()
            || request.sample_rate.is_some()
            || request.channels.is_some()
            || request.coded_width.is_some()
            || request.coded_height.is_some()
        {
            return Err(PlatformError::new(
                PlatformErrorCode::InvalidState,
                "decode.submit",
                "decode request sequence, kind, codec, payload, or metadata is invalid",
            ));
        }
        let next_sequence = self.next_sequence.checked_add(1).ok_or_else(|| {
            PlatformError::new(
                PlatformErrorCode::InvalidState,
                "decode.submit",
                "decode request sequence overflowed",
            )
        })?;
        let output = match (request.kind, request.stream_action) {
            (DecodeKind::Video, roukaku_platform::DecodeStreamAction::Start) => {
                let video = video_stream::VideoStream::open(&request)?;
                let descriptor = video.descriptor();
                self.video = Some(video);
                descriptor
            }
            (DecodeKind::Video, roukaku_platform::DecodeStreamAction::Next) => self
                .video
                .as_mut()
                .ok_or_else(|| host_error("decode.stream.next", "video stream is not open"))?
                .next()?,
            (DecodeKind::Image, roukaku_platform::DecodeStreamAction::OneShot) => {
                decode_image(request)?
            }
            (DecodeKind::Audio, roukaku_platform::DecodeStreamAction::OneShot) => {
                decode_avfoundation(request)?
            }
            _ => {
                return Err(host_error(
                    "decode.submit",
                    "unsupported decode stream action",
                ));
            }
        };
        self.next_sequence = next_sequence;
        Ok(output)
    }
}

pub(super) fn supported_codec(kind: DecodeKind, codec: &str) -> bool {
    match kind {
        DecodeKind::Image => matches!(codec, "png" | "jpeg" | "jpg" | "webp"),
        DecodeKind::Audio => matches!(codec, "mp3" | "aac" | "opus" | "mp4" | "webm"),
        DecodeKind::Video => matches!(codec, "h264" | "vp9" | "mp4" | "webm"),
    }
}

pub(super) fn decode_image(request: PlatformDecodeRequest) -> Result<DecodeOutput, PlatformError> {
    let result = roukaku_media::ImageDecodeProvider
        .decode(&roukaku_media::DecodeRequest {
            kind: roukaku_media::DecodeKind::Image,
            codec: request.codec,
            bytes: request.bytes,
            profile: "macos-release".to_string(),
        })
        .map_err(media_decode_error)?;
    match result.output {
        MediaDecodeOutput::CpuBuffer { bytes, format } => {
            Ok(DecodeOutput::CpuBuffer { format, bytes })
        }
        MediaDecodeOutput::AudioPcmI16 { .. } | MediaDecodeOutput::AudioPcmF32 { .. } => Err(
            host_error("decode.submit", "image decoder returned audio PCM"),
        ),
        MediaDecodeOutput::MediaSurfaceToken(_) => Err(host_error(
            "decode.submit",
            "image decoder returned an unsupported external media surface",
        )),
    }
}
