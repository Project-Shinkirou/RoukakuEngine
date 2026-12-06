use super::*;

impl ApplicationHandler for AndroidHostApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        if self.resumed {
            return;
        }
        self.resumed = true;
        if let Err(error) = self.restore_surfaces() {
            self.player_result = Some(Err(error));
            return;
        }
        for handle in self.audio_outputs.handles().collect::<Vec<_>>() {
            if let Err(error) = self
                .audio_outputs
                .get_mut(handle)
                .and_then(|audio| audio.set_suspended(false))
            {
                self.player_result = Some(Err(error));
                return;
            }
        }
        self.emit(PlatformEventKind::Resumed);
        if let Some(player) = self.player.take() {
            match thread::Builder::new()
                .name("roukaku-player-android".to_string())
                .spawn(player)
            {
                Ok(thread) => self.player_thread = Some(thread),
                Err(_) => {
                    self.player_result = Some(Err(host_error(
                        "player.start",
                        "Android Player thread could not be started",
                    )))
                }
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if !self.resumed {
            return;
        }
        self.resumed = false;
        for handle in self.audio_outputs.handles().collect::<Vec<_>>() {
            if let Err(error) = self
                .audio_outputs
                .get_mut(handle)
                .and_then(|audio| audio.set_suspended(true))
            {
                self.player_result = Some(Err(error));
            }
        }
        self.suspend_surfaces();
        self.emit(PlatformEventKind::Suspended);
    }

    fn memory_warning(&mut self, _event_loop: &ActiveEventLoop) {
        self.emit(PlatformEventKind::MemoryPressure {
            level: MemoryPressureLevel::Critical,
        });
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
        let accessibility_actions = match self.accessibility.as_mut() {
            Some(accessibility) => match accessibility.drain_actions() {
                Ok(actions) => actions,
                Err(error) => {
                    self.player_result = Some(Err(error));
                    event_loop.exit();
                    return;
                }
            },
            None => Vec::new(),
        };
        for action in accessibility_actions {
            self.emit(PlatformEventKind::AccessibilityAction {
                window: action.window,
                semantic_id: action.semantic_id,
                action: action.action,
                value: action.value,
            });
        }
        let window = self.window_ids.values().next().copied();
        let bridge_events = match super::super::drain_bridge_events(window) {
            Ok(events) => events,
            Err(error) => {
                self.player_result = Some(Err(error));
                event_loop.exit();
                return;
            }
        };
        for event in bridge_events {
            match event {
                PlatformEventKind::AudioFocusChanged { state } => {
                    let handles = self.audio_outputs.handles().collect::<Vec<_>>();
                    for handle in handles {
                        if let Err(error) = self
                            .audio_outputs
                            .get_mut(handle)
                            .and_then(|audio| audio.apply_focus(state))
                        {
                            tracing::error!(
                                event = "platform.android.audio.focus_apply_failed",
                                diagnostic_code = ?error.code,
                                operation = %error.operation,
                                "Android audio focus change could not be applied"
                            );
                        }
                    }
                    self.emit(PlatformEventKind::AudioFocusChanged { state });
                }
                other => self.emit(other),
            }
        }
        if self.player_result.is_none()
            && let Ok(result) = self.player_result_rx.try_recv()
        {
            let failed = result.is_err();
            self.player_result = Some(result);
            if failed {
                event_loop.exit();
            }
        }
        if self.player_result.as_ref().is_some_and(Result::is_err) {
            event_loop.exit();
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: ()) {
        self.process_commands(event_loop);
        self.process_package_completions();
    }
}

pub(super) use roukaku_platform_common::winit_host::capture_wgpu_surface as capture_surface;

pub(super) fn host_error(operation: &'static str, message: &'static str) -> PlatformError {
    PlatformError::new(PlatformErrorCode::InvalidState, operation, message)
}
