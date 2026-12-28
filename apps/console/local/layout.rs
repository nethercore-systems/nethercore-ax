//! Physical defaults for the desktop host. Indices are per action kind, in
//! declaration order. Only the resulting action samples enter the game.
#[cfg(not(windows))]
use super::held::{VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2};
use super::{ActionKind, ActionSchema, Button, Control, Profile, Source, Target, pads};
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
    VK_XBUTTON2,
};
use winit::{keyboard::KeyCode, platform::scancode::PhysicalKeyExtScancode};

use KeyCode::{
    Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, KeyC, KeyE, KeyF, KeyG, KeyQ, KeyR, KeyT, KeyX,
    KeyZ, Space,
};
use ax_core::input::controls::DIRECTIONS;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
const KEYS: [KeyCode; 16] = [
    Space, KeyE, KeyQ, KeyF, KeyR, KeyC, KeyZ, KeyX, KeyT, KeyG, Digit1, Digit2, Digit3, Digit4,
    Digit5, Digit6,
];
// An author can suggest just one binding. Move any displaced default to
// the newly free position, leaving other buttons playable. The cartridge
// reader already guarantees that explicit suggestions are unique.
fn suggest<T: Copy + Eq>(buttons: &mut [Option<T>], i: usize, suggestion: Option<T>) {
    if let Some(value) = suggestion {
        if let Some(j) = buttons.iter().position(|v| *v == Some(value)) {
            buttons.swap(i, j);
        } else {
            buttons[i] = Some(value);
        }
    }
}

// winit raw button numbers, in binding order for the split mouse seat.
const MOUSE: [u32; 5] = [1, 0, 2, 3, 4];
pub(super) const RIGHT: Button = Button {
    device: 1,
    control: 1,
};

fn key(code: KeyCode) -> Button {
    Button {
        device: 0,
        control: code.to_scancode().expect("physical key with a scan code") as u16,
    }
}

/// Linux tracks held keys by scan code, so the key id is the scan code.
#[cfg(not(windows))]
pub(super) fn virtual_key(code: KeyCode) -> u16 {
    key(code).control
}

#[cfg(windows)]
pub(super) fn virtual_key(code: KeyCode) -> u16 {
    // SAFETY: a physical scan code in the active keyboard layout. Preserve
    // the extended prefix (notably for the arrows) when resolving the key.
    unsafe { MapVirtualKeyW(key(code).control.into(), MAPVK_VSC_TO_VK_EX) as u16 }
}

pub(super) struct Snapshot {
    pub keys: Vec<(Button, bool)>,
    pub mouse: Vec<(Button, bool)>,
}

pub(super) fn direction(schema: &ActionSchema, key: KeyCode) -> bool {
    let count = schema
        .declarations()
        .iter()
        .filter(|(_, kind)| *kind == ActionKind::Vector)
        .count();
    DIRECTIONS[..count].iter().any(|keys| keys.contains(&key))
}

type Labels = BTreeMap<u8, BTreeMap<Box<str>, Vec<String>>>;

// Prompts describe the latest local controls. A stalled sampler may
// still be finishing an F2 handoff from a previous layout.
struct Prompts {
    normal: Labels,
    handoff: Option<Labels>,
    shared: Rc<Cell<bool>>,
}

impl ax_core::game::BindingLabels for Prompts {
    fn label(&self, slot: u8, action: &str, index: usize) -> Option<&str> {
        let labels = if self.shared.get() {
            self.handoff.as_ref().unwrap_or(&self.normal)
        } else {
            &self.normal
        };
        Some(labels.get(&slot)?.get(action)?.get(index)?.as_str())
    }
}

pub(crate) struct Layout {
    pub schema: ActionSchema,
    pub single: bool,
    pub transfer: bool,
    pub deltas: bool,
    vectors: usize,
    triggers: bool,
    keys: Vec<KeyCode>,
    mouse: [bool; 5],
    // One effective mapping owns the guide, device snapshots and every sampler.
    sets: Vec<Vec<Vec<Control>>>,
    pub(super) displaced: Vec<(usize, Button)>,
    summary: String,
}

impl Layout {
    // Controls may show an incomplete mapping so a player can repair it.
    // Admission and device setup must agree on what can actually be played.
    pub fn for_play(schema: &ActionSchema, slots: usize, profile: &Profile) -> crate::Result<Self> {
        let limit = crate::input::local_limit(schema);
        if slots > limit {
            return Err(crate::input::local_capacity(limit));
        }
        let layout = Self::with_profile(schema, slots, profile);
        if slots > crate::input::GAMEPADS && !schema.declarations().is_empty() {
            // The split mouse no longer belongs to P2. Check the actual
            // routes, since a smaller group's profile can now leave a seat
            // empty even though it doesn't require a pad.
            if !(0..slots).any(|seat| layout.desktop(seat))
                || (0..slots).any(|seat| layout.bindings(seat, false).is_empty())
            {
                return Err(crate::Failure::input("local_controls", "seats"));
            }
        }
        Ok(layout)
    }

    pub fn with_profile(schema: &ActionSchema, slots: usize, profile: &Profile) -> Self {
        let actions = schema.declarations();
        let count = |kind| actions.iter().filter(|(_, k)| *k == kind).count();
        let buttons = count(ActionKind::Button);
        let vectors = count(ActionKind::Vector);
        let single = buttons == 1 && actions.len() == 1;
        // With four pads and a fifth player, leave the whole desktop together.
        let split = (2..=crate::input::GAMEPADS).contains(&slots)
            && actions.len() == buttons
            && (1..=MOUSE.len()).contains(&buttons);
        let mut keys: Vec<_> = (0..buttons).map(|i| KEYS.get(i).copied()).collect();
        let mut mouse: Vec<_> = (0..buttons)
            .map(|i| {
                if split {
                    MOUSE.get(i).map(|&raw| raw as u8)
                } else {
                    (!single && i < MOUSE.len()).then_some(i as u8)
                }
            })
            .collect();
        let mut pad: Vec<_> = (0..buttons)
            .map(|i| pads::button(i).map(|_| i as u8))
            .collect();
        for (i, defaults) in schema.button_defaults().enumerate() {
            suggest(
                &mut keys,
                i,
                defaults.key.filter(|&k| Control::keyboard(k).is_some()),
            );
            suggest(&mut mouse, i, defaults.mouse);
            suggest(&mut pad, i, defaults.pad);
        }
        let mut sets: Vec<_> = (0..slots)
            .map(|seat| {
                (0..buttons)
                    .map(|i| {
                        let mut controls = Vec::new();
                        if seat == 0
                            && let Some(code) = keys[i]
                        {
                            controls.push(Control::Key(key(code).control));
                        }
                        if seat == usize::from(split)
                            && let Some(button) = mouse[i]
                        {
                            controls.push(Control::Mouse(button));
                        }
                        if let Some(button) = pad[i] {
                            controls.push(Control::Pad(button));
                        }
                        controls
                    })
                    .collect()
            })
            .collect();
        let displaced = profile.apply(&mut sets);
        let mut keys: Vec<_> = DIRECTIONS[..vectors].iter().flatten().copied().collect();
        let mut mouse = [false; 5];
        for c in sets.iter().flatten().flatten() {
            if let Some(k) = c.code() {
                keys.push(k);
            }
            if let Control::Mouse(i) = *c {
                mouse[i as usize] = true;
            }
        }
        let mut parts: Vec<_> = (0..vectors).map(direction_label).collect();
        let mut first = Vec::new();
        for row in &sets[0] {
            if let Some(&c) = row.first() {
                first.push(c.label());
            }
        }
        if !first.is_empty() {
            parts.push(first.join("/"));
        }
        if sets[0].iter().any(Vec::is_empty) {
            parts.push("| unbound buttons".into());
        }
        if count(ActionKind::Scalar) > 0 {
            parts.push("pad triggers".into());
        }
        let mut layout = Self {
            schema: schema.clone(),
            single: single
                && !profile.changed(0)
                && !profile.changed(1)
                && sets[0][0] == [Control::Key(key(Space).control), Control::Pad(0)]
                && (!split || sets[1][0] == [Control::Mouse(1), Control::Pad(0)]),
            transfer: single && split && sets[1][0].contains(&Control::Mouse(1)),
            deltas: count(ActionKind::Delta) != 0,
            vectors,
            triggers: count(ActionKind::Scalar) != 0,
            keys,
            mouse,
            sets,
            displaced,
            summary: parts.join(" "),
        };
        // Only expose effective bindings. A pad alternative saved for a
        // smaller gathering stays in the profile when all pads are taken.
        if slots > crate::input::GAMEPADS
            && let Some(seat) = (0..slots).rev().find(|&s| layout.desktop(s))
        {
            for row in &mut layout.sets[seat] {
                row.retain(|c| !matches!(c, Control::Pad(_)));
            }
        }
        layout
    }

    pub fn controls(&self, row: Target) -> Option<&[Control]> {
        self.sets.get(row.seat)?.get(row.action).map(Vec::as_slice)
    }

    pub fn reclaims(&self, seat: usize) -> bool {
        self.displaced.iter().any(|&(i, _)| i == seat)
    }

    pub fn seats(&self) -> usize {
        self.sets.len()
    }

    pub(super) fn find(&self, for_seat: usize, new: Control) -> Option<Target> {
        let button = new.button(for_seat);
        for (seat, set) in self.sets.iter().enumerate() {
            for (action, controls) in set.iter().enumerate() {
                if controls.iter().any(|c| c.button(seat) == button) {
                    return Some(Target { seat, action });
                }
            }
        }
        None
    }

    pub fn desktop(&self, seat: usize) -> bool {
        !self.triggers
            && (seat == 0 || (self.vectors == 0 && !self.sets[seat].is_empty()))
            && self.sets[seat]
                .iter()
                .all(|cs| cs.is_empty() || cs.iter().any(|c| !matches!(c, Control::Pad(_))))
    }

    pub fn pad_order(&self) -> impl Iterator<Item = usize> + '_ {
        [false, true]
            .into_iter()
            .flat_map(move |desktop| {
                (0..self.sets.len()).filter(move |&seat| self.desktop(seat) == desktop)
            })
            .take(crate::input::GAMEPADS)
    }

    pub fn keyboard_enabled(&self) -> bool {
        !self.keys.is_empty()
    }

    pub fn mouse_enabled(&self) -> bool {
        self.deltas || self.mouse.contains(&true)
    }

    pub fn keyboard(&self, code: KeyCode) -> Option<Button> {
        self.keys.contains(&code).then(|| key(code))
    }

    pub fn mouse(&self, raw: u32) -> Option<Button> {
        self.mouse
            .get(raw as usize)
            .copied()
            .filter(|&used| used)
            .map(|_| Button {
                device: 1,
                control: raw as u16,
            })
    }

    pub(super) fn snapshot(&self, swapped: bool, down: impl Fn(u16) -> bool) -> Snapshot {
        let mut mouse = [VK_RBUTTON, VK_LBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
        if swapped {
            mouse.swap(0, 1);
        }
        Snapshot {
            keys: self
                .keys
                .iter()
                .copied()
                .map(|k| (key(k), down(virtual_key(k))))
                .collect(),
            mouse: MOUSE
                .into_iter()
                .zip(mouse)
                .filter_map(|(raw, vk)| self.mouse(raw).map(|b| (b, down(vk))))
                .collect(),
        }
    }

    pub fn summary(&self, shared: bool, second: u8) -> String {
        let mut summary = self.summary.clone();
        if self.transfer {
            if shared {
                summary.push_str(" and right mouse (F2)");
            } else {
                summary.push_str(&format!(" | P{second} right mouse (F2)"));
            }
        } else if self
            .sets
            .get(1)
            .is_some_and(|set| set.iter().flatten().any(|c| matches!(c, Control::Mouse(_))))
        {
            summary.push_str(&format!(" | P{second} mouse"));
        } else if self.mouse_enabled() {
            summary.push_str(" | mouse");
        }
        summary
    }

    pub fn device_label(&self, seat: usize) -> String {
        let pad = self
            .pad_order()
            .position(|i| i == seat)
            .map(|i| i as u32 + 1);
        self.assigned_label(seat, pad)
    }

    pub fn assigned_label(&self, seat: usize, pad: Option<u32>) -> String {
        let set = &self.sets[seat];
        let keys =
            (seat == 0 && self.vectors > 0) || set.iter().flatten().any(|c| c.code().is_some());
        let mouse = (seat == 0 && self.deltas)
            || set.iter().flatten().any(|c| matches!(c, Control::Mouse(_)));
        let desktop = match (keys, mouse) {
            (true, true) => "Keys+mouse",
            (true, false) => "Keys",
            (false, true) => "Mouse",
            _ => "",
        };
        match pad {
            Some(i) if desktop.is_empty() => format!("Pad {i}"),
            Some(i) => format!("{desktop} / Pad {i}"),
            None if desktop.is_empty() => "No device".into(),
            None => desktop.into(),
        }
    }

    fn button_controls(
        &self,
        seat: usize,
        i: usize,
        shared: bool,
    ) -> impl Iterator<Item = Control> + '_ {
        self.sets[seat][i]
            .iter()
            .copied()
            .filter(move |&c| !(shared && c.button(seat) == RIGHT))
            .chain((shared && seat == 0).then_some(Control::Mouse(1)))
    }

    fn labels(&self, seat: usize, kind: ActionKind, i: usize, shared: bool) -> Vec<String> {
        match kind {
            ActionKind::Button => self
                .button_controls(seat, i, shared)
                .map(Control::label)
                .collect(),
            ActionKind::Scalar => vec![["Pad LT", "Pad RT"][i].into()],
            ActionKind::Vector => {
                let mut names = Vec::new();
                if seat == 0 {
                    names.push(direction_label(i));
                }
                if self.pad_order().any(|s| s == seat) {
                    names.push(format!("Pad {} stick", ["L", "R"][i]));
                }
                names
            }
            ActionKind::Delta if seat == 0 => vec![["Mouse motion", "Mouse wheel"][i].into()],
            ActionKind::Delta => Vec::new(),
        }
    }

    pub(super) fn prompts(
        &self,
        players: &[usize],
        slots: &[u8],
        shared: Rc<Cell<bool>>,
    ) -> Rc<dyn ax_core::game::BindingLabels> {
        let collect = |handoff| {
            players
                .iter()
                .enumerate()
                .map(|(seat, &player)| {
                    let rows = self
                        .schema
                        .declarations()
                        .iter()
                        .map(|(name, kind)| {
                            let (_, i) = self.schema.lookup(name).unwrap();
                            (name.clone(), self.labels(seat, *kind, i, handoff))
                        })
                        .collect();
                    (slots[player], rows)
                })
                .collect()
        };
        Rc::new(Prompts {
            normal: collect(false),
            handoff: self.transfer.then(|| collect(true)),
            shared,
        })
    }

    pub fn legend(
        &self,
        seat: usize,
    ) -> impl Iterator<Item = (String, String, Option<usize>)> + '_ {
        self.schema.declarations().iter().map(move |(name, kind)| {
            let i = self.schema.lookup(name).unwrap().1;
            let name: String = name
                .chars()
                .take(22)
                .map(|c| {
                    if c.is_ascii_graphic() || c == ' ' {
                        c
                    } else {
                        '?'
                    }
                })
                .collect();
            let labels = self.labels(seat, *kind, i, false);
            let controls = match kind {
                ActionKind::Delta if labels.is_empty() => "No local mouse".into(),
                ActionKind::Vector => labels.join("   "),
                _ if labels.is_empty() => "Unbound".into(),
                _ => labels.join("/"),
            };
            (name, controls, (*kind == ActionKind::Button).then_some(i))
        })
    }

    pub fn bindings(&self, seat: usize, shared: bool) -> Vec<(&str, Source)> {
        let mut routes = Vec::new();
        let mut indices = [0; 4];
        for (name, kind) in self.schema.declarations() {
            let action = name.as_ref();
            let i = indices[*kind as usize];
            indices[*kind as usize] += 1;
            match kind {
                ActionKind::Button => {
                    for control in self.button_controls(seat, i, shared) {
                        routes.push((action, Source::Button(control.button(seat))));
                    }
                }
                ActionKind::Vector => {
                    if seat == 0 {
                        routes.push((action, Source::Directions(DIRECTIONS[i].map(key))));
                    }
                    routes.push((action, Source::Stick(i as u8)));
                }
                ActionKind::Scalar => routes.push((action, Source::Trigger(i as u8))),
                ActionKind::Delta if seat == 0 => routes.push((
                    action,
                    if i == 0 {
                        Source::Motion(1)
                    } else {
                        Source::Wheel(1)
                    },
                )),
                ActionKind::Delta => {}
            }
        }
        routes
    }
}

pub(super) fn label(code: KeyCode) -> String {
    if code == Space {
        return "Space".into();
    }
    #[cfg(windows)]
    return char::from_u32(virtual_key(code).into())
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .map_or_else(|| format!("{code:?}"), |c| c.to_string());
    // Linux: name the key by its position (KeyQ is "Q"), as printed on a US board.
    #[cfg(not(windows))]
    {
        let name = format!("{code:?}");
        let short = name
            .strip_prefix("Key")
            .or_else(|| name.strip_prefix("Digit"))
            .filter(|rest| rest.len() == 1);
        short.map_or(name.clone(), str::to_owned)
    }
}

fn direction_label(i: usize) -> String {
    if i == 1 {
        return "Arrows".into();
    }
    let [left, right, down, up] = DIRECTIONS[i];
    [up, left, down, right].into_iter().map(label).collect()
}
