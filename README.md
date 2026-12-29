# Yantra — an AI-agent-native 3D game engine (Rust + wgpu)

**Yantra** (यन्त्र, "instrument / machine") is a compact 3D game engine written in Rust for
**AI agents as the first-class user**. Every capability is a deterministic function, a CLI
subcommand, a JSON document or a JSON-RPC method, and everything that can be drawn can also be
rendered **headlessly to PNG** so an agent can look at its own work and iterate.

It is the engine layer beneath the **Shilpi** 3D creation suite and the **KTM Heat** Kathmandu
open-world game.

![Golden hour demo](docs/screenshots/demo_golden.png)

| Dusk | Night |
|---|---|
| ![Dusk](docs/screenshots/demo_dusk.png) | ![Night](docs/screenshots/demo_night.png) |

### Starter game: `yantra init my-game`

| Title | Wave 1 | Wave 2 | Game over |
|---|---|---|---|
| ![Title](docs/screenshots/starter/title.png) | ![Wave 1](docs/screenshots/starter/wave1.png) | ![Wave 2](docs/screenshots/starter/wave2.png) | ![Game over](docs/screenshots/starter/game_over.png) |

## Why "agent-native"?

* **Starter in one command.** `yantra init my-game` writes a complete playable Rust game
  (*Neon Arena*: title screen, waves, auto-fire, dash, particles, point lights, HUD, game over),
  `AGENTS.md` and two scripted playtests. `cargo run --release` plays it; the playtests test it.
* **Agent skill built in.** `yantra skill` prints an installable skill (SKILL.md + references
  for engine, game loop, scripted playtests, CLI and Shilpi assets); `--install` writes it to
  `~/.claude/skills/yantra`, `--check` reports whether an installed copy is stale.
* **Headless first.** `Renderer::new_headless()` + `render_to_png()` work without a display or
  window system. A game renders its frame into a `RenderRequest`; the same request goes to a
  window or a PNG file.
* **Deterministic scripted playtests with assertions.** `yantra::script` drives any `Simulation`
  at a fixed timestep with timed key holds, mouse motion, scripted events, screenshots and
  `expect` assertions on telemetry paths (`equals`, `gte`, `lte`, `contains`, `exists`). The
  report lists every check; failing checks exit with code 2.
* **JSON-RPC studio server.** `yantra rpc` exposes scene, camera, settings, rendering and
  benchmarking over JSON-RPC 2.0 on stdio so an agent can build a scene incrementally and
  screenshot it between every step.
* **Everything is data.** Scenes are plain JSON (meshes, materials, entities, colliders,
  lighting presets, free-form `extras`), scripts are JSON. Procedural meshes, validation
  diagnostics and scene summaries are deterministic and diffable.
* **Live progress bars built in.** `yantra::progress::Progress` gives CLI tools and game loading
  screens a live bar on stderr (TTY) or parseable lines (pipes), plus an env override.
* **Immediate-mode HUD.** Rects, gradients, circles, rings, lines, triangles, 8×8 bitmap text,
  rotated/tinted image sprites and textured quads are batched into the same frame as the 3D
  scene — used for the full game UI of KTM Heat and Neon Arena.

## Feature tour

| Module | What it does |
|---|---|
| `render` | wgpu 0.20 renderer: procedurally shaded sky with clouds + sun disc + stars, directional sun with 2048² PCF shadows, hemisphere ambient, exponential fog, ACES tonemapping, animated water shader, static geometry merged per material, up to 4096 dynamic draws per frame, **up to 16 dynamic point lights** per frame (radius falloff, diffuse wrap), **alpha-blended draws** (`DrawCall::alpha < 1`, blended after opaque geometry, no depth write), **4x MSAA** on the 3D + HUD target, a **post-process pass** (compact FXAA, gentle saturation lift, soft vignette) used for both the window and PNG capture, **CPU-generated mip chains + 16x anisotropic filtering** on material textures, HDR → sRGB blit, HUD pass, PNG readback. |
| `mesh` | `MeshBuilder` (boxes, cylinders, discs, spheres, pyramids, quads/triangles, planes), `MeshData` merge/transform/recompute-normals helpers; vertex = `pos, normal, uv, color` where `color.a` is the **tint mask**. |
| `scene` | `Scene` / `Entity` / `Material` / `Camera` / `Collider`, lighting presets (`golden_hour`, `noon`, `dusk`, `night`, `lerp`), validation diagnostics, summary, JSON save/load. |
| `collision` | Deterministic XZ collision world built from scene colliders or inserted AABBs: `resolve_circle`, `overlaps_circle`, `raycast_2d/3d` on a uniform grid. Used by vehicles, pedestrians and cameras. |
| `script` | `Simulation` trait, `Script` JSON (inputs, shots, events, `expect` assertions), `run_headless`, `HeadlessReport` with `checks`, `passed()`, `checks_summary()` and `format_checks()`. |
| `hud` | `HudBatch` immediate-mode 2D API + palette (crimson/gold theme, panels, bars, `text_shadow`, `image`, rotated/tinted `sprite`...). |
| `input` | Portable `InputState` with held/pressed/released edges, mouse deltas, buttons, wheel. |
| `rpc` | JSON-RPC 2.0 stdio studio server: `engine.info`, `scene.load`, `scene.summary`, `scene.validate`, `scene.entities`, `scene.add_entity`, `scene.update_entity`, `scene.remove_entity`, `scene.serialize`, `camera.set/get`, `settings.set/get`, `render.frame`, `bench`, `quit`. |
| `progress` | Live progress bars (`Progress::new(label, total)`, `set`, `inc`, `finish`). |
| `window` | winit 0.29 windowed front-end (`run_windowed`) with cursor-grab handling and resize support. |

## Quick start

```powershell
# 0. Start a new game from the starter (Neon Arena) and run its playtests
cargo run --release -- init my-game
cd my-game
cargo run --release                                            # play it
cargo run -- --script playtests/smoke.json --out out/smoke     # 9 checks, screenshots
cargo run -- --script playtests/gameover.json --out out/over   # 7 checks, death + restart

# 1. Check the GPU adapter and engine version
cargo run --release -- info

# 2. Render the demo scene headlessly (writes out_demo/demo_*.png)
cargo run --release --example demo_scene

# 3. Render any scene JSON to PNG with camera / atmosphere overrides
cargo run --release -- render my_scene.json out.png --width 1280 --height 720 `
    --eye 120 80 200 --target 0 10 0 --preset dusk --hud

# 4. Validate / inspect a scene
cargo run --release -- validate my_scene.json
cargo run --release -- summary my_scene.json

# 5. Start the JSON-RPC studio server on stdio
cargo run --release -- rpc

# 6. Print / install the agent skill
cargo run --release -- skill                # SKILL.md
cargo run --release -- skill --ref engine   # one reference
cargo run --release -- skill --install      # -> ~/.claude/skills/yantra
cargo run --release -- skill --check        # exit 1 when stale or missing
```

### CLI commands

| Command | What it does |
|---|---|
| `yantra init <dir> [--force]` | starter game (Cargo.toml, `src/main.rs`, `AGENTS.md`, `playtests/`) |
| `yantra skill [--ref NAME] [--install] [--dir PATH] [--check]` | agent skill (SKILL.md + references: engine, game-loop, script-playtests, cli, shilpi-assets) |
| `yantra info` | version + GPU adapter (JSON) |
| `yantra render <scene> -o <png> [...]` | headless scene render with camera/preset/HUD overrides |
| `yantra validate <scene>` / `yantra summary <scene>` | scene diagnostics / JSON summary |
| `yantra script <script.json> [--out DIR]` | generic scripted runner for a scene; exits 2 on failed checks |
| `yantra rpc` | JSON-RPC 2.0 server on stdio |

### Library sketch

```rust
use yantra::prelude::*;

let mut scene = Scene::new("demo");
scene.add_material("m", Material::color([0.8, 0.3, 0.2]));
let mut mb = MeshBuilder::new();
mb.color([0.9, 0.8, 0.7]).add_box(glam::Vec3::new(0.0, 0.5, 0.0), glam::Vec3::ONE);
scene.add_mesh("cube", mb.build());
scene.add_entity(Entity::new("cube", "cube", "m"));

let mut renderer = Renderer::new_headless()?;
renderer.load_scene(&scene, std::path::Path::new("."))?;
let req = RenderRequest { camera: Camera::new(Vec3::new(4.0, 3.0, 5.0), Vec3::new(0.0, 0.5, 0.0)), ..Default::default() };
renderer.render_to_png(&req, "cube.png")?;
```

A full windowed game implements `yantra::script::Simulation` and calls
`yantra::window::run_windowed(Box::new(sim), &scene, asset_root, WindowConfig::new("My Game", 1280, 720))`.
See [KTM Heat](../ktm-heat) for a complete example.

### Scripted playtests

```json
{
  "fps": 30,
  "duration": 6.0,
  "width": 1280,
  "height": 720,
  "inputs": [
    { "from": 0.0, "to": 1.5, "keys": ["W", "Shift"], "mouse_dx": 0.0 },
    { "from": 2.0, "to": 2.05, "keys": ["F"] }
  ],
  "events": [ { "time": 0.5, "name": "my_event", "data": { "x": 1 } } ],
  "shots": [ { "time": 3.0, "path": "shot.png" } ],
  "expect": [
    { "time": 3.0, "path": "score", "gte": 100 },
    { "time": 3.0, "path": "mission.phase", "equals": "passed" },
    { "time": 3.0, "path": "inventory", "contains": "key" }
  ]
}
```

`run_headless` steps the simulation at `1/fps`, delivers `events` once, renders every `shots`
frame into `<out>/...`, evaluates every `expect` against `sim.telemetry()` at its timestamp
(`equals` with numeric tolerance, `gte`, `lte`, `contains`, `exists`; dotted paths like
`mission.phase` and `enemies.0.hp`) and writes `<out>/report.json` with frames, shots,
telemetry and `checks`. `report.passed()` / `report.checks_summary()` summarise the run; game
binaries exit with code 2 when a check fails. This is how all KTM Heat features and the Neon
Arena starter are tested automatically.

### Live progress bars

`yantra::progress::Progress` draws an in-place bar on **stderr** when it is a TTY:

```
Building Kathmandu (Shilpi) [██████████████░░░░░░] 58%  1.4s eta 1.0s  Raising New Road buildings
```

* Forced bar mode in captured output: `YANTRA_PROGRESS=bar`.
* Plain `[NN%]` log lines for CI: `YANTRA_PROGRESS=plain`.
* Mute: `YANTRA_NO_PROGRESS=1`.
* Width from `COLUMNS` (default 100).

### Rendering notes

* Colours authored in scenes are **sRGB**; the renderer converts to linear on the CPU.
  HDR output is tonemapped (ACES) and blitted to sRGB.
* Vertex `color.a` is a **tint mask**: `1.0` lets `Material::base_color × DrawCall::tint`
  recolour the vertex; `0.0` pins the authored vertex colour. Static scene entities bake the
  tint at load time; dynamic draws (`RenderRequest::draws`) apply it per draw call.
* Static entities are merged per material into one vertex/index buffer for speed; dynamic
  draws are limited to `MAX_SLOTS = 4096` per frame.
* `DrawCall::emissive` overrides the material emissive for that draw (glowing pickups, sirens,
  objective beams...).
* **Anti-aliasing & post:** the scene, sky and HUD render into a 4x multisampled target that
  resolves into the offscreen sRGB frame; a fullscreen post pipeline then applies compact FXAA,
  a 1.08 saturation lift and a soft vignette. Headless screenshots run through the same post
  pipeline, so `render_to_png` output matches the window.
* **Texture filtering:** material albedo textures are uploaded with a full CPU box-filtered mip
  chain and sampled with linear-mipmap-linear filtering and 16x anisotropy, which keeps roads,
  sidewalks and facades clean at grazing angles.

## Repositories in this family

| Repo | Role |
|---|---|
| **yantra-engine** (this repo) | Engine: renderer, scene format, physics helpers, HUD, scripting, RPC. |
| [shilpi-3d](../shilpi) | 3D creation suite on Yantra: procedural textures, architecture, vehicles, characters, the Kathmandu world generator. Depends on `../yantra`. |
| [ktm-heat](../ktm-heat) | Open-world Kathmandu action game built with both. Depends on `../yantra` and `../shilpi`. |

Shilpi and KTM Heat depend on this repo through the relative path `../yantra`, and KTM Heat also
depends on `../shilpi`, so clone the family **side by side using the folder names `yantra`,
`shilpi` and `ktm-heat`**:

```powershell
git clone https://github.com/sbdhkfl/yantra-engine yantra
git clone https://github.com/sbdhkfl/shilpi-3d shilpi
git clone https://github.com/sbdhkfl/ktm-heat
```

## Tests

```powershell
cargo test          # 14 unit tests + 2 doc tests
```

They cover scene serialisation/validation, mesh building, collision resolution and raycasts,
HUD batching, input edges, script input timing, telemetry assertions and headless rendering.
The starter's own playtests (`playtests/smoke.json`, `playtests/gameover.json`) check the
gameplay: 9 + 7 assertions on modes, kills, score, waves, health, game over and restart.

## Honest scope

Yantra is a compact, readable engine for procedural low-poly 3D games and agent-driven
workflows — not a general-purpose AAA engine. Today it has one forward render path (sun
shadow map, up to 16 dynamic point lights, no IBL/SSAO/bloom/volumetrics), rigid-part
characters (no skeletal skinning), no built-in audio and no 3D rigid-body physics beyond the
deterministic XZ collision helpers. Games are Rust crates (no data-only scene/script format,
no browser build, no live editor). It is fast to build, deterministic to test and pleasant to
script, which is exactly what the agent workflow needs.

## License

MIT — see [LICENSE](LICENSE).
