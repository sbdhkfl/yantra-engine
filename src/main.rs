//! Yantra command-line interface: engine info, scene rendering, RPC server and
//! scripted playtest runner.

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use yantra::render::{RenderRequest, Renderer};
use yantra::scene::{Camera, Scene, SceneSettings};
use yantra::script::{run_headless, Script, Simulation};
use yantra::{rpc, VERSION};

#[derive(Parser, Debug)]
#[command(name = "yantra", version, about = "Yantra: an AI-agent-native 3D game engine (headless rendering, JSON-RPC control, scripted playtests)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print engine, version and GPU adapter information.
    Info,
    /// Render a scene JSON to a PNG image (headless).
    Render {
        /// Scene file (.json or .yantra)
        scene: PathBuf,
        /// Output PNG path
        #[arg(short, long)]
        out: PathBuf,
        /// Asset root for relative textures (defaults to the scene's folder)
        #[arg(long)]
        assets: Option<PathBuf>,
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        /// Camera eye x,y,z
        #[arg(long, allow_hyphen_values = true, num_args = 3)]
        eye: Option<Vec<f32>>,
        /// Camera target x,y,z
        #[arg(long, allow_hyphen_values = true, num_args = 3)]
        target: Option<Vec<f32>>,
        /// Vertical field of view in degrees
        #[arg(long, default_value_t = 60.0)]
        fov: f32,
        /// Atmosphere preset: golden | noon | dusk | night
        #[arg(long)]
        preset: Option<String>,
        /// Simulation time (animates water, clouds)
        #[arg(long, default_value_t = 0.0)]
        time: f32,
        /// Also render a HUD test overlay
        #[arg(long)]
        hud: bool,
    },
    /// Start the JSON-RPC 2.0 studio server on stdio.
    Rpc,
    /// Validate a scene file and print diagnostics.
    Validate { scene: PathBuf },
    /// Print a scene summary as JSON.
    Summary { scene: PathBuf },
    /// Run a scripted headless playtest (requires a game binary that embeds Yantra).
    Script {
        script: PathBuf,
        #[arg(long, default_value = "playtest_out")]
        out: PathBuf,
    },
}

/// Minimal simulation that renders a static scene (used for `yantra script` smoke tests).
struct StaticSim {
    scene: Scene,
    camera: Camera,
    settings: Option<SceneSettings>,
    time: f32,
}

impl Simulation for StaticSim {
    fn on_resize(&mut self, _w: u32, _h: u32) {}
    fn step(&mut self, _dt: f32, time: f32, _input: &yantra::input::InputState, _events: &[yantra::script::ScriptEvent]) -> RenderRequest {
        self.time = time;
        RenderRequest {
            camera: self.camera,
            settings: self.settings.clone(),
            time,
            ..Default::default()
        }
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Info => {
            let r = Renderer::new_headless()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "name": "yantra",
                    "version": VERSION,
                    "gpu": r.info,
                }))?
            );
        }
        Command::Validate { scene } => {
            let s = Scene::load(&scene)?;
            let diags = s.validate();
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "scene": scene, "has_errors": s.has_errors(), "diagnostics": diags
            }))?);
            if s.has_errors() {
                std::process::exit(2);
            }
        }
        Command::Summary { scene } => {
            let s = Scene::load(&scene)?;
            println!("{}", serde_json::to_string_pretty(&s.summary())?);
        }
        Command::Render { scene, out, assets, width, height, eye, target, fov, preset, time, hud } => {
            let s = Scene::load(&scene)?;
            if s.has_errors() {
                for d in s.validate() {
                    if d.severity == yantra::scene::Severity::Error {
                        eprintln!("validation error: {}: {}", d.code, d.message);
                    }
                }
                anyhow::bail!("scene failed validation");
            }
            let root = assets.unwrap_or_else(|| scene.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")));
            let mut renderer = Renderer::new_headless()?;
            renderer.load_scene(&s, &root)?;
            let summary = s.summary();
            let center = (glam::Vec3::from_array(summary.bounds_min) + glam::Vec3::from_array(summary.bounds_max)) * 0.5;
            let diag = (glam::Vec3::from_array(summary.bounds_max) - glam::Vec3::from_array(summary.bounds_min)).length().max(10.0);
            let mut cam = Camera {
                eye: center + glam::Vec3::new(0.55, 0.42, 0.78).normalize() * diag * 0.72,
                target: center,
                fov_y_deg: fov,
                far: (diag * 4.0).max(2500.0),
                ..Default::default()
            };
            if let Some(e) = eye {
                if e.len() == 3 {
                    cam.eye = glam::Vec3::new(e[0], e[1], e[2]);
                }
            }
            if let Some(t) = target {
                if t.len() == 3 {
                    cam.target = glam::Vec3::new(t[0], t[1], t[2]);
                }
            }
            let settings = match preset.as_deref() {
                Some("noon") => Some(SceneSettings::noon()),
                Some("dusk") => Some(SceneSettings::dusk()),
                Some("night") => Some(SceneSettings::night()),
                Some("golden") | None => None,
                Some(other) => anyhow::bail!("unknown preset '{other}' (golden, noon, dusk, night)"),
            };
            let mut req = RenderRequest {
                camera: cam,
                viewport: (width, height),
                shadow_focus: cam.target,
                settings,
                time,
                ..Default::default()
            };
            if hud {
                use yantra::hud::{palette, HudBatch};
                let mut h = HudBatch::new(width as f32, height as f32);
                h.rect(20.0, 20.0, 360.0, 74.0, palette::PANEL);
                h.text_shadow(34.0, 32.0, &format!("YANTRA v{VERSION} HUD TEST"), 3.0, palette::GOLD);
                h.text(34.0, 64.0, "The quick brown fox jumps over 13 lazy dogs.", 1.0, palette::WHITE);
                h.bar(34.0, 78.0, 200.0, 8.0, 0.72, palette::BLACK, palette::HEALTH, palette::MUTED);
                req.hud = h;
            }
            renderer.render_to_png(&req, &out)?;
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "out": out, "width": width, "height": height, "stats": renderer.stats,
            }))?);
        }
        Command::Rpc => rpc::run_rpc()?,
        Command::Script { script, out } => {
            // Generic scripted runner for arbitrary scenes: the script's
            // "scene" field (or a scene.json in the same folder) is rendered
            // with an orbiting camera. Games provide their own runner with a
            // full Simulation implementation.
            let text = std::fs::read_to_string(&script)?;
            let json: serde_json::Value = serde_json::from_str(&text)?;
            let scene_path = json
                .get("scene")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .unwrap_or_else(|| script.parent().unwrap_or(std::path::Path::new(".")).join("scene.json"));
            let scene = Scene::load(&scene_path)?;
            let root = scene_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
            let mut renderer = Renderer::new_headless()?;
            renderer.load_scene(&scene, &root)?;
            let sc: Script = serde_json::from_str(&text)?;
            let mut sim = StaticSim {
                scene: scene.clone(),
                camera: Camera::new(glam::Vec3::new(60.0, 35.0, 60.0), glam::Vec3::new(0.0, 5.0, 0.0)),
                settings: None,
                time: 0.0,
            };
            let report = run_headless(&mut sim, &mut renderer, &sc, &out)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }
    Ok(())
}
