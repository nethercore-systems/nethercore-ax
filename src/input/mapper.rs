use super::{
    ActionKind, ActionSample, ActionSchema, Binding, Button, DIRECTION_ONLY, DigitalError,
    DigitalSampler, PadAxes, TimedDigitalEvent,
    actions::{DELTAS, SCALARS, UNIT, VECTORS, magnitude_squared},
    relative_deltas, saturate_delta,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Button(Button),
    Trigger(u8),
    Stick(u8),
    /// Digital directions in left, right, down, up order.
    Directions([Button; 4]),
    Motion(u16),
    Wheel(u16),
}

/// One explicitly routed seat; device identity is never recorded.
pub struct ActionSampler {
    schema: ActionSchema,
    digital: DigitalSampler,
    scalars: [Vec<AxisBinding>; SCALARS],
    vectors: [Vec<AxisBinding>; VECTORS],
    deltas: [Vec<Source>; DELTAS],
}

struct AxisBinding {
    source: Source,
    ready: bool,
}

fn direction_action(vector: usize, direction: usize) -> u8 {
    DIRECTION_ONLY + (4 * vector + direction) as u8
}

impl ActionSampler {
    pub fn new(
        hz: u16,
        schema: ActionSchema,
        pad: Option<u16>,
        bindings: &[(&str, Source)],
    ) -> Result<Self, DigitalError> {
        let mut digital = Vec::new();
        let mut scalars: [Vec<_>; SCALARS] = Default::default();
        let mut vectors: [Vec<_>; VECTORS] = Default::default();
        let mut deltas: [Vec<_>; DELTAS] = Default::default();
        for (i, &(name, source)) in bindings.iter().enumerate() {
            if bindings[..i].contains(&(name, source)) {
                return Err(DigitalError::Bindings);
            }
            let kind = match source {
                Source::Button(b) => {
                    if matches!(b.control, Button::PAD_LT | Button::PAD_RT) && Some(b.device) != pad
                    {
                        return Err(DigitalError::Bindings);
                    }
                    ActionKind::Button
                }
                Source::Trigger(0..=1) if pad.is_some() => ActionKind::Scalar,
                Source::Stick(0..=1) if pad.is_some() => ActionKind::Vector,
                Source::Directions(_) => ActionKind::Vector,
                Source::Motion(_) | Source::Wheel(_) => ActionKind::Delta,
                _ => return Err(DigitalError::Bindings),
            };
            let Some((_, index)) = schema.lookup(name).filter(|&(k, _)| k == kind) else {
                return Err(DigitalError::Bindings);
            };
            let axis = AxisBinding {
                source,
                ready: true,
            };
            match source {
                Source::Button(button) => digital.push(Binding {
                    button,
                    action: index as u8,
                }),
                Source::Trigger(_) => scalars[index].push(axis),
                Source::Stick(_) => vectors[index].push(axis),
                Source::Directions(buttons) => {
                    for (direction, button) in buttons.into_iter().enumerate() {
                        let action = direction_action(index, direction);
                        if matches!(button.control, Button::PAD_LT | Button::PAD_RT)
                            && Some(button.device) != pad
                        {
                            return Err(DigitalError::Bindings);
                        }
                        if !digital
                            .iter()
                            .any(|b| b.button == button && b.action == action)
                        {
                            digital.push(Binding { button, action });
                        }
                    }
                    vectors[index].push(axis);
                }
                Source::Motion(_) | Source::Wheel(_) => deltas[index].push(source),
            }
        }
        let mut digital = DigitalSampler::with_bindings(hz, &digital)?;
        if let Some(device) = pad {
            digital = digital.with_pad(device);
        }
        Ok(Self {
            schema,
            digital,
            scalars,
            vectors,
            deltas,
        })
    }

    /// Between ticks, replace routes without resetting time. Removed held
    /// actions release unless another source still holds them. New bindings
    /// need a neutral report; use ButtonState for a current physical snapshot.
    pub fn rebind(
        &mut self,
        pad: Option<u16>,
        bindings: &[(&str, Source)],
    ) -> Result<(), DigitalError> {
        let mut next = Self::new(self.digital.hz, self.schema.clone(), pad, bindings)?;
        if let Some(old) = &self.digital.pad
            && Some(old.device) == pad
        {
            for (before, after) in self
                .scalars
                .iter()
                .zip(&mut next.scalars)
                .chain(self.vectors.iter().zip(&mut next.vectors))
            {
                for binding in after {
                    binding.ready = before
                        .iter()
                        .find(|b| b.source == binding.source)
                        .map_or_else(
                            || match binding.source {
                                Source::Stick(i) => {
                                    old.stick_ready[usize::from(i)]
                                        && old.axes.sticks[usize::from(i)] == [0; 2]
                                }
                                Source::Trigger(i) => {
                                    old.trigger_ready[usize::from(i)]
                                        && old.axes.triggers[usize::from(i)] == 0
                                }
                                _ => true,
                            },
                            |b| b.ready,
                        );
                }
            }
        }
        self.digital.update_bindings(next.digital);
        self.scalars = next.scalars;
        self.vectors = next.vectors;
        self.deltas = next.deltas;
        Ok(())
    }

    pub fn sample(
        &mut self,
        events: &mut &[TimedDigitalEvent],
    ) -> Result<ActionSample, DigitalError> {
        let batch = *events;
        let focused = self.digital.focused;
        let buttons = self.digital.sample(events)?;
        let axes = self
            .digital
            .pad
            .as_ref()
            .map_or_else(PadAxes::default, |p| p.axes);
        let relative = if self.deltas.iter().all(Vec::is_empty) {
            Default::default()
        } else {
            relative_deltas(focused, &batch[..batch.len() - events.len()])
        };
        let scalars = self.scalars.each_mut().map(|sources| {
            sources
                .iter_mut()
                .map(|binding| {
                    let Source::Trigger(i) = binding.source else {
                        unreachable!()
                    };
                    let i = usize::from(i);
                    binding.ready |= self
                        .digital
                        .pad
                        .as_ref()
                        .is_some_and(|p| p.neutral_triggers[i]);
                    if binding.ready { axes.triggers[i] } else { 0 }
                })
                .max()
                .unwrap_or(0)
        });
        let vectors = std::array::from_fn(|index| {
            let mut best = [0; 2];
            for binding in &mut self.vectors[index] {
                let v = match binding.source {
                    Source::Stick(i) => {
                        let i = usize::from(i);
                        binding.ready |= self
                            .digital
                            .pad
                            .as_ref()
                            .is_some_and(|p| p.neutral_sticks[i]);
                        if binding.ready {
                            axes.sticks[i]
                        } else {
                            [0; 2]
                        }
                    }
                    Source::Directions(buttons) => {
                        let [left, right, down, up] = std::array::from_fn(|direction| {
                            i16::from(
                                self.digital
                                    .down(buttons[direction], direction_action(index, direction)),
                            )
                        });
                        [(right - left) * i16::MAX, (up - down) * i16::MAX]
                    }
                    _ => unreachable!(),
                };
                let v = clamp_vector(v);
                if magnitude_squared(v) > magnitude_squared(best) {
                    best = v;
                }
            }
            best
        });
        let deltas = self.deltas.each_ref().map(|sources| {
            let mut sum = [0i128; 2];
            for &source in sources {
                let (device, offset) = match source {
                    Source::Motion(device) => (device, 0),
                    Source::Wheel(device) => (device, 2),
                    _ => unreachable!(),
                };
                if let Some(v) = relative.get(&device) {
                    sum[0] += v[offset];
                    sum[1] += v[offset + 1];
                }
            }
            sum.map(saturate_delta)
        });
        Ok(ActionSample {
            buttons,
            scalars,
            vectors,
            deltas,
        })
    }
}

fn clamp_vector(v: [i16; 2]) -> [i16; 2] {
    let square = magnitude_squared(v);
    if square <= UNIT * UNIT {
        return v;
    }
    // Round the divisor up and each axis toward zero to stay inside the integer disk.
    let root = square.isqrt();
    let divisor = root + i64::from(root * root < square);
    v.map(|n| (i64::from(n) * UNIT / divisor) as i16)
}
