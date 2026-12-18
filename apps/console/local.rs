//! Opt-in Windows input. Space for one seat, plus right mouse for a second.
use super::{ActionSchema, Failure, Frame, GgrsError, Result, Sample, Value, files, json};
use ax_core::input::{
    ActionKind, ActionSampler, Button, DigitalEvent as Event, Source, TimedDigitalEvent, tick_at,
};
use ax_core::scheduler::{TICK_HZ, tick_deadline_ns};
use std::{collections::VecDeque, path::Path};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetKeyState, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LWIN, VK_RBUTTON, VK_RCONTROL, VK_RMENU,
        VK_RWIN, VK_SPACE,
    },
    WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
};
use winit::{
    event::{DeviceEvent, DeviceId, RawKeyEvent, WindowEvent},
    keyboard::KeyCode,
};

const SPACE: Button = Button {
    device: 0,
    control: 0,
};
const RIGHT: Button = Button {
    device: 1,
    control: 0,
};
const CONTROLS: [Button; 2] = [SPACE, RIGHT];
// The Windows menu, layout switcher and IME use modified Space. Track each
// side separately so releasing one modifier can't clear another.
const SHORTCUTS: [(KeyCode, u16); 6] = [
    (KeyCode::AltLeft, VK_LMENU),
    (KeyCode::AltRight, VK_RMENU),
    (KeyCode::SuperLeft, VK_LWIN),
    (KeyCode::SuperRight, VK_RWIN),
    (KeyCode::ControlLeft, VK_LCONTROL),
    (KeyCode::ControlRight, VK_RCONTROL),
];
// Bound temporary input even if the message pump outruns simulation. Never drop an edge.
const MAX_PENDING: usize = 4096;

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;

pub struct Seats<Id = DeviceId> {
    name: Box<str>,
    samplers: Box<[ActionSampler]>,
    focused: bool,
    inside: bool,
    enabled: [bool; 2],
    owners: [Option<Id>; 2],
    modifiers: [bool; SHORTCUTS.len()],
    pending: Vec<TimedDigitalEvent>,
    transfers: VecDeque<u64>,
    shared: bool,
    mouse_down: bool,
    presses: [usize; 2],
    samples: Vec<Sample>,
    // Unrecorded desktop play retains only the last row for stalled retries.
    live_frame: Option<Frame>,
}

fn down(vk: u16) -> bool {
    // SAFETY: integer virtual keys only. Read on the window thread during
    // dispatch: asynchronous state can already include later queued edges.
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

fn snapshot() -> [bool; 2] {
    // SAFETY: read-only integer metric. Match raw button 1 (physical right)
    // even when Windows delivers it as the logical left button.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    button_state(swapped, down)
}

fn button_state(swapped: bool, at_message: impl Fn(u16) -> bool) -> [bool; 2] {
    [VK_SPACE, if swapped { VK_LBUTTON } else { VK_RBUTTON }].map(at_message)
}

impl<Id: Copy + Eq> Seats<Id> {
    pub fn new(cart: &ActionSchema, slots: usize, ticks: u16) -> Result<Self> {
        let [(name, ActionKind::Button)] = cart.declarations() else {
            return Err(Failure::input("expected_one_button", "actions"));
        };
        if !(1..=CONTROLS.len()).contains(&slots) {
            return Err(Failure::input("expected_one_or_two_slots", "session.slots"));
        }
        let sampler = |button| {
            ActionSampler::new(
                TICK_HZ,
                cart.clone(),
                None,
                &[(name, Source::Button(button))],
            )
            .map_err(|_| Failure::host("binding_failed", "inputs"))
        };
        Ok(Self {
            name: name.clone(),
            samplers: CONTROLS[..slots]
                .iter()
                .copied()
                .map(sampler)
                .collect::<Result<_>>()?,
            focused: false,
            inside: false,
            enabled: [false; 2],
            owners: [None; 2],
            modifiers: [false; SHORTCUTS.len()],
            pending: Vec::new(),
            transfers: VecDeque::new(),
            shared: false,
            mouse_down: false,
            presses: [0; 2],
            samples: Vec::with_capacity(usize::from(ticks.max(1)) * slots),
            live_frame: (ticks == 0).then_some(-1),
        })
    }

    fn room(&self) -> Result<()> {
        if self.pending.len() + self.transfers.len() >= MAX_PENDING {
            return Err(Failure::host("event_limit", "inputs").phase("update"));
        }
        Ok(())
    }

    fn push(&mut self, ns: u64, event: Event) -> Result<()> {
        self.room()?;
        self.pending.push(TimedDigitalEvent { ns, event });
        Ok(())
    }

    fn acquire(&mut self, ns: u64, down: [bool; 2], selected: [bool; 2]) -> Result<()> {
        for (i, button) in CONTROLS.into_iter().take(self.samplers.len()).enumerate() {
            if selected[i] {
                self.enabled[i] = true;
                self.push(ns, Event::ButtonState(button, down[i]))?;
            }
        }
        Ok(())
    }

    fn focus(&mut self, ns: u64, focused: bool, state: impl FnOnce() -> [bool; 2]) -> Result<()> {
        if self.focused != focused {
            self.focused = focused;
            if !focused {
                self.modifiers.fill(false);
                self.push(ns, Event::FocusLost)?;
            } else {
                self.push(ns, Event::FocusGained)?;
                if self.enabled.contains(&true) {
                    self.acquire(ns, state(), self.enabled)?;
                }
            }
        }
        Ok(())
    }

    fn command(&mut self, ns: u64, key: KeyCode, state: impl FnOnce() -> [bool; 2]) -> Result<()> {
        if self.focused && key == KeyCode::F8 {
            // Rejoin only missing devices. Do not reset the other seat's held contribution.
            self.acquire(ns, state(), self.enabled.map(|enabled| !enabled))?;
        } else if self.focused && key == KeyCode::F2 && self.enabled[1] {
            self.room()?;
            self.transfers.push_back(tick_at(ns, TICK_HZ));
        }
        Ok(())
    }

    pub fn window(&mut self, ns: u64, event: &WindowEvent) -> Result<()> {
        match event {
            WindowEvent::Focused(focus) => {
                if *focus && !self.focused && self.enabled[0] {
                    self.modifiers = SHORTCUTS.map(|(_, vk)| down(vk));
                }
                self.focus(ns, *focus, snapshot)?;
            }
            WindowEvent::CursorEntered { .. } => self.inside = true,
            WindowEvent::CursorLeft { .. } => self.inside = false,
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() && !event.repeat => {
                if let winit::keyboard::PhysicalKey::Code(code) = event.physical_key {
                    if self.focused && code == KeyCode::F8 && !self.enabled[0] {
                        self.modifiers = SHORTCUTS.map(|(_, vk)| down(vk));
                    }
                    self.command(ns, code, snapshot)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn device(&mut self, ns: u64, id: Id, event: DeviceEvent) -> Result<()> {
        let (index, state) = match event {
            DeviceEvent::Added | DeviceEvent::Removed => {
                // Hotplug carries no class. An unclaimed F8 snapshot cannot
                // authorize a later arrival. Only removal can evict an owner.
                let lost = (matches!(event, DeviceEvent::Removed)
                    && self.owners.contains(&Some(id)))
                .then_some(id);
                for (i, button) in CONTROLS.into_iter().enumerate() {
                    if self.enabled[i] && self.owners[i] == lost {
                        if button == SPACE {
                            self.modifiers.fill(false);
                        }
                        self.owners[i] = None;
                        self.enabled[i] = false;
                        self.push(ns, Event::DeviceLost(button.device))?;
                    }
                }
                return Ok(());
            }
            DeviceEvent::Key(RawKeyEvent {
                physical_key,
                state,
            }) if physical_key == KeyCode::Space => (0, state),
            DeviceEvent::Key(key)
                if self.focused
                    && self.enabled[0]
                    && self.owners[0].is_none_or(|owner| owner == id) =>
            {
                if let Some(i) = SHORTCUTS
                    .iter()
                    .position(|&(code, _)| key.physical_key == code)
                {
                    self.modifiers[i] = key.state.is_pressed();
                }
                return Ok(());
            }
            // winit's Windows raw mouse button indices start at zero.
            DeviceEvent::Button { button: 1, state } if self.inside || !state.is_pressed() => {
                (1, state)
            }
            _ => return Ok(()),
        };
        if self.focused && self.enabled[index] && *self.owners[index].get_or_insert(id) == id {
            if index == 0 && state.is_pressed() && self.modifiers.contains(&true) {
                // Gate repeats until Space-up, even if Alt comes up first. A
                // snapshot never cancels a legitimate already-held binding.
                return self.push(ns, Event::ButtonState(SPACE, true));
            }
            self.push(ns, Event::Button(CONTROLS[index], state.is_pressed()))?;
        }
        Ok(())
    }

    pub fn row(&mut self, frame: Frame) -> std::result::Result<&[Sample], GgrsError> {
        let width = self.samplers.len();
        let start = if self.live_frame.is_some() {
            0
        } else {
            frame as usize * width
        };
        if self
            .live_frame
            .map_or(start == self.samples.len(), |last| last != frame)
        {
            let invalid = |_| GgrsError::InvalidRequest {
                info: "local input order or binding".into(),
            };
            if let Some(last) = &mut self.live_frame {
                *last = frame;
                self.samples.clear();
            }
            // All samplers advance across the same tick boundary.
            let mut consumed = 0;
            for (sampler, count) in self.samplers.iter_mut().zip(&mut self.presses) {
                let mut events = self.pending.as_slice();
                let sample = sampler.sample(&mut events).map_err(invalid)?;
                *count += sample.buttons.pressed as usize;
                self.samples.push(sample);
                consumed = self.pending.len() - events.len();
            }
            // Track physical state at this boundary, not at the end of a catch-up batch.
            for e in self.pending.drain(..consumed) {
                match e.event {
                    Event::Button(RIGHT, down) | Event::ButtonState(RIGHT, down) => {
                        self.mouse_down = down
                    }
                    Event::FocusLost => self.mouse_down = true, // unknown until reacquisition
                    Event::DeviceLost(d) if d == RIGHT.device => self.mouse_down = true,
                    _ => {}
                }
            }
            let mut transfer = false;
            while self.transfers.front() == Some(&(frame as u64)) {
                self.transfers.pop_front();
                transfer = !transfer;
            }
            if transfer {
                self.shared = !self.shared;
                let mouse = (self.name.as_ref(), Source::Button(RIGHT));
                let routes = [(self.name.as_ref(), Source::Button(SPACE)), mouse];
                let split = 1 + usize::from(self.shared);
                self.samplers[0]
                    .rebind(None, &routes[..split])
                    .map_err(invalid)?;
                self.samplers[1]
                    .rebind(None, &routes[split..])
                    .map_err(invalid)?;
                self.pending.insert(
                    0,
                    TimedDigitalEvent {
                        ns: tick_deadline_ns(frame as u32),
                        event: Event::ButtonState(RIGHT, self.mouse_down),
                    },
                );
            }
        }
        // A stalled forward attempt reuses exactly the committed row.
        Ok(&self.samples[start..start + width])
    }

    pub fn title(&self) -> String {
        let width = self.samplers.len();
        let last = self.samples.rchunks_exact(width).next();
        let state = |i: usize| {
            if last.is_some_and(|row| row[i].buttons.held != 0) {
                "down"
            } else {
                "up"
            }
        };
        let join = if self.enabled[..width].contains(&false) {
            "F8: enable input | "
        } else {
            ""
        };
        let controls = if self.live_frame.is_some() {
            "F5: Reset | Esc: Launcher | "
        } else {
            ""
        };
        if width == 1 {
            return format!(
                "Nethercore AX Console | {controls}{join}Space: 1 | 1: {} ({})",
                state(0),
                self.presses[0]
            );
        }
        let mouse = if self.shared { 1 } else { 2 };
        format!(
            "Nethercore AX Console | {controls}{join}Space: 1 | Right mouse: {mouse} (F2) | 1: {} ({}) | 2: {} ({})",
            state(0),
            self.presses[0],
            state(1),
            self.presses[1]
        )
    }

    pub fn publish(
        self,
        dir: &Path,
        artifacts: &mut Vec<Value>,
        identity: &mut Value,
    ) -> Result<()> {
        let schema = serde_json::to_vec(
            &json!({"version":1,"actions":[{"name":self.name,"kind":"button"}]}),
        )
        .unwrap();
        let bytes: Vec<_> = self
            .samples
            .into_iter()
            .flat_map(Sample::to_le_bytes)
            .collect();
        for (role, path, data) in [
            ("input_schema", "schema.json", schema),
            ("inputs", "inputs.bin", bytes),
        ] {
            files::publish_bytes(dir, path, &data)
                .map_err(|_| Failure::host("recording_write", "out"))?;
            let hash = files::hash(&data);
            if role == "inputs" {
                identity["inputs_sha256"] = json!(hash);
            }
            artifacts.push(
                json!({"role":role,"path":path,"bytes":data.len(),"sha256":hash,"complete":true}),
            );
        }
        Ok(())
    }
}
