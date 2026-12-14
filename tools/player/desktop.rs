//! No-cartridge bootstrap.
use crate::surface;

use ax_bench::{
    cartridge::budget::{Budgets, Pool, Reservation},
    host::{HostVm, Profile},
};
use ax_graphics::{Blit, attachment, display::Display, texture};
use font8x8::{BASIC_FONTS, UnicodeFonts};
use std::{process::ExitCode, sync::Arc};
use wgpu as w;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};

type Result<T> = std::result::Result<T, &'static str>;

// One trusted, grant-free System label. No project, cart, launcher or callbacks.
fn status() -> Result<String> {
    HostVm::fixture(Profile::System, false)
        .and_then(|vm| vm.run(|lua| lua.load("return 'No cartridge loaded'").eval()))
        .map_err(|_| "system")
}

struct Idle<'a> {
    window: Arc<Window>,
    blit: Blit,
    label: w::BindGroup,
    width: u32,
    native: surface::Native<'a>,
    _label_charge: Reservation<'a>,
    #[cfg(all(test, windows))]
    presented: usize,
}

impl<'a> Idle<'a> {
    fn open(
        events: &ActiveEventLoop,
        errors: EventLoopProxy<()>,
        budgets: &'a Budgets,
    ) -> Result<Self> {
        let text = status()?;
        let attrs = Window::default_attributes()
            .with_title(format!("Nethercore AX Console — {text}"))
            .with_inner_size(LogicalSize::new(800, 450))
            .with_min_inner_size(LogicalSize::new(240, 100));
        let window = Arc::new(events.create_window(attrs).map_err(|_| "window")?);
        let (instance, surface) = surface::create(events, window.clone(), false)?;
        let (adapter, device, queue) =
            surface::device(&instance, Some(&surface), false, move || {
                let _ = errors.send_event(());
            })?;
        let display = Display::unconfigured(
            &adapter,
            device,
            queue,
            surface,
            window.inner_size().into(),
            false,
        )?;
        let device = &display.device;
        // Upload the static bitmap once, using the existing display-referred UI blit.
        let width = text.len() as u32 * 8;
        let bytes = width as usize * 8 * 4;
        let charge = budgets
            .reserve(Pool::PlannedGraphics, bytes)
            .map_err(|_| "frame_memory")?;
        let _upload = budgets
            .reserve(Pool::Temporary, bytes)
            .map_err(|_| "frame_memory")?;
        let mut pixels = vec![0; bytes];
        for (i, ch) in text.chars().enumerate() {
            for (y, row) in BASIC_FONTS.get(ch).ok_or("system")?.into_iter().enumerate() {
                for x in 0..8 {
                    let p = (y * width as usize + i * 8 + x) * 4;
                    let color = if row & (1 << x) == 0 {
                        [4, 7, 12, 255]
                    } else {
                        [200, 219, 255, 255]
                    };
                    pixels[p..p + 4].copy_from_slice(&color);
                }
            }
        }
        let image = texture(
            device,
            [width, 8],
            w::TextureFormat::Rgba8Unorm,
            w::TextureUsages::COPY_DST | w::TextureUsages::TEXTURE_BINDING,
        );
        display.queue.write_texture(
            image.as_image_copy(),
            &pixels,
            w::TexelCopyBufferLayout {
                bytes_per_row: Some(width * 4),
                ..Default::default()
            },
            image.size(),
        );
        display.queue.submit([]);
        let blit = Blit::new(device, display.format(), false);
        let label = blit.source(device, &image.create_view(&Default::default()));
        surface::drain(device)?;
        window.request_redraw();
        Ok(Self {
            window,
            blit,
            label,
            width,
            native: surface::Native::new(display),
            _label_charge: charge,
            #[cfg(all(test, windows))]
            presented: 0,
        })
    }

    fn redraw(&mut self, budgets: &'a Budgets) -> Result<()> {
        let size @ [w, h]: [u32; 2] = self.window.inner_size().into();
        if w == 0 || h == 0 || self.window.is_minimized() == Some(true) {
            return Ok(());
        }
        if w.max(h) > self.native.display.device.limits().max_texture_dimension_2d {
            return Err("surface_size");
        }
        let replacement = (self.native.output.as_ref().map(|c| c.0) != Some(size))
            .then(|| budgets.reserve(Pool::PlannedGraphics, w as usize * h as usize * 4))
            .transpose()
            .map_err(|_| "frame_memory")?;
        let Some(frame) = self.native.acquire(&self.window, size, replacement)? else {
            return Ok(());
        };
        let display = &self.native.display;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = display.device.create_command_encoder(&Default::default());
        let clear = w::Color {
            r: 4. / 255.,
            g: 7. / 255.,
            b: 12. / 255.,
            a: 1.,
        };
        {
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(attachment(&view, clear))],
                ..Default::default()
            });
            let scale = (2. * self.window.scale_factor()).round() as u32;
            let scale = scale.min(w / self.width).min(h / 8);
            let (width, height) = ((self.width * scale).max(1), (8 * scale).max(1));
            self.blit.draw(
                &mut pass,
                &self.label,
                [
                    ((w - width) / 2) as f32,
                    ((h - height) / 2) as f32,
                    width as f32,
                    height as f32,
                ],
            );
        }
        display.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        display.queue.present(frame);
        surface::drain(&display.device)?;
        #[cfg(all(test, windows))]
        {
            self.presented += 1;
        }
        Ok(())
    }
}

struct Desktop<'a> {
    budgets: &'a Budgets,
    errors: EventLoopProxy<()>,
    idle: Option<Idle<'a>>,
    result: Result<()>,
}

impl ApplicationHandler for Desktop<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.idle.is_none() && !events.exiting() {
            match Idle::open(events, self.errors.clone(), self.budgets) {
                Ok(idle) => self.idle = Some(idle),
                Err(e) => {
                    self.result = Err(e);
                    events.exit();
                }
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, (): ()) {
        if !events.exiting() {
            self.result = Err("device_error");
            events.exit();
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(idle) = &mut self.idle else { return };
        if events.exiting() {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => events.exit(),
            WindowEvent::Resized(_) => {
                idle.native.reconfigure = true;
                idle.window.request_redraw();
            }
            WindowEvent::Occluded(false)
            | WindowEvent::Focused(true)
            | WindowEvent::ScaleFactorChanged { .. } => idle.window.request_redraw(),
            WindowEvent::RedrawRequested => {
                self.result = idle.redraw(self.budgets);
                if self.result.is_err() {
                    events.exit();
                }
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.idle.take();
    }
}

fn run() -> Result<()> {
    #[cfg(test)]
    crate::compile_tests::device_boundary();
    let events = EventLoop::new().map_err(|_| "event_loop")?;
    let budgets = Budgets::new(32 << 20);
    let mut desktop = Desktop {
        budgets: &budgets,
        errors: events.create_proxy(),
        idle: None,
        result: Ok(()),
    };
    events.run_app(&mut desktop).map_err(|_| "event_loop")?;
    desktop.result
}

fn message(reason: &str) -> &'static str {
    match reason {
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

pub(super) fn open() -> ExitCode {
    // A backend panic also has no console on Windows. Never resume a failed session.
    match std::panic::catch_unwind(run).unwrap_or(Err("presentation")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            #[cfg(windows)]
            report(message(e));
            #[cfg(not(windows))]
            eprintln!("{}", message(e));
            ExitCode::FAILURE
        }
    }
}

#[test]
fn idle_status() {
    let label = status().unwrap();
    assert_eq!(label, "No cartridge loaded");
    assert!(label.chars().all(|ch| BASIC_FONTS.get(ch).is_some()));
    assert!(message("adapter").contains("graphics driver"));
    assert!(message("surface_lost").contains("Reopen"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows desktop and GPU"]
fn idle_surface() {
    use winit::platform::windows::EventLoopBuilderExtWindows;

    struct Probe<'a>(Desktop<'a>, bool);
    impl ApplicationHandler for Probe<'_> {
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        fn resumed(&mut self, events: &ActiveEventLoop) {
            let host = &mut self.0;
            host.resumed(events);
            host.result.unwrap();
            let b = host.budgets;
            let idle = host.idle.as_mut().unwrap();
            let window = Arc::downgrade(&idle.window);
            let id = idle.window.id();
            assert_eq!(
                idle.window.title(),
                "Nethercore AX Console — No cartridge loaded"
            );
            assert_eq!(b.usage(Pool::Temporary).live, 0);
            let label = b.usage(Pool::PlannedGraphics).live;
            let pressure = b
                .reserve(Pool::PlannedGraphics, (128 << 20) - label)
                .unwrap();
            assert_eq!(idle.redraw(b), Err("frame_memory"));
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
            assert_eq!(live, label + (config.width * config.height * 4) as usize);
            host.window_event(events, id, WindowEvent::CloseRequested);
            assert!(events.exiting());
            host.exiting(events);
            assert!(window.upgrade().is_none());
            assert_eq!(b.usage(Pool::PlannedGraphics).live, 0);
            println!(
                "refused before acquisition; presented {}x{} {:?}; graphics {live} -> 0; window released",
                config.width, config.height, config.format
            );
            self.1 = true;
        }
    }
    let events = EventLoop::builder().with_any_thread(true).build().unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut probe = Probe(
        Desktop {
            budgets: &budgets,
            errors: events.create_proxy(),
            idle: None,
            result: Ok(()),
        },
        false,
    );
    events.run_app(&mut probe).unwrap();
    assert!(probe.1);
}
