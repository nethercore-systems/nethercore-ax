//! The same trusted System VM and binding editor stay available during play.
//! Only a launcher handoff brings a profile. Explicit CLI runs remain isolated.
use super::{Bindings, Controls, Guide, Launcher, Library};
use crate::{Failure, Result, local::Seats, video::Player};
use ax_core::{
    cartridge::{
        Artwork,
        budget::{Budgets, Reservation},
    },
    host::HostVm,
};
use ax_graphics::canvas::Quad;
use mlua::{Function, Table};
use std::rc::Rc;
use winit::{
    event::{MouseButton, WindowEvent},
    keyboard::KeyCode,
};

pub(crate) struct Playing {
    warning: Option<crate::launcher::progress::Warning>,
    vm: Rc<HostVm>,
    handler: Function,
    bindings: Bindings,
    library: Option<Library>,
    digest: [u8; 32],
    players: Vec<u8>,
    online: bool,
    sound: bool,
    shared: bool,
    pointer: [f64; 2],
    message: &'static str,
}

impl Launcher<'_> {
    pub(crate) fn local_player(&self) -> Player<'_> {
        let mut player = self.player(self.local_controls(), Some(self.digest), false);
        if self.preset.is_some()
            && let Some(progress) = &self.progress
        {
            player.progress = progress.sink();
            player.live.menu.as_mut().unwrap().warning = Some(progress.warning.clone());
        }
        player
    }

    pub(in crate::launcher) fn player<'a>(
        &self,
        controls: Controls<'a>,
        digest: Option<[u8; 32]>,
        online: bool,
    ) -> Player<'a> {
        let mut player = Player::new(controls, &self.video);
        if let Some(digest) = digest {
            player.live.menu = Some(Box::new(Playing {
                warning: None,
                vm: self.vm.clone(),
                handler: self.handler.clone(),
                bindings: Bindings {
                    profile: player.controls.profile.clone(),
                    guide: None,
                },
                digest,
                library: self.library.clone(),
                online,
                players: vec![],
                shared: false,
                sound: false,
                pointer: [-1.; 2],
                message: "",
            }));
        }
        player
    }
}

impl Playing {
    pub fn active(&self) -> bool {
        self.bindings.guide.is_some()
    }

    pub fn open<Id: Copy + Eq>(
        &mut self,
        seats: &Seats<Id>,
        slots: Option<&[u8]>,
        sound: bool,
        art: &Artwork,
    ) -> Result<()> {
        self.players = seats.players(slots);
        self.sound = sound;
        self.shared = seats.shared_mouse();
        self.pointer = [-1.; 2];
        self.message = "";
        self.bindings.guide = Some(Guide {
            library: self.library.clone(),
            digest: self.digest,
            pads: Some(seats.assigned_pads()),
            layout: crate::local::Layout::with_profile(
                seats.schema(),
                self.players.len(),
                &self.bindings.profile,
            ),
            seat: 0,
            listening: None,
            conflict: None,
            help: (0, 0),
        });
        self.dispatch("open", [-1.; 2], art)?;
        Ok(())
    }

    fn dispatch(
        &self,
        event: &str,
        [x, y]: [f64; 2],
        art: &Artwork,
    ) -> Result<(Option<Table>, Option<Table>)> {
        self.vm
            .run(|lua| {
                let p = lua.create_table()?;
                self.bindings.view(lua, &p, Some(art))?;
                p.set("players", self.players.as_slice())?;
                p.set("message", self.message)?;
                p.set(
                    "warning",
                    self.warning.as_ref().and_then(|w| w.get().copied()),
                )?;
                p.set("online", self.online)?;
                p.set("sound", self.sound)?;
                p.set("x", x)?;
                p.set("y", y)?;
                let layout = &self.bindings.guide.as_ref().unwrap().layout;
                let data: Table = p.get("bindings")?;
                for (name, key) in [
                    ("f1", KeyCode::F1),
                    ("f3", KeyCode::F3),
                    ("f4", KeyCode::F4),
                ] {
                    data.set(name, layout.keyboard(key).is_some())?;
                }
                if layout.transfer {
                    data.set("transfer", true)?;
                    data.set("handoff", self.shared)?;
                    data.set("mouse", self.players[usize::from(!self.shared)])?;
                }
                self.handler.call(("playing", event, p))
            })
            .map_err(|_| Failure::host("system", "controls"))
    }

    pub fn paint<'a>(
        &self,
        budgets: &'a Budgets,
        art: &Artwork,
    ) -> Result<(Vec<Quad>, Reservation<'a>)> {
        let (_, rows) = self.dispatch("paint", [-1.; 2], art)?;
        let (quads, _temporary) = self
            .vm
            .run(|_| crate::rows::paint(rows.unwrap(), budgets))
            .map_err(|_| Failure::host("frame_memory", "controls"))?;
        // Cache until the next System event, without occupying Game scratch
        // while simulation, corrections and presentation continue.
        let display = budgets
            .reserve(crate::Pool::Display, quads.capacity() * size_of::<Quad>())
            .map_err(|_| Failure::host("target_memory", "controls"))?;
        Ok((quads, display))
    }

    pub fn poll(&mut self, seats: &Seats) -> bool {
        let Some(g) = &mut self.bindings.guide else {
            return false;
        };
        let Some(c) = &mut g.listening else {
            return false;
        };
        let Some(button) = seats.capture_pad(g.seat, &mut c.pad) else {
            return false;
        };
        self.message = self.bindings.bind_button(Some(button));
        true
    }

    // Return whether the System surface changed. Window lifecycle events
    // (resize, redraw, close) still belong to the presentation host.
    pub fn event(
        &mut self,
        event: &WindowEvent,
        focused: bool,
        size: [u32; 2],
        art: &Artwork,
    ) -> Result<bool> {
        if self.bindings.capture(event, focused, &mut self.message) {
            return Ok(true);
        }
        let action = match event {
            WindowEvent::Focused(false)
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::Resized(_) => {
                self.pointer = [-1.; 2];
                "blur"
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (*position).into();
                return Ok(false);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if focused => {
                if state.is_pressed() {
                    "down"
                } else {
                    "up"
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if focused && event.state.is_pressed() && !event.repeat => {
                let Some(action) =
                    crate::desktop::navigation(&event.logical_key, event.physical_key)
                else {
                    return Ok(false);
                };
                action
            }
            _ => return Ok(false),
        };
        let point = crate::desktop::canvas(size)
            .pointer(self.pointer)
            .unwrap_or([-1.; 2]);
        self.action(action, point, art)?;
        Ok(true)
    }

    fn action(&mut self, event: &str, point: [f64; 2], art: &Artwork) -> Result<()> {
        let (request, _) = self.dispatch(event, point, art)?;
        let Some(request) = request else {
            return Ok(());
        };
        let invalid = |_| Failure::host("system", "controls");
        let op: String = request.get("binding").map_err(invalid)?;
        self.message = "";
        match op.as_str() {
            "close" => self.bindings.guide = None,
            "show" => {
                let g = self.bindings.guide.as_mut().unwrap();
                let seat: usize = request.get("seat").map_err(invalid)?;
                g.seat = seat - 1;
                g.help = (0, 0);
            }
            _ => {
                self.message = self
                    .bindings
                    .request(&op, &request, Some(art))
                    .err()
                    .unwrap_or("")
            }
        }
        Ok(())
    }
    pub fn profile(&self) -> &crate::local::Profile {
        &self.bindings.profile
    }
}

#[cfg(test)]
#[test]
fn online_guide_follows_admitted_cartridge_and_real_local_order() {
    use crate::local::Control;
    use ax_core::cartridge::export::build;
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("ax.toml"),
        concat!(
            "entry='main.luau'\nactions=[['jump','button']]\n",
            "[controls]\njump={description='Jump the gap'}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("main.luau"),
        "return {init=function() end,update=function() end,draw=function() end}",
    )
    .unwrap();
    let path = root.join("jump.axrom");
    build(root).unwrap().publish(&path).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut app = Launcher::new(&budgets).unwrap();
    app.open_library(root);
    app.select(path.clone()).unwrap();
    let schema = app.schema().unwrap();
    let digest = app.digest;
    let (_, mut art) = app.media();
    art.finish_upload();
    std::fs::remove_file(path).unwrap();
    app.back("");
    let mut panel = app
        .player(Controls::default(), Some(digest), true)
        .live
        .menu
        .unwrap();
    let mut seats = Seats::<u8>::new(&schema, 2, 0).unwrap();
    seats.assign(&[2, 4], &[4, 2]);
    panel.open(&seats, Some(&[2, 4]), false, &art).unwrap();
    let shows = |p: &Playing, text: &str| {
        p.dispatch("paint", [-1.; 2], &art)
            .unwrap()
            .1
            .unwrap()
            .sequence_values::<Table>()
            .any(|r| r.unwrap().get::<String>(5).unwrap().contains(text))
    };
    assert!(shows(&panel, "Esc Disconnect") && !shows(&panel, "F5") && !shows(&panel, "F9"));
    assert!(shows(&panel, "F3 Connection details"));
    let press = |p: &mut Playing, event| p.action(event, [-1.; 2], &art).unwrap();
    press(&mut panel, "Enter");
    assert!(shows(&panel, "Online controls    P4") && shows(&panel, "Jump the gap"));
    assert!(!shows(&panel, "Assign controllers"));
    press(&mut panel, "Enter");
    assert!(shows(&panel, "Online controls    P2"));
    for key in ["Down", "Enter", "Enter"] {
        press(&mut panel, key)
    }
    assert!(panel.bindings.listening());
    assert!(shows(&panel, "Esc Cancel") && !shows(&panel, "Enter Select"));
    panel.bindings.bind_button(Control::keyboard(KeyCode::F1));
    assert!(shows(&panel, "Change    F1"));
    for _ in 0..2 {
        press(&mut panel, "Escape")
    }
    assert!(shows(&panel, "Ctrl+F1"));
    for key in ["Enter", "Down", "Enter", "Enter"] {
        press(&mut panel, key)
    }
    assert!(panel.bindings.listening());
    panel.bindings.bind_button(Control::keyboard(KeyCode::F3));
    for _ in 0..2 {
        press(&mut panel, "Escape")
    }
    let rows = panel.dispatch("paint", [-1.; 2], &art).unwrap().1.unwrap();
    let line = rows
        .sequence_values::<Table>()
        .map(|r| r.unwrap())
        .find(|r| {
            r.get::<String>(5)
                .unwrap()
                .contains("Ctrl+F3 Connection details")
        })
        .unwrap();
    let label = line.get::<String>(5).unwrap();
    assert!(8 + label.len() * 8 <= line.get::<usize>(3).unwrap());
    press(&mut panel, "Escape");
    assert!(!panel.active());
    assert!(panel.profile().changed(1));
    assert_eq!(panel.profile(), &app.load_profile(&digest, &schema));
    assert!(!app.load_profile(&app.digest, &schema).changed(1));
}
