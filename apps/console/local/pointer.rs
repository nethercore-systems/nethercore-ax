//! One pointer per live Windows play window. No grab in a recording or replay.
use ax_core::game::MouseMode;
use std::{sync::Arc, time::Instant};
use windows_sys::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{ClipCursor, GetClipCursor},
};
use winit::{
    event::{MouseButton, WindowEvent},
    window::{CursorGrabMode, Window},
};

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
    clip: Option<[i32; 4]>,
}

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
