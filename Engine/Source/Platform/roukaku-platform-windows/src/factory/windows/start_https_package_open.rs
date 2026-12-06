use super::*;

impl WindowsHostApp {
    pub(super) fn start_https_package_open(
        &mut self,
        url: String,
        expected_hash: String,
        reply: oneshot::Sender<Result<PackageSourceHandle, PlatformError>>,
    ) {
        let completion_tx = self.package_completion_tx.clone();
        let policies = self.package_source_policies.clone();
        let package_id = self.package_id.clone();
        let policy = self.package_cache_policy.clone();
        let event_loop_proxy = self.event_loop_proxy.clone();
        self.pending_package_opens += 1;
        thread::spawn(move || {
            let result = (|| {
                let cache_root = VerifiedPackageCache::platform_cache_root(&package_id)?;
                let mut cache = VerifiedPackageCache::open(cache_root, policy)?;
                let client = roukaku_platform_common::HttpRangeClient::from_policies(&policies)?;
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| {
                        host_error("package.https.open", "HTTPS runtime could not start")
                    })?;
                runtime.block_on(client.fetch_into_cache(&url, &expected_hash, &mut cache))?;
                cache.open_source(&expected_hash)
            })();
            if completion_tx
                .send(PackageCompletion { reply, result })
                .is_ok()
                && event_loop_proxy.send_event(()).is_err()
            {
                tracing::error!(
                    event = "platform.windows.package_completion_wake.failed",
                    diagnostic_code = "ROUKAKU_PLATFORM_EVENT_LOOP_CLOSED",
                    "Windows package completion could not wake the event loop"
                );
            }
        });
    }

    pub(super) fn start_audio_output_open(
        &mut self,
        request: AudioOutputRequest,
        reply: oneshot::Sender<Result<OpenedAudioOutput, PlatformError>>,
    ) {
        let completion_tx = self.audio_completion_tx.clone();
        let event_loop_proxy = self.event_loop_proxy.clone();
        let audio_wake = self.backend.audio_wake();
        let test_null_audio = self.test_null_audio;
        self.pending_audio_opens += 1;
        thread::spawn(move || {
            let result = AudioResource::new(request, audio_wake, test_null_audio);
            if completion_tx
                .send(AudioCompletion { reply, result })
                .is_ok()
                && event_loop_proxy.send_event(()).is_err()
            {
                tracing::error!(
                    event = "platform.windows.audio_completion_wake.failed",
                    diagnostic_code = "ROUKAKU_PLATFORM_EVENT_LOOP_CLOSED",
                    "Windows audio completion could not wake the event loop"
                );
            }
        });
    }

    pub(super) fn process_audio_completions(&mut self) {
        while let Ok(completion) = self.audio_completion_rx.try_recv() {
            self.pending_audio_opens = self.pending_audio_opens.saturating_sub(1);
            let result = completion.result.and_then(|(resource, lane, format)| {
                let handle = self.audio_outputs.insert(resource)?;
                Ok(OpenedAudioOutput {
                    handle,
                    format,
                    lane: Box::new(lane),
                    capture: None,
                })
            });
            let _ = completion.reply.send(result);
        }
    }

    pub(super) fn process_package_completions(&mut self) {
        while let Ok(completion) = self.package_completion_rx.try_recv() {
            self.pending_package_opens = self.pending_package_opens.saturating_sub(1);
            let result = completion.result.and_then(|source| {
                self.package_sources
                    .insert(PackageSourceResource::Cached(source))
            });
            let _ = completion.reply.send(result);
        }
    }
}

impl ApplicationHandler for WindowsHostApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        let sequence = self.next_sequence();
        let result = self
            .backend
            .emit_event(PlatformEvent::new(sequence, PlatformEventKind::Resumed));
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(result);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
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
        if let (Ok(native), Some(bridge)) = (
            self.windows.get(window),
            self.accessibility.get_mut(&window_id),
        ) {
            bridge.process_event(native.as_ref(), &event);
        }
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
        self.process_audio_completions();
        self.process_commands(event_loop);
        let accessibility_actions = self
            .accessibility
            .values_mut()
            .flat_map(WindowsAccessibilityBridge::drain_actions)
            .collect::<Vec<_>>();
        for request in accessibility_actions {
            self.emit(PlatformEventKind::AccessibilityAction {
                window: request.window,
                semantic_id: request.semantic_id,
                action: request.action,
                value: request.value,
            });
        }
        while let Ok(events) = self.gamepad_events.try_recv() {
            for event in events {
                self.emit(event);
            }
        }
        // The gamepad worker owns the backend and wakes this event loop
        // when it has a bounded batch. There is intentionally no render-
        // or input-driven timer here; gilrs' internal 250 ms wait is only
        // a low-frequency discovery fallback on platforms without a
        // hotplug handle.
        event_loop.set_control_flow(ControlFlow::Wait);
    }
}

pub(super) struct PackageCompletion {
    pub(super) reply: oneshot::Sender<Result<PackageSourceHandle, PlatformError>>,
    pub(super) result: Result<CachedPackageSource, PlatformError>,
}

pub(super) struct AudioCompletion {
    pub(super) reply: oneshot::Sender<Result<OpenedAudioOutput, PlatformError>>,
    pub(super) result: Result<
        (
            AudioResource,
            roukaku_platform_common::NativeAudioProducer,
            AudioDeviceFormat,
        ),
        PlatformError,
    >,
}

pub(super) type PackageSourceResource = roukaku_platform_common::winit_host::PackageSourceResource;

impl Drop for WindowsHostApp {
    fn drop(&mut self) {
        self.gamepad_stop.store(true, Ordering::Release);
        self.gamepad_events = std_mpsc::sync_channel(0).1;
        if let Some(worker) = self.gamepad_thread.take()
            && worker.join().is_err()
        {
            tracing::error!(
                event = "platform.windows.gamepad.worker_panic",
                diagnostic_code = "ROUKAKU_PLATFORM_GAMEPAD_WORKER_PANIC",
                "Windows Gaming Input worker panicked during shutdown"
            );
        }
    }
}

pub(super) fn windows_gamepad_worker(
    gamepads: gilrs::Gilrs,
    gamepad_mapper: roukaku_platform_common::GamepadMapper,
    stop: Arc<AtomicBool>,
    event_loop_proxy: EventLoopProxy<()>,
    tx: std_mpsc::SyncSender<Vec<PlatformEventKind>>,
) {
    roukaku_platform_common::gilrs_gamepad::run_gamepad_worker(
        "windows",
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
