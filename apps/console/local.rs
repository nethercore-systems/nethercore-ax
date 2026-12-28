//! Route desktop controls to the same per-seat sampler used by recorded Game input.
mod bindings;
mod layout;
mod pads;
mod pointer;
use super::{ActionSchema, Failure, Frame, GgrsError, Result, Sample, Value, files, json};
use ax_core::input::{
    ActionKind, ActionSampler, Button, DigitalEvent as Event, Source, TimedDigitalEvent, tick_at,
};
use ax_core::scheduler::{TICK_HZ, tick_deadline_ns};
pub(crate) use bindings::{Control, Profile, Target};
pub(crate) use layout::Layout;
use layout::{RIGHT, Snapshot};
pub(crate) use pads::ButtonCapture;
use pads::Pad;
use std::{cell::Cell, collections::VecDeque, path::Path, rc::Rc};
#[cfg(not(windows))]
mod held;
#[cfg(not(windows))]
pub(crate) use held::VK_LCONTROL;
#[cfg(not(windows))]
use held::{VK_LMENU, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RWIN};
#[cfg(not(windows))]
pub(crate) use held::{observe_device, observe_window, raw_event};
#[cfg(windows)]
pub(crate) use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LCONTROL;
#[cfg(windows)]
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{GetKeyState, VK_LMENU, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RWIN},
    WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
};
use winit::{
    event::{DeviceEvent, DeviceId, MouseScrollDelta, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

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

/// Device preferences stay on this host, distinct from the invited player IDs.
#[derive(Default)]
pub(crate) struct Controls<'a> {
    pub order: &'a [u8],
    pub profile: Profile,
}

pub fn seat_names(slots: &[u8]) -> String {
    match slots {
        [slot] => format!("Seat {slot}"),
        _ => format!(
            "Seats {}",
            slots
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

// Compare only fields the window actually displays. The schema, player
// order, bindings, route and network seats are fixed for this window.
#[derive(PartialEq, Eq)]
struct Caption {
    ready: Option<&'static str>,
    reconnect: bool,
    unavailable: bool,
    shared: bool,
    pads: [Option<u32>; ax_core::input::MAX_SLOTS],
    counters: [(bool, usize); 2],
}

// The desktop filters new events with the latest layout immediately.
// Each earlier layout still owns the unsampled ticks before its replacement.
struct PreviousLayout {
    layout: Layout,
    until: u64,
}

pub struct Seats<Id = DeviceId> {
    menu: bool,
    profile: Profile,
    caption: Option<Caption>,
    layout: Layout,
    previous: VecDeque<PreviousLayout>,
    pads: Vec<Pad>,
    start_on_focus: bool,
    join_pads: bool,
    ready: bool,
    pads_unavailable: bool,
    samplers: Box<[ActionSampler]>,
    // Physical keyboard, mouse and pad bindings stay put. Only the destination
    // of a newly sampled row changes, never the order of recorded player slots.
    players: Vec<usize>,
    focused: bool,
    inside: bool,
    pointer: pointer::Pointer,
    enabled: [bool; 2],
    keyboard: Option<Id>,
    mice: pointer::Sources<Id>,
    // One raw ID per pending Relative only. Never expose IDs to a game or replay.
    motion_sources: VecDeque<Id>,
    modifiers: [bool; SHORTCUTS.len()],
    pending: Vec<TimedDigitalEvent>,
    transfers: VecDeque<u64>,
    shared: Rc<Cell<bool>>,
    mouse_down: bool,
    presses: Vec<usize>,
    samples: Vec<Sample>,
    // Unrecorded desktop play retains only the last row for stalled retries.
    live_frame: Option<Frame>,
    input_floor_ns: u64,
}

#[cfg(not(windows))]
pub(crate) fn down(vk: u16) -> bool {
    held::down(vk)
}
// Windows tracks held keys itself; nothing to observe.
#[cfg(windows)]
pub(crate) fn observe_window(_: &WindowEvent) {}
#[cfg(windows)]
pub(crate) fn observe_device(_: &DeviceEvent) {}
/// Raw events already use the Windows numbering the seats expect.
#[cfg(windows)]
pub(crate) fn raw_event(event: DeviceEvent) -> Option<DeviceEvent> {
    Some(event)
}

/// Whether the user swapped the primary and secondary mouse buttons. Linux
/// applies any swap before winit sees the button, so it is never swapped here.
fn swapped_buttons() -> bool {
    // SAFETY: a plain system metric query.
    #[cfg(windows)]
    return unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    #[cfg(not(windows))]
    return false;
}

#[cfg(windows)]
pub(crate) fn down(vk: u16) -> bool {
    // SAFETY: integer virtual keys only. Read on the window thread during
    // dispatch: asynchronous state can already include later queued edges.
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

pub(crate) fn shortcut_held() -> bool {
    SHORTCUTS.iter().any(|&(_, vk)| down(vk))
}

impl Layout {
    // Unmodified F1/F3/F4/F6 still belong to the game if a player bound them.
    // Modified keys already stay out of the raw action stream.
    pub(crate) fn system_shortcut(&self, code: KeyCode, held: impl Fn(u16) -> bool) -> bool {
        let mut ctrl = false;
        for (key, vk) in SHORTCUTS {
            if held(vk) {
                if !matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight) {
                    return false;
                }
                ctrl = true;
            }
        }
        ctrl || self.keyboard(code).is_none()
    }
}

pub(crate) fn pointer_button(button: winit::event::MouseButton) -> Option<Control> {
    use winit::event::MouseButton::*;
    let index = match button {
        Left | Right => {
            // Window events are logical, while raw mouse events follow hardware.
            let swapped = swapped_buttons();
            u8::from((button == Right) != swapped)
        }
        Middle => 2,
        Back => 3,
        Forward => 4,
        Other(_) => return None,
    };
    Some(Control::Mouse(index))
}

fn snapshot(layout: &Layout) -> Snapshot {
    // SAFETY: match the physical button reported by raw input even when the
    // user has swapped the logical buttons.
    layout.snapshot(swapped_buttons(), down)
}

impl<Id: Copy + Eq> Seats<Id> {
    /// Starting a local game assigns controls. Invited players ready up separately.
    pub fn local(cart: &ActionSchema, slots: usize, ticks: u16) -> Result<Self> {
        let mut seats = Self::new(cart, slots, ticks)?;
        seats.start_on_focus = true;
        Ok(seats)
    }

    pub fn new(cart: &ActionSchema, slots: usize, ticks: u16) -> Result<Self> {
        Self::configured(cart, slots, ticks, &Profile::default())
    }

    pub fn live(
        cart: &ActionSchema,
        players: &[u8],
        controls: Controls<'_>,
        start_on_focus: bool,
    ) -> Result<Self> {
        // Let the controller service find devices before the window asks.
        pads::open();
        let mut seats = Self::configured(cart, players.len(), 0, &controls.profile)?;
        seats.assign(players, controls.order);
        seats.start_on_focus = start_on_focus;
        Ok(seats)
    }

    fn configured(
        cart: &ActionSchema,
        slots: usize,
        ticks: u16,
        profile: &Profile,
    ) -> Result<Self> {
        if !(1..=ax_core::input::MAX_SLOTS).contains(&slots) {
            return Err(Failure::input("invalid_slots", "session.slots"));
        }
        // A successful timed take must fit the same reader used for replay,
        // even when action names expand to JSON escape sequences.
        if ticks != 0 && cart.recording_json().len() > super::input::JSON_LIMIT {
            return Err(Failure::input("too_large", "input_schema"));
        }
        if !profile.valid(cart) {
            return Err(Failure::host("binding_failed", "inputs"));
        }
        let layout = Layout::for_play(cart, slots, profile)?;
        let samplers = (0..slots)
            .map(|seat| {
                ActionSampler::new(
                    TICK_HZ,
                    cart.clone(),
                    Some(pads::device(seat)),
                    &layout.bindings(seat, false),
                )
                .map_err(|_| Failure::host("binding_failed", "inputs"))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            menu: false,
            profile: profile.clone(),
            layout,
            previous: VecDeque::new(),
            samplers,
            players: (0..slots).collect(),
            pads: (0..slots).map(|_| Pad::default()).collect(),
            start_on_focus: false,
            join_pads: false,
            ready: false,
            pads_unavailable: false,
            focused: false,
            inside: false,
            pointer: pointer::Pointer::default(),
            enabled: [false; 2],
            keyboard: None,
            mice: pointer::Sources::new(),
            motion_sources: VecDeque::new(),
            modifiers: [false; SHORTCUTS.len()],
            pending: Vec::new(),
            transfers: VecDeque::new(),
            shared: Rc::default(),
            mouse_down: false,
            presses: vec![0; slots],
            samples: Vec::with_capacity(usize::from(ticks.max(1)) * slots),
            live_frame: (ticks == 0).then_some(-1),
            input_floor_ns: 0,
            caption: None,
        })
    }

    fn room(&self) -> Result<()> {
        if self.pending.len() + self.transfers.len() + self.previous.len() >= MAX_PENDING {
            return Err(Failure::host("event_limit", "inputs").phase("update"));
        }
        Ok(())
    }

    pub fn players(&self, slots: Option<&[u8]>) -> Vec<u8> {
        self.players
            .iter()
            .map(|&i| slots.map_or(i as u8 + 1, |s| s[i]))
            .collect()
    }

    pub fn schema(&self) -> &ActionSchema {
        &self.layout.schema
    }
    pub fn shared_mouse(&self) -> bool {
        self.shared.get()
    }

    pub fn assigned_pads(&self) -> Vec<Option<u32>> {
        self.pads
            .iter()
            .map(|p| p.joined().then_some(p.number))
            .collect()
    }

    pub fn enable_menu(&mut self) {
        self.menu = true;
    }
    pub fn menu_hint(&self) -> &'static str {
        if self.layout.keyboard(KeyCode::F1).is_some() {
            "Ctrl+F1 Help & controls"
        } else {
            "F1 Help & controls"
        }
    }

    // Treat System as a focus handoff. The same acquisition snapshots as
    // alt-tab require a release before held keys, buttons or axes rearm.
    pub fn open_menu(&mut self, ns: u64) -> Result<()> {
        self.focus(ns, false, snapshot)
    }

    pub fn resume(&mut self, ns: u64, profile: Option<&Profile>) -> Result<bool> {
        self.modifiers = SHORTCUTS.map(|(_, vk)| down(vk));
        if let Some(profile) = profile {
            return self.resume_with(ns, profile, snapshot);
        }
        self.focus(ns, true, snapshot)?;
        Ok(false)
    }

    fn resume_with(
        &mut self,
        ns: u64,
        profile: &Profile,
        state: impl FnOnce(&Layout) -> Snapshot,
    ) -> Result<bool> {
        let changed = profile != &self.profile;
        if changed {
            self.room()?;
            let layout = Layout::for_play(&self.layout.schema, self.players.len(), profile)?;
            if self.layout.mouse_enabled() != layout.mouse_enabled() {
                self.enabled[1] = layout.mouse_enabled();
                self.mice = pointer::Sources::new();
            }
            // Even a very short menu must not reinterpret an earlier tap
            // in the same tick. Keep reacquisition and new events together.
            if let Some(last) = self.pending.last() {
                self.input_floor_ns = tick_deadline_ns(tick_at(last.ns, TICK_HZ) as u32);
            } else if let Some(last) = self.live_frame.filter(|&f| f >= 0) {
                self.input_floor_ns = tick_deadline_ns(last as u32);
            }
            self.previous.push_back(PreviousLayout {
                layout: std::mem::replace(&mut self.layout, layout),
                until: tick_at(ns.max(self.input_floor_ns), TICK_HZ),
            });
            self.profile = profile.clone();
            self.caption = None;
        }
        self.focus(ns, true, state)?;
        Ok(changed)
    }

    // A paced peer can hold at the start while another catches up. Keep
    // queued events in source order at the next unsealed input boundary.
    // Compact each layout separately: a tick can only have one mapping.
    pub fn realign(&mut self) {
        if let Some(last) = self.live_frame.filter(|&f| f >= 0) {
            let mut frame = last as u64 + 1;
            let mut events = self.pending.as_mut_slice();
            let mut transfers = self.transfers.make_contiguous();
            for previous in &mut self.previous {
                let n = events.partition_point(|e| tick_at(e.ns, TICK_HZ) < previous.until);
                let m = transfers.partition_point(|&tick| tick < previous.until);
                for e in &mut events[..n] {
                    e.ns = tick_deadline_ns(frame as u32 - 1);
                }
                transfers[..m].fill(frame);
                events = &mut events[n..];
                transfers = &mut transfers[m..];
                frame += u64::from(n != 0 || m != 0);
                previous.until = frame;
            }
            self.input_floor_ns = tick_deadline_ns(frame as u32 - 1);
            for e in events {
                e.ns = self.input_floor_ns;
            }
            transfers.fill(frame);
        }
    }

    fn push(&mut self, ns: u64, event: Event) -> Result<()> {
        self.room()?;
        let ns = ns.max(self.input_floor_ns);
        self.pending.push(TimedDigitalEvent { ns, event });
        Ok(())
    }

    fn acquire(&mut self, ns: u64, state: Snapshot, selected: [bool; 2]) -> Result<()> {
        for (i, controls) in [state.keys, state.mouse].into_iter().enumerate() {
            if selected[i] && (i == 0 || self.layout.mouse_enabled()) {
                self.enabled[i] = true;
                for (button, down) in controls {
                    let down = if i == 1 {
                        let Some(down) = self.mice.snapshot(button.control, down) else {
                            continue;
                        };
                        down
                    } else {
                        down
                    };
                    self.push(ns, Event::ButtonState(button, down))?;
                }
            }
        }
        Ok(())
    }

    fn focus(
        &mut self,
        ns: u64,
        focused: bool,
        state: impl FnOnce(&Layout) -> Snapshot,
    ) -> Result<()> {
        if self.focused != focused {
            self.focused = focused;
            if !focused {
                self.release_pointer();
                self.modifiers.fill(false);
                for pad in &mut self.pads {
                    pad.forget();
                }
                self.push(ns, Event::FocusLost)?;
            } else {
                self.push(ns, Event::FocusGained)?;
                if std::mem::take(&mut self.start_on_focus) {
                    self.enabled = [true, self.layout.mouse_enabled()];
                    self.join_pads = true;
                }
                if self.enabled.contains(&true) {
                    self.acquire(ns, state(&self.layout), self.enabled)?;
                }
            }
        }
        Ok(())
    }

    fn command(
        &mut self,
        ns: u64,
        key: KeyCode,
        state: impl FnOnce(&Layout) -> Snapshot,
    ) -> Result<()> {
        if self.focused && key == KeyCode::F8 {
            self.pointer.resume();
            // An already active touchpad doesn't cover a mouse that
            // arrived after the last acquisition.
            let mut join = self.enabled.map(|enabled| !enabled);
            join[1] |= self.mice.join();
            self.acquire(ns, state(&self.layout), join)?;
        } else if self.focused && key == KeyCode::F2 && self.enabled[1] && self.layout.transfer {
            self.room()?;
            self.transfers
                .push_back(tick_at(ns.max(self.input_floor_ns), TICK_HZ));
        }
        Ok(())
    }

    pub fn window(&mut self, ns: Option<u64>, event: &WindowEvent, lobby: bool) -> Result<()> {
        // Crossing the client edge changes where the next raw input belongs
        // even while pause has stopped the gameplay clock.
        match event {
            WindowEvent::CursorEntered { .. } => self.inside = true,
            WindowEvent::CursorLeft { .. } => self.inside = false,
            _ => {}
        }
        let Some(ns) = ns else { return Ok(()) };
        self.pointer.window(event, self.focused, self.inside);
        match event {
            WindowEvent::Focused(focus) => {
                if *focus && !self.focused && (self.start_on_focus || self.enabled[0]) {
                    self.modifiers = SHORTCUTS.map(|(_, vk)| down(vk));
                }
                self.focus(ns, *focus, snapshot)?;
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() && !event.repeat => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let code = if lobby && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
                        KeyCode::F8
                    } else {
                        code
                    };
                    if self.focused && code == KeyCode::F8 {
                        if !lobby
                            && self.enabled[1]
                            && self.pointer.wants_grab()
                            && (down(VK_LCONTROL) || down(VK_RCONTROL))
                        {
                            return self.suspend_mouse(ns, snapshot);
                        }
                        if !self.enabled[0] {
                            self.modifiers = SHORTCUTS.map(|(_, vk)| down(vk));
                        }
                        self.join_pads = true;
                    }
                    self.command(ns, code, snapshot)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn device(&mut self, ns: u64, id: Id, event: DeviceEvent) -> Result<()> {
        let (button, state) = match event {
            DeviceEvent::Added | DeviceEvent::Removed => {
                return self.hotplug(ns, id, matches!(event, DeviceEvent::Removed));
            }
            // Only the keyboard locks to one raw device. A touchpad
            // and a mouse drive the same desktop pointer.
            DeviceEvent::Key(key)
                if self.focused
                    && self.enabled[0]
                    && self.keyboard.is_none_or(|owner| owner == id) =>
            {
                let PhysicalKey::Code(code) = key.physical_key else {
                    return Ok(());
                };
                if let Some(i) = SHORTCUTS.iter().position(|&(k, _)| code == k) {
                    self.modifiers[i] = key.state.is_pressed();
                    return Ok(());
                }
                let Some(button) = self.layout.keyboard(code) else {
                    return Ok(());
                };
                self.keyboard = Some(id);
                if key.state.is_pressed() && self.modifiers.contains(&true) {
                    // Gate repeats until key-up, even if Alt comes up first. A
                    // snapshot never cancels a legitimate already-held binding.
                    return self.push(ns, Event::ButtonState(button, true));
                }
                (button, key.state)
            }
            DeviceEvent::Button { button, state } if self.focused => {
                let Some(button) = self.layout.mouse(button) else {
                    return Ok(());
                };
                if !self.enabled[1] {
                    // Record the source of an already-held button for F8,
                    // even when the previous mouse was the last to leave.
                    self.mice.added(id);
                }
                if !self.mice.edge(
                    id,
                    button.control,
                    state.is_pressed(),
                    self.pointer.accepts(self.inside),
                ) {
                    return Ok(());
                }
                (button, state)
            }
            DeviceEvent::MouseMotion { delta: (x, y) } => {
                return self.relative(ns, id, [x as i32, -y as i32], [0; 2]);
            }
            DeviceEvent::MouseWheel { delta } => {
                let wheel = match delta {
                    MouseScrollDelta::LineDelta(x, y) => [x, y].map(|v| (v * 120.).round() as i32),
                    MouseScrollDelta::PixelDelta(d) => [d.x.round() as i32, d.y.round() as i32],
                };
                return self.relative(ns, id, [0; 2], wheel);
            }
            _ => return Ok(()),
        };
        self.push(ns, Event::Button(button, state.is_pressed()))
    }

    fn mouse_active(&self) -> bool {
        self.focused && self.enabled[1]
    }

    fn hotplug(&mut self, ns: u64, id: Id, removed: bool) -> Result<()> {
        let keyboard = removed && self.keyboard == Some(id);
        let released = if removed { self.mice.removed(id) } else { None };
        // An arrival or unidentified removal invalidates only unclaimed
        // snapshots. Removing one pointer leaves every survivor armed.
        let unknown = !keyboard && released.is_none();
        if self.enabled[0] && (keyboard || (unknown && self.keyboard.is_none())) {
            self.keyboard = None;
            self.modifiers.fill(false);
            self.enabled[0] = false;
            self.push(ns, Event::DeviceLost(0))?;
        }
        if !self.enabled[1] {
            return Ok(());
        }
        if !self.mice.active() && (unknown || released.is_some()) {
            self.enabled[1] = false;
            self.release_pointer();
            self.push(ns, Event::DeviceLost(1))?;
        } else if let Some(mut buttons) = released {
            // Only this tick's unsampled motion from the lost source is
            // discarded. Earlier ticks may still be waiting for catch-up.
            let tick = tick_at(ns.max(self.input_floor_ns), TICK_HZ);
            let mut sources = self.motion_sources.iter().rev();
            for e in self
                .pending
                .iter_mut()
                .rev()
                .take_while(|e| tick_at(e.ns, TICK_HZ) == tick)
            {
                if let Event::Relative { motion, wheel, .. } = &mut e.event
                    && sources.next() == Some(&id)
                {
                    *motion = [0; 2];
                    *wheel = [0; 2];
                }
            }
            while buttons != 0 {
                let control = buttons.trailing_zeros() as u16;
                buttons &= buttons - 1;
                self.push(ns, Event::Button(Button { device: 1, control }, false))?;
            }
        } else if !removed {
            self.mice.added(id);
        }
        Ok(())
    }

    fn relative(&mut self, ns: u64, id: Id, motion: [i32; 2], wheel: [i32; 2]) -> Result<()> {
        if self.layout.deltas
            && self.mouse_active()
            && self.mice.motion(id, self.pointer.accepts(self.inside))
        {
            self.push(
                ns,
                Event::Relative {
                    device: 1,
                    motion,
                    wheel,
                },
            )?;
            self.motion_sources.push_back(id);
        }
        Ok(())
    }

    pub fn present_pointer(
        &mut self,
        window: &std::sync::Arc<winit::window::Window>,
        views: &[ax_core::game::View],
    ) -> Option<&'static str> {
        self.pointer
            .request(ax_core::game::MouseMode::requested(views));
        if self.mouse_active() {
            return self.pointer.present(window, self.menu, self.mice.waiting());
        }
        None
    }

    pub fn release_pointer(&mut self) {
        self.mice.suspend();
        self.pointer.suspend();
    }

    fn suspend_mouse(&mut self, ns: u64, state: impl FnOnce(&Layout) -> Snapshot) -> Result<()> {
        self.release_pointer();
        // Clear this mouse's held actions and pending motion at the next input
        // boundary. Re-arm only neutral buttons without disturbing other devices.
        self.push(ns, Event::DeviceLost(1))?;
        self.acquire(ns, state(&self.layout), [false, true])
    }

    pub fn labels(&self, slots: &[u8]) -> Rc<dyn ax_core::game::BindingLabels> {
        self.layout
            .prompts(&self.players, slots, self.shared.clone())
    }

    pub fn assign(&mut self, slots: &[u8], order: &[u8]) {
        self.players.sort_by_key(|&i| {
            order
                .iter()
                .position(|&id| id == slots[i])
                .unwrap_or(usize::MAX)
        });
    }

    fn rebind(&mut self, count: usize) -> std::result::Result<(), ax_core::input::DigitalError> {
        let layout = self.previous.front().map_or(&self.layout, |p| &p.layout);
        self.shared.set(self.shared.get() && layout.transfer);
        for (seat, sampler) in self.samplers[..count].iter_mut().enumerate() {
            sampler.rebind(
                Some(pads::device(seat)),
                &layout.bindings(seat, self.shared.get()),
            )?;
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
            // Retry never reaches this point. Change the samplers exactly
            // once before the first row of the next layout, not at menu exit.
            if self
                .previous
                .front()
                .is_some_and(|p| p.until == frame as u64)
            {
                self.previous.pop_front();
                self.rebind(width).map_err(invalid)?;
            }
            // All samplers advance across the same tick boundary.
            let mut consumed = 0;
            self.samples.resize(start + width, Sample::default());
            for (sampler, &player) in self.samplers.iter_mut().zip(&self.players) {
                let mut events = self.pending.as_slice();
                let sample = sampler.sample(&mut events).map_err(invalid)?;
                self.presses[player] += sample.buttons.pressed.count_ones() as usize;
                self.samples[start + player] = sample;
                consumed = self.pending.len() - events.len();
            }
            // Track physical state at this boundary, not at the end of a catch-up batch.
            for e in self.pending.drain(..consumed) {
                match e.event {
                    Event::Button(RIGHT, down) | Event::ButtonState(RIGHT, down) => {
                        self.mouse_down = down
                    }
                    Event::Relative { .. } => {
                        self.motion_sources.pop_front();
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
                self.shared.set(!self.shared.get());
                self.rebind(2).map_err(invalid)?;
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

    // Before an invited round, F8 claims devices but there is no simulation
    // clock yet. Never queue lobby movement, taps or transfers for tick zero.
    pub fn controls_ready(&mut self) -> Result<bool> {
        self.pending.clear();
        self.motion_sources.clear();
        self.transfers.clear();
        self.poll_pads(0)?;
        // Loaded is a commitment. A later hotplug can be repaired with F8
        // without trying to withdraw the signal from other Consoles.
        // Enter or F8 must still claim the keyboard even without gameplay keys.
        self.ready |= self.enabled[0] && self.desktop_ready() && !self.needs_pad();
        Ok(self.ready)
    }

    fn desktop_ready(&self) -> bool {
        (!self.layout.keyboard_enabled() || self.enabled[0])
            && (!self.layout.mouse_enabled() || self.enabled[1])
    }

    fn needs_pad(&self) -> bool {
        self.pads
            .iter()
            .enumerate()
            .any(|(seat, p)| !self.layout.desktop(seat) && !p.joined())
    }

    pub fn begin_match(&mut self) -> Result<()> {
        self.begin_with(snapshot)
    }

    fn begin_with(&mut self, state: impl FnOnce(&Layout) -> Snapshot) -> Result<()> {
        // Start from the aggregate button snapshot, never from lobby downs.
        self.mice.suspend();
        self.pending.clear();
        self.motion_sources.clear();
        self.transfers.clear();
        for pad in &mut self.pads {
            pad.forget();
        }
        if self.focused {
            self.push(0, Event::FocusGained)?;
            self.acquire(0, state(&self.layout), self.enabled)
        } else {
            self.push(0, Event::FocusLost)
        }
    }

    pub fn ready_prompt(&self) -> &'static str {
        if self.ready {
            if self.needs_pad() || !self.desktop_ready() {
                "Ready. Press F8 to reconnect controls"
            } else {
                "Ready. Waiting for other players"
            }
        } else if self.needs_pad() {
            "Connect required gamepads and press F8"
        } else {
            "Press Enter or F8 when ready"
        }
    }

    pub fn system_shortcut(&self, code: KeyCode) -> bool {
        self.layout.system_shortcut(code, down)
    }

    fn show_presses(&self) -> bool {
        self.layout.single
            && self.samplers.len() <= 2
            && !self.pads_unavailable
            && !self.pads.iter().any(Pad::joined)
    }

    pub fn title_change(&mut self, peer: bool, ready: bool) -> bool {
        let mut caption = Caption {
            ready: ready.then(|| self.ready_prompt()),
            reconnect: !self.start_on_focus && !self.desktop_ready(),
            unavailable: self.pads_unavailable,
            shared: self.shared.get(),
            pads: [None; ax_core::input::MAX_SLOTS],
            counters: [(false, 0); 2],
        };
        for (slot, pad) in caption.pads.iter_mut().zip(&self.pads) {
            *slot = pad.joined().then_some(pad.number);
        }
        if !peer
            && self.show_presses()
            && let Some(row) = self.samples.rchunks_exact(self.samplers.len()).next()
        {
            for ((held, presses), (sample, count)) in caption
                .counters
                .iter_mut()
                .zip(row.iter().zip(&self.presses))
            {
                *held = sample.buttons.held != 0;
                *presses = *count;
            }
        }
        if self.caption.as_ref() == Some(&caption) {
            return false;
        }
        self.caption = Some(caption);
        true
    }

    pub fn ready_title(&self, slots: &[u8], route: &str) -> String {
        let prompt = self.ready_prompt();
        let mut title = format!(
            "Nethercore AX Console | {route} | {} | {prompt}",
            seat_names(slots)
        );
        self.pad_status(&mut title, |i| slots[i]);
        title.push_str(" | Esc: Leave");
        title
    }

    pub fn peer_title(&self, slots: &[u8], recorded: bool) -> String {
        let mut title = format!("Nethercore AX Console | {} | ", seat_names(slots));
        if recorded {
            title.push_str("Recorded input");
        } else {
            if self.menu {
                title.push_str(self.menu_hint());
                title.push_str(" | ");
            }
            if !self.start_on_focus && !self.desktop_ready() {
                title.push_str("F8: reconnect input | ");
            }
            title.push_str(&format!("P{} ", slots[self.players[0]]));
            let second = self.players.get(1).map_or(2, |&i| slots[i]);
            title.push_str(&self.layout.summary(self.shared.get(), second));
            self.pad_status(&mut title, |i| slots[i]);
        }
        title.push_str(" | Esc: Disconnect");
        title
    }

    fn pad_status(&self, title: &mut String, slot: impl Fn(usize) -> u8) {
        for (i, pad) in self.pads.iter().enumerate() {
            let player = slot(self.players[i]);
            if pad.joined() {
                title.push_str(&format!(" | P{player} pad {}", pad.number));
            } else if !self.layout.desktop(i) {
                title.push_str(&format!(" | P{player} needs pad (F8)"));
            }
        }
        if self.pads_unavailable {
            title.push_str(" | Controller service unavailable");
        }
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
        let join = if !self.start_on_focus && !self.desktop_ready() {
            "F8: reconnect input | "
        } else {
            ""
        };
        let pause = if self.layout.keyboard(KeyCode::F6).is_some() {
            "Ctrl+F6: Pause"
        } else {
            "F6: Pause"
        };
        let controls = if self.menu {
            format!(
                "{} | {pause} | F5: Reset | Esc: Launcher | ",
                self.menu_hint()
            )
        } else if self.live_frame.is_some() {
            format!("{pause} | F5: Reset | Esc: Launcher | ")
        } else {
            format!("{pause} | ")
        };
        let keyboard = self.players[0] + 1;
        let second = self.players.get(1).map_or(2, |&i| i as u8 + 1);
        if !self.show_presses() {
            let mut title = format!("Nethercore AX Console | {controls}{join}P{keyboard} ");
            title.push_str(&self.layout.summary(self.shared.get(), second));
            self.pad_status(&mut title, |i| (i + 1) as u8);
            return title;
        }
        if width == 1 {
            return format!(
                "Nethercore AX Console | {controls}{join}Space: 1 | 1: {} ({})",
                state(0),
                self.presses[0]
            );
        }
        let mouse = if self.shared.get() {
            keyboard as u8
        } else {
            second
        };
        format!(
            "Nethercore AX Console | {controls}{join}Space: {keyboard} | Right mouse: {mouse} (F2) | 1: {} ({}) | 2: {} ({})",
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
        let schema = self.layout.schema.recording_json();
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
