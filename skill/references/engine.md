# Engine reference

## Coordinates
X east, Y up, Z south. Yaw 0 faces +Z; `Mat4::from_rotation_y(a)` rotates +X
toward -Z. Matrices are `translation * rotation * scale`.

## Scene (static world)
```rust
let mut scene = Scene::new("level");
scene.add_material("floor", Material::color([0.06, 0.08, 0.13]));
scene.add_material("neon", Material::color([0.05, 0.35, 0.5]).unlit().emissive([0.04, 0.5, 0.85]));
scene.add_material("brick", Material::textured("textures/brick.png", 2.0));
let mut mb = MeshBuilder::new();
mb.color([1.0, 1.0, 1.0]).add_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(2.0, 1.0, 2.0));
mb.add_cylinder(Vec3::ZERO, 0.5, 0.2, 2.0, 12, true);   // base, r_bottom, r_top, height, segments, smooth
mb.add_sphere(Vec3::new(0.0, 1.0, 0.0), 0.5, 12, 8);
mb.add_pyramid(Vec3::ZERO, 1.0, 2.0, 0.0);
mb.add_plane(0.0, 0.0, 0.0, 40.0, 40.0);
scene.add_mesh("crate", mb.build());
scene.add_entity(
    Entity::new("crate_1", "crate", "floor")
        .at(0.0, 0.0, 0.0)
        .yaw(15.0)                                  // degrees
        .collider(Collider::new([0.0, 0.5, 0.0], [1.0, 0.5, 1.0])), // local center, half size
);
```
`Scene` also loads from JSON (`Scene::from_json`, `Scene::load`), validates
(`validate()`, `has_errors()`) and summarises (`summary()`). Vertex colours are
multiplied with the material base colour; the default vertex colour is white,
so colour a mesh in the builder OR in the material. `MeshBuilder::color(rgb)`
sets the colour for following primitives; `Entity::tint(rgb)` tints an entity.

## Dynamic objects: DrawCall
```rust
DrawCall::new("player_mesh", "m_player", transform)
    .tint([0.35, 0.95, 1.0])        // multiplies base colour
    .emissive([0.04, 0.5, 0.68])    // added glow (stronger at night)
    .alpha(0.6)                     // < 1 -> alpha-blended pass, no shadow
    .no_shadow()
```
Meshes and materials referenced by a DrawCall must exist in the Scene (add
them with `scene.add_mesh` / `scene.add_material`; no entity needed).

## Point lights
`PointLight::new([x, y, z], [r, g, b], radius, intensity)` — up to
`MAX_POINT_LIGHTS` (16) per frame; extras are ignored. Falloff:
`win = clamp(1 - dist/radius, 0, 1)`, `att = win*win / (1 + 0.55*dist^2)`,
added diffuse = `color * att * max(dot(n, ldir), 0) * 2.2`.

## Camera and settings
```rust
Camera::new(eye, target).with_fov(55.0).with_range(0.5, 600.0)
```
`RenderRequest::settings: Option<SceneSettings>` overrides the scene's
atmosphere for this frame: `SceneSettings::golden_hour()`, `noon()`, `dusk()`,
`night()`, `lerp(a, b, t)`. Fields include sun_dir/sun_color/sun_intensity,
ambient_sky, ambient_ground, ambient_intensity, sky_top/horizon/ground,
fog_color, fog_density, clouds, night, water_color, exposure.
`shadow_focus` centres the sun shadow map (put it on the player).

## HUD
```rust
let mut hud = HudBatch::new(w, h);
hud.add_image(1, 64, 64, rgba_pixels);        // user images use ids >= 2 (0 font, 1 white)
hud.rect(x, y, w, h, [r, g, b, a]);
hud.rect_outline(x, y, w, h, thickness, color);
hud.rect_gradient(x, y, w, h, top, bottom);
hud.text(x, y, "SCORE 100", 2.0, color);       // scale = pixel size of one font pixel
hud.text_shadow(x, y, text, scale, color);
hud.text_centered(cx, y, text, scale, color);
hud.text_centered_shadow(cx, y, text, scale, color);
hud.bar(x, y, w, h, frac, bg, fg, border);
hud.line(x1, y1, x2, y2, thickness, color);
hud.circle(cx, cy, r, color);
hud.ring(cx, cy, r_inner, r_outer, color);
hud.sprite(image_id, cx, cy, w, h, rotation_rad, [u0, v0, u1, v1], tint);
HudBatch::text_width("text", scale) -> f32
```
Pixel coordinates, origin top-left. Text is ASCII. Palette constants live in
`yantra::hud::palette`.

## Input
`input.down(key)`, `input.pressed(key)`, `input.released(key)`,
`input.any_pressed(&[..])`, `input.mouse_dx`, `input.mouse_dy`,
`input.mouse_left`, `input.mouse_left_pressed`, `input.mouse_right`,
`input.wheel`. Key names: `"A".."Z"`, `"0".."9"`, `"Space"`, `"Enter"`,
`"Escape"`, `"Tab"`, `"Shift"`, `"Ctrl"`, `"Up"`, `"Down"`, `"Left"`,
`"Right"`, `"F1".."F12"`.

## Collision
`CollisionWorld::from_scene(&scene)` builds XZ AABBs from every entity with a
collider. `resolve_circle(Vec3::new(x, 0.0, z), radius, height)` returns
`(resolved_pos, hit, normal)`; `overlaps_circle`, `raycast_2d`, `raycast_3d`,
`insert_aabb` are also available.

## Window
```rust
run_windowed(Box::new(game), &scene, asset_root, WindowConfig::new("Title", 1280, 720).with_cursor_grab(false))
```
Escape does not close the window by itself: handle it in your state machine.
`WindowConfig::cursor_grab_flag` is an `Arc<AtomicBool>` you can flip at
runtime (e.g. to release the mouse in a pause menu).

## Headless rendering and JSON-RPC
`Renderer::new_headless()?.load_scene(&scene, &root)?` then
`render_to_png(&request, &path)?`. `yantra::rpc::run_rpc()` serves JSON-RPC 2.0
on stdio (`render.frame` renders a scene JSON to a base64 PNG, plus scene and
asset queries) for tool-driven agents.
