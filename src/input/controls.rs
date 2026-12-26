//! Portable control names for cartridge suggestions. A player profile uses
//! host controls, never these names as input samples.
use winit::keyboard::KeyCode::{self, *};

pub const DIRECTIONS: [[KeyCode; 4]; 2] = [
    [KeyA, KeyD, KeyS, KeyW],
    [ArrowLeft, ArrowRight, ArrowDown, ArrowUp],
];
pub const MOUSE: [&str; 5] = ["Left", "Right", "Middle", "Side1", "Side2"];
pub const PAD: [&str; 16] = [
    "South", "East", "West", "North", "LB", "RB", "L3", "R3", "D-up", "D-down", "D-left",
    "D-right", "Menu", "View", "LT", "RT",
];

// Physical positions. Console uses the active layout to label them.
#[rustfmt::skip]
const KEYS: &[(&str, KeyCode)] = &[
    ("A", KeyA), ("B", KeyB), ("C", KeyC), ("D", KeyD), ("E", KeyE),
    ("F", KeyF), ("G", KeyG), ("H", KeyH), ("I", KeyI), ("J", KeyJ),
    ("K", KeyK), ("L", KeyL), ("M", KeyM), ("N", KeyN), ("O", KeyO),
    ("P", KeyP), ("Q", KeyQ), ("R", KeyR), ("S", KeyS), ("T", KeyT),
    ("U", KeyU), ("V", KeyV), ("W", KeyW), ("X", KeyX), ("Y", KeyY),
    ("Z", KeyZ),
    ("1", Digit1), ("2", Digit2), ("3", Digit3), ("4", Digit4), ("5", Digit5),
    ("6", Digit6), ("7", Digit7), ("8", Digit8), ("9", Digit9), ("0", Digit0),
    ("Space", Space), ("Tab", Tab), ("Enter", Enter), ("ShiftLeft", ShiftLeft), ("ShiftRight", ShiftRight),
    ("ArrowUp", ArrowUp), ("ArrowDown", ArrowDown), ("ArrowLeft", ArrowLeft), ("ArrowRight", ArrowRight),
    ("Comma", Comma), ("Period", Period), ("Slash", Slash), ("Backslash", Backslash), ("Semicolon", Semicolon),
    ("Quote", Quote), ("BracketLeft", BracketLeft), ("BracketRight", BracketRight), ("Minus", Minus), ("Equal", Equal),
    ("Backquote", Backquote), ("Home", Home), ("End", End), ("PageUp", PageUp), ("PageDown", PageDown),
    ("Insert", Insert), ("Delete", Delete), ("F1", F1), ("F3", F3), ("F4", F4), ("F6", F6), ("F7", F7), ("F12", F12),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ButtonDefaults {
    pub key: Option<KeyCode>,
    pub mouse: Option<u8>,
    pub pad: Option<u8>,
}

impl ButtonDefaults {
    pub(crate) fn parse(key: &str, mouse: &str, pad: &str) -> Result<Self, &'static str> {
        let find = |names: &[&str], value: &str, err| {
            if value.is_empty() {
                Ok(None)
            } else {
                names
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(value))
                    .map(|i| Some(i as u8))
                    .ok_or(err)
            }
        };
        Ok(Self {
            key: if key.is_empty() {
                None
            } else {
                Some(
                    KEYS.iter()
                        .find(|(s, _)| s.eq_ignore_ascii_case(key))
                        .ok_or("unknown or reserved key")?
                        .1,
                )
            },
            mouse: find(&MOUSE, mouse, "unknown mouse button")?,
            pad: find(&PAD, pad, "unknown gamepad button")?,
        })
    }

    pub(crate) fn check(
        self,
        kind: super::ActionKind,
        vectors: usize,
        previous: impl Iterator<Item = Self>,
    ) -> Result<(), &'static str> {
        if self == Self::default() {
            return Ok(());
        }
        if kind != super::ActionKind::Button {
            return Err("only button actions have button defaults");
        }
        if self.key.is_some_and(|key| {
            DIRECTIONS
                .iter()
                .take(vectors)
                .any(|set| set.contains(&key))
        }) {
            return Err("key reserved for a movement vector");
        }
        for other in previous {
            if self.key.is_some() && self.key == other.key
                || self.mouse.is_some() && self.mouse == other.mouse
                || self.pad.is_some() && self.pad == other.pad
            {
                return Err("two actions claim the same default control");
            }
        }
        Ok(())
    }
}
