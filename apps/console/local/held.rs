//! Linux held-key and held-button state for focus snapshots and shortcuts.
//!
//! Windows answers `GetKeyState` from the window thread's own input queue.
//! Linux has no such query, so the window thread records keys and buttons
//! from winit's events instead. On X11 winit replays every held key as a
//! synthetic press when focus returns and a synthetic release when it leaves,
//! so the table matches the keyboard at each focus change. Keys are evdev
//! scan codes (what `PhysicalKeyExtScancode` reports); mouse buttons use ids
//! above the scan code range.
use std::{cell::RefCell, collections::BTreeSet};
use winit::{
    event::{DeviceEvent, ElementState, MouseButton, WindowEvent},
    keyboard::PhysicalKey,
    platform::scancode::PhysicalKeyExtScancode,
};

// evdev codes for the modifiers the Console treats as system shortcuts.
pub(crate) const VK_LCONTROL: u16 = 29;
pub(crate) const VK_RCONTROL: u16 = 97;
pub(crate) const VK_LMENU: u16 = 56;
pub(crate) const VK_RMENU: u16 = 100;
pub(crate) const VK_LWIN: u16 = 125;
pub(crate) const VK_RWIN: u16 = 126;

// Logical mouse buttons, in the order of the Windows virtual keys.
pub(crate) const VK_LBUTTON: u16 = 0x1001;
pub(crate) const VK_RBUTTON: u16 = 0x1002;
pub(crate) const VK_MBUTTON: u16 = 0x1004;
pub(crate) const VK_XBUTTON1: u16 = 0x1005;
pub(crate) const VK_XBUTTON2: u16 = 0x1006;

thread_local! {
    static HELD: RefCell<BTreeSet<u16>> = const { RefCell::new(BTreeSet::new()) };
}

pub(super) fn down(id: u16) -> bool {
    HELD.with(|held| held.borrow().contains(&id))
}

fn set(id: u16, state: ElementState) {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if state.is_pressed() {
            held.insert(id);
        } else {
            held.remove(&id);
        }
    });
}

fn key(key: PhysicalKey, state: ElementState) {
    if let Some(code) = key.to_scancode()
        && let Ok(code) = u16::try_from(code)
        && code < VK_LBUTTON
    {
        set(code, state);
    }
}

/// Record a window event. Call before anything reads held state for it.
pub(crate) fn observe_window(event: &WindowEvent) {
    match event {
        WindowEvent::KeyboardInput { event, .. } => key(event.physical_key, event.state),
        WindowEvent::MouseInput { button, state, .. } => {
            let id = match button {
                MouseButton::Left => VK_LBUTTON,
                MouseButton::Right => VK_RBUTTON,
                MouseButton::Middle => VK_MBUTTON,
                MouseButton::Back => VK_XBUTTON1,
                MouseButton::Forward => VK_XBUTTON2,
                MouseButton::Other(_) => return,
            };
            set(id, *state);
        }
        // Releases while another window has focus never reach us.
        WindowEvent::Focused(false) => HELD.with(|held| held.borrow_mut().clear()),
        _ => {}
    }
}

/// Record a raw device event, so held state stays current even when a raw
/// key arrives before (or without) its window event.
pub(crate) fn observe_device(event: &DeviceEvent) {
    if let DeviceEvent::Key(raw) = event {
        key(raw.physical_key, raw.state);
    }
}

/// Translate an X11 raw button number to the Windows raw order the layouts
/// use: 0 left, 1 right, 2 middle, 3 back, 4 forward. Wheel steps (4 to 7)
/// arrive as wheel motion instead and are dropped here.
fn raw_button(button: u32) -> Option<u32> {
    match button {
        1 => Some(0),
        3 => Some(1),
        2 => Some(2),
        8 => Some(3),
        9 => Some(4),
        _ => None,
    }
}

/// Bring a raw device event into the Windows raw numbering the seats and
/// layouts use. Wheel button presses are dropped (they also arrive as wheel motion).
pub(crate) fn raw_event(event: DeviceEvent) -> Option<DeviceEvent> {
    match event {
        DeviceEvent::Button { button, state } => {
            raw_button(button).map(|button| DeviceEvent::Button { button, state })
        }
        other => Some(other),
    }
}
