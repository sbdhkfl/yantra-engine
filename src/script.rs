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

/// An assertion on the simulation's telemetry, evaluated when the clock
/// reaches `time`. `path` is a dotted path into the JSON returned by
/// [`Simulation::telemetry`] (`"mission.phase"`, `"enemies.0.hp"`, `"score"`).
/// Every condition that is present must hold; an expectation with no
/// conditions only requires the path to exist.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Expect {
    #[serde(default)]
    pub time: f32,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<f64>,
    /// Substring for strings, or an element for arrays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exists: Option<bool>,
}

/// Outcome of one [`Expect`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckResult {
    pub time: f32,
    pub path: String,
    pub passed: bool,
    pub expected: String,
    pub actual: Value,
}

/// Resolve a dotted path ("a.b.0.c") inside a JSON value.
pub fn resolve_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.trim().trim_start_matches('$').trim_start_matches('.');
    let mut cur = value;
    for seg in path.split('.') {
        if seg.is_empty() {
            continue;
        }
        cur = match cur {
            Value::Object(map) => map.get(seg)?,
            Value::Array(arr) => arr.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * y.abs().max(1.0),
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map(|w| json_eq(v, w)).unwrap_or(false)),
        _ => a == b,
    }
}

impl Expect {
    /// Human-readable description of what this expectation requires.
    pub fn expected_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(eq) = &self.equals {
            parts.push(format!("equals {}", compact(eq)));
        }
        if let Some(g) = self.gte {
            parts.push(format!(">= {}", fmt_num(g)));
        }
        if let Some(l) = self.lte {
            parts.push(format!("<= {}", fmt_num(l)));
        }
        if let Some(c) = &self.contains {
            parts.push(format!("contains {c:?}"));
        }
        if let Some(ex) = self.exists {
            parts.push(if ex { "exists".into() } else { "does not exist".into() });
        }
        if parts.is_empty() {
            parts.push("exists".into());
        }
        parts.join(" && ")
    }

    /// Evaluate the expectation against a telemetry snapshot.
    pub fn check(&self, telemetry: &Value) -> CheckResult {
        let actual = resolve_path(telemetry, &self.path).cloned().unwrap_or(Value::Null);
        let mut passed = true;
        if let Some(eq) = &self.equals {
            passed &= json_eq(&actual, eq);
        }
        if let Some(g) = self.gte {
            passed &= actual.as_f64().map(|v| v >= g).unwrap_or(false);
        }
        if let Some(l) = self.lte {
            passed &= actual.as_f64().map(|v| v <= l).unwrap_or(false);
        }
        if let Some(c) = &self.contains {
            passed &= match &actual {
                Value::String(s) => s.contains(c.as_str()),
                Value::Array(a) => a.iter().any(|v| v.as_str().map(|s| s == c).unwrap_or(false)),
                _ => false,
            };
        }
        let has_condition = self.equals.is_some() || self.gte.is_some() || self.lte.is_some() || self.contains.is_some();
        let wants_exists = self.exists.unwrap_or(!has_condition);
        if self.exists.is_some() || !has_condition {
            passed &= (actual != Value::Null) == wants_exists;
        }
        CheckResult { time: self.time, path: self.path.clone(), passed, expected: self.expected_text(), actual }
    }
}

fn compact(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{s:?}"),
        other => other.to_string(),
    }
}

/// Format a number without a trailing ".0" for whole values.
fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Format check results as one line per check ("  [ok] ..." / "  [FAIL] ...").
pub fn format_checks(checks: &[CheckResult]) -> String {
    let mut out = String::new();
    for c in checks {
        let mark = if c.passed { "ok" } else { "FAIL" };
        out.push_str(&format!(
            "  [{mark}] t={:.2} {} {} (actual: {})\n",
            c.time, c.path, c.expected, compact(&c.actual)
        ));
    }
    out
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
    /// Assertions on telemetry checked at their timestamps.
    #[serde(default)]
    pub expect: Vec<Expect>,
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
            expect: Vec::new(),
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
    /// Results of the script's `expect` assertions, in time order.
    #[serde(default)]
    pub checks: Vec<CheckResult>,
}

impl HeadlessReport {
    /// True when every expectation in the script passed.
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }

    /// "3/3 checks passed" or "2/3 checks passed, 1 failed".
    pub fn checks_summary(&self) -> String {
        let total = self.checks.len();
        let failed = self.checks.iter().filter(|c| !c.passed).count();
        if total == 0 {
            "no expectations".to_string()
        } else if failed == 0 {
            format!("{total}/{total} checks passed")
        } else {
            format!("{}/{total} checks passed, {failed} failed", total - failed)
        }
    }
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
    let mut expects = script.expect.clone();
    expects.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    let mut expect_idx = 0usize;
    let mut checks: Vec<CheckResult> = Vec::new();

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
        if expect_idx < expects.len() && expects[expect_idx].time <= time + 1e-6 {
            let telemetry = sim.telemetry();
            while expect_idx < expects.len() && expects[expect_idx].time <= time + 1e-6 {
                checks.push(expects[expect_idx].check(&telemetry));
                expect_idx += 1;
            }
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

    let final_telemetry = sim.telemetry();
    // Expectations scheduled after the run ended (or after an early quit) are
    // checked against the final telemetry.
    while expect_idx < expects.len() {
        checks.push(expects[expect_idx].check(&final_telemetry));
        expect_idx += 1;
    }
    let report = HeadlessReport {
        frames,
        duration: frames as f32 * dt,
        fps,
        viewport: [width, height],
        shots: taken,
        telemetry: final_telemetry,
        checks,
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

    #[test]
    fn expectations_resolve_paths_and_compare() {
        let telemetry = serde_json::json!({
            "mode": "playing",
            "score": 300,
            "hp": 42.5,
            "mission": {"phase": "passed", "items": [{"id": "a"}, {"id": "b"}]},
            "tags": ["open", "night"],
            "empty": null
        });
        assert_eq!(resolve_path(&telemetry, "mission.items.1.id"), Some(&serde_json::json!("b")));
        assert_eq!(resolve_path(&telemetry, "$.score"), Some(&serde_json::json!(300)));
        assert_eq!(resolve_path(&telemetry, "mission.nope"), None);

        let script = Script::from_json(
            r#"{
                "expect": [
                    {"time": 1.0, "path": "mode", "equals": "playing"},
                    {"time": 1.0, "path": "score", "gte": 300, "lte": 300.0},
                    {"time": 1.0, "path": "hp", "gte": 40},
                    {"time": 1.0, "path": "mission.phase", "equals": "passed"},
                    {"time": 1.0, "path": "tags", "contains": "night"},
                    {"time": 1.0, "path": "mission.items.0.id", "equals": "a"},
                    {"time": 1.0, "path": "missing", "exists": false},
                    {"time": 1.0, "path": "score", "equals": 301},
                    {"time": 1.0, "path": "hp", "gte": 50},
                    {"time": 1.0, "path": "mode", "contains": "play"}
                ]
            }"#,
        )
        .unwrap();
        let results: Vec<CheckResult> = script.expect.iter().map(|e| e.check(&telemetry)).collect();
        let passed: Vec<bool> = results.iter().map(|r| r.passed).collect();
        assert_eq!(passed, vec![true, true, true, true, true, true, true, false, false, true]);
        assert_eq!(results[7].actual, serde_json::json!(300));
        assert_eq!(results[1].expected, ">= 300 && <= 300");
        // Missing paths report null and fail numeric comparisons.
        let missing = Expect { time: 0.0, path: "nope".into(), gte: Some(1.0), ..Default::default() };
        let r = missing.check(&telemetry);
        assert!(!r.passed);
        assert_eq!(r.actual, serde_json::Value::Null);
        // No condition at all means "exists".
        let exists = Expect { time: 0.0, path: "empty".into(), ..Default::default() };
        assert!(!exists.check(&telemetry).passed);
        let exists = Expect { time: 0.0, path: "score".into(), ..Default::default() };
        assert!(exists.check(&telemetry).passed);
    }
}
