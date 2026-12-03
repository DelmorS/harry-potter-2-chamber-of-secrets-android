//! Pointer and key capture for menus the engine draws itself (the start menu).
//!
//! While [`capturing`], the input pump does not translate touch, mouse or keyboard events into
//! game input; it queues them here as window-normalised [`Event`]s, and the menu drains them once
//! per engine tick. Gameplay input (and the on-screen touch controls) stay quiet until the menu
//! releases the capture, so a tap on a menu button can never also walk Harry forward.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

/// Stage of a pointer press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

/// One captured input event. Coordinates are fractions of the window (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Pointer { x: f32, y: f32, phase: Phase },
    /// Escape or the Android Back button.
    Back,
    /// Keyboard navigation (`Up`/`Down`/`Enter`) for desktop runs.
    Previous,
    Next,
    Confirm,
}

/// Events kept while the menu is not draining (a hung menu must not grow memory).
const MAX_QUEUED: usize = 256;

static CAPTURE: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<Event>> = Mutex::new(Vec::new());

/// Starts or stops the capture. Stopping drops anything still queued.
pub fn set_capture(on: bool) {
    CAPTURE.store(on, Ordering::Relaxed);
    if !on {
        QUEUE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether the pump currently diverts input to the menu.
pub fn capturing() -> bool {
    CAPTURE.load(Ordering::Relaxed)
}

/// Queues an event; ignored when no menu is capturing.
pub fn push(event: Event) {
    if !capturing() {
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() < MAX_QUEUED {
        queue.push(event);
    }
}

/// Takes every queued event in arrival order.
pub fn drain() -> Vec<Event> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Translates a flattened SDL event, `None` for events the menu does not use.
/// `window` is the window size in pixels (mouse coordinates are pixels; fingers are normalised).
pub fn translate(event: &crate::input_pump::SdlEvent, window: (f32, f32)) -> Option<Event> {
    use crate::input_pump::sdl_event as k;
    let normalised = |x: f32, y: f32, phase: Phase| (window.0 > 0.0 && window.1 > 0.0).then(|| Event::Pointer { x: x / window.0, y: y / window.1, phase });
    match event.kind {
        k::FINGERDOWN => Some(Event::Pointer { x: event.finger_x, y: event.finger_y, phase: Phase::Down }),
        k::FINGERMOTION => Some(Event::Pointer { x: event.finger_x, y: event.finger_y, phase: Phase::Move }),
        k::FINGERUP => Some(Event::Pointer { x: event.finger_x, y: event.finger_y, phase: Phase::Up }),
        // Touch also synthesises mouse events; the finger events above already carry the touch.
        k::MOUSEBUTTONDOWN if !event.touch_mouse => normalised(event.motion_x as f32, event.motion_y as f32, Phase::Down),
        k::MOUSEBUTTONUP if !event.touch_mouse => normalised(event.motion_x as f32, event.motion_y as f32, Phase::Up),
        k::MOUSEMOTION if !event.touch_mouse => normalised(event.motion_x as f32, event.motion_y as f32, Phase::Move),
        k::KEYDOWN => match event.key_sym {
            0x1B => Some(Event::Back),
            0x4000_0052 => Some(Event::Previous), // SDLK_UP
            0x4000_0051 => Some(Event::Next),     // SDLK_DOWN
            0x0D => Some(Event::Confirm),
            _ => None,
        },
        k::CONTROLLERBUTTONDOWN => {
            use crate::game_controller::button as b;
            match event.joy_button as i32 {
                b::DPAD_UP => Some(Event::Previous),
                b::DPAD_DOWN => Some(Event::Next),
                b::A | b::START => Some(Event::Confirm),
                b::B | b::BACK => Some(Event::Back),
                _ => None,
            }
        }
        k::CONTROLLERAXISMOTION if event.joy_axis as i32 == crate::game_controller::axis::LEFT_Y => {
            // One step per push past the threshold; the stick has to come back before the next.
            let value = event.joy_axis_value;
            let previous = STICK_STEP.load(Ordering::Relaxed);
            let now = if value <= -STICK_PRESS { -1 } else if value >= STICK_PRESS { 1 } else if value.abs() < STICK_RELEASE { 0 } else { previous };
            STICK_STEP.store(now, Ordering::Relaxed);
            match (previous, now) {
                (0, -1) => Some(Event::Previous),
                (0, 1) => Some(Event::Next),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Left stick menu step state: -1 up, 1 down, 0 centred.
static STICK_STEP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
const STICK_PRESS: i32 = 20000;
const STICK_RELEASE: i32 = 12000;

/// Whether the pump should swallow `event` while capturing (everything pointer or keyboard).
pub fn swallows(event: &crate::input_pump::SdlEvent) -> bool {
    use crate::input_pump::sdl_event as k;
    matches!(
        event.kind,
        k::FINGERDOWN | k::FINGERUP | k::FINGERMOTION | k::MOUSEBUTTONDOWN | k::MOUSEBUTTONUP | k::MOUSEMOTION | k::MOUSEWHEEL | k::KEYDOWN | k::KEYUP | k::TEXTINPUT
            | k::CONTROLLERBUTTONDOWN | k::CONTROLLERBUTTONUP | k::CONTROLLERAXISMOTION
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_pump::{SdlEvent, sdl_event as k};

    #[test]
    fn finger_events_keep_their_normalised_position() {
        let event = SdlEvent { kind: k::FINGERDOWN, finger_x: 0.25, finger_y: 0.75, ..SdlEvent::default() };
        assert_eq!(translate(&event, (100.0, 100.0)), Some(Event::Pointer { x: 0.25, y: 0.75, phase: Phase::Down }));
    }

    #[test]
    fn touch_synthesised_mouse_events_are_dropped() {
        let event = SdlEvent { kind: k::MOUSEBUTTONDOWN, touch_mouse: true, motion_x: 10, motion_y: 10, ..SdlEvent::default() };
        assert_eq!(translate(&event, (100.0, 100.0)), None);
    }

    #[test]
    fn mouse_pixels_become_fractions() {
        let event = SdlEvent { kind: k::MOUSEBUTTONUP, motion_x: 50, motion_y: 25, ..SdlEvent::default() };
        assert_eq!(translate(&event, (100.0, 100.0)), Some(Event::Pointer { x: 0.5, y: 0.25, phase: Phase::Up }));
    }

    #[test]
    fn gamepad_navigates() {
        use crate::game_controller::{axis, button};
        let press = |b: i32| SdlEvent { kind: k::CONTROLLERBUTTONDOWN, joy_button: b as u8, ..SdlEvent::default() };
        assert_eq!(translate(&press(button::DPAD_DOWN), (1.0, 1.0)), Some(Event::Next));
        assert_eq!(translate(&press(button::A), (1.0, 1.0)), Some(Event::Confirm));
        assert_eq!(translate(&press(button::B), (1.0, 1.0)), Some(Event::Back));
        let stick = |v: i32| SdlEvent { kind: k::CONTROLLERAXISMOTION, joy_axis: axis::LEFT_Y as u8, joy_axis_value: v, ..SdlEvent::default() };
        assert_eq!(translate(&stick(-30000), (1.0, 1.0)), Some(Event::Previous));
        assert_eq!(translate(&stick(-32000), (1.0, 1.0)), None);
        assert_eq!(translate(&stick(0), (1.0, 1.0)), None);
        assert_eq!(translate(&stick(25000), (1.0, 1.0)), Some(Event::Next));
        assert_eq!(translate(&stick(0), (1.0, 1.0)), None);
    }

    #[test]
    fn escape_is_back() {
        let event = SdlEvent { kind: k::KEYDOWN, key_sym: 0x1B, ..SdlEvent::default() };
        assert_eq!(translate(&event, (1.0, 1.0)), Some(Event::Back));
    }
}
