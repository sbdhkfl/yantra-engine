//! Renders a small showcase scene headlessly to verify the renderer.
//! Usage: cargo run --example demo_scene -- [out_dir]

use glam::{Vec3};
use std::path::PathBuf;
use yantra::prelude::*;

fn main() -> anyhow::Result<()> {
    let out = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("demo_out"));
    std::fs::create_dir_all(&out)?;
    let mut scene = Scene::new("yantra-demo");
    scene.settings = SceneSettings::golden_hour();
    scene.add_material("ground", Material { base_color: [0.55, 0.5, 0.42, 1.0], ..Default::default() });
    scene.add_material("brick", Material { base_color: [0.72, 0.32, 0.22, 1.0], ..Default::default() });
    scene.add_material("cream", Material { base_color: [0.86, 0.8, 0.68, 1.0], ..Default::default() });
    scene.add_material("roof", Material { base_color: [0.3, 0.26, 0.24, 1.0], ..Default::default() });
    scene.add_material("window", Material::color([0.2, 0.25, 0.3]).emissive([1.0, 0.75, 0.35]));
    scene.add_material("water", Material::water());
    scene.add_material("red", Material { base_color: [0.8, 0.15, 0.12, 1.0], ..Default::default() });
    scene.add_material("gold", Material { base_color: [0.9, 0.7, 0.2, 1.0], metallic: 1.0, roughness: 0.25, ..Default::default() });
    scene.add_material("white", Material { base_color: [0.95, 0.95, 0.92, 1.0], ..Default::default() });

    let mut mb = MeshBuilder::new();
    mb.add_plane(0.0, 0.0, 0.0, 400.0, 400.0);
    scene.add_mesh("ground", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_box(Vec3::new(0.0, 6.0, 0.0), Vec3::new(14.0, 12.0, 14.0));
    scene.add_mesh("tower", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_box(Vec3::new(0.0, 0.4, 0.0), Vec3::new(14.8, 0.8, 14.8));
    mb.add_box(Vec3::new(0.0, 12.6, 0.0), Vec3::new(15.2, 0.9, 15.2));
    scene.add_mesh("trim", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_pyramid(Vec3::new(0.0, 13.0, 0.0), 8.2, 5.5, 2.2);
    mb.add_cylinder(Vec3::new(0.0, 18.5, 0.0), 1.6, 1.0, 2.5, 16, true);
    mb.add_sphere(Vec3::new(0.0, 21.6, 0.0), 1.1, 16, 10);
    scene.add_mesh("roof", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_box(Vec3::ZERO, Vec3::new(1.6, 2.2, 0.2));
    scene.add_mesh("pane", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_box(Vec3::new(0.0, 1.5, 0.0), Vec3::new(2.0, 3.0, 2.0));
    scene.add_mesh("pillar", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_plane(0.0, 0.15, 0.0, 400.0, 16.0);
    scene.add_mesh("river", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_cylinder(Vec3::ZERO, 1.2, 1.2, 0.4, 20, true);
    scene.add_mesh("pedestal", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_cylinder(Vec3::new(0.0, 0.4, 0.0), 0.5, 0.5, 6.0, 20, true);
    scene.add_mesh("column", mb.build());

    let mut mb = MeshBuilder::new();
    mb.add_sphere(Vec3::ZERO, 1.2, 24, 14);
    scene.add_mesh("dome", mb.build());

    scene.add_entity(Entity::new("ground", "ground", "ground").collider(Collider::footprint(200.0, 200.0, -1.0, 0.0)));
    scene.add_entity(Entity::new("tower", "tower", "cream").collider(Collider::footprint(7.0, 7.0, 0.0, 12.0)));
    scene.add_entity(Entity::new("trim", "trim", "brick"));
    scene.add_entity(Entity::new("roof", "roof", "roof"));
    scene.add_entity(Entity::new("river", "river", "water").at(0.0, 0.0, 60.0));

    // Windows on all four sides
    for floor in 0..3 {
        for i in 0..4 {
            let x = -4.5 + i as f32 * 3.0;
            let y = 2.6 + floor as f32 * 3.4;
            for (z, yaw) in [(7.05, 0.0), (-7.05, 180.0)] {
                scene.add_entity(Entity::new(format!("win_z{floor}_{i}_{z}"), "pane", "window").at(x, y, z).yaw(yaw));
            }
            for (x2, yaw) in [(7.05, 90.0), (-7.05, -90.0)] {
                scene.add_entity(Entity::new(format!("win_x{floor}_{i}_{x2}"), "pane", "window").at(x2, y, x).yaw(yaw));
            }
        }
    }
    // Pillars around
    for i in 0..8 {
        let a = i as f32 / 8.0 * std::f32::consts::TAU;
        let p = Vec3::new(a.cos() * 16.0, 0.0, a.sin() * 16.0);
        scene.add_entity(Entity::new(format!("pillar{i}"), "pillar", "white").at(p.x, 0.0, p.z).yaw(a.to_degrees()));
    }
    // Stupa in front
    scene.add_entity(Entity::new("pedestal", "pedestal", "white").at(0.0, 0.0, -22.0));
    scene.add_entity(Entity::new("column", "column", "white").at(0.0, 0.0, -22.0));
    scene.add_entity(Entity::new("dome", "dome", "gold").at(0.0, 8.2, -22.0));

    let scene_path = out.join("demo_scene.json");
    scene.save(&scene_path)?;
    println!("{}", serde_json::to_string_pretty(&scene.summary())?);

    let mut renderer = Renderer::new_headless()?;
    println!("gpu: {} ({})", renderer.info.name, renderer.info.backend);
    renderer.load_scene(&scene, &out)?;

    let cam = Camera::new(Vec3::new(26.0, 12.0, -34.0), Vec3::new(0.0, 7.0, 0.0)).with_fov(58.0);
    for (name, settings, time) in [
        ("demo_golden.png", SceneSettings::golden_hour(), 1.0),
        ("demo_noon.png", SceneSettings::noon(), 2.0),
        ("demo_dusk.png", SceneSettings::dusk(), 3.0),
        ("demo_night.png", SceneSettings::night(), 4.0),
    ] {
        let req = RenderRequest {
            camera: cam,
            viewport: (1280, 720),
            shadow_focus: Vec3::new(0.0, 0.0, -8.0),
            settings: Some(settings),
            time,
            ..Default::default()
        };
        let path = out.join(name);
        renderer.render_to_png(&req, &path)?;
        println!("wrote {} {:?}", path.display(), renderer.stats);
    }
    Ok(())
}
