# Command line

## yantra
| Command | What it does |
|---|---|
| `yantra info` | version + GPU adapter info (JSON) |
| `yantra render scene.json -o out.png [--width W --height H] [--eye x y z --target x y z --fov deg] [--preset golden\|noon\|dusk\|night] [--time s] [--hud]` | render a scene JSON headlessly to PNG |
| `yantra validate scene.json` | validate a scene; exit code 2 on errors |
| `yantra summary scene.json` | scene bounds/entity/mesh counts as JSON |
| `yantra script script.json [--out DIR]` | generic scripted runner for a scene (game binaries implement their own Simulation) |
| `yantra rpc` | JSON-RPC 2.0 studio server on stdio |
| `yantra init <dir> [--force]` | create the starter game (Neon Arena): Cargo.toml, src/main.rs, playtests/, AGENTS.md |
| `yantra skill [--ref NAME] [--install [--dir PATH]] [--check]` | print the agent skill; `--ref` prints one reference; `--install` writes `~/.claude/skills/yantra`; `--check` exits 1 if the installed copy is stale or missing |

`yantra init` writes a Cargo.toml whose Yantra dependency points at the
checkout the `yantra` binary was built from (override by editing the path).

## shilpi
| Command | What it does |
|---|---|
| `shilpi info` | suite overview |
| `shilpi textures --out DIR [--size N]` | 12 procedural albedo textures into `DIR/textures` |
| `shilpi meshes --out DIR` | export the mesh + material library as JSON |
| `shilpi export-city --out FILE.yscene [--seed N --density F --with-textures]` | build the Kathmandu Valley world |
| `shilpi preview --out DIR [--shots ...] [--generate-textures]` | render Kathmandu preview screenshots |
| `shilpi handbook --out FILE.md` | write the agent handbook |
| `shilpi assets [--json]` | list the parametric asset library |
| `shilpi asset-check <id> [--set k=v]... [--json]` | status (ok/warn/broken), part tree, budgets, clips, problems |
| `shilpi asset-render <id> --out sheet.png [--views front,right,top,iso] [--mode shaded\|clay\|normals\|uv] [--set k=v]... [--clip NAME --t S] [--size WxH]` | multi-view sheet on an ortho-like grid |
| `shilpi asset-animate <id> --clip NAME --out sheet.png [--frames N] [--set k=v]...` | animation contact sheet |
| `shilpi asset-export <id> --format glb\|obj\|stl\|json --out FILE [--set k=v]...` | export geometry (+ materials for GLB/OBJ) |
| `shilpi manifest --out DIR` | write `assets.manifest.json` + thumbnails for every asset |
| `shilpi view [--port 3947]` | live asset viewer in the browser: sliders for every param, view/mode/clip switches, notes pinned to `<id>.feedback.md` |
| `shilpi asset-feedback <id> [--done N --reply TEXT]` | read notes pinned by a person; close one with a reply |

`--set` takes a param name and value: `--set color=#d04030 --set width=1.4
--set kind=taxi`. Values are parsed according to the param's schema.

## Environment
- `YANTRA_NO_PROGRESS=1` silences progress bars on stderr.
- `SHILPI_VIEW_PORT` sets the default viewer port.

## Calling from an agent
- Run commands with a timeout; a headless render takes about a second.
- Use `--out` folders and read the PNGs back to judge visuals.
- Treat exit codes as the truth: yantra scenes/scripts exit 2 on validation or
  check failures, `shilpi asset-check` exits 1 for broken assets.
