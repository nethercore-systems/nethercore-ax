//! One event loop; each handoff ends the current window's lifetime.
use crate::{
    launcher::{Choice, Launcher},
    surface,
};

use ax_core::cartridge::budget::{Budgets, Pool, Reservation};
use ax_graphics::{
    attachment,
    canvas::{self, Bitmap},
    display::Display,
};
use std::{path::PathBuf, process::ExitCode, sync::Arc};
use wgpu as w;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, KeyCode, NamedKey, PhysicalKey},
    platform::{
        modifier_supplement::KeyEventExtModifierSupplement, run_on_demand::EventLoopExtRunOnDemand,
    },
    window::{Window, WindowId},
};

type Result<T> = std::result::Result<T, &'static str>;

#[cfg(desktop)]
pub(crate) fn canvas([w, h]: [u32; 2]) -> canvas::Canvas {
    canvas::Canvas::new([0, 0, w.max(1), h.max(1)], Some([480, 270]))
}

// Windows can report an arrow as a physical keypad key. Both System
// surfaces navigate by its logical meaning after physical binding capture.
pub(crate) fn navigation(logical: &Key, physical: PhysicalKey) -> Option<&'static str> {
    match (logical, physical) {
        (Key::Named(NamedKey::ArrowDown), _) => Some("Down"),
        (Key::Named(NamedKey::ArrowUp), _) => Some("Up"),
        (_, PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter)) => Some("Enter"),
        (_, PhysicalKey::Code(KeyCode::ArrowDown | KeyCode::Tab)) => Some("Down"),
        (_, PhysicalKey::Code(KeyCode::ArrowUp)) => Some("Up"),
        (_, PhysicalKey::Code(KeyCode::Escape)) => Some("Escape"),
        _ => None,
    }
}

#[test]
fn system_arrows_take_precedence_over_keypad_digits() {
    for (arrow, pad, digit, action) in [
        (NamedKey::ArrowDown, KeyCode::Numpad2, "2", "Down"),
        (NamedKey::ArrowUp, KeyCode::Numpad8, "8", "Up"),
    ] {
        assert_eq!(navigation(&Key::Named(arrow), pad.into()), Some(action));
        assert_eq!(navigation(&Key::Character(digit.into()), pad.into()), None);
    }
}

fn title(menu: &Launcher<'_>) -> String {
    if let Some(result) = menu.report.first() {
        format!("Nethercore AX Console: {result}")
    } else if menu.owner != 0 {
        format!("Nethercore AX Console {}: Join", menu.owner + 1)
    } else {
        "Nethercore AX Console: Local cartridges".into()
    }
}

struct Idle<'a> {
    window: Arc<Window>,
    bitmap: Bitmap,
    pointer: [f64; 2],
    wheel: f64,
    #[cfg(desktop)]
    pad: crate::local::ButtonCapture,
    #[cfg(desktop)]
    next_pad: std::time::Instant,
    failed: Arc<std::sync::atomic::AtomicBool>,
    native: surface::Native<'a>,
    _label_charge: Reservation<'a>,
    #[cfg(all(test, desktop))]
    presented: usize,
}

impl<'a> Idle<'a> {
    fn open(
        events: &ActiveEventLoop,
        errors: EventLoopProxy<()>,
        budgets: &'a Budgets,
        menu: &mut Launcher<'_>,
    ) -> Result<Self> {
        let attrs = Window::default_attributes()
            .with_title(title(menu))
            .with_inner_size(LogicalSize::new(960, 540))
            .with_min_inner_size(LogicalSize::new(480, 270));
        let window = Arc::new(events.create_window(attrs).map_err(|_| "window")?);
        #[cfg(desktop)]
        let result = crate::video::attach(events, window.clone(), menu.video.instance.as_ref());
        #[cfg(not(desktop))]
        let result = surface::create(events, window.clone(), false);
        let (instance, surface) = result?;
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let owner = Arc::downgrade(&failed);
        let notify = move || {
            if let Some(flag) = owner.upgrade() {
                flag.store(true, std::sync::atomic::Ordering::Release);
                let _ = errors.send_event(());
            }
        };
        #[cfg(desktop)]
        let (adapter, device, queue) = menu.video.open(instance, &surface, notify)?;
        #[cfg(not(desktop))]
        let (adapter, device, queue) = surface::device(&instance, Some(&surface), false, notify)?;
        let display = Display::unconfigured(
            &adapter,
            device,
            queue,
            surface,
            window.inner_size().into(),
            false,
        )?;
        let device = &display.device;
        let charge = budgets
            .reserve(Pool::PlannedGraphics, canvas::TEXTURE_BYTES)
            .map_err(|_| "frame_memory")?;
        let upload = surface::Staging::for_bitmap(device, &display.queue, budgets, [])
            .map_err(|_| "frame_memory")?;
        let bitmap = upload.install_bitmap(display.format(), [])?;
        window.request_redraw();
        Ok(Self {
            window,
            bitmap,
            pointer: [-1.; 2],
            wheel: 0.,
            #[cfg(desktop)]
            pad: Default::default(),
            #[cfg(desktop)]
            next_pad: std::time::Instant::now(),
            failed,
            native: surface::Native::new(display),
            _label_charge: charge,
            #[cfg(all(test, desktop))]
            presented: 0,
        })
    }

    fn redraw(&mut self, budgets: &'a Budgets, menu: &mut Launcher<'a>) -> Result<()> {
        let size @ [w, h]: [u32; 2] = self.window.inner_size().into();
        if w == 0 || h == 0 || self.window.is_minimized() == Some(true) {
            return Ok(());
        }
        if w.max(h) > self.native.display.device.limits().max_texture_dimension_2d {
            return Err("surface_size");
        }
        let grid = menu.reflow(size, self.window.scale_factor());
        let (quads, _charge) = menu.paint(budgets)?;
        let texels = grid.texels(&quads);
        let (mut ui, _plan) =
            surface::hud_frame(&self.native.display.device, budgets, quads.len(), texels)?;
        ui.view(size, grid, &quads);
        let bytes = ui.planned_bytes();
        let _gpu = budgets
            .reserve(Pool::PlannedGraphics, bytes)
            .map_err(|_| "frame_memory")?;
        let _upload = budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| "frame_memory")?;
        let Some(frame) = self.native.acquire(&self.window, size, budgets)? else {
            return Ok(());
        };
        let display = &self.native.display;
        let ui = surface::hud_upload(&display.device, &ui)?;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = display.device.create_command_encoder(&Default::default());
        let clear = w::Color {
            r: 4. / 255.,
            g: 7. / 255.,
            b: 12. / 255.,
            a: 1.,
        };
        {
            let _pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(attachment(&view, clear))],
                ..Default::default()
            });
        }
        self.bitmap.draw(&display.device, &mut encoder, &view, &ui);
        display.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        display.queue.present(frame);
        surface::drain(&display.device)?;
        #[cfg(all(test, desktop))]
        {
            self.presented += 1;
        }
        Ok(())
    }
}

struct Desktop<'a> {
    menu: Launcher<'a>,
    play: bool,
    budgets: &'a Budgets,
    errors: EventLoopProxy<()>,
    idle: Option<Idle<'a>>,
    result: Result<()>,
}

impl Desktop<'_> {
    fn action(&mut self, events: &ActiveEventLoop, action: &str) {
        let Some(idle) = &mut self.idle else { return };
        if action == "blur" {
            idle.wheel = 0.;
        }
        let grid = self
            .menu
            .reflow(idle.window.inner_size().into(), idle.window.scale_factor());
        let point = grid.pointer(idle.pointer);
        if point.is_none() && matches!(action, "WheelDown" | "WheelUp") {
            return;
        }
        let point = point.unwrap_or([-1.; 2]);
        let caption = (self.menu.owner, self.menu.report.is_empty());
        match self
            .menu
            .event(action, point, |session| pick(&idle.window, session))
        {
            Ok(true) => {
                self.play = true;
                events.exit();
            }
            Err(_) => {
                self.result = Err("system");
                events.exit();
            }
            #[cfg(desktop)]
            Ok(false) if self.menu.close => return events.exit(),
            Ok(false) => (),
        }
        if caption != (self.menu.owner, self.menu.report.is_empty()) {
            idle.window.set_title(&title(&self.menu));
        }
        idle.window.request_redraw();
    }
}

impl ApplicationHandler for Desktop<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.idle.is_none() && !events.exiting() {
            match Idle::open(events, self.errors.clone(), self.budgets, &mut self.menu) {
                Ok(idle) => self.idle = Some(idle),
                Err(e) => {
                    self.result = Err(e);
                    events.exit();
                }
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, (): ()) {
        if !events.exiting()
            && self
                .idle
                .as_ref()
                .is_some_and(|i| i.failed.load(std::sync::atomic::Ordering::Acquire))
        {
            self.result = Err("device_error");
            events.exit();
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        #[cfg(desktop)]
        crate::local::observe_window(&event);
        let Some(idle) = &mut self.idle else { return };
        if events.exiting() || id != idle.window.id() {
            return;
        }
        #[cfg(desktop)]
        if self.menu.capture_binding(&event, idle.window.has_focus()) {
            return idle.window.request_redraw();
        }
        let action = match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => return events.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                idle.native.reconfigure = true;
                "blur"
            }
            WindowEvent::Occluded(false) | WindowEvent::Focused(true) => {
                return idle.window.request_redraw();
            }
            WindowEvent::Focused(false) | WindowEvent::CursorLeft { .. } => {
                #[cfg(desktop)]
                if matches!(event, WindowEvent::Focused(false)) {
                    idle.pad = Default::default();
                }
                idle.pointer = [-1.; 2];
                "blur"
            }
            WindowEvent::CursorMoved { position, .. } => {
                idle.pointer = position.into();
                return;
            }
            WindowEvent::MouseWheel { delta, .. } if idle.window.has_focus() => {
                idle.wheel += match delta {
                    MouseScrollDelta::LineDelta(_, lines) => f64::from(lines),
                    MouseScrollDelta::PixelDelta(p) => p.y / (44. * idle.window.scale_factor()),
                };
                if idle.wheel.abs() < 1. {
                    return;
                }
                let up = idle.wheel > 0.;
                idle.wheel = idle.wheel.fract();
                if up { "WheelUp" } else { "WheelDown" }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if idle.window.has_focus() => {
                if state.is_pressed() {
                    "down"
                } else {
                    "up"
                }
            }
            WindowEvent::KeyboardInput {
                ref event,
                is_synthetic: false,
                ..
            } if idle.window.has_focus() && event.state.is_pressed() && !event.repeat => {
                if let Some(action) = navigation(&event.logical_key, event.physical_key) {
                    action
                } else if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::Backspace => "Backspace",
                        KeyCode::F4 if !self.menu.report.is_empty() => "F4",
                        _ if event.text_with_all_modifiers() == Some("\x16") => "Paste",
                        _ if event
                            .text
                            .as_deref()
                            .is_some_and(|s| matches!(s.as_bytes(), [b' '..=b'~'])) =>
                        {
                            event.text.as_deref().unwrap()
                        }
                        KeyCode::Digit0 | KeyCode::Numpad0 => "0",
                        KeyCode::Digit1 | KeyCode::Numpad1 => "1",
                        KeyCode::Digit2 | KeyCode::Numpad2 => "2",
                        KeyCode::Digit3 | KeyCode::Numpad3 => "3",
                        KeyCode::Digit4 | KeyCode::Numpad4 => "4",
                        KeyCode::Digit5 | KeyCode::Numpad5 => "5",
                        KeyCode::Digit6 | KeyCode::Numpad6 => "6",
                        KeyCode::Digit7 | KeyCode::Numpad7 => "7",
                        KeyCode::Digit8 | KeyCode::Numpad8 => "8",
                        KeyCode::Digit9 | KeyCode::Numpad9 => "9",
                        _ => return,
                    }
                } else {
                    return;
                }
            }
            WindowEvent::RedrawRequested => {
                self.result = idle.redraw(self.budgets, &mut self.menu);
                if self.result.is_err() {
                    events.exit();
                }
                return;
            }
            _ => return,
        };
        self.action(events, action);
    }

    #[cfg(desktop)]
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        // A completed inspection wakes the event loop via the same proxy as device errors.
        if self.menu.poll_library()
            && let Some(idle) = &self.idle
        {
            idle.window.request_redraw();
        }
        let Some(idle) = &mut self.idle else { return };
        let focused = idle.window.has_focus() && idle.window.is_minimized() != Some(true);
        if self.menu.listening() || self.menu.waiting || !focused {
            idle.pad = Default::default();
        }
        if self.menu.listening() && focused {
            if self.menu.poll_binding() {
                idle.window.request_redraw();
            }
            events.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                std::time::Instant::now() + std::time::Duration::from_millis(8),
            ));
        } else if !self.menu.waiting && focused && !events.exiting() {
            use std::time::{Duration, Instant};
            let now = Instant::now();
            let mut action = None;
            if now >= idle.next_pad {
                action = idle.pad.navigation();
                idle.next_pad =
                    now + Duration::from_millis(if idle.pad.connected() { 16 } else { 500 });
            }
            events.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(idle.next_pad));
            if let Some(action) = action {
                self.action(events, action);
                // This action can start a room or a binding listener.
                events.set_control_flow(winit::event_loop::ControlFlow::Poll);
            }
        } else if !self.menu.waiting {
            events.set_control_flow(winit::event_loop::ControlFlow::Wait);
        } else if !events.exiting() {
            let ready = self.menu.poll();
            if (self.menu.take_redraw() || !self.menu.waiting)
                && let Some(idle) = &self.idle
            {
                idle.window.request_redraw();
            }
            if ready {
                self.play = true;
                events.exit();
            } else if self.menu.close {
                events.exit();
            } else if self.menu.waiting_on_pipe() {
                // Local child invitations have no worker to wake the loop.
                events.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                    std::time::Instant::now() + std::time::Duration::from_millis(20),
                ));
            } else {
                events.set_control_flow(winit::event_loop::ControlFlow::Wait);
            }
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        #[cfg(desktop)]
        if let Some(idle) = &self.idle {
            self.menu.video.display = idle.window.current_monitor();
        }
        self.idle.take();
    }
}

#[cfg(windows)]
fn pick(window: &Window, choice: Choice) -> Result<Option<PathBuf>> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::{Win32::UI::Controls::Dialogs::*, w};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let error = "Cannot open the file dialog. Try again.";
    let RawWindowHandle::Win32(handle) = window.window_handle().map_err(|_| error)?.as_raw() else {
        return Err(error);
    };
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: handle.hwnd.get() as _,
        lpstrFilter: match choice {
            Choice::Session => w!("Session files\0*.json\0"),
            Choice::Cartridge => w!("AX cartridges\0*.axrom\0"),
            Choice::Recording => w!("Seat recordings (requires schema.json)\0*.bin\0"),
        },
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER
            | OFN_HIDEREADONLY,
        ..Default::default()
    };
    // SAFETY: live owner on its event thread, double-NUL filters and writable
    // UTF-16 buffer remain valid for the synchronous common dialog.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        // SAFETY: read this thread's dialog status immediately after failure.
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(error)
        };
    }
    let end = path.iter().position(|c| *c == 0).ok_or(error)?;
    Ok(Some(OsString::from_wide(&path[..end]).into()))
}
/// Linux: ask the desktop's file chooser through zenity, which GNOME, Cinnamon,
/// MATE and Xfce ship, or kdialog on KDE. Cancel returns `None`.
#[cfg(all(desktop, not(windows)))]
fn pick(_: &Window, choice: Choice) -> Result<Option<PathBuf>> {
    use std::process::Command;
    let error = "Cannot open the file dialog. Install zenity or kdialog and try again.";
    let (title, label, pattern) = match choice {
        Choice::Session => ("Open a session", "Session files", "*.json"),
        Choice::Cartridge => ("Open a cartridge", "AX cartridges", "*.axrom"),
        Choice::Recording => (
            "Open a seat recording",
            "Seat recordings (requires schema.json)",
            "*.bin",
        ),
    };
    let zenity = Command::new("zenity")
        .args(["--file-selection", "--title", title])
        .arg(format!("--file-filter={label} | {pattern}"))
        .output();
    let output = match zenity {
        Ok(output) => output,
        Err(_) => Command::new("kdialog")
            .args(["--title", title, "--getopenfilename", "."])
            .arg(format!("{pattern}|{label}"))
            .output()
            .map_err(|_| error)?,
    };
    if !output.status.success() {
        // Both tools exit 1 on cancel.
        return if output.status.code() == Some(1) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    let text = String::from_utf8(output.stdout).map_err(|_| error)?;
    let path = text.trim_end_matches(['\n', '\r']);
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}
#[cfg(not(desktop))]
fn pick(_: &Window, _: Choice) -> Result<Option<PathBuf>> {
    Err("Offline play requires Windows or Linux.")
}

fn run(path: Option<PathBuf>, standalone: bool) -> Result<()> {
    #[cfg(test)]
    crate::compile_tests::device_boundary();
    let mut events = event_loop()?;
    let budgets = Budgets::new(32 << 20);
    let mut desktop = Desktop {
        menu: Launcher::new(&budgets)?,
        play: false,
        budgets: &budgets,
        errors: events.create_proxy(),
        idle: None,
        result: Ok(()),
    };
    #[cfg(desktop)]
    if let Some(base) = data_base() {
        desktop.menu.open_library(&base);
    }
    #[cfg(desktop)]
    if standalone && desktop.menu.owner == 0 {
        let base = data_base();
        desktop.menu.progress = Some(crate::launcher::progress::Progress::open(base.as_deref()));
    }
    if let Some(path) = path
        && let Err(message) = desktop.menu.select_startup(path, standalone)
    {
        desktop.menu.back(message);
    }
    #[cfg(desktop)]
    {
        let proxy = events.create_proxy();
        let wake = move || {
            let _ = proxy.send_event(());
        };
        desktop.menu.set_room_wake(wake.clone());
        desktop.menu.check_library(wake);
    }
    loop {
        desktop.play = false;
        events.set_control_flow(winit::event_loop::ControlFlow::Wait);
        events
            .run_app_on_demand(&mut desktop)
            .map_err(|_| "event_loop")?;
        desktop.result?;
        if !desktop.play {
            return Ok(());
        }
        #[cfg(desktop)]
        if let Some(wire) = desktop.menu.connection.take() {
            desktop.menu.peer(&mut events, wire);
            desktop
                .menu
                .event("reset", [-1.; 2], |_| unreachable!())
                .map_err(|_| "system")?;
            continue;
        }
        // A local game never published a port. Keep the invitation for return.
        let result = desktop.menu.play(|menu, game, schema, presented| {
            #[cfg(desktop)]
            {
                super::presentation::play(
                    &mut events,
                    menu.media(),
                    &budgets,
                    (game, schema),
                    menu.slots(),
                    menu.local_player(),
                    presented,
                )
                .map_err(Into::into)
            }
            #[cfg(not(desktop))]
            {
                let _ = (menu, game, schema, presented);
                Err("Offline play requires Windows or Linux.".into())
            }
        });
        desktop.menu.finish_play(result);
        desktop
            .menu
            .event("reset", [-1.; 2], |_| unreachable!())
            .map_err(|_| "system")?;
    }
}

/// Open the window system. Linux play reads each key, button and motion once
/// from raw X11 events, which winit's Wayland backend doesn't deliver for keys
/// and buttons. Choose X11 even inside a Wayland session, where XWayland serves it.
pub(super) fn event_loop() -> Result<EventLoop<()>> {
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        EventLoop::builder()
            .with_x11()
            .build()
            .map_err(|_| "x11_unavailable")
    }
    #[cfg(not(target_os = "linux"))]
    EventLoop::new().map_err(|_| "event_loop")
}

fn message(reason: &str) -> &'static str {
    match reason {
        "x11_unavailable" => {
            "Nethercore AX Console needs an X11 display. On a Wayland desktop, install or turn on XWayland and check that DISPLAY is set."
        }
        "window" | "event_loop" => {
            "Nethercore AX Console couldn't open a window. Close other apps and try again."
        }
        "system" => "Nethercore AX Console couldn't start. Try a fresh copy of the app.",
        "surface_size" | "frame_memory" => {
            "Nethercore AX Console couldn't display a window this large. Reopen the app and use a smaller window."
        }
        "adapter"
        | "device"
        | "surface"
        | "no_presentable_surface"
        | "unsupported_surface_format" => {
            "Nethercore AX Console couldn't start graphics. Check your graphics driver and reopen the app."
        }
        _ => {
            "Nethercore AX Console stopped displaying the window. Reopen the app. If this continues, check your graphics driver."
        }
    }
}

/// The per-user application data root: `%LOCALAPPDATA%` on Windows, and
/// `$XDG_DATA_HOME` (default `~/.local/share`) elsewhere.
#[cfg(desktop)]
pub(super) fn data_base() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    // XDG ignores a relative XDG_DATA_HOME. A fresh account may not have the
    // base yet; the spec creates missing data directories with mode 0700.
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::DirBuilderExt;
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|v| v.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&base);
        Some(base)
    }
}

/// Linux: print the fatal message and, when a desktop is present, show it too.
#[cfg(all(desktop, not(windows)))]
fn report(text: &str) {
    eprintln!("{text}");
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let _ = std::process::Command::new("zenity")
            .args([
                "--error",
                "--title",
                "Nethercore AX Console",
                "--text",
                text,
            ])
            .status();
    }
}

#[cfg(windows)]
fn report(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let body: Vec<_> = text.encode_utf16().chain([0]).collect();
    // SAFETY: both strings are NUL-terminated and live until the synchronous call returns.
    // No owner window or working graphics device is required for fatal recovery.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            windows_sys::w!("Nethercore AX Console"),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub(super) fn open(path: Option<PathBuf>, standalone: bool) -> ExitCode {
    // A backend panic also has no console on Windows. Never resume a failed session.
    match std::panic::catch_unwind(|| run(path, standalone)).unwrap_or(Err("presentation")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            #[cfg(desktop)]
            report(message(e));
            #[cfg(not(desktop))]
            eprintln!("{}", message(e));
            ExitCode::FAILURE
        }
    }
}

#[test]
fn launcher_status() {
    let budgets = Budgets::new(32 << 20);
    let menu = Launcher::new(&budgets).unwrap();
    assert!(!menu.paint(&budgets).unwrap().0.is_empty());
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    assert!(message("adapter").contains("graphics driver"));
    assert!(message("surface_lost").contains("Reopen"));
}

#[cfg(desktop)]
#[test]
#[ignore = "requires a desktop session and GPU"]
fn idle_surface() {
    #[cfg(windows)]
    use winit::platform::windows::EventLoopBuilderExtWindows;
    #[cfg(not(windows))]
    use winit::platform::x11::EventLoopBuilderExtX11;

    struct Probe<'a>(Desktop<'a>, bool);
    impl ApplicationHandler for Probe<'_> {
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn resumed(&mut self, events: &ActiveEventLoop) {
            let host = &mut self.0;
            let prior = host.menu.video.instance.clone().unwrap();
            let reusable = crate::video::current(&prior);
            host.resumed(events);
            host.result.unwrap();
            let active = host.menu.video.instance.as_ref().unwrap();
            assert_eq!(&prior == active, reusable);
            let mut seen = std::collections::BTreeSet::new();
            for (id, label) in &host.menu.video.adapters {
                assert!(seen.insert(id), "duplicate graphics choice {label}");
                eprintln!("graphics choice {label}");
            }
            let b = host.budgets;
            let idle = host.idle.as_mut().unwrap();
            let window = Arc::downgrade(&idle.window);
            let id = idle.window.id();
            if self.1 {
                host.menu
                    .system_handler("error('Choose a regular local file.')");
                host.window_event(events, id, WindowEvent::Focused(false));
                assert!(events.exiting());
                return;
            }
            // winit reads titles back only on Windows; X11 and Wayland return "".
            #[cfg(windows)]
            assert_eq!(
                idle.window.title(),
                "Nethercore AX Console: Local cartridges"
            );
            assert_eq!(b.usage(Pool::Temporary).live, 0);
            let label = b.usage(Pool::PlannedGraphics).live;
            let pressure = b
                .reserve(Pool::PlannedGraphics, b.remaining(Pool::PlannedGraphics))
                .unwrap();
            assert_eq!(idle.redraw(b, &mut host.menu), Err("frame_memory"));
            assert_eq!(idle.native.acquisitions, 0);
            assert!(idle.native.display.surface.get_configuration().is_none());
            drop(pressure);
            host.resumed(events);
            assert_eq!(host.idle.as_ref().unwrap().window.id(), id);
            host.window_event(events, id, WindowEvent::RedrawRequested);
            host.result.unwrap();
            let idle = host.idle.as_ref().unwrap();
            assert_eq!(idle.presented, 1);
            let config = idle.native.display.surface.get_configuration().unwrap();
            let live = b.usage(Pool::PlannedGraphics).live;
            assert_eq!(live, label);
            assert_eq!(
                b.usage(Pool::Display).live,
                (config.width * config.height * 4) as usize
            );
            host.window_event(events, id, WindowEvent::CloseRequested);
            assert!(events.exiting());
            host.exiting(events);
            assert!(window.upgrade().is_none());
            assert!(host.menu.video.instance.is_some());
            assert_eq!(b.usage(Pool::PlannedGraphics).live, 0);
            assert_eq!(b.usage(Pool::Display).live, 0);
            println!(
                "refused before acquisition; presented {}x{} {:?}; graphics {live} -> 0; window released",
                config.width, config.height, config.format
            );
            self.1 = true;
        }
    }
    let mut events = EventLoop::builder().with_any_thread(true).build().unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut probe = Probe(
        Desktop {
            menu: Launcher::new(&budgets).unwrap(),
            play: false,
            budgets: &budgets,
            errors: events.create_proxy(),
            idle: None,
            result: Ok(()),
        },
        false,
    );
    // An instance with no DXGI factory cannot confirm its adapter list.
    // It must be replaced before the first paint, even on Vulkan systems.
    let mut desc = w::InstanceDescriptor::new_without_display_handle();
    desc.backends = w::Backends::empty();
    let unknown = w::Instance::new(desc);
    assert!(!crate::video::current(&unknown));
    probe.0.menu.video.instance = Some(unknown);
    events.run_app_on_demand(&mut probe).unwrap();
    assert!(probe.1);
    events.run_app_on_demand(&mut probe).unwrap();
    assert_eq!(probe.0.result, Err("system"));
    assert!(!probe.0.play);
}
