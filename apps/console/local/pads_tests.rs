//! Generated controller events only. No device is opened.
use super::super::{Layout, Seats};
use super::*;
use ax_core::input::{Action, ActionKind, ActionSchema};
use std::collections::VecDeque;

pub(crate) const SOUTH: u16 = 1;
pub(crate) const EAST: u16 = 1 << 1;
pub(crate) const WEST: u16 = 1 << 2;
pub(crate) const MENU: u16 = 1 << 12;
pub(crate) const VIEW: u16 = 1 << 13;
const D_UP: u16 = 1 << 8;
const D_DOWN: u16 = 1 << 9;

enum Change {
    Connect,
    Disconnect,
    Buttons(u16),
}

// Same contract as gilrs: each event updates the state, and a returning
// controller gets its old slot.
#[derive(Default)]
struct Queue {
    events: VecDeque<Change>,
    pad: Option<Reading>,
    connections: Connections,
}

impl Queue {
    fn with(events: impl IntoIterator<Item = Change>) -> Self {
        let mut queue = Self::default();
        queue.events.extend(events);
        queue
    }
}

impl Source for Queue {
    fn next(&mut self) -> Option<(PadId, Reading)> {
        loop {
            match self.events.pop_front()? {
                Change::Connect => {
                    self.connections.changed(0);
                    self.pad = Some(Reading::default());
                }
                Change::Disconnect => {
                    self.connections.changed(0);
                    self.pad = None;
                }
                Change::Buttons(buttons) => {
                    let pad = self.pad.as_mut()?;
                    pad.buttons = buttons;
                    return Some((self.connections.id(0), *pad));
                }
            }
        }
    }

    fn connected(&self) -> Vec<(PadId, Reading)> {
        self.pad
            .map(|r| (self.connections.id(0), r))
            .into_iter()
            .collect()
    }
}

const MS: u64 = 1_000_000;

fn joined() -> (Seats<u8>, Queue) {
    let schema = ActionSchema::new(&[Action {
        name: "fire",
        kind: ActionKind::Button,
    }])
    .unwrap();
    let mut seats = Seats::<u8>::local(&schema, 1, 0).unwrap();
    seats
        .focus(0, true, |layout: &Layout| layout.snapshot(false, |_| false))
        .unwrap();
    let mut queue = Queue::with([Change::Connect]);
    seats.update_pads(0, true, &mut queue).unwrap();
    assert!(seats.pads[0].joined());
    let row = seats.row(0).unwrap()[0];
    assert_eq!((row.buttons.pressed, row.buttons.held), (0, 0));
    (seats, queue)
}

#[test]
fn a_tap_between_polls_keeps_both_edges() {
    let at = |tick| ax_core::scheduler::tick_deadline_ns(tick);
    let edges = |polls: &[&[u16]]| {
        let (mut seats, mut queue) = joined();
        for (i, poll) in polls.iter().enumerate() {
            queue
                .events
                .extend(poll.iter().map(|&b| Change::Buttons(b)));
            let ns = at(0) + (i as u64 + 1) * MS;
            seats.update_pads(ns, false, &mut queue).unwrap();
        }
        let buttons = seats.row(1).unwrap()[0].buttons;
        (buttons.pressed, buttons.released, buttons.held)
    };
    assert_eq!(edges(&[&[SOUTH], &[0]]), (1, 1, 0));
    assert_eq!(edges(&[&[SOUTH, 0]]), (1, 1, 0));
    assert_eq!(edges(&[&[]]), (0, 0, 0));
}

#[test]
fn reconnecting_in_the_same_slot_needs_f8_and_neutral() {
    let at = |tick| ax_core::scheduler::tick_deadline_ns(tick);
    let (mut seats, mut queue) = joined();
    queue
        .events
        .extend([Change::Disconnect, Change::Connect, Change::Buttons(SOUTH)]);
    seats.update_pads(at(0) + MS, false, &mut queue).unwrap();
    assert!(!seats.pads[0].joined());
    let fired = |seats: &mut Seats<u8>, tick| seats.row(tick).unwrap()[0].buttons.pressed;
    assert_eq!(fired(&mut seats, 1), 0);

    // Rejoining while the button is still down doesn't fire either.
    seats.update_pads(at(1) + MS, true, &mut queue).unwrap();
    assert!(seats.pads[0].joined());
    assert_eq!(fired(&mut seats, 2), 0);
    queue
        .events
        .extend([Change::Buttons(0), Change::Buttons(SOUTH)]);
    seats.update_pads(at(2) + MS, false, &mut queue).unwrap();
    assert_eq!(fired(&mut seats, 3), 1);
}

#[test]
fn navigation_waits_for_neutral_and_consumes_each_press() {
    fn press(capture: &mut ButtonCapture, buttons: u16) -> Option<&'static str> {
        let i = capture.read(Reading {
            buttons,
            ..Default::default()
        })?;
        capture.navigate(i)
    }
    let mut capture = ButtonCapture::default();
    assert_eq!(press(&mut capture, D_UP), None);
    assert_eq!(press(&mut capture, 0), None);
    assert_eq!(press(&mut capture, D_UP), Some("Up"));
    assert_eq!(press(&mut capture, D_UP), None);
    assert_eq!(press(&mut capture, D_DOWN), None);
    assert_eq!(press(&mut capture, SOUTH), None);
    assert_eq!(press(&mut capture, 0), None);
    assert_eq!(press(&mut capture, SOUTH), Some("Enter"));
    assert_eq!(press(&mut capture, 0), None);
    assert_eq!(press(&mut capture, EAST), Some("Escape"));
    assert_eq!(press(&mut capture, 0), None);
    assert_eq!(press(&mut capture, D_DOWN), Some("Down"));
}

#[test]
fn a_menu_tap_between_polls_counts_and_a_new_connection_starts_neutral() {
    let mut capture = ButtonCapture::default();
    let mut queue = Queue::with([Change::Connect]);
    let mut take = |queue: &mut Queue, events: &mut dyn Iterator<Item = Change>| {
        queue.events.extend(events);
        capture.take(queue, |list| list.first().copied()).is_some()
    };
    assert!(!take(&mut queue, &mut std::iter::empty()));
    let mut tap = [Change::Buttons(SOUTH), Change::Buttons(0)].into_iter();
    assert!(take(&mut queue, &mut tap));
    let mut returned = [Change::Disconnect, Change::Connect, Change::Buttons(SOUTH)].into_iter();
    assert!(!take(&mut queue, &mut returned));
}
