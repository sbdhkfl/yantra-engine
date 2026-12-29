//! Deterministic scripted playtests for AI agents.
//!
//! A [`Script`] is a JSON document describing timed key holds, timed
//! screenshots and named events. [`run_headless`] steps a [`Simulation`] at a
//! fixed timestep, renders requested screenshots through the normal renderer
//! and writes a machine-readable `report.json` with final telemetry.

use crate::input::InputState;
use crate::render::{RenderRequest, Renderer};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Something the engine can drive: either the live windowed front-end or a
/// headless scripted run.
pub trait Simulation {
    /// Viewport size changed (called once at start and on every resize).
    fn on_resize(&mut self, width: u32, height: u32);
    /// Advance simulation time by `dt` seconds and return the frame to render.
    /// `events` contains script events scheduled for this frame (empty when
    /// running windowed).
    fn step(&mut self, dt: f32, time: f32, input: &InputState, events: &[ScriptEvent]) -> RenderRequest;
    /// Machine-readable summary written to `report.json` after a headless run.
    fn telemetry(&self) -> Value {
        Value::Null
    }
    /// Stop a headless run early (e.g. a scripted "quit" action).
    fn is_finished(&self) -> bool {
        false
    }
}

fn default_fps() -> u32 {
    30
}
fn default_width() -> u32 {
    1280
}
fn default_height() -> u32 {
    720
}

/// A single input hold. While `from <= t < to`, all `keys` are held down and
/// mouse deltas / buttons are applied.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputSpan {
    pub from: f32,
    pub to: f32,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub mouse_dx: f32,
    #[serde(default)]
    pub mouse_dy: f32,
    #[serde(default)]
    pub mouse_left: bool,
    #[serde(default)]
    pub mouse_right: bool,
}

/// Timed screenshot. `path` is relative to the output directory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shot {
    pub time: f32,
    pub path: String,
}

/// Named event delivered to [`Simulation::step`] once when the clock crosses `time`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptEvent {
    pub time: f32,
    pub name: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Script {
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub duration: f32,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default)]
    pub inputs: Vec<InputSpan>,
    #[serde(default)]
    pub shots: Vec<Shot>,
    #[serde(default)]
    pub events: Vec<ScriptEvent>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            fps: default_fps(),
            duration: 5.0,
            width: default_width(),
            height: default_height(),
            inputs: Vec::new(),
            shots: Vec::new(),
            events: Vec::new(),
        }
    }
}

impl Script {
    pub fn from_json(s: &str) -> Result<Self> {
        Ok(serde_json::from_str(s)?)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let text = std::fs::read_to_string(path.as_ref())
            .with_context(|| format!("reading script {}", path.as_ref().display()))?;
        Self::from_json(&text)
    }

    /// Compute the input state at time `time`, updating edge-triggered sets
    /// relative to `prev` (which is replaced with the new state).
    pub fn input_at(&self, time: f32, prev: &mut InputState) -> InputState {
        let mut down = HashSet::new();
        let mut mouse_dx = 0.0;
        let mut mouse_dy = 0.0;
        let mut mouse_left = false;
        let mut mouse_right = false;
        for span in &self.inputs {
            if time >= span.from && time < span.to {
                for k in &span.keys {
                    down.insert(k.clone());
                }
                mouse_dx += span.mouse_dx;
                mouse_dy += span.mouse_dy;
                mouse_left |= span.mouse_left;
                mouse_right |= span.mouse_right;
            }
        }
        let just_pressed: HashSet<String> = down.difference(&prev.down).cloned().collect();
        let just_released: HashSet<String> = prev.down.difference(&down).cloned().collect();
        let new_state = InputState {
            down,
            just_pressed,
            just_released,
            mouse_dx,
            mouse_dy,
            mouse_left,
            mouse_left_pressed: mouse_left && !prev.mouse_left,
            mouse_right,
            mouse_right_pressed: mouse_right && !prev.mouse_right,
            wheel: 0.0,
        };
        *prev = new_state.clone();
        new_state
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HeadlessReport {
    pub frames: u32,
    pub duration: f32,
    pub fps: u32,
    pub viewport: [u32; 2],
    pub shots: Vec<String>,
    pub telemetry: Value,
}

/// Run a deterministic headless playtest.
///
/// * `sim` is stepped at `1 / script.fps` for `script.duration` seconds (or
///   until `sim.is_finished()`).
/// * Screenshots in `script.shots` are rendered from the precise frame at or
///   after their timestamp and written under `out_dir`.
/// * `out_dir/report.json` receives the report returned by this function.
pub fn run_headless(
    sim: &mut dyn Simulation,
    renderer: &mut Renderer,
    script: &Script,
    out_dir: &Path,
) -> Result<HeadlessReport> {
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let fps = script.fps.clamp(1, 240);
    let dt = 1.0 / fps as f32;
    let width = script.width.max(16);
    let height = script.height.max(16);
    sim.on_resize(width, height);

    let mut shots = script.shots.clone();
    shots.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    let mut events = script.events.clone();
    events.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));

    let mut prev_input = InputState::default();
    let mut shot_idx = 0usize;
    let mut event_idx = 0usize;
    let mut taken: Vec<String> = Vec::new();
    let total_frames = (script.duration.max(0.0) * fps as f32).ceil() as u32;
    let mut frames = 0u32;
    let mut last_time = 0.0f32;

    for frame in 0..total_frames {
        let time = (frame + 1) as f32 * dt;
        last_time = time;
        let input = script.input_at(time, &mut prev_input);
        let mut frame_events = Vec::new();
        while event_idx < events.len() && events[event_idx].time <= time + 1e-6 {
            frame_events.push(events[event_idx].clone());
            event_idx += 1;
        }
        let mut req = sim.step(dt, time, &input, &frame_events);
        req.viewport = (width, height);
        let mut due: Vec<PathBuf> = Vec::new();
        while shot_idx < shots.len() && shots[shot_idx].time <= time + 1e-6 {
            due.push(out_dir.join(&shots[shot_idx].path));
            shot_idx += 1;
        }
        for path in due {
            renderer
                .render_to_png(&req, &path)
                .with_context(|| format!("rendering screenshot {}", path.display()))?;
            taken.push(path.to_string_lossy().to_string());
        }
        frames += 1;
        if sim.is_finished() {
            break;
        }
    }

    // Render any shots scheduled after the run ended (e.g. an early quit).
    let mut pending: Vec<PathBuf> = shots[shot_idx..].iter().map(|s| out_dir.join(&s.path)).collect();
    while let Some(path) = pending.first().cloned() {
        let input = InputState::default();
        let mut req = sim.step(dt, last_time + dt, &input, &[]);
        req.viewport = (width, height);
        renderer
            .render_to_png(&req, &path)
            .with_context(|| format!("rendering screenshot {}", path.display()))?;
        taken.push(path.to_string_lossy().to_string());
        pending.remove(0);
    }

    let report = HeadlessReport {
        frames,
        duration: frames as f32 * dt,
        fps,
        viewport: [width, height],
        shots: taken,
        telemetry: sim.telemetry(),
    };
    let report_path = out_dir.join("report.json");
    std::fs::write(&report_path, serde_json::to_string_pretty(&report)?)
        .with_context(|| format!("writing {}", report_path.display()))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_input_tracks_edges() {
        let script = Script::from_json(
            r#"{"duration": 2.0, "inputs": [
                {"from": 0.0, "to": 0.5, "keys": ["W"]},
                {"from": 0.2, "to": 0.7, "keys": ["W", "Shift"], "mouse_dx": 3.0}
            ]}"#,
        )
        .unwrap();
        let mut prev = InputState::default();
        let a = script.input_at(1.0 / 30.0, &mut prev);
        assert!(a.down("W") && a.pressed("W"));
        let b = script.input_at(0.3, &mut prev);
        assert!(b.down("Shift") && b.pressed("Shift"));
        assert!(!b.pressed("W"));
        assert!((b.mouse_dx - 3.0).abs() < 1e-6);
        let c = script.input_at(0.9, &mut prev);
        assert!(c.down.is_empty());
        assert!(c.released("W") && c.released("Shift"));
    }
}
