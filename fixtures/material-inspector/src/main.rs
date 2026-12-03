mod inspector;
mod view;
use std::{error::Error, sync::Arc};
use view::View;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};
#[derive(Default)]
struct Host {
    view: Option<View>,
    cursor: Option<PhysicalPosition<f64>>,
    drag: Option<MouseButton>,
    failure: Option<Box<dyn Error>>,
}
impl Host {
    fn event(
        &mut self,
        events: &ActiveEventLoop,
        event: WindowEvent,
    ) -> Result<(), Box<dyn Error>> {
        let Some(v) = self.view.as_mut() else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(_) => v.resize(),
            WindowEvent::RedrawRequested => v.render()?,
            WindowEvent::Occluded(false) => v.window.request_redraw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                if self.drag.is_some() {
                    let (x, y) = v.pointer(position.x, position.y);
                    v.input("move", x, y)?;
                }
            }
            WindowEvent::Focused(false) => {
                self.drag = None;
                self.cursor = None;
                v.input("up", 0., 0.)?;
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput { state, button, .. }
                if matches!(button, MouseButton::Left | MouseButton::Right) =>
            {
                if state == ElementState::Released && self.drag == Some(button) {
                    self.drag = None;
                    v.input("up", 0., 0.)?;
                } else if state == ElementState::Pressed
                    && let Some(p) = self.cursor
                {
                    self.drag = Some(button);
                    let (x, y) = v.pointer(p.x, p.y);
                    v.input(
                        if button == MouseButton::Left {
                            "left"
                        } else {
                            "right"
                        },
                        x,
                        y,
                    )?;
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                let (action, x, y) = match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) => {
                        events.exit();
                        return Ok(());
                    }
                    Key::Named(NamedKey::Tab | NamedKey::ArrowDown) => ("next", 0., 0.),
                    Key::Named(NamedKey::ArrowUp) => ("prev", 0., 0.),
                    Key::Named(NamedKey::ArrowLeft) => ("less", 0., 0.),
                    Key::Named(NamedKey::ArrowRight) => ("more", 0., 0.),
                    Key::Character(c) => match c.to_ascii_lowercase().as_str() {
                        "r" => ("reset", 0., 0.),
                        "u" if !event.repeat => ("mode", 0., 0.),
                        "w" => ("orbit", 0., 0.09),
                        "s" => ("orbit", 0., -0.09),
                        "a" => ("orbit", -0.09, 0.),
                        "d" => ("orbit", 0.09, 0.),
                        "i" => ("light", 0., 0.12),
                        "k" => ("light", 0., -0.12),
                        "j" => ("light", -0.12, 0.),
                        "l" => ("light", 0.12, 0.),
                        _ => return Ok(()),
                    },
                    _ => return Ok(()),
                };
                v.input(action, x, y)?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl ApplicationHandler for Host {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        let open = || -> Result<View, Box<dyn Error>> {
            let window = Arc::new(
                events.create_window(
                    Window::default_attributes()
                        .with_title("AX / Material Lab")
                        .with_inner_size(LogicalSize::new(960, 600))
                        .with_min_inner_size(LogicalSize::new(640, 360)),
                )?,
            );
            pollster::block_on(View::new(events, window))
        };
        match open() {
            Ok(v) => {
                v.window.request_redraw();
                self.view = Some(v)
            }
            Err(e) => {
                self.failure = Some(e);
                events.exit()
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Err(e) = self.event(events, event) {
            self.failure = Some(e);
            events.exit()
        }
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let mut app = Host::default();
    EventLoop::new()?.run_app(&mut app)?;
    match app.failure {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
