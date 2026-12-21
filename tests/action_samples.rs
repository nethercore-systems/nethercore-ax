use ax_core::{input::*, scheduler::FixedClock};
use std::time::Duration;

const ACTIONS: [Action<'static>; 6] = [
    Action {
        name: "fire",
        kind: ActionKind::Button,
    },
    Action {
        name: "move",
        kind: ActionKind::Vector,
    },
    Action {
        name: "brake",
        kind: ActionKind::Scalar,
    },
    Action {
        name: "accelerate",
        kind: ActionKind::Scalar,
    },
    Action {
        name: "look",
        kind: ActionKind::Delta,
    },
    Action {
        name: "wheel",
        kind: ActionKind::Delta,
    },
];

#[test]
fn full_two_seat_samples_match_one_golden_across_dispatch_cadences() {
    use DigitalEvent::{Button as Key, Pad, Relative};
    let schema = ActionSchema::new(&ACTIONS).unwrap();
    let pad = |x, y, lt, rt| PadAxes {
        sticks: [[x, y], [0; 2]],
        triggers: [lt, rt],
    };
    let key = |device, control| Button { device, control };
    let map = |device| {
        ActionSampler::new(
            120,
            schema.clone(),
            Some(device + 1),
            &[
                ("fire", Source::Button(key(device, 1))),
                ("fire", Source::Button(key(device, 2))),
                ("move", Source::Stick(0)),
                ("brake", Source::Trigger(0)),
                ("accelerate", Source::Trigger(1)),
                ("look", Source::Motion(device)),
                ("wheel", Source::Wheel(device)),
            ],
        )
        .unwrap()
    };
    let run = |schedule: &[u64], changed: bool| {
        let logs = [
            vec![
                (0, Pad(2, PadAxes::default())),
                (2, Key(key(1, 1), true)),
                (3, Key(key(1, 1), false)),
                (4, Pad(2, pad(0x1234, -2, 0x2345, 0xabcd))),
                (
                    5,
                    Relative {
                        device: 1,
                        motion: [-256, 256],
                        wheel: [1, -1],
                    },
                ),
                (
                    6,
                    Relative {
                        device: 1,
                        motion: [-1, 5],
                        wheel: [0; 2],
                    },
                ),
                (8_333_334, Key(key(1, 1), true)),
                (8_333_334, Key(key(1, 2), true)),
                (8_333_334, Key(key(1, 1), false)),
                (16_666_667, Key(key(1, 2), changed)),
            ],
            vec![
                (1, Pad(4, PadAxes::default())),
                (8_333_333, Pad(4, pad(-1, 0x0102, 0xfedc, 0x1234))),
                (
                    8_333_334,
                    Relative {
                        device: 3,
                        motion: [40_000, -40_000],
                        wheel: [2, 4],
                    },
                ),
                (25_000_000, DigitalEvent::DeviceLost(4)),
            ],
        ]
        .map(|events| {
            events
                .into_iter()
                .map(|(ns, event)| TimedDigitalEvent { ns, event })
                .collect::<Vec<_>>()
        });
        let mut samplers = [map(1), map(3)];
        let mut cursors = [0; 2];
        let mut clock = FixedClock::default();
        let mut out = Vec::new();
        for &elapsed in schedule {
            clock.run_due(Duration::from_nanos(elapsed), 4, |_| {
                out.push(std::array::from_fn::<_, 2, _>(|seat| {
                    let log = &logs[seat];
                    let end = log.partition_point(|event| event.ns <= elapsed);
                    let mut prefix = &log[cursors[seat]..end];
                    let sample = samplers[seat].sample(&mut prefix).unwrap();
                    cursors[seat] = end - prefix.len();
                    sample.to_le_bytes()
                }));
                true
            });
        }
        assert_eq!(cursors, logs.each_ref().map(Vec::len));
        out
    };

    // Each row is a full seat record: held / pressed / released, vectors, scalars, deltas.
    let expected = [
        ["0000000000000000 0100000000000000 0100000000000000 3412feff00000000 4523cdab fffe05010100ffff",
         "0000000000000000 0000000000000000 0000000000000000 ffff020100000000 dcfe3412 0000000000000000"],
        ["0100000000000000 0100000000000000 0000000000000000 3412feff00000000 4523cdab 0000000000000000",
         "0000000000000000 0000000000000000 0000000000000000 ffff020100000000 dcfe3412 ff7f008002000400"],
        ["0000000000000000 0000000000000000 0100000000000000 3412feff00000000 4523cdab 0000000000000000",
         "0000000000000000 0000000000000000 0000000000000000 ffff020100000000 dcfe3412 0000000000000000"],
        ["0000000000000000 0000000000000000 0000000000000000 3412feff00000000 4523cdab 0000000000000000",
         "0000000000000000 0000000000000000 0000000000000000 0000000000000000 00000000 0000000000000000"],
    ].map(|tick| tick.map(|hex| {
        let hex = hex.replace(' ', "");
        std::array::from_fn(|i| u8::from_str_radix(&hex[i*2..i*2+2],16).unwrap())
    }));
    let uncapped = (0..=34_000_000).step_by(500_000).collect::<Vec<_>>();
    for schedule in [
        &[34_000_000][..],
        &[9_000_000, 17_000_000, 25_000_000, 34_000_000],
        &uncapped,
    ] {
        assert_eq!(run(schedule, false), expected);
        let mut changed = expected;
        changed[2][0][0] = 1;
        changed[2][0][16] = 0;
        changed[3][0][0] = 1;
        assert_eq!(run(schedule, true), changed);
    }
}

#[test]
fn focus_snapshot_arms_an_up_key_but_not_a_held_key() {
    use DigitalEvent::{Button as Key, ButtonState, FocusGained, FocusLost};
    let fresh = Button {
        device: 1,
        control: 1,
    };
    let held = Button {
        device: 1,
        control: 2,
    };
    let schema = ActionSchema::new(&[
        Action {
            name: "jump",
            kind: ActionKind::Button,
        },
        Action {
            name: "fire",
            kind: ActionKind::Button,
        },
    ])
    .unwrap();
    let mut mapper = ActionSampler::new(
        100,
        schema,
        None,
        &[
            ("jump", Source::Button(fresh)),
            ("fire", Source::Button(held)),
        ],
    )
    .unwrap();
    let events = [
        (0, Key(fresh, true)),
        (1, Key(fresh, false)),
        (2, Key(held, true)),
        (10, FocusLost),
        (20, FocusGained),
        (20, ButtonState(fresh, false)),
        (20, ButtonState(held, true)),
        (21, Key(held, true)),
        (22, Key(fresh, true)),
        (30, Key(held, false)),
        (31, Key(held, true)),
    ]
    .map(|(ms, event)| TimedDigitalEvent {
        ns: ms * 1_000_000,
        event,
    });
    let mut pending = events.as_slice();
    for (held, pressed, released) in [(2, 3, 1), (0, 0, 2), (1, 1, 0), (3, 2, 0)] {
        assert_eq!(
            mapper.sample(&mut pending).unwrap().buttons,
            DigitalSample {
                held,
                pressed,
                released
            }
        );
    }
}

#[test]
fn pad_transfer_releases_old_slot_and_cannot_press_on_new_slot_before_neutral() {
    use DigitalEvent::{Button as Key, Pad};
    let schema = ActionSchema::new(&ACTIONS).unwrap();
    let button = |device| Button { device, control: 0 };
    let a = ("fire", Source::Button(button(1)));
    let b = ("fire", Source::Button(button(2)));
    let pad_button = ("fire", Source::Button(button(3)));
    let analog = ("brake", Source::Trigger(0));
    let mut a_seat =
        ActionSampler::new(100, schema.clone(), Some(3), &[a, pad_button, analog]).unwrap();
    let mut b_seat = ActionSampler::new(100, schema, None, &[b]).unwrap();
    let neutral = PadAxes::default();
    let active = PadAxes {
        triggers: [45000, 0],
        ..neutral
    };
    let sample = |mapper: &mut ActionSampler, ms: u64, events: &[DigitalEvent]| {
        let events = events
            .iter()
            .map(|&event| TimedDigitalEvent {
                ns: ms * 1_000_000,
                event,
            })
            .collect::<Vec<_>>();
        let mut pending = events.as_slice();
        let sample = mapper.sample(&mut pending).unwrap();
        assert!(pending.is_empty());
        sample
    };
    assert_eq!(
        sample(
            &mut a_seat,
            0,
            &[Pad(3, neutral), Pad(3, active), Key(button(3), true)]
        )
        .scalars,
        [45000, 0]
    );
    assert_eq!(
        sample(&mut b_seat, 0, &[Key(button(2), true)]).buttons.held,
        1
    );
    a_seat.rebind(None, &[a]).unwrap();
    b_seat.rebind(Some(3), &[b, pad_button, analog]).unwrap();
    let old = sample(&mut a_seat, 10, &[]);
    assert_eq!(
        old,
        ActionSample {
            buttons: DigitalSample {
                released: 1,
                ..Default::default()
            },
            ..Default::default()
        }
    );
    let new = sample(
        &mut b_seat,
        10,
        &[Pad(3, active), Key(button(3), true), Key(button(2), false)],
    );
    assert_eq!(new, old);
    let ready = sample(
        &mut b_seat,
        20,
        &[
            Pad(3, neutral),
            Key(button(3), false),
            Pad(3, active),
            Key(button(3), true),
        ],
    );
    assert_eq!(
        ready.buttons,
        DigitalSample {
            held: 1,
            pressed: 1,
            released: 0
        }
    );
    assert_eq!(ready.scalars, [45000, 0]);
}

#[test]
fn vector_bindings_cancel_opposites_and_break_unit_length_ties_in_declaration_order() {
    use DigitalEvent::{Button as Key, Pad};
    let keys = [0, 1, 2, 3].map(|control| Button { device: 1, control });
    let [left, right, _, up] = keys;
    let schema = ActionSchema::new(&ACTIONS).unwrap();
    let sources = [
        ("move", Source::Directions(keys)),
        ("move", Source::Stick(0)),
    ];
    let mut mapper = ActionSampler::new(100, schema.clone(), Some(2), &sources).unwrap();
    let pad = |xy| {
        Pad(
            2,
            PadAxes {
                sticks: [xy, [0; 2]],
                triggers: [0; 2],
            },
        )
    };
    let events = [
        (0, pad([0, 0])),
        (0, Key(right, true)),
        (1, Key(up, true)),
        (10, Key(left, true)),
        (10, pad([-32767, 0])),
        (20, Key(up, false)),
    ]
    .map(|(ms, event)| TimedDigitalEvent {
        ns: ms * 1_000_000,
        event,
    });
    let mut pending = events.as_slice();
    for expected in [[23169, 23169], [0, 32767], [-32767, 0]] {
        let sample = mapper.sample(&mut pending).unwrap();
        assert_eq!(sample.vectors[0], expected);
        assert_eq!(schema.bind(sample), Ok(sample));
    }
}

#[test]
fn schema_bounds_names_kinds_and_all_sample_fields() {
    use ActionKind::{Button as Digital, Delta, Scalar, Vector};
    let names = (0..65).map(|i| format!("button-{i}")).collect::<Vec<_>>();
    let buttons = names
        .iter()
        .map(|name| Action {
            name,
            kind: Digital,
        })
        .collect::<Vec<_>>();
    assert_eq!(ActionSchema::new(&buttons), Err(ActionError::Schema));
    let schema = ActionSchema::new(&buttons[..64]).unwrap();
    // A second physical control for the last button uses the same action bit.
    let mut routes: Vec<_> = (0..64)
        .map(|i| {
            (
                names[i].as_str(),
                Source::Button(Button {
                    device: 0,
                    control: i as u16,
                }),
            )
        })
        .collect();
    let alternate = Button {
        device: 1,
        control: 0,
    };
    routes.push((names[63].as_str(), Source::Button(alternate)));
    let mut mapper = ActionSampler::new(120, schema.clone(), None, &routes).unwrap();
    let press = [TimedDigitalEvent {
        ns: 0,
        event: DigitalEvent::Button(alternate, true),
    }];
    let row = mapper.sample(&mut &press[..]).unwrap();
    assert_eq!(row.buttons.pressed, 1 << 63);
    mapper.rebind(None, &routes).unwrap();
    assert_eq!(mapper.sample(&mut &[][..]).unwrap().buttons.held, 1 << 63);

    let mut sample = ActionSample::default();
    sample.buttons.held = 1 << 63;
    assert_eq!(schema.bind(sample), Ok(sample));
    assert_eq!(
        ActionSchema::new(&buttons[..63]).unwrap().bind(sample),
        Err(ActionError::Undeclared)
    );
    for kind in [Scalar, Vector, Delta] {
        let actions = ["a", "b", "c"].map(|name| Action { name, kind });
        assert_eq!(ActionSchema::new(&actions), Err(ActionError::Schema));
        assert!(ActionSchema::new(&actions[..2]).is_ok());
    }
    assert_eq!(
        ActionSchema::new(&[
            ACTIONS[0],
            Action {
                kind: Scalar,
                ..ACTIONS[0]
            }
        ]),
        Err(ActionError::Schema)
    );
    for name in ["  ", &"é".repeat(33)] {
        assert_eq!(
            ActionSchema::new(&[Action {
                name,
                kind: Digital
            }]),
            Err(ActionError::Schema)
        );
    }
    let neutral = ActionSample::default();
    let schema = ActionSchema::new(&ACTIONS).unwrap();
    let mut sample = neutral;
    sample.buttons.pressed = 1;
    assert_eq!(schema.bind(sample), Err(ActionError::ButtonEdges));
    sample.buttons.released = 1;
    sample.scalars = [u16::MAX, 0];
    sample.vectors[0] = [-32767, 0];
    sample.deltas[0] = [i16::MIN, i16::MAX];
    assert_eq!(
        schema.decode_tick(&schema, 1, &[sample.to_le_bytes()]),
        Ok(vec![sample])
    );
    assert_eq!(
        schema.decode_tick(&schema, 2, &[sample.to_le_bytes()]),
        Err(ActionError::Slots)
    );
    assert_eq!(
        schema.decode_tick(&schema, 17, &[sample.to_le_bytes(); 17]),
        Err(ActionError::Slots)
    );
    sample.vectors[0] = [i16::MIN, 0];
    assert_eq!(schema.bind(sample), Err(ActionError::VectorRange));
    for sample in [
        ActionSample {
            scalars: [0, 1],
            ..neutral
        },
        ActionSample {
            vectors: [[0; 2], [1, 0]],
            ..neutral
        },
        ActionSample {
            deltas: [[0; 2], [0, 1]],
            ..neutral
        },
    ] {
        assert_eq!(
            ActionSchema::new(&ACTIONS[..3]).unwrap().bind(sample),
            Err(ActionError::Undeclared)
        );
    }
}

#[test]
fn rebinding_a_held_stick_on_the_same_pad_requires_neutral_for_the_new_action() {
    let schema = ActionSchema::new(&[
        Action {
            name: "move",
            kind: ActionKind::Vector,
        },
        Action {
            name: "look",
            kind: ActionKind::Vector,
        },
    ])
    .unwrap();
    let mut mapper =
        ActionSampler::new(100, schema, Some(1), &[("move", Source::Stick(0))]).unwrap();
    let report = |ns, x| TimedDigitalEvent {
        ns,
        event: DigitalEvent::Pad(
            1,
            PadAxes {
                sticks: [[x, 0], [0; 2]],
                triggers: [0; 2],
            },
        ),
    };
    let first = [report(0, 0), report(1, 20_000)];
    assert_eq!(
        mapper.sample(&mut first.as_slice()).unwrap().vectors,
        [[20_000, 0], [0; 2]]
    );
    mapper
        .rebind(
            Some(1),
            &[("move", Source::Stick(0)), ("look", Source::Stick(0))],
        )
        .unwrap();
    let held = [report(10_000_000, 20_000)];
    assert_eq!(
        mapper.sample(&mut held.as_slice()).unwrap().vectors,
        [[20_000, 0], [0; 2]]
    );
    let fresh = [report(20_000_000, 0), report(20_000_001, 15_000)];
    assert_eq!(
        mapper.sample(&mut fresh.as_slice()).unwrap().vectors,
        [[15_000, 0]; 2]
    );
}

#[test]
fn newly_bound_digital_trigger_cannot_fire_while_already_squeezed() {
    let schema = ActionSchema::new(&ACTIONS).unwrap();
    let mut mapper =
        ActionSampler::new(100, schema, Some(1), &[("brake", Source::Trigger(0))]).unwrap();
    let report = |ns, value| TimedDigitalEvent {
        ns,
        event: DigitalEvent::Pad(
            1,
            PadAxes {
                triggers: [value, 0],
                ..Default::default()
            },
        ),
    };
    let start = [report(0, 0), report(1, 40_000)];
    assert_eq!(
        mapper.sample(&mut start.as_slice()).unwrap().scalars[0],
        40_000
    );
    mapper
        .rebind(
            Some(1),
            &[
                ("brake", Source::Trigger(0)),
                (
                    "fire",
                    Source::Button(Button {
                        device: 1,
                        control: Button::PAD_LT,
                    }),
                ),
            ],
        )
        .unwrap();
    let no_new_press = [report(10_000_000, 20_000), report(10_000_001, 41_000)];
    assert_eq!(
        mapper.sample(&mut no_new_press.as_slice()).unwrap().buttons,
        DigitalSample::default()
    );
    let press_after_neutral = [report(20_000_000, 0), report(20_000_001, 41_000)];
    assert_eq!(
        mapper
            .sample(&mut press_after_neutral.as_slice())
            .unwrap()
            .buttons
            .pressed,
        1
    );
}
