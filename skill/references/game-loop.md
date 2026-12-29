# Game loop reference

## The Simulation trait
```rust
pub trait Simulation {
    fn on_resize(&mut self, width: u32, height: u32);
    fn step(&mut self, dt: f32, time: f32, input: &InputState, events: &[ScriptEvent]) -> RenderRequest;
    fn telemetry(&self) -> serde_json::Value { Value::Null }
    fn is_finished(&self) -> bool { false }
}
```
`step` is called every frame in the window (dt = real frame time) and at a
fixed `1 / fps` in scripted runs. `events` are script events for this frame
(empty in the window). `is_finished` stops a scripted run early.

## Recommended structure
```rust
enum Mode { Title, Playing, Paused, GameOver }

struct Game {
    mode: Mode,
    // world + player + entities + timers + score ...
    viewport: (u32, u32),
}

impl Game {
    fn restart(&mut self) { /* reset everything, mode = Playing */ }
    fn step_playing(&mut self, dt: f32, input: &InputState) { /* systems */ }
    fn build_frame(&self) -> RenderRequest { /* camera, draws, lights, hud */ }
}

impl Simulation for Game {
    fn on_resize(&mut self, w: u32, h: u32) { self.viewport = (w, h); }
    fn step(&mut self, dt: f32, time: f32, input: &InputState, events: &[ScriptEvent]) -> RenderRequest {
        for ev in events { /* named events: teleport, spawn, skip, ... */ }
        match self.mode {
            Mode::Title => { /* any_pressed(&["Enter","Space"]) -> restart(); Esc -> quit */ }
            Mode::Playing => { /* Esc -> Paused; else step_playing(dt, input) */ }
            Mode::Paused => { /* Esc/Enter -> Playing */ }
            Mode::GameOver => { /* Enter -> restart; Esc -> Title */ }
        }
        self.build_frame()
    }
    fn telemetry(&self) -> serde_json::Value {
        serde_json::json!({ "mode": ..., "score": self.score, "hp": self.hp, "player": [x, z] })
    }
    fn is_finished(&self) -> bool { self.wants_quit }
}
```
Keep `build_frame(&self)` free of state changes so the frame always matches
the simulation state, and keep the HUD inside it.

## Cameras that feel good
- Third person follow: `eye = target + offset`, look at `target + (0, 1.5, 0)`.
- Top-down: `eye = focus + (0, 23, 12)`, `fov 50`, `shadow_focus = focus`.
- Always set `far` to a few times your world size; near `0.3..0.5` avoids z-fighting.
- Smooth with `current = current.lerp(target, 1 - (-dt * k).exp())` (frame-rate independent).

## Determinism
- Seeded PRNG for all gameplay randomness (see the starter's `Rng`).
- Scripted runs always use `dt = 1 / script.fps`, so gameplay must derive from
  `dt` (never from wall-clock time or frame count).
- Same seed + same script = same telemetry and the same frames.

## Performance habits
- Static geometry belongs in the `Scene` (merged into batches at load).
- Dynamic draws: one `DrawCall` per object; keep meshes low-poly (the starter's
  meshes are 12..200 triangles). Shadows: `.no_shadow()` on small ghosts,
  particles and glow meshes.
- `req.no_dynamic_shadows = true` skips dynamic casts in the shadow pass.
- `DrawCall::alpha < 1` costs nothing extra beyond the blend pass; prefer it
  for particles and glass over cutout tricks.
- Point lights are cheap (max 16): use them for gameplay glow, not for huge
  static lighting rigs; bake static mood into materials/emissive.

## Common patterns
- **Cooldowns**: `cd = (cd - dt).max(0.0)`; fire when `cd <= 0.0`; reset to the interval.
- **Invulnerability blink**: `if invuln > 0.0 && (time * 20.0).sin() > 0.25 { dim }`.
- **Particles**: `Vec<Particle>` with `pos/vel/life/max_life/color/size`; gravity
  on `vel.y`, bounce on the floor, `retain(|p| p.life > 0.0)`, draw as
  `DrawCall::alpha(life / max_life)` with emissive colour.
- **Screen shake**: offset `camera.eye` and `camera.target` by a decaying
  random vector; never shake the HUD.
- **HUD scaling**: `let s = (h / 720.0).max(0.5);` multiply every size/offset by `s`.
- **Menus**: a single `Mode` enum plus `pressed`/`any_pressed` checks is
  enough; test each transition with an `expect` on `telemetry().mode`.
