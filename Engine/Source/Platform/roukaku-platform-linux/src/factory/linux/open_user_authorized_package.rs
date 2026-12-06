use super::*;

impl LinuxHostApp {
    pub(super) fn open_user_authorized_package(
        &mut self,
        expected_hash: &str,
    ) -> Result<CachedPackageSource, PlatformError> {
        use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| {
                host_error(
                    "package.open_user_authorized",
                    "portal runtime could not start",
                )
            })?;
        let selected = runtime
            .block_on(async {
                SelectedFiles::open_file()
                    .title("Open Roukaku package")
                    .modal(true)
                    .filter(FileFilter::new("Roukaku package").glob("*.roukakupkg"))
                    .send()
                    .await?
                    .response()
            })
            .map_err(|error| {
                let code = if error.to_string().contains("cancel") {
                    PlatformErrorCode::Cancelled
                } else {
                    PlatformErrorCode::ProviderUnavailable
                };
                PlatformError::new(
                    code,
                    "package.open_user_authorized",
                    "XDG portal package selection failed",
                )
            })?;
        let uri = selected.uris().first().ok_or_else(|| {
            PlatformError::new(
                PlatformErrorCode::Cancelled,
                "package.open_user_authorized",
                "user cancelled package selection",
            )
        })?;
        let path = url::Url::parse(uri.as_str())
            .ok()
            .and_then(|uri| uri.to_file_path().ok())
            .ok_or_else(|| {
                host_error(
                    "package.open_user_authorized",
                    "portal returned a non-file package URI",
                )
            })?;
        let bytes = std::fs::read(path).map_err(|_| {
            host_error(
                "package.open_user_authorized",
                "portal-authorized package could not be read",
            )
        })?;
        self.package_cache.store_verified(expected_hash, &bytes)?;
        self.package_cache.open_source(expected_hash)
    }

    pub(super) fn start_https_package_open(
        &mut self,
        url: String,
        expected_hash: String,
        mut reply: oneshot::Sender<Result<PackageSourceHandle, PlatformError>>,
    ) {
        let completion_tx = self.package_completion_tx.clone();
        let completion_proxy = self.event_loop_proxy.clone();
        let policies = self.package_source_policies.clone();
        let package_id = self.package_id.clone();
        let policy = self.package_cache_policy.clone();
        self.pending_package_opens += 1;
        self.package_workers
            .push(PackageWorker::spawn(move |cancelled| {
                let result = (|| {
                    let cache_root = VerifiedPackageCache::platform_cache_root(&package_id)?;
                    let mut cache = VerifiedPackageCache::open(cache_root, policy)?;
                    let client =
                        roukaku_platform_common::HttpRangeClient::from_policies(&policies)?;
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| {
                            host_error("package.https.open", "HTTPS runtime could not start")
                        })?;
                    runtime.block_on(cancellable_fetch(
                        &mut reply,
                        cancelled,
                        client.fetch_into_cache(&url, &expected_hash, &mut cache),
                    ))?;
                    cache.open_source(&expected_hash)
                })();
                PackageCompletion { reply, result }.publish(&completion_tx, || {
                    let _ = completion_proxy.send_event(());
                });
            }));
    }

    pub(super) fn process_package_completions(&mut self) {
        self.package_workers.retain(|worker| !worker.is_finished());
        while let Ok(completion) = self.package_completion_rx.try_recv() {
            self.pending_package_opens = self.pending_package_opens.saturating_sub(1);
            completion.deliver(&mut self.package_sources);
        }
    }
}

impl ApplicationHandler for LinuxHostApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let sequence = self.next_sequence();
        let result = self
            .backend
            .emit_event(PlatformEvent::new(sequence, PlatformEventKind::Resumed));
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(result);
        }
        self.process_commands(event_loop);
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window_ids.get(&window_id).copied() else {
            return;
        };
        let scale_factor = self
            .windows
            .get(window)
            .ok()
            .map(|native| native.scale_factor());
        if let Some(kind) =
            roukaku_platform_common::winit_host::translate_window_event(window, scale_factor, event)
        {
            self.emit(kind);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.process_package_completions();
        while let Ok(events) = self.gamepad_events.try_recv() {
            for event in events {
                self.emit(event);
            }
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: ()) {
        self.process_package_completions();
        self.process_commands(event_loop);
    }
}

impl Drop for LinuxHostApp {
    fn drop(&mut self) {
        // Signal every request before joining any worker. Dropping the
        // fetch future also drops incomplete cache staging files.
        for worker in &mut self.package_workers {
            worker.cancel();
        }
        self.package_workers.clear();
        self.gamepad_stop.store(true, Ordering::Release);
        self.gamepad_events = std_mpsc::sync_channel(0).1;
        if let Some(worker) = self.gamepad_thread.take()
            && worker.join().is_err()
        {
            tracing::error!(
                event = "platform.linux.gamepad.worker_panic",
                diagnostic_code = "ROUKAKU_PLATFORM_GAMEPAD_WORKER_PANIC",
                "Linux Gaming Input worker panicked during shutdown"
            );
        }
    }
}

pub(super) fn linux_gamepad_worker(
    gamepads: gilrs::Gilrs,
    gamepad_mapper: roukaku_platform_common::GamepadMapper,
    stop: Arc<AtomicBool>,
    event_loop_proxy: EventLoopProxy<()>,
    tx: std_mpsc::SyncSender<Vec<PlatformEventKind>>,
) {
    roukaku_platform_common::gilrs_gamepad::run_gamepad_worker(
        "linux",
        gamepads,
        gamepad_mapper,
        stop,
        tx,
        move || event_loop_proxy.send_event(()).is_ok(),
    );
}

pub(super) type SurfaceResource = roukaku_platform_common::WgpuPresentationCore;
pub(super) use roukaku_platform_common::winit_host::{
    capture_wgpu_surface as capture_surface, create_wgpu_surface as create_surface,
};

pub(super) struct AudioResource(pub(super) roukaku_platform_common::cpal_audio::CpalAudioStream);
