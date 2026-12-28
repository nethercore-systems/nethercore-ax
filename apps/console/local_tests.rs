//! Generated winit events and gamepad readings only. No OS input, focus changes or device manipulation.
#[cfg(not(windows))]
use super::held::{VK_LBUTTON, VK_RBUTTON};
use super::*;
use crate::{Budgets, CartridgeSlot, WINDOW, local_history, pickup};
use std::time::Duration;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON, VK_SPACE};
/// Linux keys are tracked by evdev scan code; Space is 57.
#[cfg(not(windows))]
const VK_SPACE: u16 = 57;
use winit::event::{
    ElementState::{Pressed, Released},
    RawKeyEvent,
};

fn state(space: bool, right: bool) -> impl FnOnce(&Layout) -> Snapshot + Copy {
    move |layout| {
        layout.snapshot(false, |vk| {
            (vk == VK_SPACE && space) || (vk == VK_RBUTTON && right)
        })
    }
}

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
    s.focus(0, true, |_| unreachable!()).unwrap();
    s.inside = true;
    s
}

#[test]
fn local_play_starts_ready_but_ignores_held_controls() {
    let schema = ActionSchema::new(&[ax_core::input::Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap();
    let mut seats = Seats::<u8>::local(&schema, 2, 8).unwrap();
    seats.inside = true;
    seats.focus(0, true, state(true, true)).unwrap();
    assert!(seats.title_change(false, false));
    for event in [key(Pressed), mouse(Pressed), key(Released), mouse(Released)] {
        seats.device(1, 1, event).unwrap();
    }
    assert_eq!(pair(&mut seats, 0), ['I', 'I']);
    assert!(!seats.title_change(false, false));
    seats.device(at(1), 1, key(Pressed)).unwrap();
    seats.device(at(1), 1, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut seats, 1), ['P', 'P']);
    assert!(seats.title_change(false, false));
    assert!(!seats.title_change(false, false));
    seats.pads_unavailable = true;
    assert!(seats.title_change(false, false));
    assert!(seats.title().contains("service unavailable"));
}

#[test]
fn one_local_player_keeps_the_guest_slot_across_devices() {
    use pads::{Reading, tests::*};
    let schema = ActionSchema::new(&[ax_core::input::Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap();
    for count in [0, ax_core::input::MAX_SLOTS + 1] {
        assert!(Seats::<u8>::new(&schema, count, 0).is_err());
    }
    let mut s = Seats::<u8>::new(&schema, 1, 0).unwrap();
    let local = crate::direct::local_seats(&[0, 1, 2, 3], 3);
    s.assign(&local, &[1, 2, 3, 4]);
    s.focus(0, true, |_| unreachable!()).unwrap();
    s.inside = true;
    assert!(s.title_change(false, false));
    assert!(s.title().contains("F8") && !s.title().contains("mouse"));
    s.command(0, KeyCode::F8, state(false, false)).unwrap();
    assert!(!s.title().contains("F8"));
    assert!(s.title_change(false, false));
    assert!(!s.title_change(false, false));
    s.command(0, KeyCode::F2, |_| unreachable!()).unwrap();
    s.device(0, 1, mouse(Pressed)).unwrap();
    s.device(0, 2, key(Pressed)).unwrap();
    let first = s.row(0).unwrap().to_vec();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].buttons.pressed, 1);
    assert_eq!(s.row(0).unwrap(), first);
    s.focus(at(1), false, |_| unreachable!()).unwrap();
    assert_eq!(s.row(1).unwrap()[0].buttons.released, 1);
    s.focus(at(2), true, state(true, false)).unwrap();
    s.device(at(2), 2, key(Pressed)).unwrap();
    assert_eq!(s.row(2).unwrap(), &[Sample::default()]);
    s.device(at(3), 2, key(Released)).unwrap();
    s.device(at(3), 2, key(Pressed)).unwrap();
    assert_eq!(s.row(3).unwrap(), first);
    assert_eq!(s.presses, [2]);
    assert!(s.transfers.is_empty() && !s.shared.get());

    // Changing the controller never creates a second human or changes match identity.
    s.device(at(4), 2, key(Released)).unwrap();
    s.device(at(4), 1, mouse(Released)).unwrap();
    s.pad_report(at(4), 0, Some(Reading::default())).unwrap();
    assert_eq!(s.row(4).unwrap()[0].buttons.held, 0);
    s.pad_report(
        at(5),
        0,
        Some(Reading {
            buttons: SOUTH,
            ..Default::default()
        }),
    )
    .unwrap();
    assert_eq!(s.row(5).unwrap(), first);
    assert_eq!(s.players(Some(&local)), [4]);
}

#[test]
fn invited_controls_begin_at_tick_zero_without_lobby_edges() {
    let mut s = focused();
    assert!(!s.controls_ready().unwrap());
    let wait = at(1200);
    s.command(wait, KeyCode::F8, state(false, false)).unwrap();
    s.device(wait, 2, key(Pressed)).unwrap();
    s.command(wait, KeyCode::F2, |_| unreachable!()).unwrap();
    assert!(s.controls_ready().unwrap());
    assert!(s.samples.is_empty());
    s.device(wait, 1, mouse(Pressed)).unwrap();
    s.device(wait, 1, mouse(Released)).unwrap();
    s.begin_with(state(true, false)).unwrap();
    s.device(0, 2, key(Pressed)).unwrap();
    assert_eq!(s.row(0).unwrap(), &[Sample::default(); 2]);
    assert!(!s.shared.get() && s.transfers.is_empty());
    s.device(at(1), 2, key(Released)).unwrap();
    s.device(at(1), 2, key(Pressed)).unwrap();
    s.device(at(1), 1, mouse(Pressed)).unwrap();
    let next = s.row(1).unwrap();
    assert!(next.iter().all(|s| s.buttons.pressed == 1));
}

#[test]
fn second_seat_key_needs_no_pad_for_mouse_delta_but_not_for_a_vector() {
    use ax_core::input::Action;
    let up = state(false, false);
    for kind in [ActionKind::Vector, ActionKind::Delta] {
        let schema = ActionSchema::new(&[
            Action {
                name: "fire",
                kind: ActionKind::Button,
            },
            Action { name: "aim", kind },
        ])
        .unwrap();
        let pad_only = Seats::<u8>::new(&schema, 2, 0).unwrap();
        assert!(pad_only.needs_pad());
        assert_eq!(pad_only.layout.pad_order().next(), Some(1));
        let second = Target { seat: 1, action: 0 };
        let (profile, _) = Profile::default()
            .edit(
                &pad_only.layout,
                second,
                1,
                Control::keyboard(KeyCode::KeyI),
            )
            .unwrap();
        let mut s = Seats::<u8>::configured(&schema, 2, 0, &profile).unwrap();
        s.inside = true;
        s.focus(0, true, |_| unreachable!()).unwrap();
        s.command(0, KeyCode::F8, up).unwrap();
        if kind == ActionKind::Vector {
            assert!(s.needs_pad());
            assert!(!s.controls_ready().unwrap());
            continue;
        }
        assert!(!s.needs_pad());
        assert!(s.controls_ready().unwrap());
        s.begin_with(up).unwrap();
        s.device(1, 1, physical(KeyCode::KeyI, Pressed)).unwrap();
        s.device(2, 2, DeviceEvent::MouseMotion { delta: (23., -51.) })
            .unwrap();
        let row = s.row(0).unwrap();
        assert_eq!((row[0].buttons.pressed, row[1].buttons.pressed), (0, 1));
        assert_eq!(row[0].deltas[0], [23, 51]);
        assert_eq!(row[1].deltas, [[0; 2]; 2]);
    }
}

#[test]
fn invited_empty_schema_requires_commitment_but_not_a_keyboard() {
    let schema = ActionSchema::new(&[]).unwrap();
    let mut s = Seats::<u8>::new(&schema, 1, 0).unwrap();
    s.focus(0, true, |_| unreachable!()).unwrap();
    assert!(!s.controls_ready().unwrap());
    s.command(0, KeyCode::F8, state(false, false)).unwrap();
    assert!(s.controls_ready().unwrap());
    s.device(1, 1, DeviceEvent::Added).unwrap();
    assert!(s.controls_ready().unwrap());
    assert!(!s.ready_prompt().contains("reconnect"));
    assert!(!s.peer_title(&[1], false).contains("reconnect"));
    assert!(!s.title().contains("reconnect"));
}

#[test]
fn invited_seats_require_pads_and_keep_readiness_across_focus_changes() {
    let schema = ActionSchema::new(&[ax_core::input::Action {
        name: "throttle",
        kind: ActionKind::Scalar,
    }])
    .unwrap();
    let mut wheel = Seats::<u8>::new(&schema, 1, 0).unwrap();
    wheel.focus(0, true, |_| unreachable!()).unwrap();
    wheel.command(0, KeyCode::F8, state(false, false)).unwrap();
    assert!(!wheel.controls_ready().unwrap());
    assert!(wheel.ready_prompt().contains("gamepad"));

    let mut s = focused();
    s.command(0, KeyCode::F8, state(false, false)).unwrap();
    assert!(s.controls_ready().unwrap());
    s.focus(at(5), false, |_| unreachable!()).unwrap();
    assert!(s.controls_ready().unwrap());
    s.begin_with(|_| unreachable!()).unwrap();
    assert_eq!(s.row(0).unwrap(), &[Sample::default(); 2]);
    s.focus(at(1), true, state(false, false)).unwrap();
    s.device(at(1), 2, key(Pressed)).unwrap();
    assert_eq!(s.row(1).unwrap()[0].buttons.pressed, 1);
    s.device(at(2), 2, DeviceEvent::Removed).unwrap();
    assert!(s.ready_prompt().contains("reconnect"));
    s.command(at(3), KeyCode::F8, state(false, false)).unwrap();
    assert!(!s.ready_prompt().contains("reconnect"));
}

fn armed(right: bool) -> Seats<u8> {
    let mut s = focused();
    s.command(0, KeyCode::F8, state(false, right)).unwrap();
    s
}

fn at(tick: u64) -> u64 {
    (tick * 1_000_000_000).div_ceil(120)
}

impl Seats<u8> {
    pub(crate) fn hold_pickup(&mut self) {
        self.inside = true;
        self.focus(0, true, |_| unreachable!()).unwrap();
        self.command(0, KeyCode::F8, state(false, false)).unwrap();
        self.device(1, 1, key(Pressed)).unwrap();
        self.device(1, 1, mouse(Pressed)).unwrap();
    }

    pub(crate) fn queue_sprint(&mut self) {
        assert!(self.pending.is_empty() && self.samples.is_empty());
        assert_eq!(self.enabled, [false; 2]);
        self.focus(0, true, |_| unreachable!()).unwrap();
        self.command(0, KeyCode::F8, state(true, false)).unwrap();
        // A held key on entry must be released before it can score.
        for (tick, state) in [
            Pressed, Released, Pressed, Released, Pressed, Released, Pressed,
        ]
        .into_iter()
        .enumerate()
        {
            self.device(at(tick as u64) + 1, 1, key(state)).unwrap();
        }
        self.command(at(250), KeyCode::F2, |_| unreachable!())
            .unwrap();
    }

    pub(crate) fn aim_and_guard(&mut self, tick: u64) {
        use pads::{Reading, tests::*};
        let ns = at(tick);
        self.device(ns, 1, physical(KeyCode::ArrowRight, Pressed))
            .unwrap();
        self.pad_report(ns, 0, Some(Reading::default())).unwrap();
        self.pad_report(
            ns,
            0,
            Some(Reading {
                sticks: [[-1., 0.], [0.; 2]],
                buttons: EAST,
                ..Default::default()
            }),
        )
        .unwrap();
    }

    pub(crate) fn check_live(&self) {
        assert_eq!(self.samples.len(), self.samplers.len());
        assert_eq!(self.presses[0], 3);
        assert!(self.presses[1..].iter().all(|&n| n == 0));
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
fn device_order_is_local_and_a_retry_keeps_the_sealed_row() {
    let mut s = armed(false);
    s.assign(&[2, 4], &[1, 4, 3, 2]);
    let labels = s.labels(&[2, 4]);
    assert_eq!(labels.label(4, "move", 0), Some("Space"));
    assert_eq!(labels.label(2, "move", 0), Some("Right mouse"));
    assert_eq!(labels.label(1, "move", 0), None);
    assert!(
        s.peer_title(&[2, 4], false)
            .contains("P4 Space | P2 right mouse")
    );
    assert!(s.title().contains("Space: 2 | Right mouse: 1"));
    s.device(1, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'P']);
    s.device(at(1), 1, key(Released)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'P']);
    assert_eq!(pair(&mut s, 1), ['I', 'R']);
    s.command(at(2), KeyCode::F2, |_| unreachable!()).unwrap();
    assert_eq!(pair(&mut s, 2), ['I', 'I']);
    s.device(at(3), 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 3), ['I', 'P']);
    assert_eq!(s.presses, [0, 2]);
    assert_eq!(labels.label(2, "move", 0), Some("Pad South"));
    assert_eq!(labels.label(4, "move", 2), Some("Right mouse"));
}

#[test]
fn stalled_menu_edit_keeps_the_old_tap_and_release_boundary() {
    for held in [false, true] {
        let mut s = armed(false);
        s.live_frame = Some(-1);
        if held {
            s.device(0, 1, key(Pressed)).unwrap();
        }
        let sealed = pair(&mut s, 0);
        if !held {
            s.device(at(1), 1, key(Pressed)).unwrap();
            s.device(at(1) + 1, 1, key(Released)).unwrap();
        }
        s.open_menu(at(2)).unwrap();
        change_key(&mut s, 3, KeyCode::KeyJ);
        s.device(at(3) + 1, 1, physical(KeyCode::KeyJ, Pressed))
            .unwrap();
        assert_eq!(pair(&mut s, 0), sealed);
        assert_eq!(pair(&mut s, 1), [if held { 'H' } else { 'T' }, 'I']);
        assert_eq!(pair(&mut s, 2), [if held { 'R' } else { 'I' }, 'I']);
        assert_eq!(pair(&mut s, 3), ['P', 'I']);
    }
}

fn change_key(s: &mut Seats<u8>, frame: u64, code: KeyCode) {
    let (profile, conflict) = s
        .profile
        .edit(
            &s.layout,
            Target { seat: 0, action: 0 },
            0,
            Control::keyboard(code),
        )
        .unwrap();
    assert!(conflict.is_none());
    assert!(
        s.resume_with(at(frame), &profile, state(false, false))
            .unwrap()
    );
}

#[test]
fn stalled_menu_edits_preserve_same_tick_taps_and_f2_across_realign() {
    let mut s = armed(false);
    s.live_frame = Some(-1);
    assert_eq!(pair(&mut s, 0), ['I', 'I']);
    // The clock will collapse these onto the same unsealed tick. Separate
    // the three sets of events only where a new mapping must take effect.
    let ns = at(60);
    for event in [key(Pressed), key(Released)] {
        s.device(ns, 1, event).unwrap();
    }
    s.command(ns, KeyCode::F2, |_| unreachable!()).unwrap();
    s.open_menu(ns).unwrap();
    change_key(&mut s, 60, KeyCode::KeyJ);
    for state in [Pressed, Released] {
        s.device(ns, 1, physical(KeyCode::KeyJ, state)).unwrap();
    }
    s.open_menu(ns).unwrap();
    change_key(&mut s, 60, KeyCode::KeyK);
    s.realign();
    s.realign();
    s.device(at(1), 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'I']);
    assert_eq!(pair(&mut s, 1), ['T', 'I']);
    assert_eq!(pair(&mut s, 1), ['T', 'I']);
    assert!(s.shared_mouse());
    assert_eq!(pair(&mut s, 2), ['T', 'I']);
    assert_eq!(pair(&mut s, 3), ['P', 'I']);
    assert!(s.previous.is_empty());
    s.device(at(4), 2, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 4), ['R', 'I']);
    s.device(at(5), 1, physical(KeyCode::KeyK, Pressed))
        .unwrap();
    assert_eq!(pair(&mut s, 5), ['P', 'I']);
}

#[test]
fn stalled_menu_keeps_an_earlier_handoff_when_new_layout_removes_f2() {
    let mut s = armed(false);
    s.live_frame = Some(-1);
    s.row(0).unwrap();
    s.command(at(1), KeyCode::F2, |_| unreachable!()).unwrap();
    s.device(at(2), 2, mouse(Pressed)).unwrap();
    s.open_menu(at(3)).unwrap();
    let (profile, _) = s
        .profile
        .edit(&s.layout, Target { seat: 1, action: 0 }, 0, None)
        .unwrap();
    s.resume_with(at(4), &profile, state(false, false)).unwrap();
    // The last mouse binding went away. A continuing capture request
    // must not grab a cursor that has no route into play.
    assert!(!s.layout.mouse_enabled());
    assert!(!s.enabled[1]);
    let labels = s.labels(&[1, 2]);
    assert_eq!(pair(&mut s, 1), ['I', 'I']);
    assert_eq!(labels.label(1, "move", 0), Some("Space"));
    assert_eq!(pair(&mut s, 2), ['P', 'I']);
    assert_eq!(pair(&mut s, 3), ['R', 'I']);
    assert_eq!(pair(&mut s, 4), ['I', 'I']);
    assert!(!s.shared_mouse());
}

#[test]
fn stalled_menu_swap_keeps_a_physical_key_on_its_original_action_until_resume() {
    let schema = ActionSchema::new(&[
        ax_core::input::Action {
            name: "jump",
            kind: ActionKind::Button,
        },
        ax_core::input::Action {
            name: "fire",
            kind: ActionKind::Button,
        },
    ])
    .unwrap();
    let mut s = Seats::<u8>::local(&schema, 1, 0).unwrap();
    s.focus(0, true, state(false, false)).unwrap();
    s.row(0).unwrap();
    for event in [key(Pressed), key(Released)] {
        s.device(at(1), 1, event).unwrap();
    }
    s.open_menu(at(2)).unwrap();
    let (swap, other) = s
        .profile
        .edit(
            &s.layout,
            Target { seat: 0, action: 1 },
            0,
            Control::keyboard(KeyCode::Space),
        )
        .unwrap();
    assert_eq!(other, Some(Target { seat: 0, action: 0 }));
    s.resume_with(at(3), &swap, state(false, false)).unwrap();
    s.device(at(3), 1, key(Pressed)).unwrap();
    let tap = s.row(1).unwrap()[0].buttons;
    assert_eq!((tap.pressed, tap.released), (1, 1));
    assert_eq!(s.row(2).unwrap()[0].buttons.pressed, 0);
    assert_eq!(s.row(3).unwrap()[0].buttons.pressed, 2);
}

#[test]
fn controls_leave_a_sealed_row_alone_and_wait_for_neutral_on_resume() {
    let mut s = armed(false);
    s.assign(&[2, 4], &[4, 2]);
    s.device(1, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'P']);
    s.open_menu(at(1)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'P']);
    assert_eq!(pair(&mut s, 1), ['I', 'R']);
    for event in [
        key(Released),
        key(Pressed),
        mouse(Pressed),
        physical(KeyCode::F1, Pressed),
    ] {
        s.device(at(2), 1, event).unwrap();
    }
    assert_eq!(pair(&mut s, 2), ['I', 'I']);
    let (profile, conflict) = s
        .profile
        .edit(
            &s.layout,
            Target { seat: 0, action: 0 },
            0,
            Control::keyboard(KeyCode::F1),
        )
        .unwrap();
    assert!(conflict.is_none());
    assert!(
        s.resume_with(at(3), &profile, |l| l.snapshot(false, |_| true))
            .unwrap()
    );
    assert!(s.menu_hint().starts_with("Ctrl+F1"));
    assert_eq!(s.labels(&[2, 4]).label(4, "move", 0), Some("F1"));
    for (n, state) in [Pressed, Released, Pressed].into_iter().enumerate() {
        let ns = at(3 + n as u64);
        s.device(ns, 1, key(state)).unwrap();
        s.device(ns, 1, physical(KeyCode::F1, state)).unwrap();
        s.device(ns, 2, mouse(state)).unwrap();
    }
    assert_eq!(pair(&mut s, 3), ['I', 'I']);
    assert_eq!(pair(&mut s, 4), ['I', 'I']);
    assert_eq!(pair(&mut s, 5), ['P', 'P']);
}

#[test]
fn game_menu_buttons_stay_independent_of_console_pause() {
    use pads::{Reading, tests::*};
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("ax.toml"),
        concat!(
            "entry='main.luau'\nactions=[['menu','button'],['map','button']]\n",
            "[controls]\nmenu={key='F6',pad='Menu'}\nmap={pad='View'}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("main.luau"),
        "return {init=function() end,update=function() end,draw=function() end}",
    )
    .unwrap();
    let cart = ax_core::cartridge::export::build(dir.path()).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(cart.bytes(), None).unwrap();
    let schema = slot.installed().unwrap().actions().unwrap().unwrap();
    let mut s = Seats::<u8>::local(&schema, 2, 6).unwrap();
    s.focus(0, true, state(false, false)).unwrap();
    assert!(s.title().contains("Ctrl+F6: Pause"));
    assert!(!s.peer_title(&[1, 2], false).contains("Pause"));
    assert!(!s.layout.system_shortcut(KeyCode::F6, |_| false));
    assert!(
        s.layout
            .system_shortcut(KeyCode::F6, |vk| vk == VK_LCONTROL)
    );
    let pad = |buttons| {
        Some(Reading {
            buttons,
            ..Default::default()
        })
    };
    s.pad_report(0, 1, Some(Reading::default())).unwrap();
    s.pad_report(1, 1, pad(MENU)).unwrap();
    s.device(1, 3, physical(KeyCode::F6, Pressed)).unwrap();
    let first = s.row(0).unwrap();
    assert_eq!((first[0].buttons.pressed, first[1].buttons.pressed), (1, 1));

    // A paused interval has no input ticks. Both held buttons must
    // return to neutral before either can open an in-game menu again.
    s.open_menu(at(1)).unwrap();
    for action in [Released, Pressed, Pressed, Released, Pressed] {
        s.device(at(1), 3, physical(KeyCode::F6, action)).unwrap();
    }
    s.resume_with(at(1), &Profile::default(), |l| l.snapshot(false, |_| true))
        .unwrap();
    s.pad_report(at(1), 1, pad(MENU | VIEW)).unwrap();
    assert!(
        s.row(1)
            .unwrap()
            .iter()
            .all(|r| r.buttons.held == 0 && r.buttons.pressed == 0)
    );
    s.device(at(2), 3, physical(KeyCode::F6, Released)).unwrap();
    s.pad_report(at(2), 1, Some(Reading::default())).unwrap();
    s.row(2).unwrap();
    s.pad_report(at(3), 1, pad(VIEW)).unwrap();
    s.device(at(3), 3, physical(KeyCode::F6, Pressed)).unwrap();
    let next = s.row(3).unwrap();
    assert_eq!((next[0].buttons.pressed, next[1].buttons.pressed), (1, 2));
}

#[test]
fn monitor_shortcuts_leave_saved_game_buttons_alone() {
    let mut seats = focused();
    let schema = &seats.layout.schema;
    let mut profile = Profile::default();
    let mut layout = Layout::with_profile(schema, 2, &profile);
    let target = Target { seat: 1, action: 0 };
    for key in [KeyCode::KeyI, KeyCode::F3, KeyCode::F4] {
        let control = Control::keyboard(key).unwrap();
        let end = layout.controls(target).unwrap().len();
        profile = profile.edit(&layout, target, end, Some(control)).unwrap().0;
        layout = Layout::with_profile(schema, 2, &profile);
    }
    assert!(profile.valid(schema));
    assert!(layout.keyboard(KeyCode::KeyI).is_some());
    assert!(seats.layout.system_shortcut(KeyCode::F3, |_| false));
    seats.layout = layout;
    for key in [KeyCode::F3, KeyCode::F4] {
        assert!(!seats.layout.system_shortcut(key, |_| false));
        assert!(seats.layout.system_shortcut(key, |vk| vk == VK_LCONTROL));
        assert!(!seats.layout.system_shortcut(key, |vk| vk == VK_RMENU));
    }
}

#[test]
fn restoring_either_side_of_a_swap_returns_the_default_buttons() {
    let schema = focused().layout.schema;
    let defaults = Profile::default();
    let layout = Layout::with_profile(&schema, 2, &defaults);
    let first = Target { seat: 0, action: 0 };
    let second = Target { seat: 1, action: 0 };
    let (swapped, conflict) = defaults
        .edit(&layout, first, 0, Some(Control::Mouse(1)))
        .unwrap();
    assert_eq!(conflict, Some(second));
    let split = Layout::with_profile(&schema, 2, &swapped);
    for seat in 0..2 {
        assert!(split.reclaims(seat));
        let mut reset = swapped.clone();
        reset.reset(seat, &split);
        assert_eq!(reset, defaults);
    }
    // If P2 moves a default key to an alternate, P1 has no override of
    // their own. Reset must still be available and leave other keys alone.
    let (extra, _) = defaults
        .edit(&layout, second, 2, Control::keyboard(KeyCode::KeyI))
        .unwrap();
    let layout = Layout::with_profile(&schema, 2, &extra);
    let (mut moved, _) = extra
        .edit(&layout, second, 3, Control::keyboard(KeyCode::Space))
        .unwrap();
    let split = Layout::with_profile(&schema, 2, &moved);
    assert!(!moved.changed(0) && split.reclaims(0));
    assert!(!split.desktop(0));
    moved.reset(0, &split);
    assert_eq!(moved, extra);
    assert!(Layout::with_profile(&schema, 2, &moved).desktop(0));
}

#[test]
fn alternate_controls_follow_the_local_set_across_solo_and_invited_seats() {
    use ax_core::input::Action;
    use pads::{Reading, tests::*};
    let schema = ActionSchema::new(&["hit", "tag"].map(|name| Action {
        name,
        kind: ActionKind::Button,
    }))
    .unwrap();
    let defaults = Profile::default();
    let solo = Layout::with_profile(&schema, 1, &defaults);
    let first = Target { seat: 0, action: 0 };
    // Replacing the solo mouse must not mute the same button on player two.
    let (replaced, _) = defaults
        .edit(&solo, first, 1, Control::keyboard(KeyCode::KeyI))
        .unwrap();
    let split = Layout::with_profile(&schema, 2, &replaced);
    let second = Target { seat: 1, action: 1 };
    assert!(split.controls(second).unwrap().contains(&Control::Mouse(0)));
    assert!(split.desktop(0) && split.desktop(1));
    // A split partner's mouse can be a different solo default. Neither
    // side of a solo swap may silently steal their saved binding.
    let original = Layout::with_profile(&schema, 2, &defaults);
    let (partner, _) = defaults
        .edit(&original, second, 0, Some(Control::Mouse(1)))
        .unwrap();
    let solo_partner = Layout::with_profile(&schema, 1, &partner);
    let e = Control::keyboard(KeyCode::KeyE);
    assert!(partner.edit(&solo_partner, first, 1, e).is_err());
    assert!(
        partner
            .edit(
                &solo_partner,
                Target { seat: 0, action: 1 },
                0,
                Some(Control::Mouse(0))
            )
            .is_err()
    );
    let (mut changed, _) = partner
        .edit(&solo_partner, first, 1, Control::keyboard(KeyCode::KeyI))
        .unwrap();
    let split = Layout::with_profile(&schema, 2, &changed);
    assert_eq!(split.controls(second).unwrap()[0], Control::Mouse(1));
    assert!(split.desktop(1));
    changed.reset(0, &split);
    assert_eq!(changed, partner);
    let (also, _) = replaced
        .edit(&split, second, 0, Control::keyboard(KeyCode::KeyL))
        .unwrap();
    assert!(also.valid(&schema));
    let mut reset = also.clone();
    reset.reset(1, &Layout::with_profile(&schema, 2, &also));
    assert_eq!(reset, replaced);
    assert!(
        !Layout::with_profile(&schema, 1, &reset)
            .controls(first)
            .unwrap()
            .contains(&Control::Mouse(0))
    );
    let (custom, _) = defaults
        .edit(&solo, first, 0, Control::keyboard(KeyCode::KeyI))
        .unwrap();
    let solo = Layout::with_profile(&schema, 1, &custom);
    assert!(solo.controls(first).unwrap().contains(&Control::Mouse(0)));
    let (custom, _) = custom
        .edit(&solo, first, 3, Control::keyboard(KeyCode::Semicolon))
        .unwrap();
    let mut s = Seats::<u8>::live(
        &schema,
        &[2, 4],
        Controls {
            order: &[4, 1, 3, 2],
            profile: custom,
        },
        true,
    )
    .unwrap();
    s.inside = true;
    s.focus(0, true, |l| {
        l.snapshot(false, |vk| vk == layout::virtual_key(KeyCode::KeyI))
    })
    .unwrap();
    s.device(1, 1, physical(KeyCode::KeyI, Pressed)).unwrap();
    s.device(2, 1, key(Pressed)).unwrap(); // old Space
    assert_eq!(s.row(0).unwrap(), &[Sample::default(); 2]);
    s.device(at(1), 1, physical(KeyCode::KeyI, Released))
        .unwrap();
    s.device(at(1), 1, physical(KeyCode::KeyI, Pressed))
        .unwrap();
    s.device(at(1), 1, physical(KeyCode::KeyE, Pressed))
        .unwrap();
    s.device(at(1), 1, physical(KeyCode::Semicolon, Pressed))
        .unwrap();
    s.device(at(1), 2, mouse(Pressed)).unwrap();
    let row = s.row(1).unwrap();
    assert_eq!((row[0].buttons.pressed, row[1].buttons.pressed), (1, 3));
    s.device(at(2), 1, physical(KeyCode::KeyI, Released))
        .unwrap();
    assert_eq!(s.row(2).unwrap()[1].buttons.released, 0);
    s.device(at(3), 1, physical(KeyCode::Semicolon, Released))
        .unwrap();
    assert_eq!(s.row(3).unwrap()[1].buttons.released, 1);

    let mut pad = ButtonCapture::default();
    let held = Reading {
        buttons: WEST,
        ..Default::default()
    };
    assert_eq!(pad.read(held), None);
    assert_eq!(pad.read(Reading::default()), None);
    assert_eq!(pad.read(held), Some(2));
    assert_eq!(
        pad.read(Reading {
            triggers: [0., 1.],
            ..Default::default()
        }),
        Some(15)
    );
}

#[test]
fn four_seats_route_keyboard_mouse_and_pads_after_a_swap() {
    use pads::{Reading, tests::*};
    let schema = focused().layout.schema;
    let mut s = Seats::<u8>::local(&schema, 4, 0).unwrap();
    s.assign(&[1, 2, 3, 4], &[4, 2, 1, 3]);
    s.inside = true;
    s.focus(0, true, state(false, false)).unwrap();
    let neutral = Some(Reading::default());
    let down = Some(Reading {
        buttons: SOUTH,
        ..Default::default()
    });
    for pad in [2, 3] {
        s.pad_report(0, pad, neutral).unwrap();
    }
    s.device(1, 1, key(Pressed)).unwrap();
    s.pad_report(2, 2, down).unwrap();
    let held = |s: &mut Seats<u8>, frame| {
        s.row(frame)
            .unwrap()
            .iter()
            .map(|p| p.buttons.held)
            .collect::<Vec<_>>()
    };
    assert_eq!(held(&mut s, 0), [1, 0, 0, 1]);
    s.pad_report(at(1), 2, None).unwrap();
    s.device(at(1), 2, mouse(Pressed)).unwrap();
    s.pad_report(at(1), 3, down).unwrap();
    assert_eq!(held(&mut s, 1), [0, 1, 1, 1]);
    s.pad_report(at(2), 2, neutral).unwrap();
    s.pad_report(at(2) + 1, 2, down).unwrap();
    assert_eq!(held(&mut s, 2), [1, 1, 1, 1]);
}

#[test]
fn local_edges_and_transfer_share_tick_boundaries() {
    let mut s = armed(false);
    s.device(8_333_333, 1, key(Pressed)).unwrap();
    s.device(8_333_334, 1, key(Released)).unwrap();
    s.command(24_999_999, KeyCode::F2, |_| unreachable!())
        .unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    assert_eq!(pair(&mut s, 1), ['R', 'I']);
    assert_eq!(pair(&mut s, 2), ['I', 'I']);
    assert_eq!(s.pending[0].ns, 25_000_000);
    s.device(25_000_000, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 3), ['P', 'I']);
}

#[test]
fn start_wait_preserves_sealed_input_and_queued_edges() {
    let mut s = armed(false);
    s.live_frame = Some(-1);
    s.device(0, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    assert_eq!(pair(&mut s, 1), ['H', 'I']);
    s.device(at(62), 1, key(Released)).unwrap();
    s.command(at(63), KeyCode::F2, |_| unreachable!()).unwrap();
    s.realign();
    // A tap during the pause follows the queued release. No already
    // submitted sample changes, and the transfer applies only once.
    s.device(at(1), 2, mouse(Pressed)).unwrap();
    s.device(at(1), 2, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 1), ['H', 'I']);
    assert_eq!(pair(&mut s, 2), ['R', 'T']);
    assert!(s.shared.get() && s.transfers.is_empty());
    s.device(at(3), 2, mouse(Pressed)).unwrap();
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
        s.command(0, KeyCode::F8, |layout| {
            layout.snapshot(swapped, |vk| vk == left)
        })
        .unwrap();
        s.device(1, 1, key(Pressed)).unwrap();
        s.device(2, 2, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 0), ['P', 'P']);
        s.focus(at(1), false, |_| unreachable!()).unwrap();
        assert_eq!(pair(&mut s, 1), ['R', 'R']);

        // A held Space repeat and break are not a tap. Right is fresh.
        s.focus(at(2), true, |layout| {
            layout.snapshot(swapped, |vk| vk == VK_SPACE)
        })
        .unwrap();
        s.device(at(2), 1, key(Pressed)).unwrap();
        s.device(at(2), 1, key(Released)).unwrap();
        s.device(at(2), 2, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 2), ['I', 'P']);
        s.device(at(3), 2, DeviceEvent::Removed).unwrap();
        s.device(at(3), 3, DeviceEvent::Added).unwrap();
        assert_eq!(pair(&mut s, 3), ['I', 'R']);
        s.command(at(4), KeyCode::F8, |layout| {
            layout.snapshot(swapped, |vk| vk == right)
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
    s.command(at(2), KeyCode::F8, state(true, false)).unwrap();
    s.device(at(3), 3, DeviceEvent::Added).unwrap();
    s.device(at(3), 3, mouse(Pressed)).unwrap();
    s.command(at(4), KeyCode::F8, state(true, true)).unwrap();
    // An intervening release from a touchpad can't arm this mouse.
    s.device(at(4), 9, mouse(Released)).unwrap();
    s.device(at(4), 3, mouse(Pressed)).unwrap();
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
fn touchpad_activity_does_not_authorize_a_returning_mouse() {
    let mut s = armed(false);
    s.pointer.request(ax_core::game::MouseMode::Captured);
    s.device(1, 1, key(Pressed)).unwrap();
    s.device(2, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'P']);
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 1), ['H', 'R']);
    s.command(at(2), KeyCode::F8, state(true, false)).unwrap();
    s.device(at(2), 9, mouse(Pressed)).unwrap();
    s.device(at(2), 9, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 2), ['H', 'T']);
    s.device(at(3), 3, DeviceEvent::Added).unwrap();
    s.device(at(3), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 3), ['H', 'I']);
    s.command(at(4), KeyCode::F8, state(true, true)).unwrap();
    // The touchpad still works. Its release cannot rearm the mouse.
    s.device(at(4), 9, mouse(Pressed)).unwrap();
    s.device(at(4), 9, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 4), ['H', 'T']);
    s.device(at(5), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 5), ['H', 'I']);
    s.device(at(6), 3, mouse(Released)).unwrap();
    s.device(at(6), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 6), ['H', 'P']);
}

#[test]
fn joining_a_held_mouse_does_not_extend_a_touchpad_press() {
    let mut s = armed(false);
    s.device(1, 9, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['I', 'P']);
    s.device(at(1), 3, DeviceEvent::Added).unwrap();
    s.device(at(1), 3, mouse(Pressed)).unwrap();
    s.command(at(1), KeyCode::F8, state(false, true)).unwrap();
    s.device(at(1), 3, mouse(Pressed)).unwrap();
    s.device(at(1), 9, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 1), ['I', 'R']);
    s.device(at(2), 9, mouse(Pressed)).unwrap();
    s.device(at(2), 3, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 2), ['I', 'P']);
    s.device(at(3), 9, mouse(Released)).unwrap();
    assert_eq!(pair(&mut s, 3), ['I', 'R']);
}

#[test]
fn removal_before_first_mouse_transition_rearms_on_neutral_join() {
    let mut s = armed(true);
    s.device(1, 1, key(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'I']);
    s.device(at(1), 2, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 1), ['H', 'I']);
    s.device(at(2), 3, DeviceEvent::Added).unwrap();
    s.command(at(2), KeyCode::F8, state(true, false)).unwrap();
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
    s.command(at(2), KeyCode::F8, state(true, true)).unwrap();
    s.device(at(3), 3, DeviceEvent::Removed).unwrap();
    s.device(at(3), 4, DeviceEvent::Added).unwrap();
    s.command(at(3), KeyCode::F8, state(true, false)).unwrap();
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
    s.command(at(2), KeyCode::F8, state(true, true)).unwrap();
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
    s.focus(2, false, |_| unreachable!()).unwrap();
    s.focus(3, true, state(false, false)).unwrap();
    s.device(4, 1, key(Pressed)).unwrap();
    s.device(5, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'P']);
    s.device(at(1), 1, physical(KeyCode::AltLeft, Pressed))
        .unwrap();
    s.device(at(1), 1, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 1), ['R', 'H']);
    s.command(at(2), KeyCode::F8, state(false, true)).unwrap();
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
        // The same two-player match, including F2 transfer and reacquisition,
        // must emit the identical 44-byte rows under a different local profile.
        let mut profile = Profile::default();
        let code = if batch == 3 {
            let layout = Layout::with_profile(&schema, 2, &profile);
            profile = profile
                .edit(
                    &layout,
                    Target { seat: 0, action: 0 },
                    0,
                    Control::keyboard(KeyCode::KeyI),
                )
                .unwrap()
                .0;
            KeyCode::KeyI
        } else {
            KeyCode::Space
        };
        let key = |state| physical(code, state);
        let mut s = Seats::configured(&schema, 2, 13, &profile).unwrap();
        let up = state(false, false);
        let no_query = |_: &Layout| -> Snapshot { panic!("unexpected physical snapshot") };
        s.focus(0, true, no_query).unwrap();
        s.device(0, 9, key(Pressed)).unwrap(); // no consent
        s.command(0, KeyCode::F8, up).unwrap();
        s.device(0, 9, mouse(Pressed)).unwrap(); // outside the client area
        s.window(
            Some(0),
            &WindowEvent::CursorEntered {
                device_id: DeviceId::dummy(),
            },
            false,
        )
        .unwrap();
        for tick in 0..13 {
            let ns = (tick * 1_000_000_000u64).div_ceil(120);
            let send = |s: &mut Seats<u8>, id, event| s.device(ns, id, event).unwrap();
            match tick {
                0 => {
                    send(&mut s, 1, key(Pressed));
                    send(&mut s, 1, key(Pressed));
                    if batch == 3 {
                        // A touchpad can send the first up before the
                        // other mouse moves the second player.
                        send(&mut s, 3, mouse(Released));
                    }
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
                    s.command(ns, KeyCode::F8, state(false, true)).unwrap();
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
                    send(&mut s, 4, DeviceEvent::Removed); // The key still holds 1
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
                    s.focus(ns, true, |layout| {
                        layout.snapshot(false, |vk| vk == layout::virtual_key(code))
                    })
                    .unwrap();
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

// Use the same dual-stick cart the author can copy. P1's entire tap is inside
// tick 0. P2 blocks it, drops guard and shoots back on tick 1.
#[test]
fn pulse_in_the_offline_launcher() {
    use crate::launcher::Launcher;
    use ax_core::cartridge::export::build;
    use pads::{Reading, tests::*};
    crate::ax_compile_worker();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let cart = std::env::temp_dir().join(format!("ax-pulse-{}.axrom", std::process::id()));
    build(Path::new("examples/pulse"))
        .unwrap()
        .publish(&cart)
        .unwrap();
    menu.select(cart.clone()).unwrap();
    std::fs::remove_file(cart).unwrap();
    assert!(!menu.paint(&budgets).unwrap().0.is_empty());
    assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
    menu.play(|menu, mut game, schema, _| {
        let mut s = Seats::<u8>::local(&schema, menu.slots(), 2).unwrap();
        s.focus(0, true, state(false, false)).unwrap();
        s.pad_report(0, 1, Some(Reading::default())).unwrap();
        for key in [KeyCode::KeyD, KeyCode::ArrowRight, KeyCode::Space] {
            s.device(1, 1, physical(key, Pressed)).unwrap();
        }
        s.device(2, 1, key(Released)).unwrap();
        let mut pad = Reading {
            sticks: [[-1., 0.], [-1., 0.]],
            buttons: EAST,
            ..Default::default()
        };
        s.pad_report(3, 1, Some(pad)).unwrap();
        pad.buttons = SOUTH;
        s.pad_report(at(1), 1, Some(pad)).unwrap();
        let mut history = local_history(&schema, 2, WINDOW).unwrap();
        game.dispatch(
            Duration::MAX,
            2,
            |frame| history.step(frame, &schema, s.row(frame)?),
            |_| {},
        )
        .unwrap();
        let row = s.row(0).unwrap();
        assert_eq!(row[0].vectors, [[32767, 0]; 2]);
        assert_eq!(row[1].vectors, [[-32767, 0]; 2]);
        let tap = row[0].buttons;
        assert_eq!((tap.held, tap.pressed, tap.released), (0, 1, 1));
        assert_eq!(row[1].buttons.held, 2);
        let result = game.confirmed_result().unwrap();
        assert_eq!(result.tick, 1);
        assert_eq!(result.outcome.values, [(1, 0), (2, 1)].into());
        Ok(false)
    })
    .unwrap();
}

#[test]
fn captured_aim_and_fire_survive_another_pointer_at_launch() {
    use ax_core::{game::MouseMode, input::Action};
    use pads::{Reading, tests::*};
    let schema = ActionSchema::new(&[
        Action {
            name: "fire",
            kind: ActionKind::Button,
        },
        Action {
            name: "aim",
            kind: ActionKind::Delta,
        },
    ])
    .unwrap();
    let click = |state| DeviceEvent::Button { button: 0, state };
    let motion = |x| DeviceEvent::MouseMotion { delta: (x, -4.) };
    let neutral = Some(Reading::default());
    let pad = Some(Reading {
        buttons: SOUTH,
        ..Default::default()
    });
    for first in [click(Released), motion(2.)] {
        let mut s = Seats::<u8>::local(&schema, 1, 0).unwrap();
        s.inside = true;
        s.focus(0, true, state(false, false)).unwrap();
        s.pointer.request(MouseMode::Captured);
        s.pad_report(0, 0, neutral).unwrap();
        s.device(1, 1, first).unwrap();
        s.row(0).unwrap();
        s.device(at(1), 2, motion(45.)).unwrap();
        s.device(at(1), 2, click(Pressed)).unwrap();
        let row = s.row(1).unwrap()[0];
        assert_eq!((row.deltas[0], row.buttons.pressed), ([45, 4], 1));
        // A different pointer cannot release the held shot. Its motion
        // still belongs to this desktop, even with a pad on the seat.
        s.device(at(2), 1, click(Released)).unwrap();
        s.device(at(2), 1, motion(-16.)).unwrap();
        let row = s.row(2).unwrap()[0];
        assert_eq!((row.deltas[0], row.buttons.held), ([-16, 4], 1));
        s.pad_report(at(3), 0, pad).unwrap();
        s.device(at(3), 2, click(Released)).unwrap();
        let row = s.row(3).unwrap()[0];
        assert_eq!((row.buttons.held, row.buttons.released), (1, 0));
        s.pad_report(at(4), 0, neutral).unwrap();
        assert_eq!(s.row(4).unwrap()[0].buttons.released, 1);

        // Overlapping clicks from both sources are one press. A stall
        // samples the same row again without draining the next tick.
        s.device(at(5), 2, click(Pressed)).unwrap();
        s.device(at(5), 1, click(Pressed)).unwrap();
        s.device(at(5), 1, click(Pressed)).unwrap();
        let shot = s.row(5).unwrap()[0];
        assert_eq!(shot.buttons.pressed, 1);
        s.device(at(6), 2, click(Released)).unwrap();
        s.device(at(6), 2, motion(5.)).unwrap();
        assert_eq!(s.row(5).unwrap()[0], shot);
        let held = s.row(6).unwrap()[0];
        assert_eq!(
            (held.buttons.held, held.buttons.released, held.deltas[0]),
            (1, 0, [5, 4])
        );
        s.device(at(7), 1, click(Released)).unwrap();
        assert_eq!(s.row(7).unwrap()[0].buttons.released, 1);
    }
}

#[test]
fn disconnect_one_pointer_keeps_another_pointer_playable() {
    use ax_core::input::Action;
    for (gone, live) in [(2, 3), (3, 2)] {
        let mut s = armed(false);
        s.device(1, 2, mouse(Pressed)).unwrap();
        s.device(2, 3, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 0), ['I', 'P']);
        s.device(at(1), gone, DeviceEvent::Removed).unwrap();
        assert_eq!(pair(&mut s, 1), ['I', 'H']);
        s.device(at(2), live, mouse(Released)).unwrap();
        assert_eq!(pair(&mut s, 2), ['I', 'R']);
        s.device(at(3), live, mouse(Pressed)).unwrap();
        assert_eq!(pair(&mut s, 3), ['I', 'P']);

        let schema = ActionSchema::new(&[
            Action {
                name: "fire",
                kind: ActionKind::Button,
            },
            Action {
                name: "look",
                kind: ActionKind::Delta,
            },
        ])
        .unwrap();
        let mut s = Seats::<u8>::local(&schema, 1, 0).unwrap();
        s.inside = true;
        s.focus(0, true, state(false, false)).unwrap();
        s.pointer.request(ax_core::game::MouseMode::Captured);
        let click = DeviceEvent::Button {
            button: 0,
            state: Pressed,
        };
        s.relative(1, live, [75, -10], [0; 2]).unwrap();
        s.device(2, gone, click.clone()).unwrap();
        assert_eq!(s.row(0).unwrap()[0].buttons.pressed, 1);
        s.relative(at(1), 2, [7, -2], [0; 2]).unwrap();
        s.relative(at(1), 3, [12, 6], [0; 2]).unwrap();
        s.device(at(1), gone, DeviceEvent::Removed).unwrap();
        assert!(s.pointer.accepts(true));
        let sample = s.row(1).unwrap()[0];
        assert_eq!(sample.buttons.released, 1);
        assert_eq!(sample.deltas[0], if live == 2 { [7, -2] } else { [12, 6] });
        s.device(at(2), live, click).unwrap();
        assert_eq!(s.row(2).unwrap()[0].buttons.pressed, 1);
        s.relative(at(3), live, [-2, 3], [0; 2]).unwrap();
        s.device(at(4), live, DeviceEvent::Removed).unwrap();
        assert_eq!(s.row(3).unwrap()[0].deltas[0], [-2, 3]);
        assert_eq!(s.row(4).unwrap()[0].buttons.released, 1);
        assert!(s.motion_sources.is_empty());
    }
}

#[test]
fn pointer_disconnect_preserves_pad_and_requires_neutral_rejoin() {
    use pads::{Reading, tests::*};
    let mut s = armed(false);
    s.pointer.request(ax_core::game::MouseMode::Captured);
    s.pad_report(0, 1, Some(Reading::default())).unwrap();
    s.device(0, 1, key(Pressed)).unwrap();
    s.device(0, 2, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 0), ['P', 'P']);
    s.device(at(1), 8, DeviceEvent::Added).unwrap();
    s.device(at(1), 8, DeviceEvent::Removed).unwrap();
    s.pad_report(
        at(1),
        1,
        Some(Reading {
            buttons: SOUTH,
            ..Default::default()
        }),
    )
    .unwrap();
    assert_eq!(pair(&mut s, 1), ['H', 'H']);
    s.device(at(2), 2, DeviceEvent::Removed).unwrap();
    assert_eq!(pair(&mut s, 2), ['H', 'H']);
    assert!(!s.pointer.accepts(true));
    s.device(at(3), 3, DeviceEvent::Added).unwrap();
    s.device(at(3), 3, mouse(Pressed)).unwrap();
    s.pad_report(at(3), 1, Some(Reading::default())).unwrap();
    assert_eq!(pair(&mut s, 3), ['H', 'R']);
    s.command(at(4), KeyCode::F8, state(true, true)).unwrap();
    s.device(at(4), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 4), ['H', 'I']);
    s.device(at(5), 3, mouse(Released)).unwrap();
    s.device(at(5), 3, mouse(Pressed)).unwrap();
    assert_eq!(pair(&mut s, 5), ['H', 'P']);
}

fn fire_and_look() -> ActionSchema {
    use ax_core::input::Action;
    ActionSchema::new(&[
        Action {
            name: "fire",
            kind: ActionKind::Button,
        },
        Action {
            name: "look",
            kind: ActionKind::Delta,
        },
    ])
    .unwrap()
}

#[test]
fn paused_cursor_crossings_route_the_first_free_click_and_motion() {
    let schema = fire_and_look();
    let boundary = |inside| {
        let device_id = DeviceId::dummy();
        if inside {
            WindowEvent::CursorEntered { device_id }
        } else {
            WindowEvent::CursorLeft { device_id }
        }
    };
    let observed = [false, true].map(|launcher| {
        [true, false].map(|inside| {
            let mut s = Seats::<u8>::local(&schema, 1, 0).unwrap();
            let up = state(false, false);
            s.focus(0, true, up).unwrap();
            s.window(Some(0), &boundary(!inside), false).unwrap();
            s.row(0).unwrap();
            s.open_menu(at(1)).unwrap();
            let pending = s.pending.len();
            s.window(None, &boundary(inside), !launcher).unwrap();
            s.window(None, &WindowEvent::Focused(true), !launcher)
                .unwrap();
            let click = |state| DeviceEvent::Button { button: 0, state };
            let motion = |delta| DeviceEvent::MouseMotion { delta };
            for event in [click(Pressed), motion((90., 40.)), click(Released)] {
                s.device(at(1), 2, event).unwrap();
            }
            assert!(!s.focused && s.pending.len() == pending);
            if launcher {
                s.resume_with(at(1), &Profile::default(), up).unwrap();
            } else {
                s.focus(at(1), true, up).unwrap();
            }
            s.device(at(1), 2, click(Pressed)).unwrap();
            s.device(at(1), 2, motion((7., -3.))).unwrap();
            let row = s.row(1).unwrap()[0];
            (row.buttons.pressed, row.deltas[0])
        })
    });
    assert_eq!(observed, [[(1, [7, 3]), (0, [0, 0])]; 2]);
}

#[test]
fn resuming_capture_consumes_the_click_and_discards_unfocused_aim() {
    use ax_core::game::MouseMode;
    use winit::event::{DeviceId, MouseButton};
    let schema = fire_and_look();
    let mut s = Seats::<u8>::local(&schema, 1, 0).unwrap();
    let up = state(false, false);
    let button = |state| DeviceEvent::Button { button: 0, state };
    let click = |state| WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    };
    s.inside = true;
    s.focus(0, true, up).unwrap();
    s.pointer.request(MouseMode::Captured);
    s.relative(1, 2, [3072, -4], [0; 2]).unwrap();
    s.focus(2, false, up).unwrap();
    s.relative(3, 2, [300, 30], [0; 2]).unwrap();
    s.pointer.request(MouseMode::Free);
    s.focus(4, true, up).unwrap();
    assert!(s.pointer.accepts(true));
    s.pointer.request(MouseMode::Captured);
    assert!(!s.pointer.accepts(true));
    s.device(5, 2, button(Pressed)).unwrap();
    s.window(Some(6), &click(Pressed), false).unwrap();
    s.relative(7, 2, [10, 30], [0; 2]).unwrap();
    s.window(Some(8), &click(Released), false).unwrap();
    s.device(9, 2, button(Released)).unwrap();
    assert_eq!(s.row(0).unwrap(), &[Sample::default()]);

    s.device(at(1), 2, button(Pressed)).unwrap();
    s.relative(at(1), 2, [-12288, 6], [0; 2]).unwrap();
    let row = &s.row(1).unwrap()[0];
    assert_eq!(row.buttons.pressed, 1);
    assert_eq!(row.deltas[0], [-12288, 6]);
    s.focus(at(2), false, up).unwrap();
    s.focus(at(2), true, up).unwrap();
    s.pointer.request(MouseMode::Confined);
    assert!(!s.pointer.accepts(true));
    s.command(at(2), KeyCode::F8, up).unwrap();
    assert!(s.pointer.accepts(true));
    assert!(!s.pointer.accepts(false));
    assert_eq!(s.row(2).unwrap()[0].buttons.released, 1);

    // Voluntary release keeps focus. A game can keep requesting either grab.
    s.device(at(3), 2, button(Pressed)).unwrap();
    assert_eq!(s.row(3).unwrap()[0].buttons.pressed, 1);
    s.relative(at(4), 2, [40, 90], [0; 2]).unwrap();
    let held = |layout: &Layout| layout.snapshot(false, |vk| vk == VK_LBUTTON);
    s.suspend_mouse(at(4), held).unwrap();
    for mode in [MouseMode::Confined, MouseMode::Captured] {
        s.pointer.request(mode);
        assert!(!s.pointer.accepts(true));
        s.relative(at(4), 2, [12, 20], [0; 2]).unwrap();
    }
    let row = &s.row(4).unwrap()[0];
    assert_eq!(row.buttons.released, 1);
    assert_eq!(row.deltas[0], [0, 0]);
    s.device(at(5), 2, button(Released)).unwrap();
    s.window(Some(at(5)), &click(Pressed), false).unwrap();
    s.device(at(5), 2, button(Pressed)).unwrap();
    s.device(at(5), 2, button(Released)).unwrap();
    s.window(Some(at(5)), &click(Released), false).unwrap();
    assert_eq!(s.row(5).unwrap(), &[Sample::default()]);
    s.device(at(6), 2, button(Pressed)).unwrap();
    assert_eq!(s.row(6).unwrap()[0].buttons.pressed, 1);

    // Resuming with a held button neither reclaims capture nor fires it.
    s.open_menu(at(7)).unwrap();
    s.window(None, &click(Pressed), true).unwrap();
    s.window(None, &click(Released), true).unwrap();
    s.focus(at(7), true, held).unwrap();
    assert!(!s.pointer.accepts(s.inside));
    assert_eq!(s.row(7).unwrap()[0].buttons.released, 1);
    s.command(at(8), KeyCode::F8, held).unwrap();
    s.device(at(8), 2, button(Pressed)).unwrap();
    assert_eq!(s.row(8).unwrap(), &[Sample::default()]);
    s.device(at(9), 2, button(Released)).unwrap();
    s.device(at(9), 2, button(Pressed)).unwrap();
    assert_eq!(s.row(9).unwrap()[0].buttons.pressed, 1);
}

#[test]
fn a_two_player_mouse_binding_must_still_have_a_route_at_five() {
    let layout = focused().layout;
    let defaults = Profile::default();
    let p2 = Target { seat: 1, action: 0 };
    assert_eq!(
        layout.controls(p2).unwrap(),
        [Control::Mouse(1), Control::Pad(0)]
    );
    let (mouse_only, _) = defaults.edit(&layout, p2, 1, None).unwrap();
    let two = Layout::for_play(&layout.schema, 2, &mouse_only).unwrap();
    assert_eq!(two.controls(p2).unwrap(), [Control::Mouse(1)]);
    assert!(matches!(Layout::for_play(&layout.schema, 5, &mouse_only),
        Err(e) if e.reason == "local_controls"));
    Layout::for_play(&ActionSchema::new(&[]).unwrap(), 5, &defaults).unwrap();
}

#[test]
fn fifth_player_shares_a_console_with_four_pads() {
    use ax_core::input::Action;
    use pads::{Reading, tests::*};
    let schema = ActionSchema::new(&["hit", "tag"].map(|name| Action {
        name,
        kind: ActionKind::Button,
    }))
    .unwrap();
    let mut s = Seats::<u8>::new(&schema, 5, 0).unwrap();
    assert_eq!(s.layout.pad_order().collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert_eq!(s.layout.device_label(0), "Keys+mouse");
    assert!(
        s.layout
            .legend(0)
            .all(|(_, controls, _)| !controls.contains("Pad"))
    );
    s.focus(0, true, |_| unreachable!()).unwrap();
    s.command(0, KeyCode::F8, state(false, false)).unwrap();
    s.inside = true;
    for seat in 1..5 {
        s.pad_report(0, seat, Some(Reading::default())).unwrap();
    }
    for seat in 1..5 {
        s.pad_report(
            1,
            seat,
            Some(Reading {
                buttons: SOUTH,
                ..Default::default()
            }),
        )
        .unwrap();
    }
    s.device(2, 1, key(Pressed)).unwrap();
    s.device(3, 2, mouse(Pressed)).unwrap();
    let samples = s.row(0).unwrap();
    assert_eq!(
        samples.iter().map(|v| v.buttons.held).collect::<Vec<_>>(),
        [3, 1, 1, 1, 1]
    );
    assert!(matches!(Seats::<u8>::new(&schema, 6, 0), Err(e) if e.reason == "local_capacity"));

    let trigger = ActionSchema::new(&[Action {
        name: "gas",
        kind: ActionKind::Scalar,
    }])
    .unwrap();
    Seats::<u8>::new(&trigger, 4, 0).unwrap();
    assert!(matches!(Seats::<u8>::new(&trigger, 5, 0), Err(e) if e.reason == "local_capacity"));
}

#[test]
fn four_players_lose_and_regain_only_their_own_controls() {
    use ActionKind::*;
    use ax_core::input::Action;
    use pads::{Reading, tests::*};
    let schema = ActionSchema::new(
        &[
            ("drive", Vector),
            ("aim", Vector),
            ("fire", Button),
            ("mine", Button),
            ("throttle", Scalar),
            ("look", Delta),
            ("zoom", Delta),
        ]
        .map(|(name, kind)| Action { name, kind }),
    )
    .unwrap();
    let mut s = Seats::<u8>::new(&schema, 4, 0).unwrap();
    let up = state(false, false);
    s.focus(0, true, |_| unreachable!()).unwrap();
    s.command(0, KeyCode::F8, up).unwrap();
    s.inside = true;
    let neutral = Some(Reading::default());
    for seat in 1..4 {
        s.pad_report(0, seat, neutral).unwrap();
    }
    let fire = Some(Reading {
        buttons: SOUTH,
        sticks: [[0.; 2], [0., 1.]],
        triggers: [1., 0.],
    });
    s.device(1, 1, physical(KeyCode::KeyW, Pressed)).unwrap();
    s.device(2, 2, DeviceEvent::MouseMotion { delta: (23., -51.) })
        .unwrap();
    s.device(
        3,
        2,
        DeviceEvent::MouseWheel {
            delta: MouseScrollDelta::LineDelta(-1., 2.),
        },
    )
    .unwrap();
    s.device(4, 2, mouse(Pressed)).unwrap();
    s.pad_report(5, 1, fire).unwrap();
    s.pad_report(
        6,
        2,
        Some(Reading {
            buttons: EAST,
            ..Default::default()
        }),
    )
    .unwrap();
    s.pad_report(
        7,
        3,
        Some(Reading {
            sticks: [[-1., 0.], [0.; 2]],
            ..Default::default()
        }),
    )
    .unwrap();
    let row = s.row(0).unwrap();
    assert_eq!(row[0].vectors, [[0, 32767], [0, 0]]);
    assert_eq!(row[0].deltas, [[23, 51], [-120, 240]]);
    assert_eq!(row[1].vectors, [[0, 0], [0, 32767]]);
    assert_eq!(row[1].scalars, [65535, 0]);
    assert_eq!(row[3].vectors, [[-32767, 0], [0, 0]]);
    assert_eq!(
        row.iter().map(|v| v.buttons.held).collect::<Vec<_>>(),
        [2, 1, 2, 0]
    );
    s.pad_report(at(1), 1, None).unwrap();
    let row = s.row(1).unwrap();
    assert_eq!(row[0].deltas, [[0; 2]; 2]);
    assert_eq!(row[1].buttons.released, 1);
    assert_eq!(row[1].vectors, [[0; 2]; 2]);
    assert_eq!(row[2].buttons.held, 2);
    assert_eq!(row[3].vectors[0][0], -32767);
    s.pad_report(at(2), 1, fire).unwrap();
    assert_eq!(s.row(2).unwrap()[1], Sample::default());
    s.pad_report(at(3), 1, neutral).unwrap();
    s.pad_report(at(3) + 1, 1, fire).unwrap();
    assert_eq!(s.row(3).unwrap()[1].buttons.pressed, 1);
    s.focus(at(4), false, |_| unreachable!()).unwrap();
    assert_eq!(s.row(4).unwrap()[1].buttons.released, 1);
    s.focus(at(5), true, up).unwrap();
    s.pad_report(at(5), 1, fire).unwrap();
    assert_eq!(s.row(5).unwrap(), &[Sample::default(); 4]);
}

#[test]
fn a_pad_request_survives_losing_focus_before_the_first_poll() {
    let schema = ActionSchema::new(&[]).unwrap();
    let mut seats = Seats::<u8>::local(&schema, 1, 0).unwrap();
    let neutral = |layout: &Layout| layout.snapshot(false, |_| false);
    seats.focus(0, true, neutral).unwrap();
    // Full screen can take focus away and give it back before play polls pads.
    seats.focus(1, false, neutral).unwrap();
    seats.poll_pads(2).unwrap();
    seats.focus(3, true, neutral).unwrap();
    assert!(seats.join_pads);
    seats.poll_pads(4).unwrap();
    assert!(!seats.join_pads);
}
