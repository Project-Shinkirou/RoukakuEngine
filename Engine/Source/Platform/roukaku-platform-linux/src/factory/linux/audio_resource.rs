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
            "ALSA",
            Some(cpal::HostId::Alsa),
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

pub(super) fn host_error(operation: &'static str, message: &'static str) -> PlatformError {
    PlatformError::new(PlatformErrorCode::ProviderUnavailable, operation, message)
}

pub(super) fn default_roots(package_id: &str) -> Option<super::super::HostRoots> {
    let project = directories::ProjectDirs::from("com", "RoukakuEngine", package_id)?;
    Some(super::super::HostRoots {
        save_base: project.data_dir().join("SavedGames"),
        bundle_root: std::env::current_exe().ok()?.parent()?.to_path_buf(),
    })
}
