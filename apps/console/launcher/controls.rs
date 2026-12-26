//! The trusted launcher chooses an action. Only the host sees the device
//! event, resolves conflicts and commits a replacement set atomically.
use super::{Launcher, Result};
use crate::local::{ButtonCapture, Control, Controls, Layout, Profile, Target};
use mlua::{Lua, Table};

#[derive(Default)]
pub(super) struct Bindings {
    pub profile: Profile,
    guide: Option<Guide>,
}

struct Guide {
    layout: Layout,
    seat: usize,
    listening: Option<Listener>,
    conflict: Option<Swap>,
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

fn devices(layout: &Layout, seats: usize) -> Vec<String> {
    (0..seats).map(|i| layout.device_label(i)).collect()
}

impl Bindings {
    pub fn view(&self, lua: &Lua, room: &Table) -> mlua::Result<()> {
        let Some(guide) = &self.guide else {
            return Ok(());
        };
        let layout = &guide.layout;
        let data = lua.create_table()?;
        data.set("seat", guide.seat + 1)?;
        data.set("devices", devices(layout, layout.seats()))?;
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
            row.set("name", name)?;
            row.set("summary", summary)?;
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
                    .map(|c| match c {
                        Control::Mouse(_) => format!("{} mouse", c.label()),
                        _ => c.label(),
                    })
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

    fn save_controls(&mut self, profile: Profile) -> Result<()> {
        let guide = self.bindings.guide.as_mut().ok_or("Choose controls.")?;
        if !profile.valid(&guide.layout.schema) {
            return Err("Invalid controls.");
        }
        self.library
            .as_ref()
            .ok_or("Local storage unavailable. Controls unchanged.")?
            .save_controls(&self.digest, &profile)
            .map_err(|_| "Could not save. Your previous controls are unchanged.")?;
        guide.layout = Layout::with_profile(&guide.layout.schema, guide.layout.seats(), &profile);
        self.bindings.profile = profile;
        Ok(())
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
            if seats > self.slots() || !(1..=seats).contains(&seat) {
                return Err(invalid);
            }
            let schema = self.schema()?;
            self.bindings.guide = Some(Guide {
                layout: Layout::with_profile(&schema, seats, &self.bindings.profile),
                seat: seat - 1,
                listening: None,
                conflict: None,
            });
            return Ok(());
        }
        let guide = self.bindings.guide.as_mut().ok_or(invalid)?;
        let seat = guide.seat;
        match op.as_str() {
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
                let mut profile = self.bindings.profile.clone();
                profile.reset(seat, &guide.layout);
                self.save_controls(profile)
            }
            _ => Err(invalid),
        }
    }

    pub(crate) fn listening(&self) -> bool {
        self.bindings
            .guide
            .as_ref()
            .is_some_and(|g| g.listening.is_some())
    }

    pub(crate) fn cancel_binding(&mut self) {
        if let Some(guide) = &mut self.bindings.guide {
            guide.listening = None;
        }
        self.message = "";
    }

    pub(crate) fn poll_binding(&mut self) -> bool {
        let Some(guide) = &mut self.bindings.guide else {
            return false;
        };
        let Some(capture) = &mut guide.listening else {
            return false;
        };
        let Some(index) = guide.layout.pad_order().position(|i| i == guide.seat) else {
            return false;
        };
        let Some(control) = capture.pad.poll(index as u32) else {
            return false;
        };
        self.bind_button(Some(control));
        true
    }

    pub(crate) fn bind_button(&mut self, new: Option<Control>) {
        let Some(guide) = &mut self.bindings.guide else {
            return;
        };
        let Some(capture) = guide.listening.take() else {
            return;
        };
        let result = self
            .bindings
            .profile
            .edit(&guide.layout, capture.target, capture.index, new);
        self.message = match result {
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
        };
    }
}
