# Neon Arena — agent guide

This is a starter game for the **Yantra** engine (Rust). It is a complete,
small, playable top-down arena game. You can change it in place, break it,
run scripted playtests and look at the screenshots.

## Run it

```bash
cargo run --release                                            # play in a window
cargo run -- --script playtests/smoke.json --out out/smoke     # headless playtest
cargo run -- --script playtests/gameover.json --out out/over   # death + restart test
```

The scripted runner exits with code `2` when any `expect` assertion fails and
writes `report.json` (frames, shots, telemetry, checks) into the output folder.

## Where things are

| File | What it holds |
|---|---|
| `src/main.rs` | everything: `build_scene()` (static arena), `Arena::step` (gameplay), `Arena::build_frame` (camera, draws, lights, HUD), `Arena::telemetry` (state for tests), `main` (CLI) |
| `playtests/*.json` | scripted runs: timed inputs, events, screenshots and telemetry expectations |
| `Cargo.toml` | depends on Yantra by path |

## The loop to use

1. Make one small change in `src/main.rs`.
2. `cargo run -- --script playtests/smoke.json --out out/smoke`
3. Open the PNGs in `out/smoke/` (with an image viewer or your file-read tool)
   and check the printed checks.
4. Add an `expect` entry to the script for every behaviour you add, so the
   next change cannot silently break it.

## Engine API cheat sheet

- `Scene::new`, `add_material`, `add_mesh`, `add_entity` — the static world.
- `Entity::new(id, mesh, material).at(x,y,z).collider(Collider::new(center, half))`.
- `Mat4::from_translation(p) * Mat4::from_rotation_y(a) * Mat4::from_scale(s)` —
  matrices are `translation * rotation * scale`.
- `DrawCall::new(mesh, material, transform).tint(rgb).emissive(rgb).alpha(a).no_shadow()` —
  one dynamic object. `alpha < 1` switches to the alpha-blended pass.
- `PointLight::new(pos, rgb, radius, intensity)` — up to 16 dynamic lights per frame.
- `HudBatch::new(w, h)`: `rect`, `rect_outline`, `text`, `text_centered`,
  `text_shadow`, `bar`, `circle`, `ring`, `line`, and `sprite` (rotated,
  tinted image; register images with `add_image(id, w, h, rgba)`).
- `InputState`: `down("W")`, `pressed("Enter")`, `any_pressed(&["Escape","Enter"])`.
  Keys: letters `"A".."Z"`, `"Space"`, `"Enter"`, `"Escape"`, `"Shift"`, `"Up"`,
  `"Down"`, `"Left"`, `"Right"`, mouse buttons.
- Telemetry keys returned by this game: `mode`, `score`, `wave`, `kills`, `hp`,
  `enemies`, `bolts`, `particles`, `shots`, `fx_spawned`, `player`, `time`.

More documentation: the Yantra repo's `skill/SKILL.md` (run `yantra skill` if
you have the CLI) and `README.md`.
