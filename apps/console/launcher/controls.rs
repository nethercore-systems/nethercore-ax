//! The trusted launcher chooses an action. Only the host sees the device
//! event, resolves conflicts and commits a replacement set atomically.
use super::library::Library;
use super::{Launcher, Result};
use crate::local::{ButtonCapture, Control, Controls, Layout, Profile, Target};
use ax_core::cartridge::Artwork;
use mlua::{Lua, Table};
use winit::{
    event::WindowEvent,
    keyboard::{KeyCode, PhysicalKey::Code},
};
#[path = "playing.rs"]
pub(crate) mod playing;

#[derive(Default)]
pub(super) struct Bindings {
    pub profile: Profile,
    guide: Option<Guide>,
}

struct Guide {
    library: Option<Library>,
    digest: [u8; 32],
    // During play, keep actual device identities even after an edit
    // changes the recommended order for a future match.
    pads: Option<Vec<Option<u32>>>,
    layout: Layout,
    seat: usize,
    listening: Option<Listener>,
    conflict: Option<Swap>,
    help: (usize, usize),
}

struct Listener {
    target: Target,
    index: usize,
    pad: ButtonCapture,
}

struct Swap {
    proposal: Profile,
    other: Target,
    replace: bool,
    label: String,
}

// 456 logical pixels, 8 per glyph and a margin on each side. Only
// copy what fits on screen into System, even for very long author text.
const LINE: usize = 55;

fn line_end(text: &str, width: usize) -> usize {
    match text.char_indices().nth(width) {
        None => text.len(),
        Some((i, c)) if c.is_whitespace() => i,
        Some((i, _)) => text[..i]
            .rfind(char::is_whitespace)
            .filter(|&n| n > 0)
            .unwrap_or(i),
    }
}

fn help_page(text: &str, offset: usize) -> (Vec<&str>, Option<usize>) {
    let mut rest = &text[offset..];
    let mut lines = Vec::new();
    for _ in 0..2 {
        if rest.is_empty() {
            break;
        }
        let end = line_end(rest, LINE);
        lines.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    let next = if rest.is_empty() {
        (offset != 0).then_some(0)
    } else {
        Some(text.len() - rest.len())
    };
    (lines, next)
}

impl Bindings {
    pub fn view(&self, lua: &Lua, room: &Table, rom: Option<&Artwork>) -> mlua::Result<()> {
        let Some(guide) = &self.guide else {
            return Ok(());
        };
        let layout = &guide.layout;
        let data = lua.create_table()?;
        data.set("seat", guide.seat + 1)?;
        let devices = (0..layout.seats())
            .map(|i| match &guide.pads {
                Some(pads) => layout.assigned_label(i, pads[i]),
                None => layout.device_label(i),
            })
            .collect::<Vec<_>>();
        data.set("devices", devices)?;
        data.set("changed", self.profile.changed(guide.seat))?;
        data.set("reclaims", layout.reclaims(guide.seat))?;
        data.set("listening", guide.listening.is_some())?;
        if let Some(swap) = &guide.conflict {
            data.set("other", swap.other.seat + 1)?;
            data.set("conflict", swap.label.as_str())?;
            data.set("replace", swap.replace)?;
        }
        let actions = lua.create_table()?;
        for (i, (name, summary, button)) in layout.legend(guide.seat).enumerate() {
            let row = lua.create_table()?;
            row.set("name", name.as_str())?;
            row.set("summary", summary.as_str())?;
            if let Some(text) = rom.and_then(|r| r.action_description(i)) {
                let offset = if guide.help.0 == i { guide.help.1 } else { 0 };
                let (lines, next) = help_page(text, offset);
                row.set("help", lines)?;
                row.set("next", next)?;
                let space = LINE.saturating_sub(name.len() + summary.len() + 6);
                if space >= 8 {
                    if text.chars().nth(space).is_some() {
                        let prefix = &text[..line_end(text, space - 3)];
                        row.set("preview", format!("{prefix}..."))?;
                    } else {
                        row.set("preview", text)?;
                    }
                }
            }
            if let Some(action) = button {
                row.set("button", action)?;
                let target = Target {
                    seat: guide.seat,
                    action,
                };
                let choices = layout
                    .controls(target)
                    .unwrap()
                    .iter()
                    .map(|c| c.label())
                    .collect::<Vec<_>>();
                row.set("choices", choices)?;
            }
            actions.set(i + 1, row)?;
        }
        data.set("actions", actions)?;
        room.set("bindings", data)
    }
}

impl<'a> Launcher<'a> {
    pub(super) fn load_profile(&self, digest: &[u8; 32], schema: &crate::ActionSchema) -> Profile {
        self.library
            .as_ref()
            .and_then(|lib| lib.controls(digest, schema))
            .unwrap_or_default()
    }

    // Resolve the admitted bytes, even for Play once or a guest with a
    // different selection. Keep the validated profile through Ready.
    pub(super) fn stage_round(
        &self,
        round: crate::direct::Round<'a>,
        charge: Option<super::Reservation<'a>>,
    ) -> crate::Result<super::Pending<'a>> {
        let profile = if let Some((digest, schema, slots)) = round.live_layout() {
            let profile = self.load_profile(digest, schema);
            if slots > crate::input::GAMEPADS {
                Layout::for_play(schema, slots, &profile)?;
            }
            profile
        } else {
            Profile::default()
        };
        Ok(super::Pending {
            round,
            progress: None,
            profile,
            _charge: charge,
        })
    }

    pub(crate) fn local_controls(&self) -> Controls<'_> {
        Controls {
            order: &self.controls,
            profile: self.bindings.profile.clone(),
        }
    }

    pub(super) fn bindings_request(&mut self, request: &Table) -> Result<()> {
        let invalid = "Choose a local button.";
        let op: String = request.get("binding").map_err(|_| invalid)?;
        if op == "close" {
            self.bindings.guide = None;
            return Ok(());
        }
        if op == "show" {
            let seats: usize = request.get("seats").map_err(|_| invalid)?;
            let seat: usize = request.get("seat").map_err(|_| invalid)?;
            if seats > self.local_limit || seats > self.slots() || !(1..=seats).contains(&seat) {
                return Err(invalid);
            }
            let schema = self.schema()?;
            self.bindings.guide = Some(Guide {
                library: self.library.clone(),
                digest: self.digest,
                pads: None,
                layout: Layout::with_profile(&schema, seats, &self.bindings.profile),
                seat: seat - 1,
                listening: None,
                conflict: None,
                help: (0, 0),
            });
            return Ok(());
        }
        self.bindings
            .request(&op, request, self.inspection.as_ref().map(|s| &**s.rom()))
    }
    pub(crate) fn listening(&self) -> bool {
        self.bindings.listening()
    }
    pub(crate) fn capture_binding(&mut self, event: &WindowEvent, focused: bool) -> bool {
        self.bindings.capture(event, focused, &mut self.message)
    }
    pub(crate) fn bind_button(&mut self, new: Option<Control>) {
        self.message = self.bindings.bind_button(new);
    }
    pub(crate) fn poll_binding(&mut self) -> bool {
        let Some(g) = &mut self.bindings.guide else {
            return false;
        };
        let Some(i) = g.layout.pad_order().position(|i| i == g.seat) else {
            return false;
        };
        let Some(button) = g.listening.as_mut().and_then(|c| c.pad.poll(i as u32)) else {
            return false;
        };
        self.bind_button(Some(button));
        true
    }
}
impl Bindings {
    fn capture(&mut self, event: &WindowEvent, focused: bool, message: &mut &'static str) -> bool {
        if !self.listening() {
            return false;
        }
        match event {
            WindowEvent::Focused(false) => {
                self.cancel_binding();
                *message = "";
                false
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if focused && event.state.is_pressed() && !event.repeat => {
                *message = match event.physical_key {
                    Code(KeyCode::Escape) => {
                        self.cancel_binding();
                        ""
                    }
                    Code(KeyCode::Backspace) => self.bind_button(None),
                    key => {
                        if let Code(code) = key
                            && !crate::local::shortcut_held()
                            && let Some(c) = Control::keyboard(code)
                        {
                            self.bind_button(Some(c))
                        } else {
                            "Reserved or unsupported key. Choose another."
                        }
                    }
                };
                true
            }
            WindowEvent::MouseInput { button, state, .. } if focused && state.is_pressed() => {
                if let Some(c) = crate::local::pointer_button(*button) {
                    *message = self.bind_button(Some(c));
                }
                true
            }
            _ => false,
        }
    }
    fn save_controls(&mut self, profile: Profile) -> Result<()> {
        let guide = self.guide.as_mut().ok_or("Choose controls.")?;
        if !profile.valid(&guide.layout.schema) {
            return Err("Invalid controls.");
        }
        let layout = if let Some(pads) = &guide.pads {
            let layout = Layout::for_play(&guide.layout.schema, guide.layout.seats(), &profile)
                .map_err(|_| "Keep controls for every player.")?;
            if pads.len() > crate::input::GAMEPADS
                && pads
                    .iter()
                    .enumerate()
                    .any(|(i, p)| p.is_some() && !layout.pad_order().any(|j| j == i))
            {
                return Err("This changes controller seats. Edit before play.");
            }
            layout
        } else {
            Layout::with_profile(&guide.layout.schema, guide.layout.seats(), &profile)
        };
        guide
            .library
            .as_ref()
            .ok_or("Local storage unavailable. Controls unchanged.")?
            .save_controls(&guide.digest, &profile)
            .map_err(|_| "Could not save. Your previous controls are unchanged.")?;
        guide.layout = layout;
        self.profile = profile;
        Ok(())
    }

    fn request(&mut self, op: &str, request: &Table, art: Option<&Artwork>) -> Result<()> {
        let invalid = "Choose a local button.";
        let guide = self.guide.as_mut().ok_or(invalid)?;
        let seat = guide.seat;
        match op {
            "help" => {
                let row = request.get("row").map_err(|_| invalid)?;
                let offset = request.get("offset").map_err(|_| invalid)?;
                let text = art.and_then(|r| r.action_description(row)).ok_or(invalid)?;
                if !text.is_char_boundary(offset) {
                    return Err(invalid);
                }
                guide.help = (row, offset);
                Ok(())
            }
            "listen" => {
                let action = request.get("action").map_err(|_| invalid)?;
                let index = request.get("index").map_err(|_| invalid)?;
                let target = Target { seat, action };
                if index > guide.layout.controls(target).ok_or(invalid)?.len() {
                    return Err(invalid);
                }
                guide.listening = Some(Listener {
                    target,
                    index,
                    pad: ButtonCapture::default(),
                });
                Ok(())
            }
            "cancel" => {
                guide.conflict = None;
                guide.listening = None;
                Ok(())
            }
            "swap" => {
                let swap = guide.conflict.take().ok_or(invalid)?;
                self.save_controls(swap.proposal)
            }
            "reset" => {
                let mut profile = self.profile.clone();
                profile.reset(seat, &guide.layout);
                self.save_controls(profile)
            }
            _ => Err(invalid),
        }
    }

    pub(crate) fn listening(&self) -> bool {
        self.guide.as_ref().is_some_and(|g| g.listening.is_some())
    }

    pub(crate) fn cancel_binding(&mut self) {
        if let Some(guide) = &mut self.guide {
            guide.listening = None;
        }
    }

    pub(crate) fn bind_button(&mut self, new: Option<Control>) -> &'static str {
        let Some(guide) = &mut self.guide else {
            return "";
        };
        let Some(capture) = guide.listening.take() else {
            return "";
        };
        let result = self
            .profile
            .edit(&guide.layout, capture.target, capture.index, new);
        match result {
            Ok((proposal, Some(other))) => {
                let name = guide
                    .layout
                    .legend(other.seat)
                    .find(|(_, _, i)| *i == Some(other.action))
                    .unwrap()
                    .0;
                guide.conflict = Some(Swap {
                    proposal,
                    other,
                    replace: capture.index < guide.layout.controls(capture.target).unwrap().len(),
                    label: format!("{} is bound to {}", new.unwrap().label(), name),
                });
                ""
            }
            Ok((profile, None)) => self
                .save_controls(profile)
                .err()
                .unwrap_or("Controls saved."),
            Err(reason) => reason,
        }
    }
}
