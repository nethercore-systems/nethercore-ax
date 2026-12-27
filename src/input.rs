//! Host input mapping and the development action-sample contract.

mod actions;
pub mod controls;
pub use actions::{Action, ActionError, ActionKind, ActionSample, ActionSchema, MAX_SLOTS};
mod mapper;
pub use mapper::{ActionSampler, Source};
use std::collections::BTreeMap;

/// Four pads and, when every action can use it, one keyboard and mouse.
pub const GAMEPADS: usize = 4;
pub const MAX_LOCAL_PLAYERS: usize = GAMEPADS + 1;

pub fn local_limit(schema: &ActionSchema) -> usize {
    // Only gamepad triggers supply scalar actions on the desktop.
    if schema
        .declarations()
        .iter()
        .any(|(_, kind)| *kind == ActionKind::Scalar)
    {
        GAMEPADS
    } else {
        MAX_LOCAL_PLAYERS
    }
}

/// Use one monotonic session origin. At an exact boundary, an event belongs
/// to the new tick. Multiplication before division avoids a drifting period.
pub fn tick_at(ns: u64, hz: u16) -> u64 {
    (u128::from(ns) * u128::from(hz) / 1_000_000_000) as u64
}

/// Device and physical control IDs stay on the host. Labels are presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Button {
    pub device: u16,
    pub control: u16,
}

impl Button {
    /// Reserved control IDs on the assigned pad, fed by its calibrated
    /// analog reports rather than raw button events. Press at 32768 or
    /// above and release at 24575 or below, on a 0..=65535 scale.
    pub const PAD_LT: u16 = u16::MAX - 1;
    pub const PAD_RT: u16 = u16::MAX;
}

#[derive(Clone, Copy, Debug)]
struct Binding {
    button: Button,
    action: u8,
}

#[derive(Clone, Copy, Debug)]
pub enum DigitalEvent {
    Button(Button, bool),
    /// A physical button snapshot on reacquisition, not a gameplay transition.
    /// Supply current states before delivering new transitions. A known-up
    /// control can press immediately; a held control first needs a release.
    ButtonState(Button, bool),
    /// Losing a device releases only that device's contributions. Sources
    /// previously held must report neutral before they can press again.
    DeviceLost(u16),
    FocusLost,
    FocusGained,
    /// A full stick and trigger report, already quantized by the host.
    Pad(u16, PadAxes),
    /// Relative X/Y motion and horizontal/vertical wheel in integer host units.
    Relative {
        device: u16,
        motion: [i32; 2],
        wheel: [i32; 2],
    },
}

#[derive(Clone, Copy, Debug)]
pub struct TimedDigitalEvent {
    pub ns: u64,
    pub event: DigitalEvent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DigitalSample {
    pub held: u64,
    pub pressed: u64,
    pub released: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigitalError {
    TickRate,
    Bindings,
    TimeOrder,
}

const DIRECTION_ONLY: u8 = 64;

// Several physical routes can feed one action. Only actions occupy bits in a sample.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    WaitingForNeutral,
    Up,
    Down,
}

/// Digital contributions for one seat. The host routes and timestamps events.
struct DigitalSampler {
    bindings: Vec<(Binding, Level)>,
    released: u64,
    focused: bool,
    tick: u64,
    hz: u16,
    pad: Option<SeatPad>,
}

struct SeatPad {
    device: u16,
    axes: PadAxes,
    stick_ready: [bool; 2],
    trigger_ready: [bool; 2],
    neutral_sticks: [bool; 2],
    neutral_triggers: [bool; 2],
}

impl SeatPad {
    fn new(device: u16) -> Self {
        Self {
            device,
            axes: PadAxes::default(),
            stick_ready: [false; 2],
            trigger_ready: [false; 2],
            neutral_sticks: [false; 2],
            neutral_triggers: [false; 2],
        }
    }

    fn report(&mut self, axes: PadAxes) {
        for (i, stick) in axes.sticks.into_iter().enumerate() {
            let trigger = axes.triggers[i];
            self.neutral_sticks[i] |= stick == [0; 2];
            self.neutral_triggers[i] |= trigger == 0;
            self.stick_ready[i] |= self.neutral_sticks[i];
            self.trigger_ready[i] |= self.neutral_triggers[i];
            if self.stick_ready[i] {
                self.axes.sticks[i] = stick;
            }
            if self.trigger_ready[i] {
                self.axes.triggers[i] = trigger;
            }
        }
    }
}

impl DigitalSampler {
    #[cfg(test)]
    fn new(hz: u16, bindings: &[Binding]) -> Result<Self, DigitalError> {
        if bindings.iter().any(|b| b.action >= DIRECTION_ONLY) {
            return Err(DigitalError::Bindings);
        }
        Self::with_bindings(hz, bindings)
    }

    fn with_bindings(hz: u16, bindings: &[Binding]) -> Result<Self, DigitalError> {
        if hz == 0 {
            return Err(DigitalError::TickRate);
        }
        let mut bindings: Vec<_> = bindings.iter().map(|&b| (b, Level::Up)).collect();
        let key = |(b, _): &(Binding, Level)| (b.button, b.action);
        bindings.sort_unstable_by_key(key);
        if bindings.windows(2).any(|w| key(&w[0]) == key(&w[1])) {
            return Err(DigitalError::Bindings);
        }
        Ok(Self {
            bindings,
            released: 0,
            focused: true,
            tick: 0,
            hz,
            pad: None,
        })
    }

    /// Attach one explicitly assigned pad for this seat's analog reports.
    /// Each stick and trigger first needs a neutral report, including after
    /// focus loss and disconnect. Other devices cannot claim the assignment.
    fn with_pad(mut self, device: u16) -> Self {
        self.pad = Some(SeatPad::new(device));
        self
    }

    fn levels(&mut self, button: Button) -> impl Iterator<Item = &mut Level> {
        let start = self.bindings.partition_point(|(b, _)| b.button < button);
        self.bindings[start..]
            .iter_mut()
            .take_while(move |(b, _)| b.button == button)
            .map(|(_, level)| level)
    }

    /// Consume the next tick from a complete, timestamp-ordered event prefix.
    /// Equal timestamps keep source order. Supply the complete prefix before
    /// sealing a tick, regardless of render cadence. Reject late input here;
    /// rollback consumes the samples, not these live device events.
    fn sample(&mut self, events: &mut &[TimedDigitalEvent]) -> Result<DigitalSample, DigitalError> {
        let n = events
            .iter()
            .take_while(|e| tick_at(e.ns, self.hz) <= self.tick)
            .count();
        let (prefix, rest) = events.split_at(n);
        if prefix
            .first()
            .is_some_and(|e| tick_at(e.ns, self.hz) < self.tick)
            || prefix.windows(2).any(|w| w[0].ns > w[1].ns)
        {
            return Err(DigitalError::TimeOrder);
        }
        let mut sample = DigitalSample {
            held: self.actions(),
            released: std::mem::take(&mut self.released),
            ..DigitalSample::default()
        };
        if let Some(pad) = &mut self.pad {
            pad.neutral_sticks = [false; 2];
            pad.neutral_triggers = [false; 2];
        }
        for event in prefix {
            let mut changed = false;
            match event.event {
                DigitalEvent::FocusLost => {
                    if let Some(pad) = &mut self.pad {
                        *pad = SeatPad::new(pad.device);
                    }
                    self.focused = false;
                    // A button that looked idle can be pressed while we are unfocused.
                    for (_, level) in &mut self.bindings {
                        *level = Level::WaitingForNeutral;
                    }
                    changed = true;
                }
                DigitalEvent::DeviceLost(device) => {
                    if let Some(pad) = &mut self.pad
                        && pad.device == device
                    {
                        *pad = SeatPad::new(device);
                    }
                    let start = self
                        .bindings
                        .partition_point(|(b, _)| b.button.device < device);
                    for (_, level) in self.bindings[start..]
                        .iter_mut()
                        .take_while(|(b, _)| b.button.device == device)
                    {
                        *level = Level::WaitingForNeutral;
                        changed = true;
                    }
                }
                DigitalEvent::FocusGained => self.focused = true,
                DigitalEvent::Relative { .. } => {}
                DigitalEvent::Pad(device, axes) => {
                    let Some(pad) = self
                        .pad
                        .as_mut()
                        .filter(|p| self.focused && p.device == device)
                    else {
                        continue;
                    };
                    pad.report(axes);
                    let ready = pad.trigger_ready;
                    for (i, control) in [Button::PAD_LT, Button::PAD_RT].into_iter().enumerate() {
                        let value = axes.triggers[i];
                        for level in self.levels(Button { device, control }) {
                            let before = *level;
                            if value == 0 || (value <= 24_575 && *level == Level::Down) {
                                *level = Level::Up;
                            } else if value >= 32_768 && *level == Level::Up && ready[i] {
                                *level = Level::Down;
                            }
                            changed |= before != *level;
                        }
                    }
                }
                DigitalEvent::Button(button, down) | DigitalEvent::ButtonState(button, down) => {
                    let snapshot = matches!(event.event, DigitalEvent::ButtonState(..));
                    if (!self.focused && !snapshot)
                        || self.pad.as_ref().is_some_and(|pad| {
                            pad.device == button.device
                                && matches!(button.control, Button::PAD_LT | Button::PAD_RT)
                        })
                    {
                        continue;
                    }
                    for level in self.levels(button) {
                        let before = *level;
                        if !down {
                            *level = Level::Up;
                        } else if *level == Level::Up {
                            *level = if snapshot {
                                Level::WaitingForNeutral
                            } else {
                                Level::Down
                            };
                        }
                        changed |= before != *level;
                    }
                }
            }
            // Several routes can hold one action. Resolve them together at
            // each transition to preserve both edges within the same tick.
            if changed {
                let next = self.actions();
                sample.pressed |= next & !sample.held;
                sample.released |= sample.held & !next;
                sample.held = next;
            }
        }
        self.tick += 1;
        *events = rest;
        Ok(sample)
    }

    fn update_bindings(&mut self, mut next: Self) {
        let old_actions = self.actions();
        let old_pad = self.pad.as_ref().map(|p| p.device);
        let new_pad = next.pad.as_ref().map(|p| p.device);
        let changed_pad = old_pad != new_pad;
        for (b, state) in &mut next.bindings {
            if let Some(level) = self.level(b.button, b.action)
                && !(changed_pad
                    && (Some(b.button.device) == old_pad || Some(b.button.device) == new_pad))
            {
                *state = level;
            } else {
                let already_neutral = !changed_pad
                    && self
                        .pad
                        .as_ref()
                        .filter(|pad| pad.device == b.button.device)
                        .is_some_and(|pad| match b.button.control {
                            Button::PAD_LT => pad.trigger_ready[0] && pad.axes.triggers[0] == 0,
                            Button::PAD_RT => pad.trigger_ready[1] && pad.axes.triggers[1] == 0,
                            _ => false,
                        });
                if !already_neutral {
                    *state = Level::WaitingForNeutral;
                }
            }
        }
        self.bindings = next.bindings;
        if changed_pad {
            self.pad = next.pad;
        }
        self.released |= old_actions & !self.actions();
    }

    fn level(&self, button: Button, action: u8) -> Option<Level> {
        self.bindings
            .binary_search_by_key(&(button, action), |(b, _)| (b.button, b.action))
            .ok()
            .map(|i| self.bindings[i].1)
    }

    fn down(&self, button: Button, action: u8) -> bool {
        self.level(button, action) == Some(Level::Down)
    }

    fn actions(&self) -> u64 {
        self.bindings.iter().fold(0, |out, (b, level)| {
            if b.action < DIRECTION_ONLY && *level == Level::Down {
                out | (1 << b.action)
            } else {
                out
            }
        })
    }
}

fn relative_deltas(mut focused: bool, events: &[TimedDigitalEvent]) -> BTreeMap<u16, [i128; 4]> {
    let mut by_device = BTreeMap::<u16, [i128; 4]>::new();
    for e in events {
        match e.event {
            DigitalEvent::FocusLost => {
                focused = false;
                by_device.clear();
            }
            DigitalEvent::FocusGained => focused = true,
            DigitalEvent::DeviceLost(device) => {
                by_device.remove(&device);
            }
            DigitalEvent::Relative {
                device,
                motion,
                wheel,
            } if focused => {
                let axes = by_device.entry(device).or_default();
                for (axis, delta) in axes.iter_mut().zip(motion.into_iter().chain(wheel)) {
                    *axis += i128::from(delta);
                }
            }
            _ => {}
        }
    }
    by_device
}

fn saturate_delta(delta: i128) -> i16 {
    delta.clamp(i128::from(i16::MIN), i128::from(i16::MAX)) as i16
}

/// Two calibrated stick vectors (positive X right, Y up) and separate LT/RT travel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadAxes {
    pub sticks: [[i16; 2]; 2],
    pub triggers: [u16; 2],
}

impl PadAxes {
    /// Apply host-selected per-axis dead zones to calibrated integer readings.
    /// Sticks use symmetric -32767..32767; triggers use 0..65535. Rescale
    /// the remaining travel, rounding ties away from neutral. A dead zone
    /// covering the full travel is invalid.
    pub fn quantize(
        sticks: [[i16; 2]; 2],
        triggers: [u16; 2],
        stick_dead: u16,
        trigger_dead: u16,
    ) -> Option<Self> {
        let stick_max = i16::MAX as u16;
        if stick_dead >= stick_max || trigger_dead == u16::MAX {
            return None;
        }
        let scale = |value: u16, dead: u16, max: u16| {
            let travel = u32::from(max - dead);
            let offset = u32::from(value.min(max).saturating_sub(dead));
            ((offset * u32::from(max) + travel / 2) / travel) as u16
        };
        Some(Self {
            sticks: sticks.map(|stick| {
                stick.map(|axis| {
                    scale(axis.unsigned_abs(), stick_dead, stick_max) as i16 * axis.signum()
                })
            }),
            triggers: triggers.map(|axis| scale(axis, trigger_dead, u16::MAX)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_bindings_have_independent_hysteresis() {
        let schema = ActionSchema::new(&[
            Action {
                name: "brake-pressed",
                kind: ActionKind::Button,
            },
            Action {
                name: "gas-pressed",
                kind: ActionKind::Button,
            },
            Action {
                name: "brake",
                kind: ActionKind::Scalar,
            },
            Action {
                name: "gas",
                kind: ActionKind::Scalar,
            },
        ])
        .unwrap();
        let trigger = |control| Source::Button(Button { device: 7, control });
        let mut sampler = ActionSampler::new(
            100,
            schema,
            Some(7),
            &[
                ("brake-pressed", trigger(Button::PAD_LT)),
                ("gas-pressed", trigger(Button::PAD_RT)),
                ("brake", Source::Trigger(0)),
                ("gas", Source::Trigger(1)),
            ],
        )
        .unwrap();
        let cases = [
            ([0, 0], (0, 0, 0)),
            ([32_768, 32_767], (1, 1, 0)),
            ([24_576, 32_768], (3, 2, 0)),
            ([24_575, 24_576], (2, 0, 1)),
            ([0, 24_575], (0, 0, 2)),
        ];
        for (tick, (triggers, (held, pressed, released))) in cases.into_iter().enumerate() {
            let report = [TimedDigitalEvent {
                ns: tick as u64 * 10_000_000,
                event: DigitalEvent::Pad(
                    7,
                    PadAxes {
                        triggers,
                        ..PadAxes::default()
                    },
                ),
            }];
            let sample = sampler.sample(&mut report.as_slice()).unwrap();
            assert_eq!(sample.scalars, triggers);
            assert_eq!(
                sample.buttons,
                DigitalSample {
                    held,
                    pressed,
                    released,
                },
            );
        }
    }

    #[test]
    fn pad_axes_keep_independent_travel_and_round_from_neutral() {
        let sticks = [[i16::MIN, 1], [16_384, -16_384]];
        let triggers = [32_768, u16::MAX];
        assert_eq!(
            PadAxes::quantize(sticks, triggers, 1, 1),
            Some(PadAxes {
                sticks: [[-i16::MAX, 0], [16_384, -16_384]],
                triggers,
            }),
        );
        assert_eq!(
            PadAxes::quantize(sticks, [32_768, 1], 1, 1)
                .unwrap()
                .triggers,
            [32_768, 0],
        );
        assert!(PadAxes::quantize(sticks, triggers, i16::MAX as u16, 0).is_none());
        assert!(PadAxes::quantize(sticks, triggers, 0, u16::MAX).is_none());
    }

    #[test]
    fn relative_input_drains_once_and_discards_stale_deltas() {
        use DigitalEvent::{DeviceLost, FocusGained, FocusLost, Relative};
        let relative = |device, motion, wheel| Relative {
            device,
            motion,
            wheel,
        };
        let events = [
            (0, relative(1, [40_000, -40_000], [1, 2])),
            (1, relative(2, [-20_000, 20_000], [3, -4])),
            (10, relative(1, [20, 30], [5, 6])),
            (10, relative(2, [-2, 3], [4, -5])),
            (11, DeviceLost(1)),
            (20, relative(2, [60, -30], [3, 2])),
            (21, FocusLost),
            (22, relative(2, [11, 12], [1, 1])),
            (30, relative(2, [11, 12], [1, 1])),
            (30, FocusGained),
            (30, relative(2, [i32::MAX, i32::MIN], [0, 1])),
        ]
        .map(|(ms, event)| TimedDigitalEvent {
            ns: ms * 1_000_000,
            event,
        });
        let expected = [
            ([20_000, -20_000], [4, -2]),
            ([-2, 3], [4, -5]),
            ([0, 0], [0, 0]),
            ([i16::MAX, i16::MIN], [0, 1]),
            ([0, 0], [0, 0]),
        ];
        let schema = ActionSchema::new(&[
            Action {
                name: "motion",
                kind: ActionKind::Delta,
            },
            Action {
                name: "wheel",
                kind: ActionKind::Delta,
            },
        ])
        .unwrap();
        let sampler = || {
            ActionSampler::new(
                100,
                schema.clone(),
                None,
                &[
                    ("motion", Source::Motion(1)),
                    ("motion", Source::Motion(2)),
                    ("wheel", Source::Wheel(1)),
                    ("wheel", Source::Wheel(2)),
                ],
            )
            .unwrap()
        };
        let mut full = sampler();
        let mut batched = sampler();
        let mut all = events.as_slice();
        let mut remaining = all;
        for (tick, (motion, wheel)) in expected.into_iter().enumerate() {
            let n = remaining.partition_point(|e| e.ns < (tick as u64 + 1) * 10_000_000);
            let (mut batch, rest) = remaining.split_at(n);
            remaining = rest;
            let want = ActionSample {
                deltas: [motion, wheel],
                ..Default::default()
            };
            assert_eq!(full.sample(&mut all), Ok(want));
            assert_eq!(batched.sample(&mut batch), Ok(want));
            assert!(batch.is_empty());
        }
        assert!(all.is_empty() && remaining.is_empty());
    }

    #[test]
    fn pad_axes_and_mouse_share_ticks_without_stale_input() {
        use DigitalEvent::{DeviceLost, FocusGained, FocusLost, Pad, Relative};
        let zero = PadAxes::default();
        let active = PadAxes {
            sticks: [[234, -432], [100, 200]],
            triggers: [1000, 2000],
        };
        let mouse = Relative {
            device: 9,
            motion: [8, -9],
            wheel: [0; 2],
        };
        let rt_held = PadAxes {
            triggers: [0, 2000],
            ..zero
        };
        let rt_blocked = PadAxes {
            triggers: [1000, 0],
            ..active
        };
        let events = [
            (0, Pad(8, zero)),
            (0, Pad(7, active)),
            (1, Pad(7, zero)),
            (1, Pad(7, active)),
            (1, mouse),
            (2, DeviceLost(8)),
            (3, FocusLost),
            (3, Pad(7, zero)),
            (4, FocusGained),
            (4, Pad(7, active)),
            (5, Pad(7, rt_held)),
            (6, Pad(7, active)),
            (7, DeviceLost(7)),
            (8, Pad(7, active)),
            (9, Pad(7, zero)),
            (9, Pad(7, active)),
        ]
        .map(|(tick, event)| TimedDigitalEvent {
            ns: tick * 10_000_000,
            event,
        });
        let schema = ActionSchema::new(&[
            Action {
                name: "move",
                kind: ActionKind::Vector,
            },
            Action {
                name: "rate",
                kind: ActionKind::Vector,
            },
            Action {
                name: "brake",
                kind: ActionKind::Scalar,
            },
            Action {
                name: "gas",
                kind: ActionKind::Scalar,
            },
            Action {
                name: "look",
                kind: ActionKind::Delta,
            },
        ])
        .unwrap();
        let mut sampler = ActionSampler::new(
            100,
            schema,
            Some(7),
            &[
                ("move", Source::Stick(0)),
                ("rate", Source::Stick(1)),
                ("brake", Source::Trigger(0)),
                ("gas", Source::Trigger(1)),
                ("look", Source::Motion(9)),
            ],
        )
        .unwrap();
        let mut pending = events.as_slice();
        let expected = [
            zero, active, active, zero, zero, zero, rt_blocked, zero, zero, active,
        ];
        for (tick, pad) in expected.into_iter().enumerate() {
            let motion = if tick == 1 { [8, -9] } else { [0; 2] };
            assert_eq!(
                sampler.sample(&mut pending),
                Ok(ActionSample {
                    vectors: pad.sticks,
                    scalars: pad.triggers,
                    deltas: [motion, [0; 2]],
                    ..Default::default()
                }),
            );
        }
        assert!(pending.is_empty());
    }

    #[test]
    fn unplug_and_reconnect_affect_only_the_assigned_seat() {
        use DigitalEvent::{Button as Key, DeviceLost};

        let button = |device| Button { device, control: 0 };
        let seat = |device| {
            DigitalSampler::new(
                100,
                &[Binding {
                    button: button(device),
                    action: 0,
                }],
            )
            .unwrap()
        };
        let mut a = seat(1);
        let mut b = seat(2);
        let events = [
            (0, Key(button(1), true)),
            (0, Key(button(2), true)),
            (10_000_000, DeviceLost(1)),
            (20_000_000, Key(button(1), true)),
            (30_000_000, Key(button(1), false)),
            (30_000_000, Key(button(1), true)),
        ]
        .map(|(ns, event)| TimedDigitalEvent { ns, event });
        let mut a_events = events.as_slice();
        let mut b_events = events.as_slice();
        let mut b_expected = DigitalSample {
            held: 1,
            pressed: 1,
            released: 0,
        };
        for (held, pressed, released) in [(1, 1, 0), (0, 0, 1), (0, 0, 0), (1, 1, 0)] {
            assert_eq!(
                a.sample(&mut a_events),
                Ok(DigitalSample {
                    held,
                    pressed,
                    released,
                }),
            );
            assert_eq!(b.sample(&mut b_events), Ok(b_expected));
            b_expected.pressed = 0;
        }
        assert!(a_events.is_empty() && b_events.is_empty());
    }

    #[test]
    fn idle_buttons_require_neutral_after_focus_loss_and_unplug() {
        use DigitalEvent::{Button as Key, DeviceLost, FocusGained, FocusLost};
        let key = Button {
            device: 1,
            control: 0,
        };
        let binding = Binding {
            button: key,
            action: 0,
        };
        let events = [
            (0, FocusLost),
            (0, Key(key, false)), // does not arm while unfocused
            (0, FocusGained),
            (0, Key(key, true)), // held at reacquisition
            (1, Key(key, false)),
            (1, Key(key, true)),
            (2, Key(key, false)),
            (2, DeviceLost(key.device)),
            (2, Key(key, true)), // held on reconnect despite being idle at loss
            (3, Key(key, false)),
            (3, Key(key, true)),
        ]
        .map(|(tick, event)| TimedDigitalEvent {
            ns: tick * 10_000_000,
            event,
        });
        let mut sampler = DigitalSampler::new(100, &[binding]).unwrap();
        let mut pending = events.as_slice();
        for (held, pressed, released) in [(0, 0, 0), (1, 1, 0), (0, 0, 1), (1, 1, 0)] {
            assert_eq!(
                sampler.sample(&mut pending),
                Ok(DigitalSample {
                    held,
                    pressed,
                    released,
                }),
            );
        }
        assert!(pending.is_empty());
    }

    #[test]
    fn digital_edges_are_tick_local_and_neutral_rearms_sources() {
        use DigitalEvent::{Button as Key, DeviceLost, FocusGained, FocusLost};
        let keyboard = Button {
            device: 1,
            control: 17,
        };
        let pad = Button {
            device: 2,
            control: 0,
        };
        let unfocused = Button {
            device: 1,
            control: 19,
        };
        let bindings = [
            Binding {
                button: keyboard,
                action: 0,
            },
            Binding {
                button: pad,
                action: 0,
            },
            Binding {
                button: unfocused,
                action: 1,
            },
            Binding {
                button: keyboard,
                action: 63,
            },
        ];
        let events = [
            (0, Key(keyboard, true)),
            (1, Key(keyboard, true)), // repeat
            (2, Key(keyboard, false)),
            (8_333_333, Key(pad, true)),
            (8_333_334, Key(keyboard, true)),
            (8_333_334, DeviceLost(pad.device)), // keyboard still holds
            (8_333_335, Key(pad, true)),         // require neutral after loss
            (8_333_336, FocusLost),
            (8_333_337, Key(unfocused, true)),
            (16_666_667, FocusGained),
            (16_666_667, Key(pad, true)),
            (16_666_668, Key(pad, false)),
            (16_666_669, Key(unfocused, true)),
            (25_000_000, Key(pad, true)), // exact boundary at 120 Hz
        ]
        .map(|(ns, event)| TimedDigitalEvent { ns, event });
        // The keyboard also drives action 64, which the pad cannot keep held.
        let high = 1 << 63;
        let expected = [
            (1, 1 | high, 1 | high),
            (0, high, 1 | high),
            (0, 0, 0),
            (1, 1, 0),
            (1, 0, 0),
        ]
        .map(|(held, pressed, released)| DigitalSample {
            held,
            pressed,
            released,
        });
        let mut sampler = DigitalSampler::new(120, &bindings).unwrap();
        let mut all = events.as_slice();
        for want in expected {
            assert_eq!(sampler.sample(&mut all), Ok(want));
        }
        assert!(all.is_empty());
        let mut sampler = DigitalSampler::new(120, &bindings).unwrap();
        let mut unused = events.as_slice();
        // Only deliver events observed by each completed tick in this cadence.
        for (tick, want) in expected.into_iter().enumerate() {
            let n = unused
                .iter()
                .take_while(|e| tick_at(e.ns, 120) == tick as u64)
                .count();
            let (mut batch, pending) = unused.split_at(n);
            assert_eq!(sampler.sample(&mut batch), Ok(want));
            assert!(batch.is_empty());
            unused = pending;
        }
        let mut late = &events[..1];
        assert_eq!(sampler.sample(&mut late), Err(DigitalError::TimeOrder));
        assert_eq!(late.len(), 1);
        assert!(matches!(
            DigitalSampler::new(120, &[bindings[0]; 2]),
            Err(DigitalError::Bindings)
        ));
    }
}
