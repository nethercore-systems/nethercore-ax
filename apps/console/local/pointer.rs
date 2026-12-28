//! One pointer per live play window. No grab in a recording or replay.
use ax_core::game::MouseMode;
use std::{sync::Arc, time::Instant};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{ClipCursor, GetClipCursor},
};
use winit::{
    event::{MouseButton, WindowEvent},
    window::{CursorGrabMode, Window},
};

// Raw Input announces a device before it identifies its class. A mouse
// already present at acquisition can play on its first motion or press.
// A later arrival needs F8, but only pointer activity should prompt for it.
#[derive(PartialEq)]
enum State {
    Unknown,
    Waiting,
    Joined,
}

struct Mouse<Id> {
    id: Id,
    state: State,
    held: u8,
    blocked: u8,
}

// One Windows pointer and seat, several possible physical sources.
// The five button bits are the raw controls accepted by Layout::mouse.
pub(super) struct Sources<Id>(Vec<Mouse<Id>>);

impl<Id: Copy + Eq> Sources<Id> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn active(&self) -> bool {
        self.0.iter().any(|m| m.state == State::Joined)
    }

    pub fn waiting(&self) -> bool {
        self.0.iter().any(|m| m.state == State::Waiting)
    }

    pub fn added(&mut self, id: Id) {
        if !self.0.iter().any(|m| m.id == id) {
            self.0.push(Mouse {
                id,
                state: State::Unknown,
                held: 0,
                blocked: 0,
            });
        }
    }

    pub fn join(&mut self) -> bool {
        let pending = self.0.iter().any(|m| m.state != State::Joined);
        // A keyboard or pad could have arrived. Do not count unidentified
        // devices as surviving pointers on a subsequent removal.
        self.0.retain(|m| m.state != State::Unknown);
        for m in &mut self.0 {
            m.state = State::Joined;
        }
        pending
    }

    pub fn suspend(&mut self) {
        for m in &mut self.0 {
            m.blocked |= m.held;
            m.held = 0;
        }
    }

    // A desktop snapshot has no raw ID. Keep a known hold intact on F8
    // and gate a known reconnect on its own release, not a touchpad tap.
    pub fn snapshot(&mut self, control: u16, down: bool) -> Option<bool> {
        let bit = 1 << control;
        if !down {
            for m in &mut self.0 {
                m.blocked &= !bit;
            }
        }
        if self.held() & bit != 0 {
            return None;
        }
        Some(down && !self.0.iter().any(|m| m.blocked & bit != 0))
    }

    fn held(&self) -> u8 {
        self.0.iter().fold(0, |held, m| held | m.held)
    }

    // Return only buttons losing their last contributor.
    pub fn removed(&mut self, id: Id) -> Option<u8> {
        let i = self.0.iter().position(|m| m.id == id)?;
        let m = self.0.swap_remove(i);
        (m.state == State::Joined).then(|| m.held & !self.held())
    }

    fn observe(&mut self, id: Id, claim: bool) -> Option<&mut Mouse<Id>> {
        if let Some(i) = self.0.iter().position(|m| m.id == id) {
            let m = &mut self.0[i];
            if m.state == State::Unknown {
                m.state = State::Waiting;
            }
            return Some(m);
        }
        if !claim {
            return None;
        }
        self.0.push(Mouse {
            id,
            state: State::Joined,
            held: 0,
            blocked: 0,
        });
        self.0.last_mut()
    }

    pub fn motion(&mut self, id: Id, inside: bool) -> bool {
        self.observe(id, inside)
            .is_some_and(|m| inside && m.state == State::Joined)
    }

    pub fn edge(&mut self, id: Id, control: u16, down: bool, inside: bool) -> bool {
        let bit = 1 << control;
        let held = self.held() & bit != 0;
        let Some(m) = self.observe(id, down && inside) else {
            // An unmatched up can rearm a snapshot, but never claims a device.
            return !down && !held;
        };
        if !down {
            m.blocked &= !bit;
            m.held &= !bit;
            return m.state == State::Joined && self.held() & bit == 0;
        }
        if m.state != State::Joined {
            m.blocked |= bit;
            return false;
        }
        if !inside || m.blocked & bit != 0 {
            return false;
        }
        m.held |= bit;
        !held
    }
}

#[derive(Default)]
pub(super) struct Pointer {
    requested: MouseMode,
    held: Option<Grab>,
    first_grab: Option<Instant>,
    suspended: bool,
    resume_click: bool,
    unavailable: bool,
}

impl Pointer {
    pub fn request(&mut self, mode: MouseMode) {
        if self.requested != mode {
            self.held = None;
            self.requested = mode;
            self.unavailable = false;
        }
    }

    pub fn wants_grab(&self) -> bool {
        self.requested != MouseMode::Free
    }

    pub fn present(
        &mut self,
        window: &Arc<Window>,
        menu: bool,
        pending: bool,
    ) -> Option<&'static str> {
        if pending {
            // Keep the game's mode and any Ctrl+F8 suspension intact.
            self.held = None;
            return Some("New mouse   Press F8 to connect");
        }
        if !self.wants_grab() || !window.has_focus() {
            return None;
        }
        if self.suspended {
            return Some("Mouse free   Click or F8 to resume");
        }
        if self.held.is_none() && !self.unavailable && window.is_minimized() != Some(true) {
            self.unavailable = !self.grab(window);
        }
        if self.unavailable {
            return Some("Mouse grab unavailable   F8 to retry");
        }
        // One hint per game, even if a menu releases and reclaims the mouse.
        self.held.as_ref()?;
        let first = self.first_grab.get_or_insert_with(Instant::now);
        (first.elapsed().as_secs() < 4).then_some(if menu {
            "Ctrl+F1 Help    Ctrl+F8 Free mouse"
        } else {
            "Ctrl+F8 to release the mouse"
        })
    }

    fn grab(&mut self, window: &Arc<Window>) -> bool {
        let mut grab = Grab {
            window: window.clone(),
            clip: None,
        };
        if !grab.apply(self.requested) {
            return false;
        }
        self.held = Some(grab);
        true
    }

    pub fn suspend(&mut self) {
        self.held = None;
        // A menu can come and go while AX is in the background. Only an
        // explicit click in the game or F8 may authorize the next grab.
        self.suspended = true;
        self.resume_click = false;
    }

    pub fn resume(&mut self) {
        self.suspended = false;
        self.resume_click = false;
        self.unavailable = false;
    }

    pub fn window(&mut self, event: &WindowEvent, focused: bool, inside: bool) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => self.suspend(),
            WindowEvent::Resized(_)
            | WindowEvent::Moved(_)
            | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(grab) = &mut self.held {
                    if !focused
                        || !grab.window.has_focus()
                        || grab.window.is_minimized() == Some(true)
                    {
                        self.suspend();
                    } else if !grab.apply(self.requested) {
                        self.held = None;
                        self.unavailable = true;
                    }
                }
            }
            // Consume the whole activation click. Raw input and window events
            // need not deliver their button-down messages in the same order.
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if self.suspended && focused => {
                if state.is_pressed() {
                    self.resume_click = inside;
                } else if std::mem::take(&mut self.resume_click) && inside {
                    self.resume();
                }
            }
            _ => {}
        }
    }

    pub fn accepts(&self, inside: bool) -> bool {
        self.held.is_some() || (inside && (!self.suspended || !self.wants_grab()))
    }
}

#[cfg(windows)]
fn current_clip() -> Option<[i32; 4]> {
    let mut rect = RECT::default();
    // SAFETY: the output is local and valid for the call.
    (unsafe { GetClipCursor(&mut rect) } != 0).then_some([
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
    ])
}

struct Grab {
    window: Arc<Window>,
    #[cfg_attr(not(windows), allow(dead_code))]
    clip: Option<[i32; 4]>,
}

// X11 confines the pointer to the window. Game motion comes from raw device
// deltas, so a pinned cursor still steers.
#[cfg(not(windows))]
impl Grab {
    fn apply(&mut self, mode: MouseMode) -> bool {
        let window = &self.window;
        if window.set_cursor_grab(CursorGrabMode::Confined).is_err() {
            return false;
        }
        window.set_cursor_visible(mode != MouseMode::Captured);
        true
    }
}

#[cfg(not(windows))]
impl Drop for Grab {
    fn drop(&mut self) {
        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        self.window.set_cursor_visible(true);
    }
}

#[cfg(windows)]
impl Grab {
    fn apply(&mut self, mode: MouseMode) -> bool {
        // On Windows winit confines a hidden pointer to the client center.
        // Locked alone can pin the previous position outside the window.
        let window = &self.window;
        if window.set_cursor_grab(CursorGrabMode::Confined).is_err() {
            return false;
        }
        window.set_cursor_visible(mode != MouseMode::Captured);
        let (Ok(origin), Some(clip @ [l, t, r, b])) = (window.inner_position(), current_clip())
        else {
            return false;
        };
        // A partially offscreen window may have a smaller visible rectangle.
        let size = window.inner_size();
        if l < origin.x
            || t < origin.y
            || r > origin.x.saturating_add_unsigned(size.width)
            || b > origin.y.saturating_add_unsigned(size.height)
            || r <= l
            || b <= t
        {
            return false;
        }
        self.clip = Some(clip);
        mode != MouseMode::Captured || (r.abs_diff(l) == 1 && b.abs_diff(t) == 1)
    }
}

#[cfg(windows)]
impl Drop for Grab {
    fn drop(&mut self) {
        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        self.window.set_cursor_visible(true);
        // winit skips ClipCursor when focus has already moved. Only release
        // the unchanged rectangle we installed, never a new foreground grab.
        if self.clip.is_some() && self.clip == current_clip() {
            // SAFETY: a null rectangle releases the desktop cursor.
            unsafe {
                ClipCursor(std::ptr::null());
            }
        }
    }
}
