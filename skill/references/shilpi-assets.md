# Shilpi assets

[Shilpi](https://github.com/sbdhkfl/shilpi-3d) is the creation suite beside Yantra. Its asset
library gives you named, parametric, budgeted 3D assets plus tools to *see*, *check*, *animate*
and *export* them. Clone it next to `yantra` (`../yantra` path dependency) and build with
`cargo build --release`.

## Commands

| Command | What it does |
|---|---|
| `shilpi assets [--json]` | list assets, budgets, params, clips |
| `shilpi asset-check <id> [--set k=v]... [--clip c --t 0.5] [--json]` | status `ok` / `warn` / `broken`, part tree, budget use, bounds, problems; exit 1 when broken |
| `shilpi asset-render <id> --out sheet.png [--views front,right,top,iso] [--mode shaded\|clay\|normals\|uv] [--set k=v]... [--clip c --t 0.5] [--size 640x480]` | multi-view sheet on a metric grid with labels; exits non-zero for broken assets |
| `shilpi asset-animate <id> --clip walk --out sheet.png [--frames 12] [--set k=v]... [--size 320x240]` | contact sheet of a clip over time (fixed framing) |
| `shilpi asset-export <id> --format glb\|obj\|stl\|json --out file [--set k=v]... [--clip c --t 0.5]` | geometry export; GLB is glTF 2.0 binary with vertex colours + materials, OBJ writes an .mtl sidecar |
| `shilpi manifest --out DIR [--only a,b]` | `assets.manifest.json`, `glb/<id>.glb`, `thumbs/<id>.png` for every asset |
| `shilpi view [--port 3947]` | live browser viewer on loopback: sliders for every param, view/mode/clip switches, pinned notes |
| `shilpi asset-feedback <id> [--done N --reply TEXT] [--json]` | read notes a person pinned in the viewer; close one with a reply |

`--set key=value` overrides a parameter; values are validated against the asset schema
(numbers clamped to their range, colours `#rrggbb`, selects must match an option).

## The bundled assets

| id | kind | params | clips |
|---|---|---|---|
| `crate` | prop | size, color, bands | - |
| `barrel` | prop | height, radius, color, lid | - |
| `chest` | prop | scale, wood, metal | `open` |
| `lamp_post` | prop | height, color, light, on | - |
| `rock` | nature | seed, size, color | - |
| `tree` | nature | height, foliage, trunk, tiers | - |
| `pillar` | architecture | height, width, color, capital | - |
| `coin` | prop | radius, thickness, color | `spin` |
| `guard` | character | shirt, pants, skin, cap | `idle`, `walk`, `run`, `wave` |
| `vehicle` | vehicle | kind (8 styles), paint | `drive` |

## Using the library from Rust

```rust
use shilpi::library::AssetBuild;

let build = AssetBuild::build("guard", &[("shirt".into(), "#b03030".into())], Some("walk"), 0.25)?;
let report = build.report(true);        // status, budgets, part tree, problems
let bounds = build.bounds();            // (min, max) in metres, clip applied
for part in &build.parts { /* name, material, color, mesh (rest), pivot, baked() */ }

shilpi::export::export_asset(&build, shilpi::export::Format::Glb, std::path::Path::new("guard.glb"))?;
shilpi::studio::render_sheet(&build, &["front".into(), "iso".into()], "shaded", 640, 480, std::path::Path::new("guard.png"))?;
```

Parts are named and carry a rotation `pivot`, so a game can animate them itself (swing limbs,
open lids) instead of baking the pose. Vertex colours are authored in sRGB; apparel pieces are
baked so the exported mesh looks the same in any glTF viewer.

## Working with a person

Run `shilpi view`, let them play with the sliders and pin notes, then call
`shilpi asset-feedback <id>`: every note carries the params, view, mode and clip it was pinned
with, so you can reproduce it with `shilpi asset-render <id> --set ... --clip ... --t ...`.
Close it with `--done N --reply "..."` once the asset changed.

## Other Shilpi kits

`shilpi textures`, `shilpi meshes`, `shilpi export-city` / `preview` (procedural Kathmandu
Valley: districts, landmarks, roads, traffic graph, terrain metadata) and `shilpi handbook`
write the full agent handbook to `docs/handbook.md`.
