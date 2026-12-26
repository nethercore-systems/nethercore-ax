//! Physical defaults for the desktop host. Indices are per action kind, in
//! declaration order. Only the resulting action samples enter the game.
use super::{ActionKind, ActionSchema, Button, Control, Profile, Source, Target, pads};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
    VK_XBUTTON2,
};
use winit::{keyboard::KeyCode, platform::scancode::PhysicalKeyExtScancode};

use KeyCode::{
    ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6,
    KeyA, KeyC, KeyD, KeyE, KeyF, KeyG, KeyQ, KeyR, KeyS, KeyT, KeyW, KeyX, KeyZ, Space,
};
const KEYS: [KeyCode; 16] = [
    Space, KeyE, KeyQ, KeyF, KeyR, KeyC, KeyZ, KeyX, KeyT, KeyG, Digit1, Digit2, Digit3, Digit4,
    Digit5, Digit6,
];
const DIRECTIONS: [[KeyCode; 4]; 2] = [
    [KeyA, KeyD, KeyS, KeyW],
    [ArrowLeft, ArrowRight, ArrowDown, ArrowUp],
];
// winit raw button numbers, in binding order for the split mouse seat.
const MOUSE: [u32; 5] = [1, 0, 2, 3, 4];
pub(super) const RIGHT: Button = Button {
    device: 1,
    control: 1,
};

fn key(code: KeyCode) -> Button {
    Button {
        device: 0,
        control: code.to_scancode().expect("physical Windows key") as u16,
    }
}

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
        if slots > crate::input::local_limit(schema) {
            return Err(crate::input::local_capacity());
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
        let mut sets: Vec<_> = (0..slots)
            .map(|seat| {
                (0..buttons)
                    .map(|i| {
                        let mut controls = Vec::new();
                        if seat == 0
                            && let Some(&code) = KEYS.get(i)
                        {
                            controls.push(Control::Key(key(code).control));
                        }
                        if seat == usize::from(split) && (!single || split) && i < MOUSE.len() {
                            controls.push(Control::Mouse(if split {
                                MOUSE[i] as u8
                            } else {
                                i as u8
                            }));
                        }
                        if pads::button(i).is_some() {
                            controls.push(Control::Pad(i as u8));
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
            single: single && !profile.changed(0) && !profile.changed(1),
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
        match self.pad_order().position(|i| i == seat) {
            Some(i) if desktop.is_empty() => format!("Pad {}", i + 1),
            Some(i) => format!("{desktop} / Pad {}", i + 1),
            None if desktop.is_empty() => "No device".into(),
            None => desktop.into(),
        }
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
            let controls = match kind {
                ActionKind::Button => {
                    let buttons = &self.sets[seat][i];
                    if buttons.is_empty() {
                        "Unbound".into()
                    } else {
                        buttons
                            .iter()
                            .map(|c| c.label())
                            .collect::<Vec<_>>()
                            .join("/")
                    }
                }
                ActionKind::Scalar => ["Pad LT", "Pad RT"][i].into(),
                ActionKind::Vector if seat == 0 && !self.pad_order().any(|s| s == seat) => {
                    direction_label(i)
                }
                ActionKind::Vector => {
                    let stick = format!("Pad {} stick", ["L", "R"][i]);
                    if seat == 0 {
                        format!("{}   {stick}", direction_label(i))
                    } else {
                        stick
                    }
                }
                ActionKind::Delta if seat == 0 => ["Mouse motion", "Mouse wheel"][i].into(),
                ActionKind::Delta => "No local mouse".into(),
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
                    for &control in &self.sets[seat][i] {
                        let button = control.button(seat);
                        if !(shared && button == RIGHT) {
                            routes.push((action, Source::Button(button)));
                        }
                    }
                    if shared && seat == 0 {
                        routes.push((action, Source::Button(RIGHT)));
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
    char::from_u32(virtual_key(code).into())
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .map_or_else(|| format!("{code:?}"), |c| c.to_string())
}

fn direction_label(i: usize) -> String {
    if i == 1 {
        return "Arrows".into();
    }
    [KeyW, KeyA, KeyS, KeyD].into_iter().map(label).collect()
}
