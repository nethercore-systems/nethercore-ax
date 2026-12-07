//! Host-side digital sampling. The rollback fixture's `Sample` is not a wire format.

/// Use one monotonic session origin. At an exact boundary, an event belongs
/// to the new tick. Multiplication before division avoids a drifting period.
fn tick_at(ns: u64, hz: u16) -> u64 {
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
pub struct Binding {
    pub button: Button,
    pub action: u8,
}

#[derive(Clone, Copy, Debug)]
pub enum DigitalEvent {
    Button(Button, bool),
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickSample {
    pub buttons: DigitalSample,
    pub pad: PadAxes,
    pub motion: [i16; 2],
    pub wheel: [i16; 2],
}

impl TickSample {
    /// Development replay encoding, not a frozen cartridge or network ABI.
    /// Held/pressed/released masks, both X/Y sticks, LT/RT, mouse X/Y, then
    /// horizontal/vertical wheel. All fields are little endian, without padding.
    pub fn to_le_bytes(self) -> [u8; 44] {
        let mut out = [0; 44];
        let masks = [
            self.buttons.held,
            self.buttons.pressed,
            self.buttons.released,
        ];
        for (dest, mask) in out[..24].chunks_exact_mut(8).zip(masks) {
            dest.copy_from_slice(&mask.to_le_bytes());
        }
        let axes = self
            .pad
            .sticks
            .into_iter()
            .flatten()
            .map(i16::to_le_bytes)
            .chain(self.pad.triggers.map(u16::to_le_bytes))
            .chain(self.motion.map(i16::to_le_bytes))
            .chain(self.wheel.map(i16::to_le_bytes));
        for (dest, axis) in out[24..].chunks_exact_mut(2).zip(axes) {
            dest.copy_from_slice(&axis);
        }
        out
    }

    /// Read one complete development replay sample. The caller binds its action schema.
    pub fn from_le_bytes(bytes: [u8; 44]) -> Self {
        let mask = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        let pair = |i| [bytes[i], bytes[i + 1]];
        let axis = |i| i16::from_le_bytes(pair(i));
        Self {
            buttons: DigitalSample {
                held: mask(0),
                pressed: mask(8),
                released: mask(16),
            },
            pad: PadAxes {
                sticks: [[axis(24), axis(26)], [axis(28), axis(30)]],
                triggers: [u16::from_le_bytes(pair(32)), u16::from_le_bytes(pair(34))],
            },
            motion: [axis(36), axis(38)],
            wheel: [axis(40), axis(42)],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimedDigitalEvent {
    pub ns: u64,
    pub event: DigitalEvent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

/// One seat. The host routes device events and sends neutral reports on
/// reacquisition. Bindings and device identities remain local to the host.
pub struct DigitalSampler {
    bindings: Vec<Binding>,
    held: u64,
    wait_neutral: u64,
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
}

/// A cart's named button action with defaults resolved to this seat's sources.
#[derive(Clone, Copy, Debug)]
pub struct ButtonAction<'a> {
    pub name: &'a str,
    pub defaults: &'a [Button],
}

impl DigitalSampler {
    /// Declaration order determines the bit index, even for unbound actions.
    /// Development limits: 64 actions, 64 total defaults, and distinct,
    /// nonblank names of at most 64 UTF-8 bytes, matched exactly.
    pub fn from_button_actions(
        hz: u16,
        actions: &[ButtonAction<'_>],
    ) -> Result<Self, DigitalError> {
        if actions.len() > 64 {
            return Err(DigitalError::Bindings);
        }
        let mut bindings = Vec::new();
        for (index, action) in actions.iter().enumerate() {
            if action.name.len() > 64
                || action.name.trim().is_empty()
                || actions[..index]
                    .iter()
                    .any(|other| other.name == action.name)
                || action.defaults.len() > 64 - bindings.len()
            {
                return Err(DigitalError::Bindings);
            }
            for &button in action.defaults {
                bindings.push(Binding {
                    button,
                    action: index as u8,
                });
            }
        }
        Self::new(hz, &bindings)
    }

    /// Development bound: at most 64 bindings and 64 named-action
    /// indices per seat. A source may feed several actions, but not the same
    /// action twice. These limits are local to this sampler, not a ROM ABI.
    pub fn new(hz: u16, bindings: &[Binding]) -> Result<Self, DigitalError> {
        if hz == 0 {
            return Err(DigitalError::TickRate);
        }
        if bindings.len() > 64 || bindings.iter().any(|b| b.action >= 64) {
            return Err(DigitalError::Bindings);
        }
        let mut bindings = bindings.to_vec();
        bindings.sort_unstable_by_key(|b| (b.button, b.action));
        if bindings
            .windows(2)
            .any(|w| (w[0].button, w[0].action) == (w[1].button, w[1].action))
        {
            return Err(DigitalError::Bindings);
        }
        Ok(Self {
            bindings,
            held: 0,
            wait_neutral: 0,
            focused: true,
            tick: 0,
            hz,
            pad: None,
        })
    }

    /// Attach one explicitly assigned pad for this seat's analog reports.
    /// Each stick and trigger first needs a neutral report, including after
    /// focus loss and disconnect. Other devices cannot claim the assignment.
    pub fn with_pad(mut self, device: u16) -> Self {
        self.pad = Some(SeatPad {
            device,
            axes: PadAxes::default(),
            stick_ready: [false; 2],
            trigger_ready: [false; 2],
        });
        self
    }

    /// Consume the next tick from a complete, timestamp-ordered event prefix.
    /// Equal timestamps keep source order. Supply the complete prefix before
    /// sealing a tick, regardless of render cadence. Reject late input here;
    /// rollback consumes the samples, not these live device events.
    pub fn sample(
        &mut self,
        events: &mut &[TimedDigitalEvent],
    ) -> Result<DigitalSample, DigitalError> {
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
            ..DigitalSample::default()
        };
        for event in prefix {
            if let Some(pad) = &mut self.pad {
                if matches!(event.event, DigitalEvent::FocusLost)
                    || matches!(event.event, DigitalEvent::DeviceLost(id) if id == pad.device)
                {
                    pad.axes = PadAxes::default();
                    pad.stick_ready = [false; 2];
                    pad.trigger_ready = [false; 2];
                } else if let DigitalEvent::Pad(id, axes) = event.event
                    && id == pad.device
                    && self.focused
                {
                    for (i, stick) in axes.sticks.into_iter().enumerate() {
                        let trigger = axes.triggers[i];
                        pad.stick_ready[i] |= stick == [0; 2];
                        pad.trigger_ready[i] |= trigger == 0;
                        if pad.stick_ready[i] {
                            pad.axes.sticks[i] = stick;
                        }
                        if pad.trigger_ready[i] {
                            pad.axes.triggers[i] = trigger;
                        }
                    }
                }
            }
            match event.event {
                DigitalEvent::FocusLost => {
                    self.focused = false;
                    // A button that looked idle can be pressed while we are unfocused.
                    self.wait_neutral = u64::MAX;
                    self.held = 0;
                }
                DigitalEvent::FocusGained => self.focused = true,
                _ => {}
            }
            // ponytail: scan at most 64 bindings; index by device only if this shows up in profiles.
            for (i, binding) in self.bindings.iter().enumerate() {
                let bit = 1 << i;
                let trigger = self
                    .pad
                    .as_ref()
                    .filter(|pad| pad.device == binding.button.device)
                    .and_then(|pad| match binding.button.control {
                        Button::PAD_LT => Some(pad.axes.triggers[0]),
                        Button::PAD_RT => Some(pad.axes.triggers[1]),
                        _ => None,
                    });
                match (self.focused, event.event) {
                    (true, DigitalEvent::Pad(device, _)) if device == binding.button.device => {
                        match trigger {
                            Some(value) if value <= 24_575 => self.held &= !bit,
                            Some(value) if value >= 32_768 => self.held |= bit,
                            _ => {}
                        }
                    }
                    (true, DigitalEvent::Button(button, down))
                        if button == binding.button && trigger.is_none() =>
                    {
                        if !down {
                            self.held &= !bit;
                            self.wait_neutral &= !bit;
                        } else if self.wait_neutral & bit == 0 {
                            self.held |= bit;
                        }
                    }
                    (_, DigitalEvent::DeviceLost(device)) if device == binding.button.device => {
                        self.wait_neutral |= bit;
                        self.held &= !bit;
                    }
                    _ => {}
                }
            }

            let next = self.actions();
            sample.pressed |= next & !sample.held;
            sample.released |= sample.held & !next;
            sample.held = next;
        }
        self.tick += 1;
        *events = rest;
        Ok(sample)
    }

    /// Consume the same tick as `sample`, including relative motion and wheel.
    /// Sum integer deltas before clamping each axis to i16; nothing carries
    /// into the next tick. The host routes only events from assigned devices.
    pub fn sample_tick(
        &mut self,
        events: &mut &[TimedDigitalEvent],
    ) -> Result<TickSample, DigitalError> {
        let batch = *events;
        let mut focused = self.focused;
        let buttons = self.sample(events)?;
        let mut by_device = std::collections::BTreeMap::<u16, [i128; 4]>::new();
        for e in &batch[..batch.len() - events.len()] {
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
        let [x, y, horizontal, vertical] = std::array::from_fn(|i| {
            let n: i128 = by_device.values().map(|axes| axes[i]).sum();
            n.clamp(i128::from(i16::MIN), i128::from(i16::MAX)) as i16
        });
        Ok(TickSample {
            buttons,
            pad: self.pad.as_ref().map_or_else(PadAxes::default, |p| p.axes),
            motion: [x, y],
            wheel: [horizontal, vertical],
        })
    }

    fn actions(&self) -> u64 {
        self.bindings.iter().enumerate().fold(0, |out, (i, b)| {
            if self.held & (1 << i) != 0 {
                out | (1 << b.action)
            } else {
                out
            }
        })
    }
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
    fn mixed_device_replay_matches_golden_bytes_at_both_cadences() {
        use DigitalEvent::{FocusLost, Pad, Relative};
        let key = Button {
            device: 1,
            control: 0,
        };
        let binding = Binding {
            button: key,
            action: 9,
        };
        let motion = Relative {
            device: 1,
            motion: [-256, 256],
            wheel: [1, -1],
        };
        let pad = PadAxes {
            sticks: [[0x1234, -2], [3, -4]],
            triggers: [0x2345, 0xabcd],
        };
        let events = [
            (0, Pad(2, PadAxes::default())),
            (0, Pad(2, pad)),
            (0, DigitalEvent::Button(key, true)),
            (0, DigitalEvent::Button(key, false)),
            (0, motion),
            (10_000_000, DigitalEvent::DeviceLost(2)),
            (10_000_000, Pad(2, pad)), // reconnect before either trigger returns to neutral
            (20_000_000, FocusLost),
        ]
        .map(|(ns, event)| TimedDigitalEvent { ns, event });
        let sampler = || DigitalSampler::new(100, &[binding]).unwrap().with_pad(2);
        let mut eager = sampler();
        let mut incremental = sampler();
        let mut all = events.as_slice();
        let (mut first, mut second) = events.split_at(5);
        let sample = eager.sample_tick(&mut all).unwrap();
        let tick = sample.to_le_bytes();
        assert_eq!(TickSample::from_le_bytes(tick), sample);
        assert_eq!(
            incremental.sample_tick(&mut first).unwrap().to_le_bytes(),
            tick,
        );
        assert_eq!(&tick[..8], &[0; 8]);
        assert_eq!(&tick[8..16], &[0, 2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&tick[16..24], &[0, 2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&tick[24..32], &[0x34, 0x12, 0xfe, 0xff, 3, 0, 0xfc, 0xff]);
        assert_eq!(&tick[32..36], &[0x45, 0x23, 0xcd, 0xab]);
        assert_eq!(&tick[36..], &[0, 0xff, 0, 1, 1, 0, 0xff, 0xff]);
        for _ in 0..2 {
            assert_eq!(eager.sample_tick(&mut all).unwrap().to_le_bytes(), [0; 44]);
            assert_eq!(
                incremental.sample_tick(&mut second).unwrap().to_le_bytes(),
                [0; 44],
            );
        }
        assert!(all.is_empty() && first.is_empty() && second.is_empty());
    }

    #[test]
    fn trigger_bindings_have_independent_hysteresis() {
        let bindings = [Button::PAD_LT, Button::PAD_RT].map(|control| Binding {
            button: Button { device: 7, control },
            action: u8::from(control == Button::PAD_RT),
        });
        let mut sampler = DigitalSampler::new(100, &bindings).unwrap().with_pad(7);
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
            let sample = sampler.sample_tick(&mut report.as_slice()).unwrap();
            assert_eq!(sample.pad.triggers, triggers);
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
        let mut full = DigitalSampler::new(100, &[]).unwrap();
        let mut batched = DigitalSampler::new(100, &[]).unwrap();
        let mut all = events.as_slice();
        let mut remaining = all;
        for (tick, (motion, wheel)) in expected.into_iter().enumerate() {
            let n = remaining.partition_point(|e| e.ns < (tick as u64 + 1) * 10_000_000);
            let (mut batch, rest) = remaining.split_at(n);
            remaining = rest;
            let want = TickSample {
                motion,
                wheel,
                ..TickSample::default()
            };
            assert_eq!(full.sample_tick(&mut all), Ok(want));
            assert_eq!(batched.sample_tick(&mut batch), Ok(want));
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
        let mut sampler = DigitalSampler::new(100, &[]).unwrap().with_pad(7);
        let mut pending = events.as_slice();
        let expected = [
            zero, active, active, zero, zero, zero, rt_blocked, zero, zero, active,
        ];
        for (tick, pad) in expected.into_iter().enumerate() {
            let motion = if tick == 1 { [8, -9] } else { [0; 2] };
            assert_eq!(
                sampler.sample_tick(&mut pending),
                Ok(TickSample {
                    pad,
                    motion,
                    ..TickSample::default()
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
    fn named_button_defaults_preserve_slots_and_reject_invalid_schema() {
        let defaults = [1, 2].map(|device| Button { device, control: 0 });
        let fire = ButtonAction {
            name: "fire",
            defaults: &defaults,
        };
        let actions = [
            ButtonAction {
                name: "jump",
                defaults: &[],
            },
            fire,
        ];
        for button in defaults {
            let mut sampler = DigitalSampler::from_button_actions(120, &actions).unwrap();
            let event = [TimedDigitalEvent {
                ns: 0,
                event: DigitalEvent::Button(button, true),
            }];
            assert_eq!(sampler.sample(&mut event.as_slice()).unwrap().pressed, 2);
        }
        for bad in [
            ButtonAction { name: " ", ..fire },
            ButtonAction {
                defaults: &[defaults[0]; 2],
                ..fire
            },
            ButtonAction {
                defaults: &[defaults[0]; 65],
                ..fire
            },
        ] {
            assert!(matches!(
                DigitalSampler::from_button_actions(120, &[bad]),
                Err(DigitalError::Bindings)
            ));
        }
        assert!(matches!(
            DigitalSampler::from_button_actions(120, &[fire, fire]),
            Err(DigitalError::Bindings)
        ));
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
        let expected = [(1, 1, 1), (0, 0, 1), (0, 0, 0), (1, 1, 0), (1, 0, 0)].map(
            |(held, pressed, released)| DigitalSample {
                held,
                pressed,
                released,
            },
        );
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
