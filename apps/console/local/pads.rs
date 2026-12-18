//! Windows Gaming Input supplies standard controls and stable object identity.
//! Read only on the window thread. Polling is never part of replay or resimulation.
use super::{Button, Event, Result, Seats};
use ax_core::input::PadAxes;
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Gaming::Input::{Gamepad, GamepadButtons as Key, GamepadReading},
    Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
};

const BUTTONS: [(Key, &str); 14] = [
    (Key::A, "South"),
    (Key::B, "East"),
    (Key::X, "West"),
    (Key::Y, "North"),
    (Key::LeftShoulder, "LB"),
    (Key::RightShoulder, "RB"),
    (Key::LeftThumbstick, "L3"),
    (Key::RightThumbstick, "R3"),
    (Key::DPadUp, "D-up"),
    (Key::DPadDown, "D-down"),
    (Key::DPadLeft, "D-left"),
    (Key::DPadRight, "D-right"),
    (Key::Menu, "Menu"),
    (Key::View, "View"),
];

pub(super) fn button(i: usize) -> Option<(u16, &'static str)> {
    match i {
        14 => Some((Button::PAD_LT, "LT")),
        15 => Some((Button::PAD_RT, "RT")),
        _ => BUTTONS.get(i).map(|&(k, label)| (k.0 as u16, label)),
    }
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

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: each guard balances one successful RoInitialize on this thread.
        unsafe { RoUninitialize() }
    }
}

impl<Id: Copy + Eq> Seats<Id> {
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
        for (code, _) in BUTTONS {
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
            // SAFETY: initialize only when explicitly armed on the window
            // thread. A failed activation leaves keyboard and mouse available.
            if unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_err() {
                self.pads_unavailable = true;
                return Ok(());
            }
            self.apartment = Some(Apartment(PhantomData));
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
        // by controller identity. Only an explicit F8 can fill an empty seat.
        if join && let Some(list) = connected {
            let first = self.layout.desktop_seats();
            for i in 0..list.Size().unwrap_or(0) {
                let Ok(pad) = list.GetAt(i) else {
                    continue;
                };
                if self.pads.iter().any(|p| p.owner.as_ref() == Some(&pad)) {
                    continue;
                }
                let Some(seat) = (first..self.pads.len())
                    .chain(0..first)
                    .find(|&s| !self.pads[s].joined())
                else {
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
