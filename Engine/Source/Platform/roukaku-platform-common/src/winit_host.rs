use std::sync::{Arc, mpsc as std_mpsc};

use roukaku_platform::{
    CapturedFrame, InputState, PlatformError, PlatformErrorCode, PlatformEventKind, PointerButton,
    SurfaceHandle, TouchPhase, WindowHandle,
};
use winit::{
    event::{
        ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase as WinitTouchPhase,
        WindowEvent,
    },
    window::Window,
};

use crate::{
    CachedPackageSource, FilePackageSource, ResourceTable, WgpuPresentationCore,
    native_wgpu_instance, wgpu_device_recovery_events, wgpu_recovery_events,
};

pub fn input_state(state: ElementState) -> InputState {
    match state {
        ElementState::Pressed => InputState::Pressed,
        ElementState::Released => InputState::Released,
    }
}

pub fn pointer_button(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Back => PointerButton::Back,
        MouseButton::Forward => PointerButton::Forward,
        MouseButton::Other(value) => PointerButton::Other(value),
    }
}

pub fn touch_phase(phase: WinitTouchPhase) -> TouchPhase {
    match phase {
        WinitTouchPhase::Started => TouchPhase::Started,
        WinitTouchPhase::Moved => TouchPhase::Moved,
        WinitTouchPhase::Ended => TouchPhase::Ended,
        WinitTouchPhase::Cancelled => TouchPhase::Cancelled,
    }
}

pub fn translate_window_event(
    window: WindowHandle,
    scale_factor: Option<f64>,
    event: WindowEvent,
) -> Option<PlatformEventKind> {
    match event {
        WindowEvent::Focused(focused) => {
            Some(PlatformEventKind::WindowFocused { window, focused })
        }
        WindowEvent::CloseRequested => Some(PlatformEventKind::WindowClosed { window }),
        WindowEvent::Resized(size) => scale_factor.map(|scale_factor| {
            PlatformEventKind::WindowResized {
                window,
                width: size.width,
                height: size.height,
                scale_factor,
            }
        }),
        WindowEvent::KeyboardInput { event, .. } => Some(PlatformEventKind::Keyboard {
            window,
            physical_key: match event.physical_key {
                winit::keyboard::PhysicalKey::Code(code) => format!("{code:?}"),
                winit::keyboard::PhysicalKey::Unidentified(code) => format!("{code:?}"),
            },
            logical_key: match event.logical_key {
                winit::keyboard::Key::Named(key) => Some(format!("{key:?}")),
                winit::keyboard::Key::Character(text) => Some(text.to_string()),
                winit::keyboard::Key::Dead(_) | winit::keyboard::Key::Unidentified(_) => None,
            },
            state: input_state(event.state),
            repeat: event.repeat,
        }),
        WindowEvent::Ime(Ime::Preedit(text, cursor)) => Some(PlatformEventKind::ImePreedit {
            window,
            text,
            cursor,
        }),
        WindowEvent::Ime(Ime::Commit(text)) => {
            Some(PlatformEventKind::ImeCommit { window, text })
        }
        WindowEvent::CursorMoved { position, .. } => Some(PlatformEventKind::PointerMoved {
            window,
            x: position.x,
            y: position.y,
        }),
        WindowEvent::MouseInput { state, button, .. } => Some(PlatformEventKind::PointerButton {
            window,
            button: pointer_button(button),
            state: input_state(state),
        }),
        WindowEvent::MouseWheel { delta, .. } => {
            let (delta_x, delta_y) = match delta {
                MouseScrollDelta::LineDelta(x, y) => (x, y),
                MouseScrollDelta::PixelDelta(position) => (position.x as f32, position.y as f32),
            };
            Some(PlatformEventKind::MouseWheel {
                window,
                delta_x,
                delta_y,
            })
        }
        WindowEvent::Touch(touch) => Some(PlatformEventKind::Touch {
            window,
            id: touch.id,
            x: touch.location.x,
            y: touch.location.y,
            phase: touch_phase(touch.phase),
        }),
        _ => None,
    }
}

pub fn create_wgpu_surface(
    window: Arc<Window>,
    width: u32,
    height: u32,
) -> Result<WgpuPresentationCore, PlatformError> {
    let instance = native_wgpu_instance()?;
    let surface = instance.create_surface(window).map_err(|_| {
        PlatformError::new(
            PlatformErrorCode::ProviderUnavailable,
            "surface.create",
            "wgpu surface creation failed",
        )
    })?;
    pollster::block_on(WgpuPresentationCore::new(
        instance, surface, width, height, true,
    ))
}

pub fn capture_wgpu_surface(
    surface: &mut WgpuPresentationCore,
) -> Result<CapturedFrame, PlatformError> {
    let readback = surface.begin_capture()?;
    let (mapped_tx, mapped_rx) = std_mpsc::sync_channel(1);
    readback.map_async(move |result| {
        let _ = mapped_tx.send(result);
    });
    surface.poll(wgpu::PollType::wait_indefinitely())?;
    mapped_rx
        .recv()
        .map_err(|_| {
            PlatformError::new(
                PlatformErrorCode::ProviderUnavailable,
                "surface.capture",
                "GPU readback callback was lost",
            )
        })?
        .map_err(|_| {
            PlatformError::new(
                PlatformErrorCode::ProviderUnavailable,
                "surface.capture",
                "GPU readback mapping failed",
            )
        })?;
    readback.finish()
}

pub fn recover_surface_present_error(
    surfaces: &mut ResourceTable<WgpuPresentationCore, SurfaceHandle>,
    surface: SurfaceHandle,
    result: &Result<(), PlatformError>,
) -> Vec<PlatformEventKind> {
    let Err(error) = result else {
        return Vec::new();
    };
    match error.code {
        PlatformErrorCode::ContextLost => {
            let recovered = surfaces
                .get_mut(surface)
                .and_then(|surface| surface.reconfigure_after_loss())
                .is_ok();
            wgpu_recovery_events("wgpu_hardware", recovered)
        }
        PlatformErrorCode::DeviceLost => {
            let recovered = surfaces
                .get_mut(surface)
                .and_then(|surface| pollster::block_on(surface.recover_device()).map(|_| ()))
                .is_ok();
            wgpu_device_recovery_events("wgpu_hardware", recovered)
        }
        _ => Vec::new(),
    }
}

pub enum PackageSourceResource {
    Bundled(FilePackageSource),
    Cached(CachedPackageSource),
}

impl PackageSourceResource {
    pub fn read_range(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, PlatformError> {
        match self {
            Self::Bundled(source) => source.read_range(offset, length),
            Self::Cached(source) => source.read_range(offset, length),
        }
    }
}
