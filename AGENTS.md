# Yantra — guide for AI agents

Yantra is a Rust 3D game engine built to be driven by code and checked from the terminal:
headless PNG rendering, deterministic scripted playtests with assertions, JSON-RPC, a starter
game generator and an installable agent skill.

## Layout

| Path | What it is |
|---|---|
| `src/render/` | wgpu renderer (`mod.rs`), scene shader (`scene.wgsl`), sky + post/FXAA blit (`blit.wgsl`) |
| `src/scene.rs` | `Scene`, `Entity`, `Material`, `Camera`, `Collider`, `SceneSettings`, validation, JSON save/load |
| `src/mesh.rs` | `MeshBuilder` and `MeshData` |
| `src/hud.rs` | `HudBatch`: rects, text, bars, circles, images, rotated `sprite`s |
| `src/collision.rs` | deterministic XZ collision world (`resolve_circle`, overlaps, raycasts) |
| `src/input.rs`, `src/window.rs` | `InputState` and the winit window (`run_windowed`) |
| `src/script.rs` | `Simulation`, script JSON (`inputs`, `events`, `shots`, `expect`), `run_headless`, reports and checks |
| `src/rpc.rs` | JSON-RPC 2.0 studio server (`yantra rpc`) |
| `src/main.rs` | CLI: `init`, `skill`, `info`, `render`, `validate`, `summary`, `script`, `rpc` |
| `templates/arena/` | the starter game *Neon Arena* copied by `yantra init` (single-file game + AGENTS.md + playtests) |
| `skill/` | the agent skill embedded in the binary: `SKILL.md` + `references/*.md` |
| `examples/demo_scene.rs` | headless demo that renders `out_demo/demo_*.png` |

## Loop

```powershell
cargo test                                   # 14 unit tests + 2 doc tests
cargo run --release -- init tmp-game         # scratch starter
cargo run --release --example demo_scene     # renders out_demo/demo_*.png
```

Read `skill/SKILL.md` first (also printed by `yantra skill`) and the references for the area
you touch: `engine`, `game-loop`, `script-playtests`, `cli`, `shilpi-assets`.

## Rules of thumb

- Keep everything deterministic: fixed-step scripted runs, seeded randomness, no wall clock.
- `yantra init` embeds `templates/arena/**` and `skill/**` at compile time (`include_str!` /
  `include_bytes!`), so any edit there needs a rebuild of the `yantra` binary and the skill
  version in `skill/SKILL.md` bumped when the API changes.
- `RenderRequest` / `DrawCall` are struct literals in downstream games: adding a field means
  updating `shilpi`, `ktm-heat`, the template and the RPC layer (`src/rpc.rs`).
- Update tests with every behaviour change; playtest assertions live in `templates/arena/playtests/`.
- README.md is the user-facing document; keep the "Honest scope" section accurate.

## Related repositories

- `sbdhkfl/shilpi-3d` — creation suite (asset library, exports, render sheets, viewer, Kathmandu world builder). Depends on `../yantra`.
- `sbdhkfl/ktm-heat` — Kathmandu open-world game built with both. Depends on `../yantra` and `../shilpi`.
