//! Windowed front-end: a winit event loop that feeds real keyboard/mouse input
//! into a [`Simulation`] and presents Yantra frames.

use crate::input::InputState;
use crate::render::Renderer;
use crate::scene::Scene;
use crate::script::Simulation;
use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::CursorGrabMode;

pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// If true, the engine grabs and hides the cursor while the window is
    /// focused. The simulation can toggle this through the shared flag.
    pub grab_cursor: bool,
    pub cursor_grab_flag: Arc<AtomicBool>,
}

impl WindowConfig {
    pub fn new(title: &str, width: u32, height: u32) -> Self {
        Self {
            title: title.to_string(),
            width,
            height,
            grab_cursor: false,
            cursor_grab_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with_cursor_grab(mut self, grab: bool) -> Self {
        self.grab_cursor = grab;
        self.cursor_grab_flag.store(grab, Ordering::Relaxed);
        self
    }
}

/// Map a winit physical key to Yantra's portable key name.
pub fn key_name(code: KeyCode) -> Option<String> {
    let name = match code {
        KeyCode::KeyA => "A".into(),
        KeyCode::KeyB => "B".into(),
        KeyCode::KeyC => "C".into(),
        KeyCode::KeyD => "D".into(),
        KeyCode::KeyE => "E".into(),
        KeyCode::KeyF => "F".into(),
        KeyCode::KeyG => "G".into(),
        KeyCode::KeyH => "H".into(),
        KeyCode::KeyI => "I".into(),
        KeyCode::KeyJ => "J".into(),
        KeyCode::KeyK => "K".into(),
        KeyCode::KeyL => "L".into(),
        KeyCode::KeyM => "M".into(),
        KeyCode::KeyN => "N".into(),
        KeyCode::KeyO => "O".into(),
        KeyCode::KeyP => "P".into(),
        KeyCode::KeyQ => "Q".into(),
        KeyCode::KeyR => "R".into(),
        KeyCode::KeyS => "S".into(),
        KeyCode::KeyT => "T".into(),
        KeyCode::KeyU => "U".into(),
        KeyCode::KeyV => "V".into(),
        KeyCode::KeyW => "W".into(),
        KeyCode::KeyX => "X".into(),
        KeyCode::KeyY => "Y".into(),
        KeyCode::KeyZ => "Z".into(),
        KeyCode::Digit0 => "0".into(),
        KeyCode::Digit1 => "1".into(),
        KeyCode::Digit2 => "2".into(),
        KeyCode::Digit3 => "3".into(),
        KeyCode::Digit4 => "4".into(),
        KeyCode::Digit5 => "5".into(),
        KeyCode::Digit6 => "6".into(),
        KeyCode::Digit7 => "7".into(),
        KeyCode::Digit8 => "8".into(),
        KeyCode::Digit9 => "9".into(),
        KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift".into(),
        KeyCode::ControlLeft | KeyCode::ControlRight => "Ctrl".into(),
        KeyCode::AltLeft | KeyCode::AltRight => "Alt".into(),
        KeyCode::Space => "Space".into(),
        KeyCode::Enter | KeyCode::NumpadEnter => "Enter".into(),
        KeyCode::Escape => "Escape".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::Backspace => "Backspace".into(),
        KeyCode::ArrowUp => "Up".into(),
        KeyCode::ArrowDown => "Down".into(),
        KeyCode::ArrowLeft => "Left".into(),
        KeyCode::ArrowRight => "Right".into(),
        KeyCode::Minus => "Minus".into(),
        KeyCode::Equal => "Equal".into(),
        KeyCode::Comma => "Comma".into(),
        KeyCode::Period => "Period".into(),
        KeyCode::Slash => "Slash".into(),
        KeyCode::F1 => "F1".into(),
        KeyCode::F2 => "F2".into(),
        KeyCode::F3 => "F3".into(),
        KeyCode::F4 => "F4".into(),
        KeyCode::F5 => "F5".into(),
        KeyCode::F6 => "F6".into(),
        KeyCode::F7 => "F7".into(),
        KeyCode::F8 => "F8".into(),
        KeyCode::F9 => "F9".into(),
        KeyCode::F10 => "F10".into(),
        KeyCode::F11 => "F11".into(),
        KeyCode::F12 => "F12".into(),
        _ => return None,
    };
    Some(name)
}

/// Run a simulation inside a real OS window until the user closes it.
pub fn run_windowed(
    mut sim: Box<dyn Simulation>,
    scene: &Scene,
    asset_root: PathBuf,
    config: WindowConfig,
) -> Result<()> {
    let event_loop = EventLoop::new().map_err(|e| anyhow!("failed to create event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let window = Arc::new(
        winit::window::WindowBuilder::new()
            .with_title(&config.title)
            .with_inner_size(LogicalSize::new(config.width as f64, config.height as f64))
            .with_min_inner_size(LogicalSize::new(640.0, 360.0))
            .build(&event_loop)
            .map_err(|e| anyhow!("failed to create window: {e}"))?,
    );
    let mut renderer = Renderer::new_windowed(window.clone())?;
    renderer.load_scene(scene, &asset_root)?;
    let scene = scene.clone();
    let grab_flag = config.cursor_grab_flag.clone();
    let _ = &scene;

    let mut input = InputState::default();
    let mut size = window.inner_size();
    sim.on_resize(size.width.max(1), size.height.max(1));
    let mut last_frame = Instant::now();
    let mut sim_time = 0.0f32;
    let mut cursor_grabbed = false;
    let _ = &grab_flag;

    event_loop
        .run(move |event, elwt| {
            elwt.set_control_flow(ControlFlow::Poll);
            match event {
                Event::WindowEvent { event, .. } => match event {
                    WindowEvent::CloseRequested => elwt.exit(),
                    WindowEvent::Resized(new_size) => {
                        size = new_size;
                        if size.width > 0 && size.height > 0 {
                            renderer.resize_surface(size.width, size.height);
                            sim.on_resize(size.width, size.height);
                        }
                    }
                    WindowEvent::Focused(focused) => {
                        if !focused {
                            // Release all keys to avoid stuck input when alt-tabbing.
                            let keys: Vec<String> = input.down.iter().cloned().collect();
                            for k in keys {
                                input.release(&k);
                            }
                            input.mouse_left = false;
                            input.mouse_right = false;
                            let _ = window.set_cursor_grab(CursorGrabMode::None);
                            window.set_cursor_visible(true);
                            cursor_grabbed = false;
                        }
                    }
                    WindowEvent::KeyboardInput { event, .. } => {
                        if let PhysicalKey::Code(code) = event.physical_key {
                            if let Some(name) = key_name(code) {
                                match event.state {
                                    ElementState::Pressed => {
                                        if !event.repeat {
                                            input.press(&name);
                                        }
                                    }
                                    ElementState::Released => input.release(&name),
                                }
                            }
                        }
                    }
                    WindowEvent::MouseInput { state, button, .. } => match button {
                        MouseButton::Left => {
                            input.mouse_left = state == ElementState::Pressed;
                            if state == ElementState::Pressed {
                                input.mouse_left_pressed = true;
                            }
                        }
                        MouseButton::Right => {
                            input.mouse_right = state == ElementState::Pressed;
                            if state == ElementState::Pressed {
                                input.mouse_right_pressed = true;
                            }
                        }
                        _ => {}
                    },
                    WindowEvent::MouseWheel { delta, .. } => {
                        input.wheel += match delta {
                            MouseScrollDelta::LineDelta(_, y) => y,
                            MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                        };
                    }
                    WindowEvent::RedrawRequested => {
                        // Cursor grab toggling.
                        let want_grab = config.grab_cursor && grab_flag.load(Ordering::Relaxed);
                        if want_grab != cursor_grabbed {
                            if want_grab {
                                let ok = window
                                    .set_cursor_grab(CursorGrabMode::Locked)
                                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                                    .is_ok();
                                window.set_cursor_visible(!ok);
                                cursor_grabbed = ok;
                            } else {
                                let _ = window.set_cursor_grab(CursorGrabMode::None);
                                window.set_cursor_visible(true);
                                cursor_grabbed = false;
                            }
                        }
                        let now = Instant::now();
                        let dt = (now - last_frame).as_secs_f32().clamp(0.0005, 0.1);
                        last_frame = now;
                        sim_time += dt;
                        let mut req = sim.step(dt, sim_time, &input, &[]);
                        req.viewport = (size.width.max(1), size.height.max(1));
                        if let Err(err) = renderer.render_frame(&req, None) {
                            log::error!("render error: {err:#}");
                        }
                        input.clear_edges();
                    }
                    _ => {}
                },
                Event::DeviceEvent { event, .. } => {
                    if cursor_grabbed {
                        if let DeviceEvent::MouseMotion { delta } = event {
                            input.mouse_dx += delta.0 as f32;
                            input.mouse_dy += delta.1 as f32;
                        }
                    }
                }
                Event::AboutToWait => {
                    window.request_redraw();
                }
                _ => {}
            }
        })
        .map_err(|e| anyhow!("event loop error: {e}"))?;
    Ok(())
}
