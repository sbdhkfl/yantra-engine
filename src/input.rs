//! Device-independent input state. Keys are plain strings ("W", "Space",
//! "Shift", "Left", ...) so scripted headless playtests and the live windowed
//! front-end speak exactly the same language.

use std::collections::HashSet;

#[derive(Clone, Debug, Default)]
pub struct InputState {
    pub down: HashSet<String>,
    pub just_pressed: HashSet<String>,
    pub just_released: HashSet<String>,
    /// Mouse movement in pixels since the previous frame.
    pub mouse_dx: f32,
    pub mouse_dy: f32,
    pub mouse_left: bool,
    pub mouse_left_pressed: bool,
    pub mouse_right: bool,
    pub mouse_right_pressed: bool,
    pub wheel: f32,
}

impl InputState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn down(&self, key: &str) -> bool {
        self.down.contains(key)
    }

    pub fn pressed(&self, key: &str) -> bool {
        self.just_pressed.contains(key)
    }

    pub fn released(&self, key: &str) -> bool {
        self.just_released.contains(key)
    }

    pub fn any_down(&self, keys: &[&str]) -> bool {
        keys.iter().any(|k| self.down(k))
    }

    pub fn any_pressed(&self, keys: &[&str]) -> bool {
        keys.iter().any(|k| self.pressed(k))
    }

    /// -1, 0 or +1 from a pair of keys.
    pub fn axis(&self, negative: &str, positive: &str) -> f32 {
        let mut v = 0.0;
        if self.down(negative) {
            v -= 1.0;
        }
        if self.down(positive) {
            v += 1.0;
        }
        v
    }

    /// Press a key (used by scripted input and tests).
    pub fn press(&mut self, key: &str) {
        if self.down.insert(key.to_string()) {
            self.just_pressed.insert(key.to_string());
        }
    }

    pub fn release(&mut self, key: &str) {
        if self.down.remove(key) {
            self.just_released.insert(key.to_string());
        }
    }

    /// Clear edge-triggered state at the end of a frame.
    pub fn clear_edges(&mut self) {
        self.just_pressed.clear();
        self.just_released.clear();
        self.mouse_dx = 0.0;
        self.mouse_dy = 0.0;
        self.mouse_left_pressed = false;
        self.mouse_right_pressed = false;
        self.wheel = 0.0;
    }

    /// True if `key` went down this frame (down and just_pressed agree).
    pub fn held_or_pressed(&self, key: &str) -> bool {
        self.down(key) || self.just_pressed.contains(key)
    }
}
