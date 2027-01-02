//! Authored input events shared by DevKit scenarios and Console replacements.
use ax_core::{
    Sample,
    input::{ActionKind, ActionSchema, MAX_SLOTS},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
#[serde(
    untagged,
    expecting = "a scalar (0 to 65535) or an [x,y] pair (-32768 to 32767)"
)]
pub enum ValueAtTick {
    Scalar(u16),
    Pair([i16; 2]),
}

/// One authored timeline. DevKit supplies every seat from tick zero. A Console
/// replacement supplies one row for the chosen seat from its fork tick.
pub struct Authored<'a> {
    pub ticks: u16,
    pub start: u16,
    pub slots: usize,
    pub initial_held: &'a [u64],
    /// Held masks on the tick before `start`. Empty means neutral.
    pub previous_held: &'a [u64],
    pub changes: &'a [(u16, Vec<u64>)],
    pub axes: &'a [(u16, u8, String, ValueAtTick)],
    pub action_source: &'a str,
}

pub fn validate_changes(
    start: u16,
    ticks: u16,
    slots: usize,
    changes: &[(u16, Vec<u64>)],
) -> Result<(), String> {
    if changes.windows(2).any(|w| w[0].0 >= w[1].0)
        || changes
            .iter()
            .any(|(t, row)| *t <= start || *t >= ticks || row.len() != slots)
    {
        return Err(format!(
            "changes need increasing ticks after {start} and before the end, with one mask per slot"
        ));
    }
    Ok(())
}

/// Expand authored events without storing held spans. Every emitted row is
/// the complete sample row for that tick range, including button edges and
/// held axes. Deltas apply only to their own tick.
pub fn expand(
    request: &Authored<'_>,
    schema: &ActionSchema,
    mut emit: impl FnMut(std::ops::Range<u16>, &[Sample]),
) -> Result<(), String> {
    let ticks = request.ticks;
    let start = request.start;
    let slots = request.slots;
    if !(1..=MAX_SLOTS).contains(&slots)
        || request.initial_held.len() != slots
        || !request.previous_held.is_empty() && request.previous_held.len() != slots
    {
        return Err("authored input needs one mask per slot".into());
    }
    validate_changes(start, ticks, slots, request.changes)?;
    let mut rows = vec![Sample::default(); slots];
    for (i, sample) in rows.iter_mut().enumerate() {
        sample.buttons.held = request.previous_held.get(i).copied().unwrap_or(0);
    }
    let mut held = request.initial_held;
    let mut changes = request.changes.iter().peekable();
    let mut axes = request.axes.iter().peekable();
    let mut assigned = BTreeSet::new();
    let mut tick = start;
    while tick < ticks {
        if let Some((_, row)) = changes.next_if(|(at, _)| *at == tick) {
            held = row;
        }
        assigned.clear();
        while let Some((_, slot, name, value)) = axes.next_if(|(at, ..)| *at == tick) {
            let Some(sample) = slot
                .checked_sub(1)
                .and_then(|i| rows.get_mut(usize::from(i)))
            else {
                return Err(format!("axes tick {tick}: unknown slot {slot}"));
            };
            if !assigned.insert((slot, name)) {
                return Err(format!(
                    "axes tick {tick}: duplicate {name:?} for slot {slot}"
                ));
            }
            match (schema.lookup(name), value) {
                (Some((ActionKind::Scalar, i)), ValueAtTick::Scalar(v)) => {
                    sample.scalars[i] = *v;
                }
                (Some((ActionKind::Vector, i)), ValueAtTick::Pair(xy)) => {
                    sample.vectors[i] = *xy;
                    // Check the stick disk here for a source diagnostic. Console
                    // still admits each complete sample, including button masks.
                    schema
                        .bind(Sample {
                            vectors: sample.vectors,
                            ..Sample::default()
                        })
                        .map_err(|e| format!("axes tick {tick}: {name:?} slot {slot}: {e}"))?;
                }
                (Some((ActionKind::Delta, i)), ValueAtTick::Pair(xy)) => {
                    sample.deltas[i] = *xy;
                }
                (None, _) => {
                    return Err(format!(
                        "axes tick {tick}: unknown action {name:?} in {}",
                        request.action_source
                    ));
                }
                (Some((ActionKind::Button, _)), _) => {
                    return Err(format!(
                        "axes tick {tick}: set button {name:?} in held or changes"
                    ));
                }
                _ => {
                    return Err(format!(
                        "axes tick {tick}: {name:?} needs an unsigned scalar or [x,y] for vector or delta"
                    ));
                }
            }
        }
        for (&mask, sample) in held.iter().zip(&mut rows) {
            let previous = sample.buttons.held;
            sample.buttons.held = mask;
            sample.buttons.pressed = mask & !previous;
            sample.buttons.released = previous & !mask;
        }
        let next = changes
            .peek()
            .map_or(ticks, |c| c.0)
            .min(axes.peek().map_or(ticks, |a| a.0));
        if next <= tick || next > ticks {
            return Err(format!(
                "axes tick {next}: use chronological ticks from {start} to {}",
                ticks - 1
            ));
        }
        emit(tick..tick + 1, &rows);
        // Button edges and displacement expire after one tick. Stick and
        // trigger positions persist until the next authored change.
        for sample in &mut rows {
            sample.buttons.pressed = 0;
            sample.buttons.released = 0;
            sample.deltas = Default::default();
        }
        if next > tick + 1 {
            emit(tick + 1..next, &rows);
        }
        tick = next;
    }
    if let Some((tick, ..)) = axes.next() {
        return Err(format!(
            "axes tick {tick}: use chronological ticks from {start} to {}",
            ticks - 1
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ax_core::input::{Action, ActionKind, DigitalSample};

    fn schema() -> ActionSchema {
        ActionSchema::new(&[
            Action {
                name: "fire",
                kind: ActionKind::Button,
            },
            Action {
                name: "aim",
                kind: ActionKind::Vector,
            },
            Action {
                name: "strain",
                kind: ActionKind::Scalar,
            },
            Action {
                name: "wheel",
                kind: ActionKind::Delta,
            },
        ])
        .unwrap()
    }

    fn run_axes(ticks: u16, start: u16, axes: &[(u16, u8, String, ValueAtTick)]) -> String {
        let changes = Vec::new();
        expand(
            &Authored {
                ticks,
                start,
                slots: 2,
                initial_held: &[0, 0],
                previous_held: &[],
                changes: &changes,
                axes,
                action_source: "ax.toml",
            },
            &schema(),
            |_, _| {},
        )
        .unwrap_err()
    }

    #[test]
    fn preserves_suite_axis_error_diagnostics() {
        let pair = |x, y| ValueAtTick::Pair([x, y]);
        assert_eq!(
            run_axes(4, 0, &[(0, 0, "aim".into(), pair(1, 0))]),
            "axes tick 0: unknown slot 0"
        );
        assert_eq!(
            run_axes(
                4,
                0,
                &[
                    (0, 1, "aim".into(), pair(1, 0)),
                    (0, 1, "aim".into(), pair(0, 1))
                ]
            ),
            "axes tick 0: duplicate \"aim\" for slot 1"
        );
        assert_eq!(
            run_axes(4, 0, &[(0, 1, "aim".into(), pair(32767, 32767))]),
            "axes tick 0: \"aim\" slot 1: input vector exceeds unit length"
        );
        assert_eq!(
            run_axes(4, 0, &[(0, 1, "jump".into(), ValueAtTick::Scalar(0))]),
            "axes tick 0: unknown action \"jump\" in ax.toml"
        );
        assert_eq!(
            run_axes(4, 0, &[(0, 1, "fire".into(), ValueAtTick::Scalar(0))]),
            "axes tick 0: set button \"fire\" in held or changes"
        );
        assert_eq!(
            run_axes(4, 0, &[(0, 1, "strain".into(), pair(1, 2))]),
            "axes tick 0: \"strain\" needs an unsigned scalar or [x,y] for vector or delta"
        );
        assert_eq!(
            run_axes(4, 0, &[(0, 1, "aim".into(), ValueAtTick::Scalar(1))]),
            "axes tick 0: \"aim\" needs an unsigned scalar or [x,y] for vector or delta"
        );
        assert_eq!(
            run_axes(
                4,
                0,
                &[
                    (2, 1, "aim".into(), pair(1, 0)),
                    (0, 1, "strain".into(), ValueAtTick::Scalar(1))
                ]
            ),
            "axes tick 0: use chronological ticks from 0 to 3"
        );
        assert_eq!(
            run_axes(
                4,
                1,
                &[
                    (2, 1, "aim".into(), pair(1, 0)),
                    (0, 1, "strain".into(), ValueAtTick::Scalar(1))
                ]
            ),
            "axes tick 0: use chronological ticks from 1 to 3"
        );
        assert_eq!(
            run_axes(4, 0, &[(4, 1, "aim".into(), pair(1, 0))]),
            "axes tick 4: use chronological ticks from 0 to 3"
        );
    }

    #[test]
    fn rejects_bad_change_spans_with_the_existing_rule() {
        let message =
            "changes need increasing ticks after 0 and before the end, with one mask per slot";
        for changes in [
            vec![(1, vec![0, 0]), (1, vec![0, 0])],
            vec![(0, vec![0, 0])],
            vec![(4, vec![0, 0])],
            vec![(2, vec![0])],
            vec![(3, vec![0, 0]), (2, vec![0, 0])],
        ] {
            assert_eq!(validate_changes(0, 4, 2, &changes).unwrap_err(), message);
        }
        assert!(validate_changes(0, 4, 2, &[(1, vec![0, 0]), (3, vec![1, 1])]).is_ok());
        assert_eq!(
            validate_changes(2, 4, 1, &[(2, vec![0])]).unwrap_err(),
            "changes need increasing ticks after 2 and before the end, with one mask per slot"
        );
    }

    #[test]
    fn held_spans_edges_and_deltas_follow_the_authored_ticks() {
        let axes = [
            (1, 1, "strain".into(), ValueAtTick::Scalar(65535)),
            (1, 1, "wheel".into(), ValueAtTick::Pair([5, -6])),
            (2, 1, "aim".into(), ValueAtTick::Pair([100, 200])),
        ];
        let changes = [(2, vec![0]), (3, vec![1])];
        let mut rows = Vec::new();
        expand(
            &Authored {
                ticks: 4,
                start: 1,
                slots: 1,
                initial_held: &[1],
                previous_held: &[1],
                changes: &changes,
                axes: &axes,
                action_source: "ax.toml",
            },
            &schema(),
            |span, row| rows.push((span.collect::<Vec<_>>(), row.to_vec())),
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].0, vec![1]);
        assert_eq!(
            rows[0].1[0],
            Sample {
                buttons: DigitalSample {
                    held: 1,
                    ..Default::default()
                },
                scalars: [65535, 0],
                deltas: [[5, -6], [0, 0]],
                ..Default::default()
            }
        );
        assert_eq!(rows[1].0, vec![2]);
        assert_eq!(
            rows[1].1[0],
            Sample {
                buttons: DigitalSample {
                    released: 1,
                    ..Default::default()
                },
                vectors: [[100, 200], [0, 0]],
                scalars: [65535, 0],
                ..Default::default()
            }
        );
        assert_eq!(rows[2].0, vec![3]);
        assert_eq!(
            rows[2].1[0],
            Sample {
                buttons: DigitalSample {
                    held: 1,
                    pressed: 1,
                    ..Default::default()
                },
                vectors: [[100, 200], [0, 0]],
                scalars: [65535, 0],
                ..Default::default()
            }
        );
    }
}
