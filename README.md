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

## Why "agent-native"?

* **Headless first.** `Renderer::new_headless()` + `render_to_png()` work without a display or
  window system. A game renders its frame into a `RenderRequest`; the same request goes to a
  window or a PNG file.
* **Deterministic scripted playtests.** `yantra::script` drives any `Simulation` at a fixed
  timestep with timed key holds, mouse motion, scripted events and screenshots, then writes
  `report.json` with machine-readable telemetry. No human hands on the keyboard are needed to
  test a game.
* **JSON-RPC studio server.** `yantra rpc` exposes scene, camera, settings, rendering and
  benchmarking over JSON-RPC 2.0 on stdio so an agent can build a scene incrementally and
  screenshot it between every step.
* **Everything is data.** Scenes are plain JSON (meshes, materials, entities, colliders,
  lighting presets, free-form `extras`). Procedural meshes, validation diagnostics and scene
  summaries are deterministic and diffable.
* **Live progress bars built in.** `yantra::progress::Progress` gives CLI tools and game loading
  screens a live bar on stderr (TTY) or parseable lines (pipes), plus an env override.
* **Immediate-mode HUD.** Rects, gradients, circles, rings, lines, triangles, 8×8 bitmap text
  and textured quads are batched into the same frame as the 3D scene — used for the full game UI
  of KTM Heat (title screen, radar, city map, dialogue, speedometer, wanted stars...).

## Feature tour

| Module | What it does |
|---|---|
| `render` | wgpu 0.20 renderer: procedurally shaded sky with clouds + sun disc + stars, directional sun with 2048² PCF shadows, hemisphere ambient, exponential fog, ACES tonemapping, animated water shader, static geometry merged per material, up to 4096 dynamic draws per frame, **4x MSAA** on the 3D + HUD target, a **post-process pass** (compact FXAA, gentle saturation lift, soft vignette) used for both the window and PNG capture, **CPU-generated mip chains + 16x anisotropic filtering** on material textures, HDR → sRGB blit, HUD pass, PNG readback. |
| `mesh` | `MeshBuilder` (boxes, cylinders, discs, spheres, pyramids, quads/triangles, planes), `MeshData` merge/transform/recompute-normals helpers; vertex = `pos, normal, uv, color` where `color.a` is the **tint mask**. |
| `scene` | `Scene` / `Entity` / `Material` / `Camera` / `Collider`, lighting presets (`golden_hour`, `noon`, `dusk`, `night`, `lerp`), validation diagnostics, summary, JSON save/load. |
| `collision` | Deterministic XZ collision world built from scene colliders or inserted AABBs: `resolve_circle`, `overlaps_circle`, `raycast_2d/3d` on a uniform grid. Used by vehicles, pedestrians and cameras. |
| `script` | `Simulation` trait, `Script` JSON (inputs, shots, events), `run_headless`, `HeadlessReport`. |
| `hud` | `HudBatch` immediate-mode 2D API + palette (crimson/gold theme, panels, bars, `text_shadow`, `image`...). |
| `input` | Portable `InputState` with held/pressed/released edges, mouse deltas, buttons, wheel. |
| `rpc` | JSON-RPC 2.0 stdio studio server: `engine.info`, `scene.load`, `scene.summary`, `scene.validate`, `scene.entities`, `scene.add_entity`, `scene.update_entity`, `scene.remove_entity`, `scene.serialize`, `camera.set/get`, `settings.set/get`, `render.frame`, `bench`, `quit`. |
| `progress` | Live progress bars (`Progress::new(label, total)`, `set`, `inc`, `finish`). |
| `window` | winit 0.29 windowed front-end (`run_windowed`) with cursor-grab handling and resize support. |

## Quick start

```powershell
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

# 6. Run the built-in scripted playtest smoke test
cargo run --release -- script
```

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
  "shots": [ { "time": 3.0, "path": "shot.png" } ]
}
```

`run_headless` steps the simulation at `1/fps`, delivers `events` once, renders every `shots`
frame into `<out>/...` and writes `<out>/report.json` containing frame counts and the
simulation's `telemetry()` JSON. This is how all KTM Heat features are tested automatically.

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
cargo test          # 13 unit tests + 2 doc tests
```

They cover scene serialisation/validation, mesh building, collision resolution and raycasts,
HUD batching, input edges, script input timing and headless rendering.

## Honest scope

Yantra is a compact, readable engine tailored for procedural low-poly worlds and agent-driven
workflows — not a general-purpose AAA engine. It has one render path (forward, one directional
shadow map, no IBL/SSAO/bloom/volumetrics), no skeletal animation (rigid-part humanoids), no
built-in audio, and no physics engine beyond the deterministic XZ collision helpers. It is
fast to build, deterministic to test and pleasant to script, which is exactly what the agent
workflow needs.

## License

MIT — see [LICENSE](LICENSE).
