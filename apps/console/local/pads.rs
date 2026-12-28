//! gilrs supplies standard controllers on Windows and Linux.
//! Read only on the window thread. Polling is never part of replay or resimulation.
use super::{Button, Event, Result, Seats};
use ax_core::input::{PadAxes, controls::PAD};
use gilrs::{
    Axis, EventType, Gilrs, GilrsBuilder,
    ev::filter::{Filter, axis_dpad_to_button},
};
use std::cell::RefCell;

// Saved profiles store positions in this list. PAD has the matching labels.
const BUTTONS: [gilrs::Button; 14] = [
    gilrs::Button::South,
    gilrs::Button::East,
    gilrs::Button::West,
    gilrs::Button::North,
    gilrs::Button::LeftTrigger,
    gilrs::Button::RightTrigger,
    gilrs::Button::LeftThumb,
    gilrs::Button::RightThumb,
    gilrs::Button::DPadUp,
    gilrs::Button::DPadDown,
    gilrs::Button::DPadLeft,
    gilrs::Button::DPadRight,
    gilrs::Button::Start,
    gilrs::Button::Select,
];

pub(super) fn button(i: usize) -> Option<(u16, &'static str)> {
    let code = match i {
        14 => Button::PAD_LT,
        15 => Button::PAD_RT,
        _ if i < BUTTONS.len() => 1 << i,
        _ => return None,
    };
    Some((code, PAD[i]))
}

pub(super) fn device(seat: usize) -> u16 {
    seat as u16 + 2 // keyboard and pointer are 0 and 1
}

/// Held buttons as bits in BUTTONS order. Sticks are -1 to 1 with up
/// positive, triggers 0 to 1.
#[derive(Clone, Copy, Default)]
pub(crate) struct Reading {
    pub buttons: u16,
    pub sticks: [[f32; 2]; 2],
    pub triggers: [f32; 2],
}

impl Reading {
    fn new(pad: &gilrs::Gamepad<'_>) -> Self {
        let stick = |x, y| [pad.value(x), pad.value(y)];
        let trigger = |b| pad.button_data(b).map_or(0., |d| d.value());
        Self {
            buttons: BUTTONS
                .iter()
                .enumerate()
                .filter(|(_, b)| pad.is_pressed(**b))
                .fold(0, |held, (i, _)| held | 1 << i),
            sticks: [
                stick(Axis::LeftStickX, Axis::LeftStickY),
                stick(Axis::RightStickX, Axis::RightStickY),
            ],
            triggers: [
                trigger(gilrs::Button::LeftTrigger2),
                trigger(gilrs::Button::RightTrigger2),
            ],
        }
    }

    fn axes(&self) -> PadAxes {
        let axis = |v: f32| (v.clamp(-1., 1.) * f32::from(i16::MAX)).round() as i16;
        let trigger = |v: f32| (v.clamp(0., 1.) * f32::from(u16::MAX)).round() as u16;
        PadAxes::quantize(
            self.sticks.map(|s| s.map(axis)),
            self.triggers.map(trigger),
            4096,
            2048,
        )
        .expect("dead zones inside full travel")
    }
}

/// One uninterrupted connection. gilrs gives a returning controller its old
/// slot, so the count keeps a new connection from inheriting the old seat.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PadId {
    slot: usize,
    connection: u32,
}

#[derive(Default)]
struct Connections(Vec<u32>);

impl Connections {
    fn changed(&mut self, slot: usize) {
        if self.0.len() <= slot {
            self.0.resize(slot + 1, 0);
        }
        self.0[slot] += 1;
    }

    fn id(&self, slot: usize) -> PadId {
        PadId {
            slot,
            connection: self.0.get(slot).copied().unwrap_or(0),
        }
    }
}

/// Queued controller events in source order, then the state they leave.
trait Source {
    /// Apply one event. Return that controller's state right after it.
    fn next(&mut self) -> Option<(PadId, Reading)>;
    fn connected(&self) -> Vec<(PadId, Reading)>;
}

struct Gamepads {
    gilrs: Gilrs,
    connections: Connections,
}

thread_local! {
    // One queue per process, read on the window thread by the launcher and play.
    static GAMEPADS: RefCell<Option<Gamepads>> = const { RefCell::new(None) };
}

impl Gamepads {
    /// `None` when the host has no controller service. Keyboard and mouse still work.
    fn with<T>(f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        GAMEPADS.with_borrow_mut(|slot| {
            if slot.is_none() {
                // The sampler applies the dead zones, so leave gilrs's out.
                let gilrs = GilrsBuilder::new()
                    .with_default_filters(false)
                    .set_update_state(false)
                    .build()
                    .ok()?;
                *slot = Some(Self {
                    gilrs,
                    connections: Connections::default(),
                });
            }
            slot.as_mut().map(f)
        })
    }
}

impl Source for Gamepads {
    fn next(&mut self) -> Option<(PadId, Reading)> {
        loop {
            let event = self
                .gilrs
                .next_event()
                .filter_ev(&axis_dpad_to_button, &mut self.gilrs)?;
            self.gilrs.update(&event);
            let slot = event.id.into();
            match event.event {
                EventType::Connected | EventType::Disconnected => self.connections.changed(slot),
                _ => {
                    if let Some(pad) = self.gilrs.connected_gamepad(event.id) {
                        return Some((self.connections.id(slot), Reading::new(&pad)));
                    }
                }
            }
        }
    }

    // Some keyboards list their media keys as a joystick. Require a face
    // button and a stick.
    fn connected(&self) -> Vec<(PadId, Reading)> {
        self.gilrs
            .gamepads()
            .filter(|(_, pad)| {
                pad.button_code(gilrs::Button::South).is_some()
                    && pad.axis_code(Axis::LeftStickX).is_some()
            })
            .map(|(id, pad)| (self.connections.id(id.into()), Reading::new(&pad)))
            .collect()
    }
}

pub(super) fn open() {
    let _ = Gamepads::with(|_| ());
}

#[derive(Default)]
pub(super) struct Pad {
    owner: Option<PadId>,
    // Display the current list number. Ownership follows the connection.
    pub number: u32,
    last: Option<(u16, PadAxes)>,
}

impl Pad {
    pub(super) fn joined(&self) -> bool {
        self.owner.is_some()
    }

    pub(super) fn forget(&mut self) {
        self.last = None;
    }
}

/// Launcher navigation and rebinding use separate listeners. An already-held
/// controller or a newly attached replacement must first report neutral.
#[derive(Default)]
pub(crate) struct ButtonCapture {
    pad: Option<PadId>,
    ready: bool,
}

impl ButtonCapture {
    pub fn poll(&mut self, number: u32) -> Option<super::Control> {
        Gamepads::with(|pads| self.take(pads, |list| list.get(number as usize).copied()))?
    }

    fn take(
        &mut self,
        source: &mut impl Source,
        select: impl FnOnce(&[(PadId, Reading)]) -> Option<(PadId, Reading)>,
    ) -> Option<super::Control> {
        let mut pressed = None;
        while let Some((id, reading)) = source.next() {
            if pressed.is_none() && self.pad == Some(id) {
                pressed = self.read(reading);
            }
        }
        let current = select(&source.connected());
        let pad = current.map(|(id, _)| id);
        if self.pad != pad {
            self.pad = pad;
            self.ready = false;
            pressed = None;
        }
        pressed
            .or_else(|| self.read(current?.1))
            .map(super::Control::Pad)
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
        match BUTTONS.get(usize::from(i))? {
            gilrs::Button::DPadUp => Some("Up"),
            gilrs::Button::DPadDown => Some("Down"),
            gilrs::Button::South => Some("Enter"),
            gilrs::Button::East => Some("Escape"),
            _ => None,
        }
    }

    pub(super) fn read(&mut self, reading: Reading) -> Option<u8> {
        let triggers = reading.axes().triggers;
        if reading.buttons == 0 && triggers == [0; 2] {
            self.ready = true;
        }
        if !self.ready {
            return None;
        }
        if reading.buttons != 0 {
            return Some(reading.buttons.trailing_zeros() as u8);
        }
        triggers
            .iter()
            .position(|&t| t >= 32768)
            .map(|i| 14 + i as u8)
    }
}

impl<Id: Copy + Eq> Seats<Id> {
    // Follow the joined connection, even if another pad was unplugged and
    // the list was renumbered while the menu was open.
    pub fn capture_pad(&self, seat: usize, capture: &mut ButtonCapture) -> Option<super::Control> {
        let owner = self.pads[seat].owner?;
        Gamepads::with(|pads| {
            capture.take(pads, |list| list.iter().find(|p| p.0 == owner).copied())
        })?
    }

    fn pad_buttons(&mut self, ns: u64, seat: usize, now: u16) -> Result<()> {
        // Without an earlier reading, wait for the snapshot in pad_report.
        let Some((held, _)) = &mut self.pads[seat].last else {
            return Ok(());
        };
        let changed = std::mem::replace(held, now) ^ now;
        let device = device(seat);
        for control in (0..BUTTONS.len()).map(|i| 1 << i) {
            if changed & control != 0 {
                let button = Button { device, control };
                self.push(ns, Event::Button(button, now & control != 0))?;
            }
        }
        Ok(())
    }

    pub(super) fn pad_report(&mut self, ns: u64, seat: usize, data: Option<Reading>) -> Result<()> {
        let device = device(seat);
        let Some(data) = data else {
            self.pads[seat] = Pad::default();
            return self.push(ns, Event::DeviceLost(device));
        };
        let axes = data.axes();
        let previous = self.pads[seat].last;
        if previous.is_some() {
            self.pad_buttons(ns, seat, data.buttons)?;
        } else {
            for control in (0..BUTTONS.len()).map(|i| 1 << i) {
                let button = Button { device, control };
                self.push(ns, Event::ButtonState(button, data.buttons & control != 0))?;
            }
        }
        self.pads[seat].last = Some((data.buttons, axes));
        if previous.is_none_or(|(_, old)| old != axes) {
            self.push(ns, Event::Pad(device, axes))?;
        }
        Ok(())
    }

    pub fn poll_pads(&mut self, ns: u64) -> Result<()> {
        // Going full screen can take focus away for a moment right after the
        // window opens. Keep the request to join until a focused poll uses it.
        if !self.focused {
            return Ok(());
        }
        let join = std::mem::take(&mut self.join_pads);
        if !join && !self.pads.iter().any(Pad::joined) {
            return Ok(());
        }
        let polled = Gamepads::with(|pads| self.update_pads(ns, join, pads));
        self.pads_unavailable = polled.is_none();
        polled.unwrap_or(Ok(()))
    }

    fn update_pads(&mut self, ns: u64, join: bool, source: &mut impl Source) -> Result<()> {
        // Deliver every queued edge in order. A tap that starts and ends
        // between two polls still counts. Sticks and triggers only need
        // their latest position, sampled below.
        while let Some((id, reading)) = source.next() {
            if let Some(seat) = self.pads.iter().position(|p| p.owner == Some(id)) {
                self.pad_buttons(ns, seat, reading.buttons)?;
            }
        }
        let connected = source.connected();
        for seat in 0..self.pads.len() {
            if let Some(owner) = self.pads[seat].owner {
                let found = connected.iter().position(|(id, _)| *id == owner);
                if let Some(i) = found {
                    self.pads[seat].number = i as u32 + 1;
                }
                self.pad_report(ns, seat, found.map(|i| connected[i].1))?;
            }
        }
        // Keep every existing assignment through a hotplug. After startup,
        // F8 fills vacant seats.
        if join {
            for (i, &(id, reading)) in connected.iter().enumerate() {
                if self.pads.iter().any(|p| p.owner == Some(id)) {
                    continue;
                }
                let Some(seat) = self.layout.pad_order().find(|&s| !self.pads[s].joined()) else {
                    break;
                };
                self.pads[seat].owner = Some(id);
                self.pads[seat].number = i as u32 + 1;
                self.pad_report(ns, seat, Some(reading))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "pads_tests.rs"]
pub(crate) mod tests;
