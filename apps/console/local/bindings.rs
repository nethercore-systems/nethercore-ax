//! Per-cartridge button preferences for the local desktop. A control set
//! follows its player even when a different peer hosts the same game.
use super::{ActionKind, ActionSchema, Button, Layout, layout, pads};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use winit::{
    keyboard::{KeyCode, PhysicalKey},
    platform::scancode::PhysicalKeyExtScancode,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Control {
    Key(u16),
    Mouse(u8),
    Pad(u8),
}

impl Control {
    pub fn keyboard(code: KeyCode) -> Option<Self> {
        use KeyCode::*;
        if matches!(code, Escape | Backspace | F2 | F5 | F8 | F9 | F10 | F11)
            || super::SHORTCUTS.iter().any(|(k, _)| code == *k)
        {
            return None;
        }
        let scan = u16::try_from(code.to_scancode()?).ok()?;
        (scan != 0
            && PhysicalKey::from_scancode(scan.into()) == code
            && layout::virtual_key(code) != 0)
            .then_some(Self::Key(scan))
    }

    pub(super) fn code(self) -> Option<KeyCode> {
        if let Self::Key(scan) = self
            && let PhysicalKey::Code(code) = PhysicalKey::from_scancode(scan.into())
        {
            Some(code)
        } else {
            None
        }
    }

    fn supported(self) -> bool {
        match self {
            Self::Key(_) => self.code().is_some_and(|k| Self::keyboard(k) == Some(self)),
            Self::Mouse(i) => i < 5,
            Self::Pad(i) => pads::button(i.into()).is_some(),
        }
    }

    pub(super) fn button(self, seat: usize) -> Button {
        match self {
            Self::Key(control) => Button { device: 0, control },
            Self::Mouse(i) => Button {
                device: 1,
                control: i.into(),
            },
            Self::Pad(i) => Button {
                device: pads::device(seat),
                control: pads::button(i.into()).unwrap().0,
            },
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Key(_) => layout::label(self.code().unwrap()),
            Self::Mouse(i) => format!("{} mouse", ax_core::input::controls::MOUSE[i as usize]),
            Self::Pad(i) => format!("Pad {}", pads::button(i.into()).unwrap().1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub seat: usize,
    pub action: usize,
}

// Override individual controls, never a snapshot of the entire layout.
// E.g. changing Space in solo must not pin the default mouse to player one
// when a second local player joins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Assignment {
    seat: usize,
    control: Control,
    action: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Profile(Vec<Assignment>);

impl Profile {
    pub fn valid(&self, schema: &ActionSchema) -> bool {
        let actions = schema
            .declarations()
            .iter()
            .filter(|(_, k)| *k == ActionKind::Button)
            .count();
        let mut used = BTreeSet::new();
        let mut active = BTreeSet::new();
        self.0.iter().all(|a| {
            a.seat < ax_core::input::MAX_SLOTS
                && a.action.is_none_or(|i| i < actions)
                && a.control.supported()
                && !a
                    .control
                    .code()
                    .is_some_and(|k| layout::direction(schema, k))
                && used.insert((a.seat, a.control.button(a.seat)))
                && (a.action.is_none() || active.insert(a.control.button(a.seat)))
        })
    }

    // An active binding claims a physical button. A removal silences only
    // this player, since e.g. the mouse moves to P2 when joining locally.
    pub(super) fn apply(&self, sets: &mut [Vec<Vec<Control>>]) -> Vec<(usize, Button)> {
        let mut displaced = Vec::new();
        if self.0.is_empty() {
            return displaced;
        }
        let mut active = std::collections::BTreeMap::new();
        let mut removed = BTreeSet::new();
        for a in self.0.iter().filter(|a| a.seat < sets.len()) {
            let button = a.control.button(a.seat);
            if a.action.is_some() {
                active.insert(button, a.seat);
            } else {
                removed.insert((a.seat, button));
            }
        }
        for (seat, set) in sets.iter_mut().enumerate() {
            for row in set {
                row.retain(|c| {
                    let button = c.button(seat);
                    if let Some(&owner) = active.get(&button) {
                        if owner != seat {
                            displaced.push((seat, button));
                        }
                        return false;
                    }
                    !removed.contains(&(seat, button))
                });
            }
        }
        for a in &self.0 {
            if let Some(set) = sets.get_mut(a.seat)
                && let Some(i) = a.action
            {
                let row = &mut set[i];
                row.push(a.control);
                row.sort_by_key(|c| c.button(a.seat).device);
            }
        }
        displaced
    }

    pub fn reset(&mut self, seat: usize, layout: &Layout) {
        self.0.retain(|a| {
            a.seat != seat
                && (a.action.is_none()
                    || !layout.displaced.contains(&(seat, a.control.button(a.seat))))
        });
    }

    pub fn changed(&self, seat: usize) -> bool {
        self.0.iter().any(|a| a.seat == seat)
    }

    // Only active players can consent to moving a binding. Check both
    // assignments in a swap, including the displaced solo default.
    fn assign(
        &mut self,
        layout: &Layout,
        seat: usize,
        control: Control,
        action: Option<usize>,
    ) -> Result<(), &'static str> {
        let id = control.button(seat);
        if action.is_some()
            && self.0.iter().any(|a| {
                a.action.is_some() && a.seat >= layout.seats() && a.control.button(a.seat) == id
            })
        {
            return Err("That control belongs to another local player.");
        }
        self.0.retain(|a| {
            a.control.button(a.seat) != id
                || (a.seat != seat && (a.action.is_none() || action.is_none()))
        });
        self.0.push(Assignment {
            seat,
            control,
            action,
        });
        Ok(())
    }

    /// A conflicting proposal requires confirmation before saving either change.
    pub fn edit(
        &self,
        layout: &Layout,
        target: Target,
        index: usize,
        control: Option<Control>,
    ) -> Result<(Self, Option<Target>), &'static str> {
        let buttons = layout.controls(target).ok_or("Unknown action.")?;
        if index > buttons.len() || control.is_some_and(|c| !c.supported()) {
            return Err("Choose a supported control.");
        }
        let previous = buttons.get(index).copied();
        if previous == control || control.is_some_and(|c| buttons.contains(&c)) {
            return Err("Already assigned to this action.");
        }
        let mut edited = self.clone();
        let mut conflict = None;
        if let Some(new) = control {
            if new
                .code()
                .is_some_and(|k| layout::direction(&layout.schema, k))
            {
                return Err("Reserved for movement. Choose another key.");
            }
            conflict = layout.find(target.seat, new);
            edited.assign(layout, target.seat, new, Some(target.action))?;
        }
        if let Some(old) = previous {
            if let Some(other) = conflict {
                if other.seat != target.seat && matches!(old, Control::Pad(_)) {
                    return Err(
                        "Different players' pads cannot be swapped. Add a binding instead.",
                    );
                }
                edited.assign(layout, other.seat, old, Some(other.action))?;
            } else {
                edited.assign(layout, target.seat, old, None)?;
            }
        }
        Ok((edited, conflict))
    }
}
