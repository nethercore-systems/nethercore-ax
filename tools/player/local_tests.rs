//! Generated winit events only. No OS input, focus changes or device manipulation.
use super::*;
use crate::{Budgets, CartridgeSlot, InputSession, LocalOnly, PlayerType, WINDOW, pickup};
use std::time::Duration;
use winit::event::ElementState::{Pressed, Released};

fn key(state: winit::event::ElementState) -> DeviceEvent {
    DeviceEvent::Key(RawKeyEvent {
        physical_key: KeyCode::Space.into(),
        state,
    })
}
fn mouse(state: winit::event::ElementState) -> DeviceEvent {
    DeviceEvent::Button { button: 1, state }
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
        let mut history =
            InputSession::new(&[PlayerType::Local; 2], WINDOW, schema.clone(), LocalOnly).unwrap();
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
        let mut history =
            InputSession::new(&[PlayerType::Local; 2], WINDOW, schema.clone(), LocalOnly).unwrap();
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
