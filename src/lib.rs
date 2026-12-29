//! # Yantra — an AI-agent-native 3D game engine
//!
//! Yantra is a compact, deterministic engine written in Rust on top of `wgpu`.
//! It is designed so that AI agents (and humans driving them from the terminal)
//! can build, inspect, test and *see* 3D scenes without a window:
//!
//! * [`mesh`] / [`scene`] — procedural meshes and a JSON scene format.
//! * [`render`] — wgpu renderer with procedural sky, sun + PCF shadows, fog,
//!   ACES tonemapping, animated water and an immediate-mode 2D HUD. Works
//!   headless (PNG readback) or windowed.
//! * [`collision`] — deterministic XZ collision world.
//! * [`script`] — scripted headless playtests with timed input and screenshots.
//! * [`rpc`] — JSON-RPC studio server for live agent control.
//! * [`window`] — winit front-end used by games.
//!
//! ```no_run
//! use yantra::prelude::*;
//! let mut scene = Scene::new("demo");
//! scene.add_material("m", Material::color([0.8, 0.3, 0.2]));
//! let mut mb = MeshBuilder::new();
//! mb.add_box(glam::Vec3::new(0.0, 0.5, 0.0), glam::Vec3::ONE);
//! scene.add_mesh("cube", mb.build());
//! scene.add_entity(Entity::new("cube", "cube", "m"));
//! let mut renderer = Renderer::new_headless().unwrap();
//! renderer.load_scene(&scene, std::path::Path::new(".")).unwrap();
//! renderer.render_to_png(&RenderRequest::default(), "demo.png").unwrap();
//! ```

pub mod collision;
pub mod hud;
pub mod input;
pub mod mesh;
pub mod progress;
pub mod render;
pub mod rpc;
pub mod scene;
pub mod script;
pub mod window;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Common imports for game code built on Yantra.
pub mod prelude {
    pub use crate::collision::CollisionWorld;
    pub use crate::hud::{palette, HudBatch};
    pub use crate::input::InputState;
    pub use crate::mesh::{MeshBuilder, MeshData, Vertex};
    pub use crate::progress::Progress;
    pub use crate::render::{DrawCall, PointLight, RenderRequest, Renderer, MAX_POINT_LIGHTS};
    pub use crate::scene::{
        Camera, Collider, Entity, Material, Scene, SceneSettings, Severity, Transform,
    };
    pub use crate::script::{
        format_checks, run_headless, CheckResult, Expect, HeadlessReport, InputSpan, Script, ScriptEvent, Shot,
        Simulation,
    };
    pub use crate::window::{run_windowed, WindowConfig};
    pub use glam::{Mat4, Quat, Vec2, Vec3};
}
