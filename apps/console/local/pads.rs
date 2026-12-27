//! Windows Gaming Input supplies standard controls and stable object identity.
//! Read only on the window thread. Polling is never part of replay or resimulation.
use super::{Button, Event, Result, Seats};
use ax_core::input::{PadAxes, controls::PAD};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Gaming::Input::{Gamepad, GamepadButtons as Key, GamepadReading},
    Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
};

const BUTTONS: [Key; 14] = [
    Key::A,
    Key::B,
    Key::X,
    Key::Y,
    Key::LeftShoulder,
    Key::RightShoulder,
    Key::LeftThumbstick,
    Key::RightThumbstick,
    Key::DPadUp,
    Key::DPadDown,
    Key::DPadLeft,
    Key::DPadRight,
    Key::Menu,
    Key::View,
];

pub(super) fn button(i: usize) -> Option<(u16, &'static str)> {
    let code = match i {
        14 => Button::PAD_LT,
        15 => Button::PAD_RT,
        _ => BUTTONS.get(i)?.0 as u16,
    };
    Some((code, PAD[i]))
}

pub(super) fn device(seat: usize) -> u16 {
    seat as u16 + 2 // keyboard and pointer are 0 and 1
}

#[derive(Clone, Copy)]
struct Reading {
    buttons: Key,
    axes: PadAxes,
}

impl From<GamepadReading> for Reading {
    fn from(r: GamepadReading) -> Self {
        let axis = |v: f64| (v.clamp(-1., 1.) * f64::from(i16::MAX)).round() as i16;
        let trigger = |v: f64| (v.clamp(0., 1.) * f64::from(u16::MAX)).round() as u16;
        let sticks = [
            [axis(r.LeftThumbstickX), axis(r.LeftThumbstickY)],
            [axis(r.RightThumbstickX), axis(r.RightThumbstickY)],
        ];
        Self {
            buttons: r.Buttons,
            axes: PadAxes::quantize(
                sticks,
                [trigger(r.LeftTrigger), trigger(r.RightTrigger)],
                4096,
                2048,
            )
            .expect("dead zones inside full travel"),
        }
    }
}

#[derive(Default)]
pub(super) struct Pad {
    owner: Option<Gamepad>,
    // Display the current Windows list number. Ownership follows the object.
    pub number: u32,
    last: Option<Reading>,
}

impl Pad {
    pub(super) fn joined(&self) -> bool {
        self.owner.is_some()
    }

    pub(super) fn forget(&mut self) {
        self.last = None;
    }
}

// Keep this non-Send guard after the controllers so that all their WinRT
// references drop before the apartment. winit's window thread uses STA.
pub(super) struct Apartment(PhantomData<Rc<()>>);

impl Apartment {
    fn open() -> Option<Self> {
        // SAFETY: a successful activation on this window thread is balanced
        // by Drop. Keyboard and mouse remain available on failure.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }
            .ok()
            .map(|_| Self(PhantomData))
    }
}

/// Launcher navigation and rebinding use separate listeners. An already-held
/// controller or a newly attached replacement must first report neutral.
#[derive(Default)]
pub(crate) struct ButtonCapture {
    pad: Option<Gamepad>,
    ready: bool,
    apartment: Option<Apartment>,
}

impl ButtonCapture {
    pub fn poll(&mut self, number: u32) -> Option<super::Control> {
        if self.apartment.is_none() {
            self.apartment = Apartment::open();
        }
        self.apartment.as_ref()?;
        let pad = Gamepad::Gamepads().and_then(|list| list.GetAt(number)).ok();
        if self.pad != pad {
            self.pad = pad;
            self.ready = false;
        }
        let Some(reading) = self.pad.as_ref().and_then(|p| p.GetCurrentReading().ok()) else {
            self.ready = false;
            return None;
        };
        self.read(reading).map(super::Control::Pad)
    }

    pub(crate) fn connected(&self) -> bool {
        self.pad.is_some()
    }

    pub(crate) fn navigation(&mut self) -> Option<&'static str> {
        let super::Control::Pad(i) = self.poll(0)? else {
            return None;
        };
        self.navigate(i)
    }

    fn navigate(&mut self, i: u8) -> Option<&'static str> {
        self.ready = false;
        let button = *BUTTONS.get(usize::from(i))?;
        match button {
            Key::DPadUp => Some("Up"),
            Key::DPadDown => Some("Down"),
            Key::A => Some("Enter"),
            Key::B => Some("Escape"),
            _ => None,
        }
    }

    pub(super) fn read(&mut self, reading: GamepadReading) -> Option<u8> {
        let data = Reading::from(reading);
        if data.buttons.0 == 0 && data.axes.triggers == [0; 2] {
            self.ready = true;
        }
        if !self.ready {
            return None;
        }
        if let Some(i) = BUTTONS.iter().position(|b| data.buttons.contains(*b)) {
            return Some(i as u8);
        }
        data.axes
            .triggers
            .iter()
            .position(|&t| t >= 32768)
            .map(|i| 14 + i as u8)
    }
}

#[test]
fn navigation_waits_for_neutral_and_consumes_each_press() {
    fn press(capture: &mut ButtonCapture, buttons: Key) -> Option<&'static str> {
        let i = capture.read(GamepadReading {
            Buttons: buttons,
            ..Default::default()
        })?;
        capture.navigate(i)
    }
    let mut capture = ButtonCapture::default();
    assert_eq!(press(&mut capture, Key::DPadUp), None);
    assert_eq!(press(&mut capture, Key(0)), None);
    assert_eq!(press(&mut capture, Key::DPadUp), Some("Up"));
    assert_eq!(press(&mut capture, Key::DPadUp), None);
    assert_eq!(press(&mut capture, Key::DPadDown), None);
    assert_eq!(press(&mut capture, Key::A), None);
    assert_eq!(press(&mut capture, Key(0)), None);
    assert_eq!(press(&mut capture, Key::A), Some("Enter"));
    assert_eq!(press(&mut capture, Key(0)), None);
    assert_eq!(press(&mut capture, Key::B), Some("Escape"));
    assert_eq!(press(&mut capture, Key(0)), None);
    assert_eq!(press(&mut capture, Key::DPadDown), Some("Down"));
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: each guard balances one successful RoInitialize on this thread.
        unsafe { RoUninitialize() }
    }
}

impl<Id: Copy + Eq> Seats<Id> {
    // Follow the joined device, even if another pad was unplugged and
    // Windows renumbered the list while the menu was open.
    pub fn capture_pad(&self, seat: usize, capture: &mut ButtonCapture) -> Option<super::Control> {
        let pad = self.pads[seat].owner.as_ref()?;
        let reading = pad.GetCurrentReading().ok()?;
        capture.read(reading).map(super::Control::Pad)
    }

    pub(super) fn pad_report(
        &mut self,
        ns: u64,
        seat: usize,
        data: Option<GamepadReading>,
    ) -> Result<()> {
        let device = device(seat);
        let Some(data) = data else {
            self.pads[seat] = Pad::default();
            return self.push(ns, Event::DeviceLost(device));
        };
        let now = Reading::from(data);
        let previous = self.pads[seat].last.replace(now);
        for code in BUTTONS {
            let button = Button {
                device,
                control: code.0 as u16,
            };
            let down = now.buttons.contains(code);
            match previous {
                None => self.push(ns, Event::ButtonState(button, down))?,
                Some(old) if old.buttons.contains(code) != down => {
                    self.push(ns, Event::Button(button, down))?
                }
                _ => {}
            }
        }
        if previous.is_none_or(|old| old.axes != now.axes) {
            self.push(ns, Event::Pad(device, now.axes))?;
        }
        Ok(())
    }

    pub fn poll_pads(&mut self, ns: u64) -> Result<()> {
        let join = std::mem::take(&mut self.join_pads);
        if !self.focused || (!join && !self.pads.iter().any(Pad::joined)) {
            return Ok(());
        }
        if self.apartment.is_none() {
            self.apartment = Apartment::open();
            if self.apartment.is_none() {
                self.pads_unavailable = true;
                return Ok(());
            }
        }
        let connected = Gamepad::Gamepads().ok();
        self.pads_unavailable = connected.is_none();
        for seat in 0..self.pads.len() {
            if let Some(pad) = &self.pads[seat].owner {
                let mut index = 0;
                let present = connected
                    .as_ref()
                    .is_some_and(|list| list.IndexOf(pad, &mut index).unwrap_or(false));
                let data = if present {
                    pad.GetCurrentReading().ok()
                } else {
                    None
                };
                self.pads[seat].number = index + 1;
                self.pad_report(ns, seat, data)?;
            }
        }
        // A list index can change at hotplug. Keep every existing assignment
        // by controller identity. After startup, F8 fills vacant seats.
        if join && let Some(list) = connected {
            for i in 0..list.Size().unwrap_or(0) {
                let Ok(pad) = list.GetAt(i) else {
                    continue;
                };
                if self.pads.iter().any(|p| p.owner.as_ref() == Some(&pad)) {
                    continue;
                }
                let Some(seat) = self.layout.pad_order().find(|&s| !self.pads[s].joined()) else {
                    break;
                };
                if let Ok(data) = pad.GetCurrentReading() {
                    self.pads[seat].owner = Some(pad);
                    self.pads[seat].number = i + 1;
                    self.pad_report(ns, seat, Some(data))?;
                }
            }
        }
        Ok(())
    }
}
