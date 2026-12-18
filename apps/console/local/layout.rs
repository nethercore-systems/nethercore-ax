//! Physical defaults for the desktop host. Indices are per action kind, in
//! declaration order. Only the resulting action samples enter the game.
use super::{ActionKind, ActionSchema, Button, Source, pads};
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
    control: 0,
};

fn key(code: KeyCode) -> Button {
    Button {
        device: 0,
        control: code.to_scancode().expect("physical Windows key") as u16,
    }
}

fn virtual_key(code: KeyCode) -> u16 {
    // SAFETY: a physical scan code in the active keyboard layout. Preserve
    // the extended prefix (notably for the arrows) when resolving the key.
    unsafe { MapVirtualKeyW(key(code).control.into(), MAPVK_VSC_TO_VK_EX) as u16 }
}

pub(super) struct Snapshot {
    pub keys: Vec<(Button, bool)>,
    pub mouse: Vec<(Button, bool)>,
}

/// Single-action carts retain the original Space / right-mouse handoff.
/// Mixed layouts use both devices for seat 1 and route pads to other seats first.
pub(crate) struct Layout {
    pub schema: ActionSchema,
    split: bool,
    pub single: bool,
    buttons: usize,
    vectors: usize,
    pub deltas: bool,
    triggers: bool,
}

impl Layout {
    pub fn new(schema: &ActionSchema, slots: usize) -> Self {
        let actions = schema.declarations();
        let count = |kind| actions.iter().filter(|(_, k)| *k == kind).count();
        let buttons = count(ActionKind::Button);
        Self {
            schema: schema.clone(),
            split: slots >= 2 && actions.len() == buttons && (1..=MOUSE.len()).contains(&buttons),
            single: buttons == 1 && actions.len() == 1,
            buttons,
            vectors: count(ActionKind::Vector),
            deltas: count(ActionKind::Delta) != 0,
            triggers: count(ActionKind::Scalar) != 0,
        }
    }

    pub fn desktop_seats(&self) -> usize {
        if self.triggers {
            0
        } else if self.split {
            2
        } else {
            1
        }
    }

    pub fn mouse_enabled(&self) -> bool {
        self.split || (!self.single && (self.buttons != 0 || self.deltas))
    }

    fn keys(&self) -> impl Iterator<Item = KeyCode> + '_ {
        KEYS.iter()
            .take(self.buttons)
            .chain(DIRECTIONS.iter().take(self.vectors).flatten())
            .copied()
    }

    pub fn keyboard(&self, code: KeyCode) -> Option<Button> {
        self.keys().find(|&k| k == code).map(key)
    }

    fn mouse_order(&self) -> [u32; 5] {
        if self.split { MOUSE } else { [0, 1, 2, 3, 4] }
    }

    pub fn mouse(&self, raw: u32) -> Option<Button> {
        if !self.mouse_enabled() {
            return None;
        }
        self.mouse_order()
            .iter()
            .take(self.buttons)
            .position(|&b| b == raw)
            .map(|i| Button {
                device: 1,
                control: i as u16,
            })
    }

    pub(super) fn snapshot(&self, swapped: bool, down: impl Fn(u16) -> bool) -> Snapshot {
        let mut mouse = [VK_RBUTTON, VK_LBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
        if swapped {
            mouse.swap(0, 1);
        }
        Snapshot {
            keys: self
                .keys()
                .map(|k| (key(k), down(virtual_key(k))))
                .collect(),
            mouse: MOUSE
                .into_iter()
                .zip(mouse)
                .filter_map(|(raw, vk)| self.mouse(raw).map(|b| (b, down(vk))))
                .collect(),
        }
    }

    pub fn summary(&self, shared: bool) -> String {
        let mut parts = vec!["P1".to_owned()];
        if self.vectors > 0 {
            parts.push(direction_label(0));
        }
        if self.vectors > 1 {
            parts.push(direction_label(1));
        }
        if self.buttons > 0 {
            parts.push(
                KEYS.iter()
                    .take(self.buttons)
                    .copied()
                    .map(label)
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
        if self.mouse_enabled() {
            parts.push(
                match (self.single, self.split, shared) {
                    (true, true, true) => "and right mouse (F2)",
                    (true, true, false) => "| P2 right mouse (F2)",
                    (_, true, _) => "| P2 mouse",
                    _ => "mouse",
                }
                .into(),
            );
        }
        if self.buttons > KEYS.len() {
            parts.push("| unbound buttons after 16".into());
        }
        if self.triggers {
            parts.push("| pad triggers".into());
        }
        parts.join(" ")
    }

    pub fn legend(&self) -> Vec<String> {
        self.schema
            .declarations()
            .iter()
            .map(|(name, kind)| {
                let i = self.schema.lookup(name).unwrap().1;
                let name: String = name
                    .chars()
                    .take(16)
                    .map(|c| {
                        if c.is_ascii_graphic() || c == ' ' {
                            c
                        } else {
                            '?'
                        }
                    })
                    .collect();
                let controls = match kind {
                    ActionKind::Button if i < KEYS.len() => {
                        let mut desktop = label(KEYS[i]);
                        if self.mouse_enabled()
                            && let Some(&raw) = self.mouse_order().get(i)
                        {
                            desktop.push_str(
                                ["/Left", "/Right", "/Middle", "/Side1", "/Side2"][raw as usize],
                            );
                        }
                        format!("{desktop}   Pad {}", pads::button(i).unwrap().1)
                    }
                    ActionKind::Button => "No default".into(),
                    ActionKind::Scalar => ["Pad LT", "Pad RT"][i].into(),
                    ActionKind::Vector => {
                        format!("{}   Pad {} stick", direction_label(i), ["L", "R"][i])
                    }
                    ActionKind::Delta => ["P1 mouse motion", "P1 mouse wheel"][i].into(),
                };
                format!("{name}   {controls}")
            })
            .collect()
    }

    pub fn bindings(&self, seat: usize, shared: bool) -> Vec<(&str, Source)> {
        let mut routes = Vec::new();
        let mut indices = [0; 4];
        let pad = pads::device(seat);
        for (name, kind) in self.schema.declarations() {
            let action = name.as_ref();
            let i = indices[*kind as usize];
            indices[*kind as usize] += 1;
            match kind {
                ActionKind::Button => {
                    if seat == 0
                        && let Some(&code) = KEYS.get(i)
                    {
                        routes.push((action, Source::Button(key(code))));
                    }
                    if seat == usize::from(self.split && !shared)
                        && let Some(&raw) = self.mouse_order().get(i)
                        && let Some(b) = self.mouse(raw)
                    {
                        routes.push((action, Source::Button(b)));
                    }
                    if let Some((control, _)) = pads::button(i) {
                        routes.push((
                            action,
                            Source::Button(Button {
                                device: pad,
                                control,
                            }),
                        ));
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

fn label(code: KeyCode) -> String {
    if code == Space {
        return "Space".into();
    }
    char::from_u32(virtual_key(code).into())
        .filter(char::is_ascii_alphanumeric)
        .map_or_else(|| format!("{code:?}"), |c| c.to_string())
}

fn direction_label(i: usize) -> String {
    if i == 1 {
        return "Arrows".into();
    }
    [KeyW, KeyA, KeyS, KeyD].into_iter().map(label).collect()
}
