//! The same trusted System VM and binding editor stay available during play.
//! Only a launcher handoff brings a profile. Explicit CLI runs remain isolated.
use super::{Bindings, Controls, Guide, Launcher, Library};
use crate::{Failure, Result, launcher::progress::Progress, local::Seats, video::Player};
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
    keyboard::{KeyCode, PhysicalKey},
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
    paused: bool,
    sound: Option<crate::audio::Playback>,
    device: Option<&'static str>,
    shared: bool,
    pointer: [f64; 2],
    message: &'static str,
}

impl Launcher<'_> {
    pub(crate) fn local_player(&self) -> Player<'_> {
        let progress = self.preset.as_ref().and(self.progress.as_ref());
        self.player(self.local_controls(), self.digest, false, progress)
    }

    pub(in crate::launcher) fn peer_player<'a>(
        &self,
        controls: Controls<'a>,
        round: &crate::direct::Round<'_>,
        progress: Option<&Progress>,
    ) -> Player<'a> {
        // A recording has a cartridge identity but no live binding editor.
        if round.live_layout().is_none() {
            Player::new(controls, &self.video, *round.digest())
        } else {
            self.player(controls, *round.digest(), true, progress)
        }
    }

    fn player<'a>(
        &self,
        controls: Controls<'a>,
        digest: [u8; 32],
        online: bool,
        progress: Option<&Progress>,
    ) -> Player<'a> {
        let mut player = Player::new(controls, &self.video, digest);
        player.progress = progress.and_then(Progress::sink);
        player.live.menu = Some(Box::new(Playing {
            warning: progress.map(|p| p.warning.clone()),
            vm: self.vm.clone(),
            handler: self.handler.clone(),
            bindings: Bindings {
                profile: player.controls.profile.clone(),
                guide: None,
            },
            digest,
            library: self.library.clone(),
            online,
            paused: false,
            players: vec![],
            shared: false,
            sound: None,
            device: None,
            pointer: [-1.; 2],
            message: "",
        }));
        player
    }
}

impl Playing {
    pub fn active(&self) -> bool {
        self.bindings.guide.is_some()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn attach_audio(&mut self, sound: crate::audio::Playback) {
        let levels = self
            .library
            .as_ref()
            .and_then(Library::audio)
            .unwrap_or_default();
        sound.set_levels(levels);
        self.device = Some(sound.status());
        self.sound = Some(sound);
    }

    pub fn open<Id: Copy + Eq>(
        &mut self,
        seats: &Seats<Id>,
        slots: Option<&[u8]>,
        art: &Artwork,
    ) -> Result<()> {
        self.players = seats.players(slots);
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
                p.set("paused", self.paused())?;
                if let Some(sound) = &self.sound
                    && let Some(levels) = sound.levels()
                {
                    let audio = lua.create_table()?;
                    audio.set("music", levels.music)?;
                    audio.set("sfx", levels.sfx)?;
                    audio.set("musicMuted", levels.music_muted)?;
                    audio.set("sfxMuted", levels.sfx_muted)?;
                    audio.set("muted", sound.muted())?;
                    audio.set("device", sound.status())?;
                    p.set("sound", audio)?;
                }
                p.set("x", x)?;
                p.set("y", y)?;
                let layout = &self.bindings.guide.as_ref().unwrap().layout;
                let data: Table = p.get("bindings")?;
                for (name, key) in [
                    ("f1", KeyCode::F1),
                    ("f3", KeyCode::F3),
                    ("f4", KeyCode::F4),
                    ("f6", KeyCode::F6),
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
        if let Some(c) = &mut g.listening
            && let Some(button) = seats.capture_pad(g.seat, &mut c.pad)
        {
            self.message = self.bindings.bind_button(Some(button));
            return true;
        }
        let state = self.sound.as_ref().map(|sound| sound.status());
        std::mem::replace(&mut self.device, state) != state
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
            } if focused && event.state.is_pressed() && !event.repeat => match event.physical_key {
                PhysicalKey::Code(KeyCode::ArrowLeft) => "Left",
                PhysicalKey::Code(KeyCode::ArrowRight) => "Right",
                PhysicalKey::Code(code @ (KeyCode::F6 | KeyCode::Pause)) => {
                    return self.pause_key(code, crate::local::down, art);
                }
                PhysicalKey::Code(KeyCode::F9) if !self.bindings.listening() => {
                    if let Some(sound) = &self.sound {
                        sound.toggle();
                        return Ok(true);
                    }
                    return Ok(false);
                }
                _ => {
                    let Some(action) =
                        crate::desktop::navigation(&event.logical_key, event.physical_key)
                    else {
                        return Ok(false);
                    };
                    action
                }
            },
            _ => return Ok(false),
        };
        let point = crate::desktop::canvas(size)
            .pointer(self.pointer)
            .unwrap_or([-1.; 2]);
        self.action(action, point, art)?;
        Ok(true)
    }

    fn pause_key(
        &mut self,
        code: KeyCode,
        held: impl Fn(u16) -> bool,
        art: &Artwork,
    ) -> Result<bool> {
        // The guide reflects edits immediately. Seats adopts them on resume.
        let guide = self.bindings.guide.as_ref().unwrap();
        if self.online || guide.listening.is_some() || !guide.layout.system_shortcut(code, held) {
            return Ok(false);
        }
        self.action("pause", [-1.; 2], art)?;
        Ok(true)
    }

    fn action(&mut self, event: &str, point: [f64; 2], art: &Artwork) -> Result<()> {
        let (request, _) = self.dispatch(event, point, art)?;
        let Some(request) = request else {
            return Ok(());
        };
        let invalid = |_| Failure::host("system", "controls");
        let op: String = request.get("binding").map_err(invalid)?;
        let audio = || {
            self.sound
                .as_ref()
                .ok_or_else(|| Failure::host("system", "controls"))
        };
        self.message = "";
        match op.as_str() {
            "pause" if !self.online => self.paused = true,
            "close" => {
                self.paused = false;
                self.bindings.guide = None;
            }
            "show" => {
                let g = self.bindings.guide.as_mut().unwrap();
                let seat: usize = request.get("seat").map_err(invalid)?;
                g.seat = seat - 1;
                g.help = (0, 0);
            }
            "master" => audio()?.toggle(),
            "reconnect" => audio()?.reconnect(),
            "levels" => {
                let sound = audio()?;
                let data: Table = request.get("levels").map_err(invalid)?;
                let levels = crate::audio::Levels {
                    music: data.get("music").map_err(invalid)?,
                    sfx: data.get("sfx").map_err(invalid)?,
                    music_muted: data.get("musicMuted").map_err(invalid)?,
                    sfx_muted: data.get("sfxMuted").map_err(invalid)?,
                };
                if !levels.valid() {
                    return Err(Failure::host("system", "controls"));
                }
                if sound.levels() != Some(levels) {
                    sound.set_levels(levels);
                    if self
                        .library
                        .as_ref()
                        .is_none_or(|lib| lib.save_audio(&levels).is_err())
                    {
                        self.message = "Could not save audio levels.";
                    }
                }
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
        .player(Controls::default(), digest, true, None)
        .live
        .menu
        .unwrap();
    let mut seats = Seats::<u8>::new(&schema, 2, 0).unwrap();
    seats.assign(&[2, 4], &[4, 2]);
    panel.open(&seats, Some(&[2, 4]), &art).unwrap();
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
    assert!(!shows(&panel, "Pause"));
    let pause_key = |p: &mut Playing, key, ctrl: bool| {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LCONTROL;
        p.pause_key(key, |vk| ctrl && vk == VK_LCONTROL, &art)
            .unwrap()
    };
    assert!(!pause_key(&mut panel, KeyCode::F6, true));
    panel.action("pause", [-1.; 2], &art).unwrap();
    assert!(!panel.paused() && shows(&panel, "Online match continues"));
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

    let sound = crate::audio::Playback::default();
    panel.attach_audio(sound.clone());
    panel.open(&seats, Some(&[2, 4]), &art).unwrap();
    for key in ["Down", "Enter", "Left", "Left", "Right"] {
        press(&mut panel, key);
    }
    assert!(shows(&panel, "Music    90%"));
    assert!(!panel.paint(&budgets, &art).unwrap().0.is_empty());
    let click = |p: &mut Playing, x, y| {
        for event in ["down", "up"] {
            p.action(event, [x, y], &art).unwrap();
        }
    };
    click(&mut panel, 370., 110.);
    assert!(shows(&panel, "SFX    100%    Muted"));
    click(&mut panel, 40., 144.);
    assert!(sound.muted());
    sound.toggle();
    assert!(!sound.muted() && sound.levels().unwrap().sfx_muted);
    click(&mut panel, 40., 163.);
    assert!(shows(&panel, "Sound connecting"));
    press(&mut panel, "Escape");
    assert!(panel.active() && shows(&panel, "Resume play"));
    press(&mut panel, "Escape");
    assert!(!panel.active());

    let mut next = Launcher::new(&budgets).unwrap();
    next.open_library(root);
    let mut other = next
        .player(Controls::default(), [2; 32], false, None)
        .live
        .menu
        .unwrap();
    let reopened = crate::audio::Playback::default();
    other.attach_audio(reopened.clone());
    assert!(!reopened.muted() && reopened.levels() == sound.levels());

    other.open(&seats, None, &art).unwrap();
    assert!(shows(&other, "F6 Pause"));
    for key in ["Down", "Down", "Enter"] {
        press(&mut other, key);
    }
    press(&mut other, "blur");
    assert!(shows(&other, "Paused") && !shows(&other, "continues"));
    press(&mut other, "Escape");
    assert!(!other.active() && !other.paused());
    other.open(&seats, None, &art).unwrap();
    press(&mut other, "pause");
    assert!(other.paused());
    click(&mut other, 206., 248.);
    assert!(!other.active() && !other.paused());
    assert!(!reopened.muted() && reopened.levels() == sound.levels());

    // The new binding is visible in the menu before the game regains input.
    for binding in [KeyCode::F6, KeyCode::KeyK] {
        other.open(&seats, None, &art).unwrap();
        for key in ["Enter", "Down", "Enter", "Enter"] {
            press(&mut other, key);
        }
        assert!(other.bindings.listening());
        assert!(!pause_key(&mut other, KeyCode::F6, false));
        assert_eq!(
            other.bindings.bind_button(Control::keyboard(binding)),
            "Controls saved."
        );
        for key in ["Escape", "Escape"] {
            press(&mut other, key);
        }
        let mapped = binding == KeyCode::F6;
        assert!(pause_key(&mut other, KeyCode::F6, mapped));
        assert!(other.paused());
        assert_eq!(shows(&other, "Ctrl+F6 or Esc"), mapped);
        if mapped {
            pause_key(&mut other, KeyCode::F6, false);
            assert!(other.paused(), "bare game F6 resumed the launcher");
        }
        assert!(pause_key(
            &mut other,
            if mapped { KeyCode::F6 } else { KeyCode::Pause },
            mapped
        ));
        assert!(!other.active() && !other.paused());
    }
}
