#![cfg(any(target_os = "macos", target_os = "ios"))]

use roukaku_platform::{PlatformError, WindowHandle};
use roukaku_platform_common::accessibility::{
    AccessibilityActionRequest, WinitAccessibilityBridge,
};
use roukaku_ui_core::UiSemanticSnapshot;
use winit::{event::WindowEvent, event_loop::ActiveEventLoop, window::Window};

pub(crate) struct MacosAccessibilityBridge(WinitAccessibilityBridge);

impl MacosAccessibilityBridge {
    pub(crate) fn new(event_loop: &ActiveEventLoop, window: &Window, handle: WindowHandle) -> Self {
        Self(WinitAccessibilityBridge::new(
            "accessibility.macos.update",
            event_loop,
            window,
            handle,
        ))
    }

    pub(crate) fn process_event(&mut self, window: &Window, event: &WindowEvent) {
        self.0.process_event(window, event);
    }

    pub(crate) fn update(&mut self, snapshot: &UiSemanticSnapshot) -> Result<(), PlatformError> {
        self.0.update(snapshot)
    }

    pub(crate) fn drain_actions(&mut self) -> Vec<AccessibilityActionRequest> {
        self.0.drain_actions()
    }
}
