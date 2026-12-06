use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
    time::Duration,
};

use gilrs::{Axis, Button, EventType};
use roukaku_platform::{GamepadControl, PlatformEventKind};

use crate::{GamepadMapper, RawGamepadEvent};

pub fn raw_gamepad_event(event: gilrs::Event) -> Option<RawGamepadEvent> {
    let raw_device_id = u32::try_from(usize::from(event.id)).ok()?;
    let map_button = |button| match button {
        Button::South => Some(GamepadControl::South),
        Button::East => Some(GamepadControl::East),
        Button::West => Some(GamepadControl::West),
        Button::North => Some(GamepadControl::North),
        Button::DPadUp => Some(GamepadControl::DpadUp),
        Button::DPadDown => Some(GamepadControl::DpadDown),
        Button::DPadLeft => Some(GamepadControl::DpadLeft),
        Button::DPadRight => Some(GamepadControl::DpadRight),
        Button::LeftTrigger => Some(GamepadControl::LeftShoulder),
        Button::RightTrigger => Some(GamepadControl::RightShoulder),
        Button::LeftTrigger2 => Some(GamepadControl::LeftTrigger),
        Button::RightTrigger2 => Some(GamepadControl::RightTrigger),
        Button::LeftThumb => Some(GamepadControl::LeftStickButton),
        Button::RightThumb => Some(GamepadControl::RightStickButton),
        Button::Start => Some(GamepadControl::Start),
        Button::Select => Some(GamepadControl::Select),
        _ => None,
    };
    let map_axis = |axis| match axis {
        Axis::LeftStickX => Some(GamepadControl::LeftStickX),
        Axis::LeftStickY => Some(GamepadControl::LeftStickY),
        Axis::RightStickX => Some(GamepadControl::RightStickX),
        Axis::RightStickY => Some(GamepadControl::RightStickY),
        _ => None,
    };
    match event.event {
        EventType::Connected => Some(RawGamepadEvent::Connected { raw_device_id }),
        EventType::Disconnected => Some(RawGamepadEvent::Disconnected { raw_device_id }),
        EventType::ButtonPressed(button, _) | EventType::ButtonRepeated(button, _) => {
            map_button(button).map(|control| RawGamepadEvent::Button {
                raw_device_id,
                control,
                pressed: true,
            })
        }
        EventType::ButtonReleased(button, _) => {
            map_button(button).map(|control| RawGamepadEvent::Button {
                raw_device_id,
                control,
                pressed: false,
            })
        }
        EventType::ButtonChanged(button, value, _) => map_button(button).map(|control| {
            if matches!(
                control,
                GamepadControl::LeftTrigger | GamepadControl::RightTrigger
            ) {
                RawGamepadEvent::Axis {
                    raw_device_id,
                    control,
                    value,
                }
            } else {
                RawGamepadEvent::Button {
                    raw_device_id,
                    control,
                    pressed: value >= 0.5,
                }
            }
        }),
        EventType::AxisChanged(axis_value, value, _) => {
            map_axis(axis_value).map(|control| RawGamepadEvent::Axis {
                raw_device_id,
                control,
                value,
            })
        }
        EventType::Dropped | EventType::ForceFeedbackEffectCompleted => None,
        _ => None,
    }
}

pub fn run_gamepad_worker<W>(
    platform: &'static str,
    mut gamepads: gilrs::Gilrs,
    mut gamepad_mapper: GamepadMapper,
    stop: Arc<AtomicBool>,
    tx: std_mpsc::SyncSender<Vec<PlatformEventKind>>,
    mut wake: W,
) where
    W: FnMut() -> bool,
{
    while !stop.load(Ordering::Acquire) {
        let Some(event) = gamepads.next_event_blocking(Some(Duration::from_millis(250))) else {
            continue;
        };
        let Some(raw_event) = raw_gamepad_event(event) else {
            continue;
        };
        let mapped = match gamepad_mapper.apply_checked(raw_event) {
            Ok(events) => events,
            Err(error) => {
                tracing::warn!(
                    event = "platform.gamepad.invalid_event",
                    platform,
                    diagnostic_code = ?error.code,
                    operation = %error.operation,
                    "gamepad event was rejected"
                );
                continue;
            }
        };
        if mapped.is_empty() || tx.send(mapped).is_err() {
            return;
        }
        if !wake() {
            tracing::debug!(
                event = "platform.gamepad.wake.closed",
                platform,
                diagnostic_code = "ROUKAKU_PLATFORM_EVENT_LOOP_CLOSED",
                "event loop was already closed after a gamepad batch"
            );
            return;
        }
    }
}
