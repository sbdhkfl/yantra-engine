//! JSON-RPC 2.0 studio server over stdio (newline-delimited JSON).
//!
//! This is the engine's programmatic control surface for AI agents: load a
//! scene, inspect it, set the camera and atmosphere, move dynamic entities,
//! render screenshots, benchmark, and serialize everything back out.

use crate::render::{DrawCall, RenderRequest, Renderer};
use crate::scene::{Camera, Scene, SceneSettings, Transform};
use anyhow::{anyhow, Result};
use glam::Vec3;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

struct DynEntity {
    id: String,
    mesh: String,
    material: String,
    transform: Transform,
    tint: [f32; 4],
    emissive: Option<[f32; 3]>,
    visible: bool,
    cast_shadow: bool,
}

pub struct RpcServer {
    renderer: Renderer,
    scene: Scene,
    loaded: bool,
    asset_root: PathBuf,
    camera: Camera,
    settings_override: Option<SceneSettings>,
    dynamic: Vec<DynEntity>,
    time: f32,
    width: u32,
    height: u32,
    shadow_focus: Vec3,
}

const METHODS: &[&str] = &[
    "engine.info",
    "scene.load",
    "scene.summary",
    "scene.validate",
    "scene.entities",
    "scene.add_entity",
    "scene.update_entity",
    "scene.remove_entity",
    "scene.serialize",
    "camera.set",
    "camera.get",
    "settings.set",
    "settings.get",
    "render.frame",
    "bench",
    "quit",
];

impl RpcServer {
    pub fn new() -> Result<Self> {
        let renderer = Renderer::new_headless()?;
        Ok(Self {
            renderer,
            scene: Scene::new("empty"),
            loaded: false,
            asset_root: PathBuf::from("."),
            camera: Camera::default(),
            settings_override: None,
            dynamic: Vec::new(),
            time: 0.0,
            width: 1280,
            height: 720,
            shadow_focus: Vec3::ZERO,
        })
    }

    /// Serve requests from stdin/stdout until EOF or `quit`.
    pub fn serve_stdio(&mut self) -> Result<()> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        for line in stdin.lock().lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (resp, quit) = self.handle_line(trimmed);
            writeln!(out, "{}", serde_json::to_string(&resp)?)?;
            out.flush()?;
            if quit {
                break;
            }
        }
        Ok(())
    }

    /// Handle one JSON-RPC line. Returns `(response, should_quit)`.
    pub fn handle_line(&mut self, line: &str) -> (Value, bool) {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return (
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {e}")}}),
                    false,
                )
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = req.get("method").and_then(|m| m.as_str()) else {
            return (
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32600,"message":"missing method"}}),
                false,
            );
        };
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        match self.dispatch(method, &params) {
            Ok((result, quit)) => (json!({"jsonrpc":"2.0","id":id,"result":result}), quit),
            Err(err) => (
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":format!("{err:#}")}}),
                false,
            ),
        }
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<(Value, bool)> {
        let result = match method {
            "engine.info" => json!({
                "name": "yantra",
                "version": env!("CARGO_PKG_VERSION"),
                "gpu": self.renderer.info,
                "methods": METHODS,
                "capabilities": ["headless_render", "windowed_frontend", "json_rpc", "scripted_playtests", "png_screenshots"],
            }),
            "scene.load" => self.op_scene_load(params)?,
            "scene.summary" => {
                self.require_loaded()?;
                json!(self.scene.summary())
            }
            "scene.validate" => {
                self.require_loaded()?;
                json!({"diagnostics": self.scene.validate(), "has_errors": self.scene.has_errors()})
            }
            "scene.entities" => {
                self.require_loaded()?;
                let tag = params.get("tag").and_then(|t| t.as_str());
                let list: Vec<Value> = self
                    .scene
                    .entities
                    .iter()
                    .filter(|e| tag.map(|t| e.tag == t).unwrap_or(true))
                    .map(|e| {
                        json!({
                            "id": e.id, "mesh": e.mesh, "material": e.material, "tag": e.tag,
                            "static": e.is_static, "position": e.transform.position,
                            "rotation": e.transform.rotation, "visible": e.visible,
                        })
                    })
                    .collect();
                json!({"count": list.len(), "entities": list})
            }
            "scene.add_entity" => self.op_add_entity(params)?,
            "scene.update_entity" => self.op_update_entity(params)?,
            "scene.remove_entity" => self.op_remove_entity(params)?,
            "scene.serialize" => {
                self.require_loaded()?;
                json!({"scene": self.scene})
            }
            "camera.set" => {
                self.op_camera_set(params)?;
                json!({"eye": self.camera.eye.to_array(), "target": self.camera.target.to_array(), "fov_y_deg": self.camera.fov_y_deg})
            }
            "camera.get" => json!({
                "eye": self.camera.eye.to_array(), "target": self.camera.target.to_array(),
                "up": self.camera.up.to_array(), "fov_y_deg": self.camera.fov_y_deg,
                "near": self.camera.near, "far": self.camera.far,
            }),
            "settings.set" => {
                self.require_loaded()?;
                let mut base = self.effective_settings().clone();
                let mut val = serde_json::to_value(&base)?;
                if let (Some(obj), Some(patch)) = (val.as_object_mut(), params.as_object()) {
                    for (k, v) in patch {
                        obj.insert(k.clone(), v.clone());
                    }
                }
                base = serde_json::from_value(val)?;
                self.settings_override = Some(base);
                json!(self.effective_settings())
            }
            "settings.get" => {
                self.require_loaded()?;
                json!(self.effective_settings())
            }
            "render.frame" => self.op_render(params)?,
            "bench" => self.op_bench(params)?,
            "quit" => return Ok((json!({"ok": true}), true)),
            other => return Err(anyhow!("unknown method '{other}'")),
        };
        Ok((result, false))
    }

    fn require_loaded(&self) -> Result<()> {
        if self.loaded {
            Ok(())
        } else {
            Err(anyhow!("no scene loaded; call scene.load first"))
        }
    }

    fn effective_settings(&self) -> &SceneSettings {
        self.settings_override.as_ref().unwrap_or(&self.scene.settings)
    }

    fn op_scene_load(&mut self, params: &Value) -> Result<Value> {
        let (scene, asset_root) = if let Some(scene_val) = params.get("scene") {
            let scene: Scene = serde_json::from_value(scene_val.clone())?;
            let root = params
                .get("asset_root")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            (scene, root)
        } else {
            let path = params
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("scene.load needs 'path' or 'scene'"))?;
            let path = PathBuf::from(path);
            let scene = Scene::load(&path)?;
            let root = params
                .get("asset_root")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .or_else(|| path.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."));
            (scene, root)
        };
        if scene.has_errors() {
            let errs: Vec<String> = scene
                .validate()
                .into_iter()
                .filter(|d| d.severity == crate::scene::Severity::Error)
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect();
            return Err(anyhow!("scene has validation errors: {}", errs.join("; ")));
        }
        self.renderer.load_scene(&scene, &asset_root)?;
        self.asset_root = asset_root;
        let summary = scene.summary();
        let center = (Vec3::from_array(summary.bounds_min) + Vec3::from_array(summary.bounds_max)) * 0.5;
        let diag = (Vec3::from_array(summary.bounds_max) - Vec3::from_array(summary.bounds_min)).length().max(10.0);
        self.camera = Camera {
            eye: center + Vec3::new(0.55, 0.42, 0.78).normalize() * diag * 0.72,
            target: center,
            up: Vec3::Y,
            fov_y_deg: 60.0,
            near: 0.1,
            far: (diag * 4.0).max(2500.0),
        };
        self.shadow_focus = center;
        self.settings_override = None;
        self.time = 0.0;
        self.width = 1280;
        self.height = 720;
        self.dynamic = scene
            .entities
            .iter()
            .filter(|e| !e.is_static && e.visible)
            .map(|e| DynEntity {
                id: e.id.clone(),
                mesh: e.mesh.clone(),
                material: e.material.clone(),
                transform: e.transform,
                tint: e.tint,
                emissive: None,
                visible: true,
                cast_shadow: e.cast_shadow,
            })
            .collect();
        self.scene = scene;
        self.loaded = true;
        Ok(json!({"summary": self.scene.summary(), "dynamic_entities": self.dynamic.len(), "asset_root": self.asset_root}))
    }

    fn op_add_entity(&mut self, params: &Value) -> Result<Value> {
        self.require_loaded()?;
        let id = params
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("scene.add_entity needs 'id'"))?
            .to_string();
        if self.scene.entities.iter().any(|e| e.id == id) {
            return Err(anyhow!("entity '{id}' already exists"));
        }
        let mesh = params
            .get("mesh")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("scene.add_entity needs 'mesh'"))?
            .to_string();
        let material = params
            .get("material")
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string();
        if !self.scene.meshes.contains_key(&mesh) {
            return Err(anyhow!("mesh '{mesh}' is not in the scene library"));
        }
        let mut e = crate::scene::Entity::new(&id, &mesh, &material).dynamic();
        if let Some(pos) = params.get("position").and_then(|v| v.as_array()) {
            e.transform.position = [
                pos.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                pos.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                pos.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ];
        }
        if let Some(rot) = params.get("rotation").and_then(|v| v.as_array()) {
            e.transform.rotation = [
                rot.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                rot.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                rot.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ];
        }
        if let Some(s) = params.get("scale") {
            e.transform.scale = match s {
                Value::Number(n) => [n.as_f64().unwrap_or(1.0) as f32; 3],
                Value::Array(a) => [
                    a.first().and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    a.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    a.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                ],
                _ => [1.0; 3],
            };
        }
        if let Some(t) = params.get("tint").and_then(|v| v.as_array()) {
            e.tint = [
                t.first().and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                t.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                t.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                1.0,
            ];
        }
        if let Some(tag) = params.get("tag").and_then(|v| v.as_str()) {
            e.tag = tag.to_string();
        }
        let emissive = params.get("emissive").and_then(|v| v.as_array()).map(|a| {
            [
                a.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                a.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ]
        });
        if let Some(m) = params.get("material").and_then(|v| v.as_str()) {
            if !self.scene.materials.contains_key(m) {
                return Err(anyhow!("material '{m}' is not in the scene library"));
            }
        }
        self.dynamic.push(DynEntity {
            id: id.clone(),
            mesh,
            material: material.clone(),
            transform: e.transform,
            tint: e.tint,
            emissive,
            visible: true,
            cast_shadow: true,
        });
        self.scene.entities.push(e);
        Ok(json!({"id": id, "material": material}))
    }

    fn find_dynamic(&self, id: &str) -> Option<usize> {
        self.dynamic.iter().position(|d| d.id == id)
    }

    fn op_update_entity(&mut self, params: &Value) -> Result<Value> {
        self.require_loaded()?;
        let id = params
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("scene.update_entity needs 'id'"))?
            .to_string();
        let Some(idx) = self.find_dynamic(&id) else {
            let is_static = self.scene.entities.iter().any(|e| e.id == id && e.is_static);
            if is_static {
                return Err(anyhow!(
                    "entity '{id}' is baked into the static batch; load it with static:false or add a dynamic entity"
                ));
            }
            return Err(anyhow!("no dynamic entity with id '{id}'"));
        };
        let d = &mut self.dynamic[idx];
        if let Some(pos) = params.get("position").and_then(|v| v.as_array()) {
            d.transform.position = [
                pos.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                pos.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                pos.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ];
        }
        if let Some(rot) = params.get("rotation").and_then(|v| v.as_array()) {
            d.transform.rotation = [
                rot.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                rot.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                rot.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ];
        }
        if let Some(s) = params.get("scale") {
            d.transform.scale = match s {
                Value::Number(n) => [n.as_f64().unwrap_or(1.0) as f32; 3],
                Value::Array(a) => [
                    a.first().and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    a.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    a.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                ],
                _ => [1.0; 3],
            };
        }
        if let Some(t) = params.get("tint").and_then(|v| v.as_array()) {
            d.tint = [
                t.first().and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                t.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                t.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                1.0,
            ];
        }
        if let Some(v) = params.get("visible").and_then(|v| v.as_bool()) {
            d.visible = v;
        }
        if let Some(e) = params.get("emissive").and_then(|v| v.as_array()) {
            d.emissive = Some([
                e.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                e.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                e.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            ]);
        }
        // Mirror into scene.entities
        if let Some(se) = self.scene.entities.iter_mut().find(|e| e.id == id) {
            se.transform = d.transform;
            se.tint = d.tint;
            se.visible = d.visible;
        }
        Ok(json!({"id": id, "position": d.transform.position, "rotation": d.transform.rotation, "visible": d.visible}))
    }

    fn op_remove_entity(&mut self, params: &Value) -> Result<Value> {
        self.require_loaded()?;
        let id = params
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("scene.remove_entity needs 'id'"))?;
        if let Some(idx) = self.find_dynamic(id) {
            self.dynamic.remove(idx);
            self.scene.entities.retain(|e| e.id != id);
            return Ok(json!({"removed": id}));
        }
        if self.scene.entities.iter().any(|e| e.id == id) {
            return Err(anyhow!("entity '{id}' is static and cannot be removed at runtime"));
        }
        Err(anyhow!("no entity with id '{id}'"))
    }

    fn op_camera_set(&mut self, params: &Value) -> Result<()> {
        if let Some(eye) = params.get("eye").and_then(|v| v.as_array()) {
            self.camera.eye = vec3_from(eye);
        }
        if let Some(target) = params.get("target").and_then(|v| v.as_array()) {
            self.camera.target = vec3_from(target);
        }
        if let Some(orbit) = params.get("orbit") {
            let target = orbit
                .get("target")
                .map(|t| vec3_from_value(t))
                .unwrap_or(self.camera.target);
            let dist = orbit.get("distance").and_then(|v| v.as_f64()).unwrap_or(40.0) as f32;
            let yaw = orbit.get("yaw_deg").and_then(|v| v.as_f64()).unwrap_or(35.0).to_radians() as f32;
            let pitch = orbit.get("pitch_deg").and_then(|v| v.as_f64()).unwrap_or(25.0).to_radians() as f32;
            let dir = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
            self.camera.eye = target + dir * dist;
            self.camera.target = target;
        }
        if let Some(fov) = params.get("fov").and_then(|v| v.as_f64()) {
            self.camera.fov_y_deg = fov as f32;
        }
        if let Some(near) = params.get("near").and_then(|v| v.as_f64()) {
            self.camera.near = near as f32;
        }
        if let Some(far) = params.get("far").and_then(|v| v.as_f64()) {
            self.camera.far = far as f32;
        }
        if let Some(focus) = params.get("shadow_focus").and_then(|v| v.as_array()) {
            self.shadow_focus = vec3_from(focus);
        } else if params.get("eye").is_some() || params.get("target").is_some() {
            // Keep shadow focus near the camera target unless explicitly set.
            self.shadow_focus = self.camera.target;
        }
        Ok(())
    }

    fn build_request(&self) -> RenderRequest {
        let draws: Vec<DrawCall> = self
            .dynamic
            .iter()
            .filter(|d| d.visible)
            .map(|d| DrawCall {
                mesh: d.mesh.clone(),
                material: d.material.clone(),
                transform: d.transform.matrix(),
                tint: d.tint,
                emissive: d.emissive,
                cast_shadow: d.cast_shadow,
                alpha: 1.0,
            })
            .collect();
        RenderRequest {
            camera: self.camera,
            viewport: (self.width, self.height),
            draws,
            hud: crate::hud::HudBatch::new(self.width as f32, self.height as f32),
            shadow_focus: self.shadow_focus,
            settings: self.settings_override.clone(),
            time: self.time,
            no_dynamic_shadows: false,
            lights: Vec::new(),
        }
    }

    fn op_render(&mut self, params: &Value) -> Result<Value> {
        self.require_loaded()?;
        if let Some(w) = params.get("width").and_then(|v| v.as_u64()) {
            self.width = (w as u32).clamp(16, 4096);
        }
        if let Some(h) = params.get("height").and_then(|v| v.as_u64()) {
            self.height = (h as u32).clamp(16, 4096);
        }
        if let Some(t) = params.get("time").and_then(|v| v.as_f64()) {
            self.time = t as f32;
        }
        let path = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("render.frame needs 'path' for the PNG output"))?;
        let req = self.build_request();
        let started = std::time::Instant::now();
        self.renderer.render_to_png(&req, Path::new(path))?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(json!({
            "path": path, "width": self.width, "height": self.height, "time": self.time,
            "ms": ms, "stats": self.renderer.stats,
        }))
    }

    fn op_bench(&mut self, params: &Value) -> Result<Value> {
        self.require_loaded()?;
        let frames = params.get("frames").and_then(|v| v.as_u64()).unwrap_or(30).clamp(1, 600);
        if let Some(w) = params.get("width").and_then(|v| v.as_u64()) {
            self.width = (w as u32).clamp(16, 4096);
        }
        if let Some(h) = params.get("height").and_then(|v| v.as_u64()) {
            self.height = (h as u32).clamp(16, 4096);
        }
        let path = params.get("path").and_then(|v| v.as_str()).map(PathBuf::from);
        let mut req = self.build_request();
        let started = std::time::Instant::now();
        let mut last_ms = 0.0;
        for i in 0..frames {
            self.time += 1.0 / 60.0;
            req.time = self.time;
            let t0 = std::time::Instant::now();
            let capture = if i + 1 == frames { path.as_deref() } else { None };
            self.renderer.render_frame(&req, capture)?;
            last_ms = t0.elapsed().as_secs_f64() * 1000.0;
        }
        let total = started.elapsed().as_secs_f64() * 1000.0;
        Ok(json!({
            "frames": frames, "total_ms": total, "avg_ms": total / frames as f64, "last_ms": last_ms,
            "fps_estimate": 1000.0 / (total / frames as f64), "stats": self.renderer.stats,
        }))
    }
}

fn vec3_from(a: &[Value]) -> Vec3 {
    Vec3::new(
        a.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
        a.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
        a.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
    )
}

fn vec3_from_value(v: &Value) -> Vec3 {
    match v.as_array() {
        Some(a) => vec3_from(a),
        None => Vec3::ZERO,
    }
}

/// Entry point for `yantra rpc`.
pub fn run_rpc() -> Result<()> {
    let mut server = RpcServer::new()?;
    server.serve_stdio()
}
