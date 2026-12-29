//! Scene description format shared by the engine, the Shilpi creation suite and
//! games. Everything is plain serde data so an AI agent can generate, mutate,
//! diff and validate it as JSON.

use crate::mesh::MeshData;
use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

fn default_true() -> bool {
    true
}
fn default_one() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
fn default_uv_scale() -> [f32; 2] {
    [0.5, 0.5]
}
fn default_roughness() -> f32 {
    0.85
}

/// Position / rotation / scale. Rotation is `[yaw, pitch, roll]` in **degrees**,
/// applied in Y-X-Z order around the local axes.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Transform {
    #[serde(default)]
    pub position: [f32; 3],
    #[serde(default)]
    pub rotation: [f32; 3],
    #[serde(default = "default_one3")]
    pub scale: [f32; 3],
}

fn default_one3() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

impl Transform {
    pub fn at(x: f32, y: f32, z: f32) -> Self {
        Self {
            position: [x, y, z],
            ..Default::default()
        }
    }

    pub fn from_pos(pos: Vec3) -> Self {
        Self::at(pos.x, pos.y, pos.z)
    }

    pub fn with_yaw(mut self, yaw_deg: f32) -> Self {
        self.rotation[0] = yaw_deg;
        self
    }

    pub fn with_rot(mut self, yaw_deg: f32, pitch_deg: f32, roll_deg: f32) -> Self {
        self.rotation = [yaw_deg, pitch_deg, roll_deg];
        self
    }

    pub fn with_scale(mut self, x: f32, y: f32, z: f32) -> Self {
        self.scale = [x, y, z];
        self
    }

    pub fn quat(&self) -> Quat {
        Quat::from_euler(
            glam::EulerRot::YXZ,
            self.rotation[0].to_radians(),
            self.rotation[1].to_radians(),
            self.rotation[2].to_radians(),
        )
    }

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            self.quat(),
            Vec3::from_array(self.position),
        )
    }

    pub fn translation(&self) -> Vec3 {
        Vec3::from_array(self.position)
    }
}

/// Decorative / rigid collider box attached to an entity (local space).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Collider {
    #[serde(default)]
    pub center: [f32; 3],
    pub half: [f32; 3],
}

impl Collider {
    pub fn new(center: [f32; 3], half: [f32; 3]) -> Self {
        Self { center, half }
    }

    /// Collider covering an entity footprint in local space, from `y0` to `y1`.
    pub fn footprint(half_x: f32, half_z: f32, y0: f32, y1: f32) -> Self {
        Self {
            center: [0.0, (y0 + y1) * 0.5, 0.0],
            half: [half_x, (y1 - y0) * 0.5, half_z],
        }
    }

    pub fn world_aabb(&self, t: &Transform) -> (Vec3, Vec3) {
        let m = t.matrix();
        let c = Vec3::from_array(self.center);
        let h = Vec3::from_array(self.half);
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let p = m.transform_point3(c + Vec3::new(h.x * sx, h.y * sy, h.z * sz));
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        (min, max)
    }
}

/// Surface description consumed by the Yantra renderer.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Material {
    #[serde(default = "default_one")]
    pub base_color: [f32; 4],
    /// Albedo texture path, relative to the asset root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo: Option<String>,
    /// Texture tiling factor (UVs are in metres for procedural meshes, so this
    /// is `1 / tile_size_in_metres`).
    #[serde(default = "default_uv_scale")]
    pub uv_scale: [f32; 2],
    #[serde(default = "default_roughness")]
    pub roughness: f32,
    #[serde(default)]
    pub metallic: f32,
    /// Emissive RGB (glows at night via `SceneSettings::night`).
    #[serde(default)]
    pub emissive: [f32; 3],
    /// Ignore lighting entirely (HUD-ish props, lampshades).
    #[serde(default)]
    pub unlit: bool,
    /// Animated water shading.
    #[serde(default)]
    pub water: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0, 1.0],
            albedo: None,
            uv_scale: [0.5, 0.5],
            roughness: 0.85,
            metallic: 0.0,
            emissive: [0.0; 3],
            unlit: false,
            water: false,
        }
    }
}

impl Material {
    pub fn textured(albedo: &str, tile_m: f32) -> Self {
        let s = if tile_m > 0.0 { 1.0 / tile_m } else { 1.0 };
        Self {
            albedo: Some(albedo.to_string()),
            uv_scale: [s, s],
            ..Default::default()
        }
    }

    pub fn color(rgb: [f32; 3]) -> Self {
        Self {
            base_color: [rgb[0], rgb[1], rgb[2], 1.0],
            ..Default::default()
        }
    }

    pub fn emissive(mut self, rgb: [f32; 3]) -> Self {
        self.emissive = rgb;
        self
    }

    pub fn unlit(mut self) -> Self {
        self.unlit = true;
        self
    }

    pub fn water() -> Self {
        Self {
            water: true,
            roughness: 0.15,
            metallic: 0.0,
            base_color: [1.0, 1.0, 1.0, 1.0],
            ..Default::default()
        }
    }

    pub fn with_tiling(mut self, tile_m: f32) -> Self {
        let s = if tile_m > 0.0 { 1.0 / tile_m } else { 1.0 };
        self.uv_scale = [s, s];
        self
    }
}

/// A drawable instance inside a [`Scene`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    /// Key into [`Scene::meshes`].
    pub mesh: String,
    /// Key into [`Scene::materials`].
    pub material: String,
    #[serde(default)]
    pub transform: Transform,
    /// Multiplied with the material base colour (through the vertex tint mask).
    #[serde(default = "default_one")]
    pub tint: [f32; 4],
    /// Static entities are merged into GPU batches at scene load. Set to
    /// `false` for objects that move every frame.
    #[serde(rename = "static", default = "default_true")]
    pub is_static: bool,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_true")]
    pub cast_shadow: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collider: Option<Collider>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
}

impl Entity {
    pub fn new(id: impl Into<String>, mesh: impl Into<String>, material: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            mesh: mesh.into(),
            material: material.into(),
            transform: Transform::default(),
            tint: [1.0; 4],
            is_static: true,
            visible: true,
            cast_shadow: true,
            collider: None,
            tag: String::new(),
        }
    }

    pub fn at(mut self, x: f32, y: f32, z: f32) -> Self {
        self.transform.position = [x, y, z];
        self
    }

    pub fn yaw(mut self, deg: f32) -> Self {
        self.transform.rotation[0] = deg;
        self
    }

    pub fn tint(mut self, rgb: [f32; 3]) -> Self {
        self.tint = [rgb[0], rgb[1], rgb[2], self.tint[3]];
        self
    }

    pub fn tag(mut self, tag: &str) -> Self {
        self.tag = tag.to_string();
        self
    }

    pub fn dynamic(mut self) -> Self {
        self.is_static = false;
        self
    }

    pub fn collider(mut self, c: Collider) -> Self {
        self.collider = Some(c);
        self
    }
}

/// Atmosphere, lighting and post settings.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SceneSettings {
    /// Direction **towards** the sun (normalised on load).
    #[serde(default = "default_sun_dir")]
    pub sun_dir: [f32; 3],
    #[serde(default = "default_sun_color")]
    pub sun_color: [f32; 3],
    #[serde(default = "default_sun_intensity")]
    pub sun_intensity: f32,
    #[serde(default = "default_ambient_sky")]
    pub ambient_sky: [f32; 3],
    #[serde(default = "default_ambient_ground")]
    pub ambient_ground: [f32; 3],
    #[serde(default = "default_sky_top")]
    pub sky_top: [f32; 3],
    #[serde(default = "default_sky_horizon")]
    pub sky_horizon: [f32; 3],
    #[serde(default = "default_sky_ground")]
    pub sky_ground: [f32; 3],
    #[serde(default = "default_fog_color")]
    pub fog_color: [f32; 3],
    #[serde(default = "default_fog_density")]
    pub fog_density: f32,
    #[serde(default = "default_one_f32")]
    pub exposure: f32,
    #[serde(default = "default_clouds")]
    pub clouds: f32,
    /// 0 = full daylight, 1 = night (boosts emissive materials).
    #[serde(default)]
    pub night: f32,
    #[serde(default = "default_water_color")]
    pub water_color: [f32; 3],
    #[serde(default = "default_shadow_strength")]
    pub shadow_strength: f32,
    /// Half-extent (metres) of the shadow map frustum around the focus point.
    #[serde(default = "default_shadow_distance")]
    pub shadow_distance: f32,
    /// Global ambient multiplier.
    #[serde(default = "default_ambient_intensity")]
    pub ambient_intensity: f32,
}

fn default_sun_dir() -> [f32; 3] {
    [-0.52, 0.58, 0.42]
}
fn default_sun_color() -> [f32; 3] {
    [1.0, 0.80, 0.58]
}
fn default_sun_intensity() -> f32 {
    2.85
}
fn default_ambient_sky() -> [f32; 3] {
    [0.42, 0.52, 0.72]
}
fn default_ambient_ground() -> [f32; 3] {
    [0.34, 0.28, 0.22]
}
fn default_sky_top() -> [f32; 3] {
    [0.09, 0.27, 0.70]
}
fn default_sky_horizon() -> [f32; 3] {
    [0.98, 0.66, 0.40]
}
fn default_sky_ground() -> [f32; 3] {
    [0.46, 0.38, 0.30]
}
fn default_fog_color() -> [f32; 3] {
    [0.84, 0.66, 0.50]
}
fn default_fog_density() -> f32 {
    0.00070
}
fn default_one_f32() -> f32 {
    1.0
}
fn default_clouds() -> f32 {
    0.40
}
fn default_water_color() -> [f32; 3] {
    [0.16, 0.30, 0.33]
}
fn default_shadow_strength() -> f32 {
    0.72
}
fn default_shadow_distance() -> f32 {
    85.0
}
fn default_ambient_intensity() -> f32 {
    0.62
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            sun_dir: default_sun_dir(),
            sun_color: default_sun_color(),
            sun_intensity: default_sun_intensity(),
            ambient_sky: default_ambient_sky(),
            ambient_ground: default_ambient_ground(),
            sky_top: default_sky_top(),
            sky_horizon: default_sky_horizon(),
            sky_ground: default_sky_ground(),
            fog_color: default_fog_color(),
            fog_density: default_fog_density(),
            exposure: 1.0,
            clouds: default_clouds(),
            night: 0.0,
            water_color: default_water_color(),
            shadow_strength: default_shadow_strength(),
            shadow_distance: default_shadow_distance(),
            ambient_intensity: default_ambient_intensity(),
        }
    }
}

impl SceneSettings {
    /// Golden hour over the Kathmandu valley.
    pub fn golden_hour() -> Self {
        Self::default()
    }

    pub fn noon() -> Self {
        Self {
            sun_dir: [0.25, 0.92, 0.30],
            sun_color: [1.0, 0.96, 0.88],
            sun_intensity: 3.2,
            ambient_sky: [0.50, 0.62, 0.85],
            ambient_ground: [0.36, 0.33, 0.28],
            sky_top: [0.12, 0.38, 0.82],
            sky_horizon: [0.72, 0.82, 0.92],
            sky_ground: [0.42, 0.42, 0.40],
            fog_color: [0.76, 0.83, 0.90],
            fog_density: 0.00055,
            clouds: 0.35,
            night: 0.0,
            water_color: [0.14, 0.34, 0.38],
            ambient_intensity: 0.72,
            exposure: 1.0,
            ..Default::default()
        }
    }

    /// Monsoon dusk with warm haze.
    pub fn dusk() -> Self {
        Self {
            sun_dir: [0.62, 0.22, -0.55],
            sun_color: [1.0, 0.55, 0.34],
            sun_intensity: 2.4,
            ambient_sky: [0.36, 0.36, 0.62],
            ambient_ground: [0.26, 0.20, 0.20],
            sky_top: [0.10, 0.16, 0.42],
            sky_horizon: [0.96, 0.52, 0.36],
            sky_ground: [0.30, 0.22, 0.24],
            fog_color: [0.72, 0.48, 0.42],
            fog_density: 0.00085,
            clouds: 0.6,
            night: 0.35,
            water_color: [0.14, 0.22, 0.28],
            ambient_intensity: 0.55,
            exposure: 1.05,
            ..Default::default()
        }
    }

    /// Clear Himalayan night with glowing windows.
    pub fn night() -> Self {
        Self {
            sun_dir: [0.35, 0.62, -0.45],
            sun_color: [0.55, 0.65, 0.95],
            sun_intensity: 0.55,
            ambient_sky: [0.08, 0.11, 0.25],
            ambient_ground: [0.055, 0.05, 0.07],
            sky_top: [0.015, 0.025, 0.085],
            sky_horizon: [0.10, 0.12, 0.24],
            sky_ground: [0.05, 0.05, 0.08],
            fog_color: [0.07, 0.09, 0.16],
            fog_density: 0.00080,
            clouds: 0.3,
            night: 1.0,
            water_color: [0.04, 0.07, 0.12],
            ambient_intensity: 0.78,
            exposure: 1.15,
            ..Default::default()
        }
    }

    /// Blend between two settings (used for the day/night cycle).
    pub fn lerp(a: &SceneSettings, b: &SceneSettings, t: f32) -> SceneSettings {
        let t = t.clamp(0.0, 1.0);
        let l = |x: f32, y: f32| x + (y - x) * t;
        let l3 = |x: [f32; 3], y: [f32; 3]| [l(x[0], y[0]), l(x[1], y[1]), l(x[2], y[2])];
        SceneSettings {
            sun_dir: l3(a.sun_dir, b.sun_dir),
            sun_color: l3(a.sun_color, b.sun_color),
            sun_intensity: l(a.sun_intensity, b.sun_intensity),
            ambient_sky: l3(a.ambient_sky, b.ambient_sky),
            ambient_ground: l3(a.ambient_ground, b.ambient_ground),
            sky_top: l3(a.sky_top, b.sky_top),
            sky_horizon: l3(a.sky_horizon, b.sky_horizon),
            sky_ground: l3(a.sky_ground, b.sky_ground),
            fog_color: l3(a.fog_color, b.fog_color),
            fog_density: l(a.fog_density, b.fog_density),
            exposure: l(a.exposure, b.exposure),
            clouds: l(a.clouds, b.clouds),
            night: l(a.night, b.night),
            water_color: l3(a.water_color, b.water_color),
            shadow_strength: l(a.shadow_strength, b.shadow_strength),
            shadow_distance: l(a.shadow_distance, b.shadow_distance),
            ambient_intensity: l(a.ambient_intensity, b.ambient_intensity),
        }
    }
}

/// A complete, self-contained scene: mesh + material libraries, entity list and
/// free-form `extras` for gameplay / pipeline metadata.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub settings: SceneSettings,
    #[serde(default)]
    pub meshes: BTreeMap<String, MeshData>,
    #[serde(default)]
    pub materials: BTreeMap<String, Material>,
    #[serde(default)]
    pub entities: Vec<Entity>,
    /// Gameplay / tooling metadata preserved untouched by the engine.
    #[serde(default)]
    pub extras: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneSummary {
    pub name: String,
    pub entities: usize,
    pub static_entities: usize,
    pub dynamic_entities: usize,
    pub meshes: usize,
    pub materials: usize,
    pub unique_mesh_instances: usize,
    pub triangles_in_library: usize,
    pub triangles_rendered: usize,
    pub colliders: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl Scene {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            settings: SceneSettings::default(),
            ..Default::default()
        }
    }

    pub fn add_material(&mut self, name: &str, material: Material) -> &mut Self {
        self.materials.insert(name.to_string(), material);
        self
    }

    pub fn add_mesh(&mut self, name: &str, mesh: MeshData) -> &mut Self {
        self.meshes.insert(name.to_string(), mesh);
        self
    }

    pub fn add_entity(&mut self, entity: Entity) -> &mut Self {
        self.entities.push(entity);
        self
    }

    /// Get a mesh from the library, inserting a clone if absent. Returns the
    /// canonical key that was actually used.
    pub fn intern_mesh(&mut self, key: &str, mesh: &MeshData) -> String {
        if let Some(existing) = self.meshes.get(key) {
            if existing.vertices.len() == mesh.vertices.len() && existing.indices.len() == mesh.indices.len() {
                return key.to_string();
            }
        }
        let mut name = key.to_string();
        let mut n = 1;
        while self.meshes.contains_key(&name) {
            n += 1;
            name = format!("{key}_{n}");
        }
        self.meshes.insert(name.clone(), mesh.clone());
        name
    }

    pub fn intern_material(&mut self, key: &str, material: &Material) -> String {
        if let Some(existing) = self.materials.get(key) {
            if existing == material {
                return key.to_string();
            }
        }
        let mut name = key.to_string();
        let mut n = 1;
        while self.materials.contains_key(&name) {
            if self.materials.get(&name) == Some(material) {
                return name;
            }
            n += 1;
            name = format!("{key}_{n}");
        }
        self.materials.insert(name.clone(), material.clone());
        name
    }

    pub fn summary(&self) -> SceneSummary {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let mut tris = 0usize;
        let mut colliders = 0usize;
        for e in &self.entities {
            if let Some(mesh) = self.meshes.get(&e.mesh) {
                let (mn, mx) = mesh.bounds();
                let m = e.transform.matrix();
                for x in [mn.x, mx.x] {
                    for y in [mn.y, mx.y] {
                        for z in [mn.z, mx.z] {
                            let p = m.transform_point3(Vec3::new(x, y, z));
                            min = min.min(p);
                            max = max.max(p);
                        }
                    }
                }
                tris += mesh.triangle_count();
            }
            if e.collider.is_some() {
                colliders += 1;
            }
        }
        if self.entities.is_empty() {
            min = Vec3::ZERO;
            max = Vec3::ZERO;
        }
        let dynamic = self.entities.iter().filter(|e| !e.is_static).count();
        let triangles_in_library = self.meshes.values().map(|m| m.triangle_count()).sum();
        SceneSummary {
            name: self.name.clone(),
            entities: self.entities.len(),
            static_entities: self.entities.len() - dynamic,
            dynamic_entities: dynamic,
            meshes: self.meshes.len(),
            materials: self.materials.len(),
            unique_mesh_instances: 0,
            triangles_in_library,
            triangles_rendered: tris,
            colliders,
            bounds_min: min.to_array(),
            bounds_max: max.to_array(),
        }
    }

    /// Structural validation with machine-readable diagnostics.
    pub fn validate(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for e in &self.entities {
            if !seen.insert(e.id.as_str()) {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "duplicate_entity_id".into(),
                    message: format!("entity id '{}' is used more than once", e.id),
                    entity: Some(e.id.clone()),
                });
            }
            if !self.meshes.contains_key(&e.mesh) {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "missing_mesh".into(),
                    message: format!("mesh '{}' is not in the mesh library", e.mesh),
                    entity: Some(e.id.clone()),
                });
            }
            if !self.materials.contains_key(&e.material) {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "missing_material".into(),
                    message: format!("material '{}' is not in the material library", e.material),
                    entity: Some(e.id.clone()),
                });
            }
            let bad_t = e
                .transform
                .position
                .iter()
                .chain(e.transform.rotation.iter())
                .chain(e.transform.scale.iter())
                .any(|v| !v.is_finite());
            if bad_t {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "non_finite_transform".into(),
                    message: "transform contains NaN or infinity".into(),
                    entity: Some(e.id.clone()),
                });
            }
            if e.transform.scale.iter().any(|s| s.abs() < 1e-6) {
                out.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "zero_scale".into(),
                    message: "entity has a zero scale axis and will not be visible".into(),
                    entity: Some(e.id.clone()),
                });
            }
            if let Some(c) = &e.collider {
                if c.half.iter().any(|h| *h <= 0.0) {
                    out.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "degenerate_collider".into(),
                        message: "collider has non-positive half extents".into(),
                        entity: Some(e.id.clone()),
                    });
                }
            }
        }
        for (name, mesh) in &self.meshes {
            if mesh.is_empty() {
                out.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "empty_mesh".into(),
                    message: format!("mesh '{name}' has no triangles"),
                    entity: None,
                });
            }
            if mesh.indices.len() % 3 != 0 {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "bad_index_count".into(),
                    message: format!("mesh '{name}' index count is not divisible by 3"),
                    entity: None,
                });
            }
            let vcount = mesh.vertices.len() as u32;
            if mesh.indices.iter().any(|&i| i >= vcount) {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    code: "index_out_of_range".into(),
                    message: format!("mesh '{name}' has indices outside its vertex buffer"),
                    entity: None,
                });
            }
        }
        let mut used_meshes = std::collections::HashSet::new();
        let mut used_materials = std::collections::HashSet::new();
        for e in &self.entities {
            used_meshes.insert(e.mesh.as_str());
            used_materials.insert(e.material.as_str());
        }
        for name in self.meshes.keys() {
            if !used_meshes.contains(name.as_str()) {
                out.push(Diagnostic {
                    severity: Severity::Info,
                    code: "unused_mesh".into(),
                    message: format!("mesh '{name}' is never referenced by an entity"),
                    entity: None,
                });
            }
        }
        for name in self.materials.keys() {
            if !used_materials.contains(name.as_str()) {
                out.push(Diagnostic {
                    severity: Severity::Info,
                    code: "unused_material".into(),
                    message: format!("material '{name}' is never referenced by an entity"),
                    entity: None,
                });
            }
        }
        out
    }

    pub fn has_errors(&self) -> bool {
        self.validate().iter().any(|d| d.severity == Severity::Error)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> anyhow::Result<Self> {
        Ok(serde_json::from_str(s)?)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, self.to_json())?;
        Ok(())
    }

    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path.as_ref())?;
        Self::from_json(&text)
    }
}

/// First-person / orbit camera.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            eye: Vec3::new(0.0, 30.0, -50.0),
            target: Vec3::ZERO,
            up: Vec3::Y,
            fov_y_deg: 60.0,
            near: 0.1,
            far: 2500.0,
        }
    }
}

impl Camera {
    pub fn new(eye: Vec3, target: Vec3) -> Self {
        Self {
            eye,
            target,
            ..Default::default()
        }
    }

    pub fn with_fov(mut self, fov_y_deg: f32) -> Self {
        self.fov_y_deg = fov_y_deg;
        self
    }

    pub fn with_range(mut self, near: f32, far: f32) -> Self {
        self.near = near;
        self.far = far;
        self
    }

    pub fn forward(&self) -> Vec3 {
        (self.target - self.eye).normalize_or_zero()
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye, self.target, self.up)
    }

    pub fn projection(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov_y_deg.to_radians(), aspect.max(0.01), self.near, self.far)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    pub fn normal_matrix(m: Mat4) -> Mat3 {
        Mat3::from_mat4(m).inverse().transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::MeshBuilder;

    fn tiny_scene() -> Scene {
        let mut s = Scene::new("test");
        s.add_material("m", Material::default());
        let mut mb = MeshBuilder::new();
        mb.add_box(Vec3::new(0.0, 0.5, 0.0), Vec3::ONE);
        s.add_mesh("box", mb.build());
        s.add_entity(
            Entity::new("e1", "box", "m")
                .at(1.0, 0.0, 2.0)
                .collider(Collider::footprint(0.5, 0.5, 0.0, 1.0)),
        );
        s
    }

    #[test]
    fn scene_roundtrip_and_validation() {
        let s = tiny_scene();
        assert!(s.validate().iter().all(|d| d.severity != Severity::Error));
        let json = s.to_json();
        let s2 = Scene::from_json(&json).unwrap();
        assert_eq!(s2.entities.len(), 1);
        assert_eq!(s2.name, "test");
    }

    #[test]
    fn validation_catches_missing_refs_and_duplicates() {
        let mut s = tiny_scene();
        s.add_entity(Entity::new("e1", "nope", "missing"));
        let diags = s.validate();
        let codes: Vec<_> = diags.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"duplicate_entity_id"));
        assert!(codes.contains(&"missing_mesh"));
        assert!(codes.contains(&"missing_material"));
    }

    #[test]
    fn transform_matrix_matches_expectations() {
        let t = Transform::at(1.0, 2.0, 3.0).with_yaw(90.0);
        let m = t.matrix();
        let p = m.transform_point3(Vec3::new(0.0, 0.0, 1.0));
        assert!((p - Vec3::new(2.0, 2.0, 3.0)).length() < 1e-4);
    }

    #[test]
    fn settings_blend() {
        let a = SceneSettings::noon();
        let b = SceneSettings::night();
        let m = SceneSettings::lerp(&a, &b, 0.5);
        assert!((m.night - 0.5).abs() < 1e-6);
    }
}
