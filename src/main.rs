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
    /// Create a starter game project (Neon Arena) with AGENTS.md and playtests.
    Init {
        /// Target folder (created if missing)
        dir: PathBuf,
        /// Overwrite files that already exist
        #[arg(long)]
        force: bool,
    },
    /// Print the Yantra agent skill, one reference, or install it for coding agents.
    Skill {
        /// Print one reference (engine, game-loop, script-playtests, cli, shilpi-assets)
        #[arg(long = "ref", value_name = "NAME")]
        reference: Option<String>,
        /// Write the skill to ~/.claude/skills/yantra (or --dir)
        #[arg(long)]
        install: bool,
        /// Skill folder for --install / --check (default ~/.claude/skills/yantra)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Compare an installed skill with this binary; exit 1 if stale or missing
        #[arg(long)]
        check: bool,
    },
}

/// Agent skill files embedded into the binary (`yantra skill ...`).
const SKILL_FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../skill/SKILL.md")),
    ("references/engine.md", include_str!("../skill/references/engine.md")),
    ("references/game-loop.md", include_str!("../skill/references/game-loop.md")),
    ("references/script-playtests.md", include_str!("../skill/references/script-playtests.md")),
    ("references/cli.md", include_str!("../skill/references/cli.md")),
    ("references/shilpi-assets.md", include_str!("../skill/references/shilpi-assets.md")),
];

fn skill_file(name: &str) -> Option<&'static str> {
    let n = name.trim();
    let n = n.strip_prefix("references/").unwrap_or(n);
    let n = n.strip_suffix(".md").unwrap_or(n);
    if n.is_empty() || n == "skill" {
        return Some(SKILL_FILES[0].1);
    }
    let want = format!("references/{n}.md");
    SKILL_FILES
        .iter()
        .find(|(p, _)| *p == want || *p == n)
        .map(|(_, c)| *c)
}

fn default_skill_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".claude").join("skills").join("yantra")
}

fn init_project(dir: &std::path::Path, force: bool) -> anyhow::Result<()> {
    let yantra_path = env!("CARGO_MANIFEST_DIR").replace('\\', "/");
    let files: Vec<(String, String)> = vec![
        (
            "Cargo.toml".into(),
            include_str!("../templates/arena/Cargo.toml.tmpl").replace("__YANTRA_PATH__", &yantra_path),
        ),
        ("src/main.rs".into(), include_str!("../templates/arena/src/main.rs").to_string()),
        ("AGENTS.md".into(), include_str!("../templates/arena/AGENTS.md").to_string()),
        ("playtests/smoke.json".into(), include_str!("../templates/arena/playtests/smoke.json").to_string()),
        ("playtests/gameover.json".into(), include_str!("../templates/arena/playtests/gameover.json").to_string()),
        (".gitignore".into(), "/target\n/out\n".to_string()),
    ];
    std::fs::create_dir_all(dir)?;
    let mut written = 0usize;
    let mut skipped = 0usize;
    for (rel, content) in &files {
        let path = dir.join(rel);
        if path.exists() && !force {
            skipped += 1;
            println!("skip   {} (exists)", path.display());
            continue;
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(&path, content)?;
        written += 1;
        println!("write  {}", path.display());
    }
    println!("\n{written} written, {skipped} skipped. Next:");
    println!("  cd {}", dir.display());
    println!("  cargo run --release");
    println!("  cargo run -- --script playtests/smoke.json --out out/smoke");
    Ok(())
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
            if !report.passed() {
                std::process::exit(2);
            }
        }
        Command::Init { dir, force } => init_project(&dir, force)?,
        Command::Skill { reference, install, dir, check } => {
            if check {
                let base = dir.unwrap_or_else(default_skill_dir);
                let mut problems: Vec<String> = Vec::new();
                for (rel, content) in SKILL_FILES {
                    let p = base.join(rel);
                    match std::fs::read_to_string(&p) {
                        Ok(existing) if existing == *content => {}
                        Ok(_) => problems.push(format!("stale:   {}", p.display())),
                        Err(_) => problems.push(format!("missing: {}", p.display())),
                    }
                }
                if problems.is_empty() {
                    println!("skill at {} is up to date ({} files)", base.display(), SKILL_FILES.len());
                } else {
                    for p in &problems {
                        println!("{p}");
                    }
                    std::process::exit(1);
                }
            } else if install {
                let base = dir.unwrap_or_else(default_skill_dir);
                for (rel, content) in SKILL_FILES {
                    let p = base.join(rel);
                    if let Some(parent) = p.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&p, content)?;
                }
                println!("installed yantra skill ({} files) to {}", SKILL_FILES.len(), base.display());
            } else if let Some(name) = reference {
                match skill_file(&name) {
                    Some(content) => print!("{content}"),
                    None => {
                        let names: Vec<String> = SKILL_FILES
                            .iter()
                            .map(|(p, _)| p.trim_start_matches("references/").trim_end_matches(".md").to_string())
                            .collect();
                        anyhow::bail!("unknown reference '{name}'; available: {}", names.join(", "));
                    }
                }
            } else {
                print!("{}", SKILL_FILES[0].1);
            }
        }
    }
    Ok(())
}
