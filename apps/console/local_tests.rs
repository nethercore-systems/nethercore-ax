//! Generated winit events only. No OS input, focus changes or device manipulation.
use super::*;
use crate::{Budgets, CartridgeSlot, WINDOW, local_history, pickup};
use std::time::Duration;
use winit::event::ElementState::{Pressed, Released};

fn key(state: winit::event::ElementState) -> DeviceEvent {
    physical(KeyCode::Space, state)
}
fn physical(code: KeyCode, state: winit::event::ElementState) -> DeviceEvent {
    DeviceEvent::Key(RawKeyEvent {
        physical_key: code.into(),
        state,
    })
}
fn mouse(state: winit::event::ElementState) -> DeviceEvent {
    DeviceEvent::Button { button: 1, state }
}

fn focused() -> Seats<u8> {
    let schema = ActionSchema::new(&[ax_core::input::Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap();
    let mut s = Seats::new(&schema, 2, 8).unwrap();
    s.focus(0, true, || unreachable!()).unwrap();
    s.inside = true;
    s
}

#[test]
fn one_local_seat_owns_only_space() {
    let schema = ActionSchema::new(&[ax_core::input::Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap();
    assert!(Seats::<u8>::new(&schema, 3, 0).is_err());
    let mut s = Seats::<u8>::new(&schema, 1, 0).unwrap();
    s.focus(0, true, || unreachable!()).unwrap();
    s.inside = true;
    assert!(s.title().contains("F8") && !s.title().contains("mouse"));
    s.command(0, KeyCode::F8, || [false; 2]).unwrap();
    assert!(!s.title().contains("F8"));
    s.command(0, KeyCode::F2, || unreachable!()).unwrap();
    s.device(0, 1, mouse(Pressed)).unwrap();
    s.device(0, 2, key(Pressed)).unwrap();
    let first = s.row(0).unwrap().to_vec();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].buttons.pressed, 1);
    assert_eq!(s.row(0).unwrap(), first);
    s.focus(at(1), false, || unreachable!()).unwrap();
    assert_eq!(s.row(1).unwrap()[0].buttons.released, 1);
    s.focus(at(2), true, || [true, false]).unwrap();
    s.device(at(2), 2, key(Pressed)).unwrap();
    assert_eq!(s.row(2).unwrap(), &[Sample::default()]);
    s.device(at(3), 2, key(Released)).unwrap();
    s.device(at(3), 2, key(Pressed)).unwrap();
    assert_eq!(s.row(3).unwrap(), first);
    assert_eq!(s.presses, [2, 0]);
    assert!(s.transfers.is_empty() && !s.shared);
}

fn armed(right: bool) -> Seats<u8> {
    let mut s = focused();
    s.command(0, KeyCode::F8, || [false, right]).unwrap();
    s
}

fn at(tick: u64) -> u64 {
    (tick * 1_000_000_000).div_ceil(120)
}

impl Seats<u8> {
    pub(crate) fn queue_sprint(&mut self) {
        assert!(self.pending.is_empty() && self.samples.is_empty());
        assert_eq!(self.enabled, [false; 2]);
        self.focus(0, true, || unreachable!()).unwrap();
        self.command(0, KeyCode::F8, || [true, false]).unwrap();
        // A held key on entry must be released before it can score.
        for (tick, state) in [
            Pressed, Released, Pressed, Released, Pressed, Released, Pressed,
        ]
        .into_iter()
        .enumerate()
        {
            self.device(at(tick as u64) + 1, 1, key(state)).unwrap();
        }
        self.command(at(250), KeyCode::F2, || unreachable!())
            .unwrap();
    }

    pub(crate) fn check_live(&self) {
        assert_eq!(self.samples.len(), self.samplers.len());
        assert_eq!(self.presses, [3, 0]);
        assert_eq!(self.transfers.len(), usize::from(self.samplers.len() == 2));
    }
}

// Read both canonical records without using the mapper as the oracle.
fn pair(s: &mut Seats<u8>, tick: Frame) -> [char; 2] {
    let row = s.row(tick).unwrap();
    std::array::from_fn(|i| {
        let b = row[i].to_le_bytes();
        match (b[0], b[8], b[16]) {
            (0, 0, 0) => 'I',
            (1, 1, 0) => 'P',
            (1, 0, 0) => 'H',
            (0, 0, 1) => 'R',
            (0, 1, 1) => 'T',
            other => panic!("unexpected edges {other:?}"),
        }
    })
}

#[test]
fn local_edges_and_transfer_share_tick_boundaries() {
    let mut s = armed(false);
    s.device(8_333_333, 1, key(Pressed)).unwrap();
    s.device(8_333_334, 1, key(Released)).unwrap();
    s.command(24_999_999, KeyCode::F2, || unreachable!())
        .unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    assert_eq!(pair(&mut s, 1), ['R', 'I']);
    assert_eq!(pair(&mut s, 2), ['I', 'I']);
    assert_eq!(s.pending[0].ns, 25_000_000);
    s.device(25_000_000, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 3), ['P', 'I']);
}

#[test]
fn acquisition_uses_message_state_before_queued_transitions() {
    for (swapped, right, left) in [
        (false, VK_RBUTTON, VK_LBUTTON),
        (true, VK_LBUTTON, VK_RBUTTON),
    ] {
        let mut s = focused();
        // Only physical left was down at F8. Both makes follow it in the queue.
        s.command(0, KeyCode::F8, || button_state(swapped, |vk| vk == left))
            .unwrap();
        s.device(1, 1, key(Pressed)).unwrap();
        s.device(2, 2, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 0), ['P', 'P']);
        s.focus(at(1), false, || unreachable!()).unwrap();
        assert_eq!(pair(&mut s, 1), ['R', 'R']);

        // A held Space repeat and break are not a tap. Right is fresh.
        s.focus(at(2), true, || button_state(swapped, |vk| vk == VK_SPACE))
            .unwrap();
        s.device(at(2), 1, key(Pressed)).unwrap();
        s.device(at(2), 1, key(Released)).unwrap();
        s.device(at(2), 2, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 2), ['I', 'P']);
        s.device(at(3), 2, DeviceEvent::Removed).unwrap();
        s.device(at(3), 3, DeviceEvent::Added).unwrap();
        assert_eq!(pair(&mut s, 3), ['I', 'R']);
        s.command(at(4), KeyCode::F8, || {
            button_state(swapped, |vk| vk == right)
        })
        .unwrap();
        s.device(at(4), 1, key(Pressed)).unwrap();
        s.device(at(4), 3, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 4), ['P', 'I']);
        s.device(at(5), 3, mouse(Released)).unwrap();
        s.device(at(5), 3, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 5), ['H', 'P']);
    }
}

#[test]
fn join_before_arrival_cannot_authorize_a_held_replacement() {
    let mut s = armed(false);
    s.device(1, 1, key(Pressed)).unwrap();
    s.device(2, 2, mouse(Pressed)).unwrap();
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    s.command(at(2), KeyCode::F8, || [true, false]).unwrap();
    s.device(at(3), 3, DeviceEvent::Added).unwrap();
    s.device(at(3), 3, mouse(Pressed)).unwrap();
    s.command(at(4), KeyCode::F8, || [true, true]).unwrap();
    s.device(at(5), 3, mouse(Released)).unwrap();
    s.device(at(6), 3, mouse(Pressed)).unwrap();
    assert_eq!(
        (0..7).map(|i| pair(&mut s, i)).collect::<Vec<_>>(),
        [
            ['P', 'P'],
            ['H', 'R'],
            ['H', 'I'],
            ['H', 'I'],
            ['H', 'I'],
            ['H', 'I'],
            ['H', 'P']
        ]
    );
}

#[test]
fn removal_before_first_mouse_transition_rearms_on_neutral_join() {
    let mut s = armed(true);
    s.device(1, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 1), ['H', 'I']);
    s.device(at(2), 3, DeviceEvent::Added).unwrap();
    s.command(at(2), KeyCode::F8, || [true, false]).unwrap();
    s.device(at(2), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 2), ['H', 'P']);
}

#[test]
fn held_rejoin_removed_again_before_first_transition() {
    let mut s = armed(false);
    s.device(1, 1, key(Pressed)).unwrap();
    s.device(2, 2, mouse(Pressed)).unwrap();
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    s.device(at(2), 3, DeviceEvent::Added).unwrap();
    s.device(at(2), 3, mouse(Pressed)).unwrap();
    s.command(at(2), KeyCode::F8, || [true, true]).unwrap();
    s.device(at(3), 3, DeviceEvent::Removed).unwrap();
    s.device(at(3), 4, DeviceEvent::Added).unwrap();
    s.command(at(3), KeyCode::F8, || [true, false]).unwrap();
    s.device(at(3), 4, mouse(Pressed)).unwrap();
    assert_eq!(
        (0..4).map(|i| pair(&mut s, i)).collect::<Vec<_>>(),
        [['P', 'P'], ['H', 'R'], ['H', 'I'], ['H', 'P']]
    );
}

#[test]
fn unclaimed_replacement_needs_join_then_release() {
    let mut s = armed(false);
    s.device(1, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    s.device(at(1), 3, DeviceEvent::Added).unwrap();
    s.device(at(1), 3, mouse(Pressed)).unwrap();
    let before = pair(&mut s, 1);
    s.command(at(2), KeyCode::F8, || [true, true]).unwrap();
    s.device(at(2), 3, mouse(Pressed)).unwrap();
    assert_eq!([before, pair(&mut s, 2)], [['H', 'I']; 2]);
    s.device(at(3), 3, mouse(Released)).unwrap();
    s.device(at(3), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 3), ['H', 'P']);
}

#[test]
fn shortcut_space_never_becomes_a_press_on_repeat() {
    for code in [
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ] {
        let mut s = armed(false);
        s.device(1, 1, physical(code, Pressed)).unwrap();
        s.device(2, 1, key(Pressed)).unwrap();
        s.device(at(1), 1, key(Released)).unwrap();
        s.device(at(1), 1, physical(code, Released)).unwrap();
        s.device(at(2), 1, key(Pressed)).unwrap();
        assert_eq!(
            [pair(&mut s, 0), pair(&mut s, 1), pair(&mut s, 2)],
            [['I', 'I'], ['I', 'I'], ['P', 'I']]
        );
        // A modifier pressed after legitimate Space cannot cancel or strand it.
        s.device(at(3), 1, physical(code, Pressed)).unwrap();
        s.device(at(3), 1, key(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 3), ['H', 'I']);
        s.device(at(4), 1, key(Released)).unwrap();
        assert_eq!(pair(&mut s, 4), ['R', 'I']);
        s.device(at(5), 1, key(Pressed)).unwrap();
        s.device(at(5), 1, physical(code, Released)).unwrap();
        s.device(at(5), 1, key(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 5), ['I', 'I']);
        s.device(at(6), 1, key(Released)).unwrap();
        s.device(at(6), 1, key(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 6), ['P', 'I']);
    }
}

#[test]
fn shortcut_state_does_not_survive_focus_or_keyboard_loss() {
    let mut s = armed(false);
    s.device(1, 1, physical(KeyCode::AltLeft, Pressed)).unwrap();
    s.focus(2, false, || unreachable!()).unwrap();
    s.focus(3, true, || [false; 2]).unwrap();
    s.device(4, 1, key(Pressed)).unwrap();
    s.device(5, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'P']);
    s.device(at(1), 1, physical(KeyCode::AltLeft, Pressed))
        .unwrap();
    s.device(at(1), 1, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 1), ['R', 'H']);
    s.command(at(2), KeyCode::F8, || [false, true]).unwrap();
    s.device(at(2), 3, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 2), ['P', 'H']);
}

#[test]
fn generated_transitions_reach_game_and_replay_across_dispatches() {
    // One independent expectation for every byte. T = press and release inside one tick.
    let expected = b"PPRHTRPIHPRRPIHIHPRRIPTHPH"
        .iter()
        .map(|&code| {
            let mut bytes = [0u8; 44];
            bytes[0] = u8::from(matches!(code, b'P' | b'H'));
            bytes[8] = u8::from(matches!(code, b'P' | b'T'));
            bytes[16] = u8::from(matches!(code, b'R' | b'T'));
            bytes
        })
        .collect::<Vec<_>>();
    for batch in [1, 3, 13] {
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        let mut game = pickup(&mut slot);
        let schema = slot.installed().unwrap().actions().unwrap().unwrap();
        let mut history = local_history(&schema, 2, WINDOW).unwrap();
        let mut s = Seats::new(&schema, 2, 13).unwrap();
        let up = || [false; 2];
        let no_query = || panic!("unexpected physical snapshot");
        s.focus(0, true, no_query).unwrap();
        s.device(0, 9, key(Pressed)).unwrap(); // no consent
        s.command(0, KeyCode::F8, up).unwrap();
        s.device(0, 9, mouse(Pressed)).unwrap(); // outside the client area
        s.window(
            0,
            &WindowEvent::CursorEntered {
                device_id: DeviceId::dummy(),
            },
        )
        .unwrap();
        for tick in 0..13 {
            let ns = (tick * 1_000_000_000u64).div_ceil(120);
            let send = |s: &mut Seats<u8>, id, event| s.device(ns, id, event).unwrap();
            match tick {
                0 => {
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 2, mouse(Pressed));
                    send(&mut s, 3, mouse(Released));
                    send(&mut s, 3, DeviceEvent::Removed);
                }
                1 => send(&mut s, 1, key(Released)),
                2 => {
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 1, key(Released));
                    send(&mut s, 2, DeviceEvent::Removed);
                    send(&mut s, 4, DeviceEvent::Added);
                    send(&mut s, 4, mouse(Pressed));
                }
                3 => {
                    s.command(ns, KeyCode::F8, || [false, true]).unwrap();
                    send(&mut s, 4, mouse(Pressed));
                    send(&mut s, 1, key(Pressed));
                }
                4 => {
                    send(&mut s, 4, mouse(Released));
                    send(&mut s, 4, mouse(Pressed));
                    s.command(ns, KeyCode::F2, no_query).unwrap();
                }
                5 => {
                    send(&mut s, 4, mouse(Pressed)); // still down after transfer
                    send(&mut s, 1, key(Released));
                }
                6 => {
                    send(&mut s, 4, mouse(Released));
                    send(&mut s, 4, mouse(Pressed));
                    send(&mut s, 1, key(Pressed));
                }
                7 => {
                    send(&mut s, 4, DeviceEvent::Removed); // Space still holds 1
                    s.command(ns, KeyCode::F8, up).unwrap();
                    s.command(ns, KeyCode::F2, no_query).unwrap();
                }
                8 => send(&mut s, 5, mouse(Pressed)),
                9 => {
                    s.focus(ns, false, no_query).unwrap();
                    send(&mut s, 1, key(Pressed));
                    s.command(ns, KeyCode::F2, no_query).unwrap();
                }
                10 => {
                    s.focus(ns, true, || [true, false]).unwrap();
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 5, mouse(Pressed));
                }
                11 => {
                    send(&mut s, 1, key(Released));
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 1, DeviceEvent::Removed);
                }
                _ => {
                    s.command(ns, KeyCode::F8, up).unwrap();
                    send(&mut s, 6, key(Pressed));
                }
            }
            if (tick + 1) % batch == 0 || tick == 12 {
                let due = Duration::from_nanos(((tick + 1) * 1_000_000_000).div_ceil(120));
                game.dispatch(
                    due,
                    13,
                    |frame| {
                        let row = s.row(frame)?.to_vec();
                        assert_eq!(s.row(frame)?, row); // retries never consume another prefix
                        history.step(frame, &schema, &row)
                    },
                    |_| {},
                )
                .unwrap();
            }
        }
        let dir = std::env::temp_dir().join(format!("ax-split-{}-{batch}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut identity = json!({});
        s.publish(&dir, &mut vec![], &mut identity).unwrap();
        let bytes = std::fs::read(dir.join("inputs.bin")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let (recorded, tail) = bytes.as_chunks::<44>();
        assert!(tail.is_empty());
        assert_eq!(identity["inputs_sha256"], files::hash(&bytes));
        assert_eq!(recorded, expected);
        let result = game.confirmed_result().unwrap().clone();
        assert_eq!(game.last_confirmed(), Some(12));
        assert_eq!(result.tick, 1);
        assert_eq!(result.outcome.values, [(1, 0), (2, 1)].into());
        let mut replay = pickup(&mut slot);
        let mut history = local_history(&schema, 2, WINDOW).unwrap();
        replay
            .dispatch(
                Duration::MAX,
                13,
                |frame| {
                    let i = frame as usize * 2;
                    let pair = schema.decode_tick(&schema, 2, &recorded[i..i + 2]).unwrap();
                    history.step(frame, &schema, &pair)
                },
                |_| {},
            )
            .unwrap();
        assert_eq!(game.confirmed_result(), replay.confirmed_result());
        assert_eq!(
            game.draw(&[Some(1), Some(2)]).unwrap(),
            replay.draw(&[Some(1), Some(2)]).unwrap()
        );
        println!("batch={batch}, confirmed=12, {identity}, result={result:?}");
    }
}
