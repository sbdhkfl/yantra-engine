---
name: yantra
description: Build, test and see 3D games with Yantra, a Rust game engine made for AI agents (wgpu renderer, headless screenshots, scripted playtests, JSON-RPC). Use when asked to make or change a game with Yantra or Shilpi.
version: 0.2.0
---

# Yantra — a game engine for AI agents

Yantra is a Rust game engine: `wgpu` renderer (4x MSAA, sun shadows, procedural
sky, fog, ACES, FXAA, water, 16 dynamic point lights, alpha-blended draws,
immediate-mode HUD), deterministic collision, fixed-step scripted playtests
with telemetry assertions, a winit window, and a headless PNG renderer.

Games are Rust crates that depend on Yantra. Shilpi (a sibling crate) is the
creation suite: procedural textures, Kathmandu architecture, vehicles,
characters, and an asset library you can render, check and export (GLB/OBJ/STL).

## Quick start

```bash
yantra init my-game        # starter game "Neon Arena" + AGENTS.md + playtests
cd my-game
cargo run --release                                          # play it
cargo run -- --script playtests/smoke.json --out out/smoke   # test it, headless
```

After every change: run the scripted playtest, read its `[ok]` / `[FAIL]`
checks, and look at the PNGs it wrote. That loop is the whole workflow.

## The shape of a Yantra game

```rust
use yantra::prelude::*;

struct Game { /* state: mode, player position, timers, score ... */ }

impl Simulation for Game {
    fn on_resize(&mut self, w: u32, h: u32) { /* remember viewport */ }
    fn step(&mut self, dt: f32, time: f32, input: &InputState, events: &[ScriptEvent]) -> RenderRequest {
        // 1. read input, advance state (input.down("W"), input.pressed("Space"))
        // 2. build the frame: Camera, Vec<DrawCall>, Vec<PointLight>, HudBatch
        RenderRequest { camera, draws, lights, hud, viewport: (1280, 720), ..Default::default() }
    }
    fn telemetry(&self) -> serde_json::Value { serde_json::json!({ "score": self.score }) }
}

fn main() -> anyhow::Result<()> {
    let scene = build_scene();                       // static world: Scene
    let world = CollisionWorld::from_scene(&scene);  // XZ colliders
    let game = Game { /* ... */ };
    run_windowed(Box::new(game), &scene, ".".into(), WindowConfig::new("My Game", 1280, 720))?;
    Ok(())
}
```

A main with `--script FILE --out DIR` runs `yantra::script::run_headless`
instead of the window, prints `report.checks_summary()` and exits 2 when an
expectation fails. Copy that from the starter.

## References

Print one with `yantra skill --ref <name>` (or read `skill/references/<name>.md`):

| Reference | Covers |
|---|---|
| `engine` | Scene, meshes, materials, DrawCall, point lights, HUD, input, window, renderer |
| `game-loop` | Simulation, state machines, cameras, determinism, telemetry, patterns |
| `script-playtests` | Script JSON: inputs, events, shots, expect assertions, report |
| `cli` | `yantra` and `shilpi` command line, JSON-RPC server |
| `shilpi-assets` | Asset library, `shilpi asset-*` commands, GLB/OBJ/STL export |

## Good habits

- One `src/main.rs` is enough for a small game; split into modules when it grows.
- Keep gameplay in `step`, keep frame assembly in a pure `build_frame(&self)`.
- Everything visible goes in `RenderRequest::draws` (dynamic) or the `Scene`
  (static, merged into big GPU batches at load, can carry colliders).
- Use `DrawCall::alpha` for particles/glass, `PointLight` for neon/lamps/explosions.
- Telemetry is the test surface: expose every value a test should assert.
- Fixed seeds and fixed-step scripted runs make failures repeatable.
- HUD text is ASCII (8x8 bitmap font); scale it with the viewport height.
- Shilpi assets: `shilpi assets` lists them, `shilpi asset-render` draws a
  view sheet, `shilpi asset-check` enforces budgets, `shilpi asset-export
  --format glb` hands a model to any other engine.
