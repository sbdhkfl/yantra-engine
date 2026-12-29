//! Live terminal progress bars.
//!
//! A tiny dependency-free helper used by the Yantra and Shilpi CLIs (and
//! available to games/tools) to show a live progress bar on `stderr`:
//!
//! ```no_run
//! use yantra::progress::Progress;
//! let mut bar = Progress::new("Generating city", 64.0);
//! for cell in 0..64 {
//!     bar.set(cell as f32, &format!("cell {cell}"));
//! }
//! bar.finish("done");
//! ```
//!
//! * On a terminal the bar redraws in place (`\r`, ~20 fps): `label [████░░░░] 42% 3.1s detail`.
//! * When stderr is redirected (CI logs, captured output) it prints a plain
//!   line at every 10 % step so logs stay clean.
//! * Set `YANTRA_NO_PROGRESS=1` to silence it entirely.

use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

pub struct Progress {
    label: String,
    total: f32,
    pos: f32,
    width: usize,
    tty: bool,
    muted: bool,
    started: Instant,
    last_draw: Instant,
    last_decile: i32,
    finished: bool,
}

impl Progress {
    /// Create a progress bar with `total` units (for example 100.0 or a count).
    pub fn new(label: impl Into<String>, total: f32) -> Self {
        let muted = std::env::var("YANTRA_NO_PROGRESS").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false);
        // YANTRA_PROGRESS=bar|plain overrides terminal detection (useful for demos / logs).
        let style = std::env::var("YANTRA_PROGRESS").unwrap_or_default().to_ascii_lowercase();
        let tty = match style.as_str() {
            "bar" | "1" | "on" => true,
            "plain" | "0" | "off" => false,
            _ => std::io::stderr().is_terminal(),
        };
        let now = Instant::now();
        Self {
            label: label.into(),
            total: total.max(0.0001),
            pos: 0.0,
            width: 26,
            tty,
            muted,
            started: now,
            last_draw: now - Duration::from_secs(1),
            last_decile: -1,
            finished: false,
        }
    }

    /// Total number of units.
    pub fn total(&self) -> f32 {
        self.total
    }

    /// Current position.
    pub fn pos(&self) -> f32 {
        self.pos
    }

    /// Set the bar position (clamped to `0..=total`) and optional detail text.
    pub fn set(&mut self, pos: f32, detail: &str) {
        self.pos = pos.clamp(0.0, self.total);
        self.draw(detail, false);
    }

    /// Advance the bar by `delta` units.
    pub fn inc(&mut self, delta: f32, detail: &str) {
        self.set(self.pos + delta, detail);
    }

    /// Change the label mid-flight.
    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    /// Complete the bar (fills to 100 % and prints a newline on terminals).
    pub fn finish(&mut self, detail: &str) {
        if self.finished {
            return;
        }
        self.pos = self.total;
        self.draw(detail, true);
        self.finished = true;
    }

    fn draw(&mut self, detail: &str, force: bool) {
        if self.muted {
            return;
        }
        let frac = (self.pos / self.total).clamp(0.0, 1.0);
        let now = Instant::now();
        if self.tty {
            if !force && now.duration_since(self.last_draw) < Duration::from_millis(50) {
                return;
            }
            self.last_draw = now;
            let w = std::env::var("COLUMNS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(100).max(40);
            let filled = ((frac * self.width as f32).round() as usize).min(self.width);
            let mut bar = String::with_capacity(self.width * 3);
            for i in 0..self.width {
                bar.push(if i < filled { '█' } else { '░' });
            }
            let elapsed = now.duration_since(self.started).as_secs_f32();
            let eta = if frac > 0.02 && frac < 0.999 {
                let total_t = elapsed / frac;
                format!(" eta {:.1}s", (total_t - elapsed).max(0.0))
            } else {
                String::new()
            };
            let mut line = format!(
                "{} [{}] {:>3.0}% {:>5.1}s{}  {}",
                self.label,
                bar,
                frac * 100.0,
                elapsed,
                eta,
                detail
            );
            // Keep the line from wrapping (which breaks \r redraws)
            let max_chars = w.saturating_sub(1);
            if line.chars().count() > max_chars {
                line = line.chars().take(max_chars).collect();
            }
            line.push_str("\x1b[K");
            let mut err = std::io::stderr().lock();
            let _ = write!(err, "\r{line}");
            let _ = err.flush();
            if force {
                let _ = writeln!(err);
                let _ = err.flush();
            }
        } else {
            let decile = (frac * 10.0).floor() as i32;
            if force || decile > self.last_decile {
                self.last_decile = decile;
                let elapsed = now.duration_since(self.started).as_secs_f32();
                let mut err = std::io::stderr().lock();
                let _ = writeln!(err, "[{:>3.0}%] {} ({:.1}s) {}", frac * 100.0, self.label, elapsed, detail);
                let _ = err.flush();
            }
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("");
        }
    }
}
