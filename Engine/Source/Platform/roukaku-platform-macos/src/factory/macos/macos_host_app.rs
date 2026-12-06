use super::*;

impl ApplicationHandler for MacosHostApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        let sequence = self.next_sequence();
        let result = self
            .backend
            .emit_event(PlatformEvent::new(sequence, PlatformEventKind::Resumed));
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(result);
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.emit(PlatformEventKind::Suspended);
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
        let actions = self
            .accessibility
            .values_mut()
            .flat_map(MacosAccessibilityBridge::drain_actions)
            .collect::<Vec<_>>();
        for request in actions {
            self.emit(PlatformEventKind::AccessibilityAction {
                window: request.window,
                semantic_id: request.semantic_id,
                action: request.action,
                value: request.value,
            });
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }
}

pub(super) struct PackageCompletion {
    pub(super) reply: oneshot::Sender<Result<PackageSourceHandle, PlatformError>>,
    pub(super) result: Result<CachedPackageSource, PlatformError>,
}

pub(super) type PackageSourceResource = roukaku_platform_common::winit_host::PackageSourceResource;

#[cfg(target_os = "macos")]
impl Drop for MacosHostApp {
    fn drop(&mut self) {
        self.gamepad_stop.store(true, Ordering::Release);
        if let Some(worker) = self.gamepad_thread.take()
            && worker.join().is_err()
        {
            tracing::error!(
                event = "platform.macos.gamepad.worker_panic",
                "macOS gamepad worker panicked during shutdown"
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) use roukaku_platform_common::gilrs_gamepad::raw_gamepad_event;

pub(super) type SurfaceResource = roukaku_platform_common::WgpuPresentationCore;
pub(super) use roukaku_platform_common::winit_host::{
    capture_wgpu_surface as capture_surface, create_wgpu_surface as create_surface,
};

pub(super) struct AudioResource(pub(super) roukaku_platform_common::cpal_audio::CpalAudioStream);
