//! Yantra's wgpu renderer.
//!
//! Design goals:
//! * **Headless first** â€” rendering goes to an offscreen sRGB target which can
//!   be read back to PNG without any window, so AI agents can see their work.
//! * **Few draw calls** â€” static scene geometry is merged per material at load
//!   time; dynamic objects (vehicles, characters, markers) use per-draw dynamic
//!   uniform offsets into one shared buffer.
//! * **Good-looking defaults** â€” procedural sky with clouds, sun + PCF shadow
//!   map, hemisphere ambient, exponential fog, ACES tonemapping, lit windows at
//!   night and animated river water.

use crate::hud::{HudBatch, HudVertex, FONT_ATLAS_H, FONT_ATLAS_W, HUD_TEX_FONT, HUD_TEX_WHITE};
use crate::mesh::{MeshData, Vertex};
use crate::scene::{Camera, Material, Scene, SceneSettings};
use anyhow::{anyhow, Context, Result};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wgpu::util::DeviceExt;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Multisample anti-aliasing sample count for the 3D scene and HUD targets.
pub const MSAA_SAMPLES: u32 = 4;
pub const SHADOW_SIZE: u32 = 2048;
pub const MAX_SLOTS: usize = 4096;
/// Maximum number of dynamic point lights honoured per frame.
pub const MAX_POINT_LIGHTS: usize = 16;
const SLOT_SIZE: usize = 256;
const DRAW_UNIFORM_SIZE: usize = 128;
const SCENE_UNIFORM_SIZE: usize = 368 + MAX_POINT_LIGHTS * 16 * 2 + 16;

/// One dynamic draw call for a frame. `mesh` and `material` refer to meshes and
/// materials registered on the renderer (from the scene libraries or via
/// [`Renderer::register_mesh`] / [`Renderer::define_material`]).
#[derive(Clone, Debug)]
pub struct DrawCall {
    pub mesh: String,
    pub material: String,
    pub transform: Mat4,
    pub tint: [f32; 4],
    pub emissive: Option<[f32; 3]>,
    pub cast_shadow: bool,
    /// Opacity in `0..=1`. Values below 1 use the alpha-blended pipeline
    /// (drawn after all opaque geometry, in `req.draws` order, no depth write,
    /// no shadow casting).
    pub alpha: f32,
}

impl DrawCall {
    pub fn new(mesh: &str, material: &str, transform: Mat4) -> Self {
        Self {
            mesh: mesh.to_string(),
            material: material.to_string(),
            transform,
            tint: [1.0, 1.0, 1.0, 1.0],
            emissive: None,
            cast_shadow: true,
            alpha: 1.0,
        }
    }

    /// Convenience constructor: translation + yaw (radians) around +Y, unit scale.
    pub fn placed(mesh: &str, material: &str, pos: Vec3, yaw: f32) -> Self {
        let transform = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(yaw), pos);
        Self::new(mesh, material, transform)
    }

    pub fn tint(mut self, rgb: [f32; 3]) -> Self {
        self.tint = [rgb[0], rgb[1], rgb[2], self.tint[3]];
        self
    }

    pub fn tint_rgba(mut self, rgba: [f32; 4]) -> Self {
        self.tint = rgba;
        self
    }

    pub fn emissive(mut self, rgb: [f32; 3]) -> Self {
        self.emissive = Some(rgb);
        self
    }

    pub fn no_shadow(mut self) -> Self {
        self.cast_shadow = false;
        self
    }

    /// Set opacity (`0..=1`). Anything below 1.0 renders in the alpha-blended
    /// pass (no shadow, no depth write, drawn after opaque geometry in request order).
    pub fn alpha(mut self, a: f32) -> Self {
        self.alpha = a.clamp(0.0, 1.0);
        if self.alpha < 0.999 {
            self.cast_shadow = false;
        }
        self
    }
}

/// A dynamic point light without shadows (torches, neon, explosions, headlights,
/// muzzle flashes...). Up to [`MAX_POINT_LIGHTS`] are shaded per frame; the
/// engine fades each light smoothly to zero at `radius`.
#[derive(Clone, Debug)]
pub struct PointLight {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub radius: f32,
    pub intensity: f32,
}

impl PointLight {
    pub fn new(pos: [f32; 3], color: [f32; 3], radius: f32, intensity: f32) -> Self {
        Self { pos, color, radius: radius.max(0.05), intensity: intensity.max(0.0) }
    }
}

/// Everything needed to render one frame.
#[derive(Clone, Debug)]
pub struct RenderRequest {
    pub camera: Camera,
    pub viewport: (u32, u32),
    pub draws: Vec<DrawCall>,
    pub hud: HudBatch,
    /// Centre of the shadow-map frustum (usually the player or camera focus).
    pub shadow_focus: Vec3,
    /// Optional full override of the scene's atmosphere settings.
    pub settings: Option<SceneSettings>,
    pub time: f32,
    /// When true, dynamic draws are skipped in the shadow pass (cheap frames).
    pub no_dynamic_shadows: bool,
    /// Dynamic point lights (first [`MAX_POINT_LIGHTS`] are shaded).
    pub lights: Vec<PointLight>,
}

impl Default for RenderRequest {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            viewport: (1280, 720),
            draws: Vec::new(),
            hud: HudBatch::default(),
            shadow_focus: Vec3::ZERO,
            settings: None,
            time: 0.0,
            no_dynamic_shadows: false,
            lights: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub yantra_version: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStats {
    pub draw_calls: usize,
    pub dynamic_draws: usize,
    pub static_batches: usize,
    pub triangles: u64,
    pub shadow_draws: usize,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct SceneUniform {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    light_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    ambient_sky: [f32; 4],
    ambient_ground: [f32; 4],
    sky_top: [f32; 4],
    sky_horizon: [f32; 4],
    sky_ground: [f32; 4],
    fog_color: [f32; 4],
    water_color: [f32; 4],
    misc: [f32; 4],
    /// xyz = world position, w = radius.
    light_pos: [[f32; 4]; MAX_POINT_LIGHTS],
    /// rgb = colour * intensity.
    light_col: [[f32; 4]; MAX_POINT_LIGHTS],
    /// x = active light count.
    light_meta: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct DrawUniform {
    model: [[f32; 4]; 4],
    tint: [f32; 4],
    emissive: [f32; 4],
    params: [f32; 4],
    flags: [f32; 4],
}

impl DrawUniform {
    fn to_slot_bytes(&self) -> [u8; DRAW_UNIFORM_SIZE] {
        let mut out = [0u8; DRAW_UNIFORM_SIZE];
        out.copy_from_slice(bytemuck::bytes_of(self));
        out
    }
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct ShadowUniform {
    light_view_proj: [[f32; 4]; 4],
}

struct GpuMesh {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
}

struct GpuMaterial {
    material: Material,
    bind_group: wgpu::BindGroup,
    _texture: Option<wgpu::Texture>,
}

struct StaticBatch {
    material: String,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    slot: usize,
}

struct RenderTargets {
    width: u32,
    height: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa_color_view: wgpu::TextureView,
    msaa_depth_view: wgpu::TextureView,
    blit_bind_group: wgpu::BindGroup,
}

pub struct Renderer {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    pub info: GpuInfo,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    surface_format: wgpu::TextureFormat,

    // Layouts
    scene_layout: wgpu::BindGroupLayout,
    draw_layout: wgpu::BindGroupLayout,
    tex_layout: wgpu::BindGroupLayout,
    shadow_layout: wgpu::BindGroupLayout,

    // Pipelines
    main_pipeline: wgpu::RenderPipeline,
    /// Same as `main_pipeline` but alpha-blended with depth writes disabled.
    main_pipeline_blend: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    hud_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,
    blit_gamma_pipeline: wgpu::RenderPipeline,
    /// Post-processing pipeline used to resolve the offscreen frame (with FXAA,
    /// vignette and grade) into the texture that is read back for screenshots.
    post_pipeline: wgpu::RenderPipeline,

    // Samplers
    repeat_sampler: wgpu::Sampler,
    clamp_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,

    // Uniform buffers and bind groups
    scene_uniform_buf: wgpu::Buffer,
    scene_bind_group: wgpu::BindGroup,
    shadow_uniform_buf: wgpu::Buffer,
    shadow_bind_group: wgpu::BindGroup,
    draw_uniform_buf: wgpu::Buffer,
    draw_bind_group: wgpu::BindGroup,
    cpu_slots: Vec<u8>,

    // Shadow map
    _shadow_texture: wgpu::Texture,
    shadow_view: wgpu::TextureView,

    // Built-in HUD textures
    white_tex: wgpu::Texture,
    white_hud_bg: wgpu::BindGroup,
    font_tex: wgpu::Texture,
    font_hud_bg: wgpu::BindGroup,
    hud_user_textures: HashMap<u32, (wgpu::Texture, wgpu::BindGroup)>,

    // Scene resources
    pub settings: SceneSettings,
    pub asset_root: PathBuf,
    gpu_meshes: HashMap<String, GpuMesh>,
    materials: HashMap<String, GpuMaterial>,
    static_batches: Vec<StaticBatch>,
    static_slot_count: usize,

    targets: Option<RenderTargets>,
    pub stats: FrameStats,
    default_material: Material,
}

impl Renderer {
    /// Create a headless renderer (no window, no surface). Frames render into
    /// an offscreen target and can be saved with [`Renderer::render_to_png`].
    pub fn new_headless() -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))
        .ok_or_else(|| anyhow!("no compatible wgpu adapter found"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("yantra-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))?;
        Ok(Self::from_device(
            Arc::new(device),
            Arc::new(queue),
            adapter.get_info(),
            None,
            COLOR_FORMAT,
        ))
    }

    /// Create a windowed renderer presenting to `window`.
    pub fn new_windowed(window: Arc<winit::window::Window>) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let surface = instance
            .create_surface(window.clone())
            .context("failed to create wgpu surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))
        .ok_or_else(|| anyhow!("no compatible wgpu adapter found for the window surface"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("yantra-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))?;
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == wgpu::TextureFormat::Bgra8UnormSrgb || *f == wgpu::TextureFormat::Rgba8UnormSrgb)
            .or_else(|| caps.formats.iter().copied().find(|f| f.is_srgb()))
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Opaque),
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let mut r = Self::from_device(Arc::new(device), Arc::new(queue), adapter.get_info(), None, format);
        r.surface = Some(surface);
        r.surface_config = Some(config);
        Ok(r)
    }

    fn from_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        info: wgpu::AdapterInfo,
        surface: Option<wgpu::Surface<'static>>,
        surface_format: wgpu::TextureFormat,
    ) -> Self {
        let scene_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yantra-scene-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into()),
        });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yantra-shadow-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shadow.wgsl").into()),
        });
        let hud_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yantra-hud-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("hud.wgsl").into()),
        });
        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yantra-blit-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });

        // --- Bind group layouts -------------------------------------------------
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(SCENE_UNIFORM_SIZE as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draw-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(DRAW_UNIFORM_SIZE as u64),
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(64),
                },
                count: None,
            }],
        });

        // --- Pipeline layouts ---------------------------------------------------
        let main_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("main-pipeline-layout"),
            bind_group_layouts: &[&scene_layout, &draw_layout, &tex_layout],
            push_constant_ranges: &[],
        });
        let sky_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky-pipeline-layout"),
            bind_group_layouts: &[&scene_layout],
            push_constant_ranges: &[],
        });
        let shadow_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow-pipeline-layout"),
            bind_group_layouts: &[&shadow_layout, &draw_layout],
            push_constant_ranges: &[],
        });
        let hud_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud-pipeline-layout"),
            bind_group_layouts: &[&tex_layout],
            push_constant_ranges: &[],
        });

        // --- Pipelines ----------------------------------------------------------
        let main_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yantra-main-pipeline"),
            layout: Some(&main_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &scene_shader,
                entry_point: "vs_main",
                compilation_options: Default::default(),
                buffers: &[Vertex::layout()],
            },
            fragment: Some(wgpu::FragmentState {
                module: &scene_shader,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: MSAA_SAMPLES,
                ..Default::default()
            },
            multiview: None,
        });

        // Alpha-blended variant for DrawCall::alpha(< 1): tested against the
        // depth buffer but does not write it, drawn after all opaque geometry.
        let main_pipeline_blend = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yantra-main-pipeline-blend"),
            layout: Some(&main_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &scene_shader,
                entry_point: "vs_main",
                compilation_options: Default::default(),
                buffers: &[Vertex::layout()],
            },
            fragment: Some(wgpu::FragmentState {
                module: &scene_shader,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: MSAA_SAMPLES,
                ..Default::default()
            },
            multiview: None,
        });

        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yantra-sky-pipeline"),
            layout: Some(&sky_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &scene_shader,
                entry_point: "vs_sky",
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &scene_shader,
                entry_point: "fs_sky",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: MSAA_SAMPLES,
                ..Default::default()
            },
            multiview: None,
        });

        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yantra-shadow-pipeline"),
            layout: Some(&shadow_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shadow_shader,
                entry_point: "vs_shadow",
                compilation_options: Default::default(),
                buffers: &[Vertex::layout()],
            },
            fragment: None,
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
        });

        let hud_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yantra-hud-pipeline"),
            layout: Some(&hud_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &hud_shader,
                entry_point: "vs_main",
                compilation_options: Default::default(),
                buffers: &[HudVertex::layout()],
            },
            fragment: Some(wgpu::FragmentState {
                module: &hud_shader,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: MSAA_SAMPLES,
                ..Default::default()
            },
            multiview: None,
        });

        let make_blit = |entry: &'static str, label: &'static str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&hud_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &blit_shader,
                    entry_point: "vs_main",
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &blit_shader,
                    entry_point: entry,
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
            })
        };
        let blit_pipeline = make_blit("fs_main", "yantra-blit-pipeline", surface_format);
        let blit_gamma_pipeline = make_blit("fs_gamma", "yantra-blit-gamma-pipeline", surface_format);
        let post_pipeline = make_blit("fs_main", "yantra-post-pipeline", COLOR_FORMAT);

        // --- Samplers -----------------------------------------------------------
        // 16x anisotropic filtering keeps roads, facades and sidewalks crisp at
        // grazing angles now that material textures carry a full mip chain.
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("repeat-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clamp-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // --- Shadow map ---------------------------------------------------------
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yantra-shadow-map"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());

        // --- Uniform buffers ----------------------------------------------------
        let scene_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene-uniform"),
            size: SCENE_UNIFORM_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene-bind-group"),
            layout: &scene_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let shadow_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow-uniform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-bind-group"),
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_uniform_buf.as_entire_binding(),
            }],
        });
        let draw_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draw-uniforms"),
            size: (MAX_SLOTS * SLOT_SIZE) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let draw_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draw-bind-group"),
            layout: &draw_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &draw_uniform_buf,
                    offset: 0,
                    size: NonZeroU64::new(DRAW_UNIFORM_SIZE as u64),
                }),
            }],
        });

        // --- Built-in HUD textures ----------------------------------------------
        let white_tex = make_texture(&device, &queue, "hud-white", &[255u8; 4], 1, 1, true);
        let white_view = white_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let white_hud_bg = make_tex_bind_group(&device, &tex_layout, &white_view, &clamp_sampler, "hud-white-bg");

        let font_rgba = build_font_atlas();
        let font_tex = make_texture(&device, &queue, "hud-font", &font_rgba, FONT_ATLAS_W, FONT_ATLAS_H, true);
        let font_view = font_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let font_hud_bg = make_tex_bind_group(&device, &tex_layout, &font_view, &clamp_sampler, "hud-font-bg");

        let default_material = Material::default();
        let mut r = Self {
            device,
            queue,
            info: GpuInfo {
                name: info.name,
                backend: format!("{:?}", info.backend),
                device_type: format!("{:?}", info.device_type),
                driver: info.driver_info,
                yantra_version: env!("CARGO_PKG_VERSION").to_string(),
            },
            surface,
            surface_config: None,
            surface_format,
            scene_layout,
            draw_layout,
            tex_layout,
            shadow_layout,
            main_pipeline,
            main_pipeline_blend,
            sky_pipeline,
            shadow_pipeline,
            hud_pipeline,
            blit_pipeline,
            blit_gamma_pipeline,
            post_pipeline,
            repeat_sampler,
            clamp_sampler,
            shadow_sampler,
            scene_uniform_buf,
            scene_bind_group,
            shadow_uniform_buf,
            shadow_bind_group,
            draw_uniform_buf,
            draw_bind_group,
            cpu_slots: vec![0u8; MAX_SLOTS * SLOT_SIZE],
            _shadow_texture: shadow_texture,
            shadow_view,
            white_tex,
            white_hud_bg,
            font_tex,
            font_hud_bg,
            hud_user_textures: HashMap::new(),
            settings: SceneSettings::default(),
            asset_root: PathBuf::from("."),
            gpu_meshes: HashMap::new(),
            materials: HashMap::new(),
            static_batches: Vec::new(),
            static_slot_count: 0,
            targets: None,
            stats: FrameStats::default(),
            default_material,
        };
        // The default material is always available for dynamic draws.
        let _ = r.ensure_material("default", &Material::default());
        r
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn has_surface(&self) -> bool {
        self.surface.is_some()
    }

    /// Primary swapchain format (useful for diagnostics).
    pub fn surface_format(&self) -> wgpu::TextureFormat {
        self.surface_format
    }

    /// Replace the scene, uploading its meshes/materials and merging all static
    /// entities into per-material batches.
    pub fn load_scene(&mut self, scene: &Scene, asset_root: &Path) -> Result<()> {
        self.asset_root = asset_root.to_path_buf();
        self.settings = scene.settings.clone();
        self.gpu_meshes.clear();
        self.materials.clear();
        self.static_batches.clear();
        self.static_slot_count = 0;
        self.hud_user_textures.clear();

        let default_mat = self.default_material.clone();
        self.ensure_material("default", &default_mat)?;
        for (name, mat) in &scene.materials {
            self.ensure_material(name, mat)?;
        }
        for (name, mesh) in &scene.meshes {
            if !mesh.is_empty() {
                self.upload_mesh(name, mesh);
            }
        }

        // Group static entities by material preserving deterministic order.
        let mut groups: BTreeMap<String, Vec<&crate::scene::Entity>> = BTreeMap::new();
        for e in &scene.entities {
            if e.is_static && e.visible {
                groups.entry(e.material.clone()).or_default().push(e);
            }
        }

        let mut batches: Vec<StaticBatch> = Vec::new();
        let mut static_uniforms: Vec<(usize, Material)> = Vec::new();
        for (mat_name, ents) in groups {
            if batches.len() >= MAX_SLOTS {
                return Err(anyhow!("scene exceeds {MAX_SLOTS} static material batches"));
            }
            let mat = scene.materials.get(&mat_name).cloned().unwrap_or_else(|| self.default_material.clone());
            let mut vertices: Vec<Vertex> = Vec::new();
            let mut indices: Vec<u32> = Vec::new();
            for e in ents {
                let Some(mesh) = scene.meshes.get(&e.mesh) else { continue };
                let m = e.transform.matrix();
                let nmat = Mat3::from_mat4(m).inverse().transpose();
                let base = vertices.len() as u32;
                // Authored colours are sRGB; lighting happens in linear space.
                let tint_lin = [
                    srgb_to_linear(mat.base_color[0] * e.tint[0]),
                    srgb_to_linear(mat.base_color[1] * e.tint[1]),
                    srgb_to_linear(mat.base_color[2] * e.tint[2]),
                ];
                for v in &mesh.vertices {
                    let p = m.transform_point3(Vec3::from_array(v.pos));
                    let n = (nmat * Vec3::from_array(v.normal)).normalize_or_zero();
                    let mask = v.color[3].clamp(0.0, 1.0);
                    let m3 = [
                        1.0 + (tint_lin[0] - 1.0) * mask,
                        1.0 + (tint_lin[1] - 1.0) * mask,
                        1.0 + (tint_lin[2] - 1.0) * mask,
                    ];
                    vertices.push(Vertex {
                        pos: p.to_array(),
                        normal: n.to_array(),
                        uv: [v.uv[0] * mat.uv_scale[0], v.uv[1] * mat.uv_scale[1]],
                        color: [
                            srgb_to_linear(v.color[0]) * m3[0],
                            srgb_to_linear(v.color[1]) * m3[1],
                            srgb_to_linear(v.color[2]) * m3[2],
                            1.0,
                        ],
                    });
                }
                indices.extend(mesh.indices.iter().map(|i| i + base));
            }
            if indices.is_empty() {
                continue;
            }
            let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("static-vbuf"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("static-ibuf"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let slot = batches.len();
            batches.push(StaticBatch {
                material: mat_name.clone(),
                vbuf,
                ibuf,
                index_count: indices.len() as u32,
                slot,
            });
            static_uniforms.push((slot, mat));
        }

        self.static_slot_count = batches.len();
        self.static_batches = batches;

        // Fill static draw uniforms.
        for (slot, mat) in &static_uniforms {
            let u = DrawUniform {
                model: Mat4::IDENTITY.to_cols_array_2d(),
                tint: [1.0, 1.0, 1.0, 1.0],
                emissive: [
                    srgb_to_linear(mat.emissive[0]),
                    srgb_to_linear(mat.emissive[1]),
                    srgb_to_linear(mat.emissive[2]),
                    1.0,
                ],
                params: [1.0, 1.0, mat.roughness, mat.metallic],
                flags: [if mat.water { 1.0 } else { 0.0 }, if mat.unlit { 1.0 } else { 0.0 }, 0.0, 0.0],
            };
            let off = slot * SLOT_SIZE;
            self.cpu_slots[off..off + DRAW_UNIFORM_SIZE].copy_from_slice(&u.to_slot_bytes());
        }
        if self.static_slot_count > 0 {
            self.queue.write_buffer(
                &self.draw_uniform_buf,
                0,
                &self.cpu_slots[..self.static_slot_count * SLOT_SIZE],
            );
        }
        Ok(())
    }

    fn upload_mesh(&mut self, name: &str, mesh: &MeshData) {
        if mesh.is_empty() {
            return;
        }
        // Vertex colours are authored in sRGB; store them linear for shading.
        // Alpha (the tint mask) is left untouched.
        let mut linear_verts: Vec<Vertex> = mesh.vertices.clone();
        for v in &mut linear_verts {
            v.color[0] = srgb_to_linear(v.color[0]);
            v.color[1] = srgb_to_linear(v.color[1]);
            v.color[2] = srgb_to_linear(v.color[2]);
        }
        let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-vbuf"),
            contents: bytemuck::cast_slice(&linear_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mesh-ibuf"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.gpu_meshes.insert(
            name.to_string(),
            GpuMesh {
                vbuf,
                ibuf,
                index_count: mesh.indices.len() as u32,
            },
        );
    }

    /// Register (or replace) a mesh that dynamic draw calls can reference.
    pub fn register_mesh(&mut self, name: &str, mesh: &MeshData) {
        self.upload_mesh(name, mesh);
    }

    /// Register (or replace) a material that dynamic draw calls can reference.
    pub fn define_material(&mut self, name: &str, material: &Material) -> Result<()> {
        self.materials.remove(name);
        self.ensure_material(name, material)
    }

    pub fn has_material(&self, name: &str) -> bool {
        self.materials.contains_key(name)
    }

    fn ensure_material(&mut self, name: &str, material: &Material) -> Result<()> {
        if self.materials.contains_key(name) {
            return Ok(());
        }
        let mut owned_tex: Option<wgpu::Texture> = None;
        let bind_group = if let Some(rel) = &material.albedo {
            let path = if Path::new(rel).is_absolute() {
                PathBuf::from(rel)
            } else {
                self.asset_root.join(rel)
            };
            match load_rgba_image(&path) {
                Ok((rgba, w, h)) => {
                    let tex = make_texture_mipped(&self.device, &self.queue, "material-albedo", &rgba, w, h);
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    let bg = make_tex_bind_group(&self.device, &self.tex_layout, &view, &self.repeat_sampler, "material-bg");
                    owned_tex = Some(tex);
                    bg
                }
                Err(err) => {
                    log::warn!("material '{name}': could not load texture '{}': {err}", path.display());
                    self.white_bind_group()
                }
            }
        } else {
            self.white_bind_group()
        };
        self.materials.insert(
            name.to_string(),
            GpuMaterial {
                material: material.clone(),
                bind_group,
                _texture: owned_tex,
            },
        );
        Ok(())
    }

    fn white_bind_group(&self) -> wgpu::BindGroup {
        let view = self.white_tex.create_view(&wgpu::TextureViewDescriptor::default());
        make_tex_bind_group(&self.device, &self.tex_layout, &view, &self.repeat_sampler, "white-material-bg")
    }

    /// Resize the swapchain (call on window resize).
    pub fn resize_surface(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if let (Some(surface), Some(config)) = (self.surface.as_ref(), self.surface_config.as_mut()) {
            config.width = width;
            config.height = height;
            surface.configure(&self.device, config);
        }
    }

    fn ensure_targets(&mut self, width: u32, height: u32) {
        let need = match &self.targets {
            Some(t) => t.width != width || t.height != height,
            None => true,
        };
        if !need {
            return;
        }
        let device = &self.device;
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yantra-offscreen-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        // Multisampled colour + depth targets: the scene, sky and HUD render into
        // these and resolve into `color` (sample_count 1) for post + present.
        let msaa_color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yantra-offscreen-color-msaa"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let msaa_color_view = msaa_color.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yantra-offscreen-depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let blit_bind_group = make_tex_bind_group(device, &self.tex_layout, &color_view, &self.clamp_sampler, "blit-bg");
        self.targets = Some(RenderTargets {
            width,
            height,
            color,
            color_view,
            msaa_color_view,
            msaa_depth_view: depth_view,
            blit_bind_group,
        });
    }

    /// Render one frame. If `capture` is `Some`, the offscreen frame (3D + HUD)
    /// is read back and written as a PNG at that path. If the renderer owns a
    /// window surface, the frame is also presented.
    pub fn render_frame(&mut self, req: &RenderRequest, capture: Option<&Path>) -> Result<()> {
        let width = req.viewport.0.max(1);
        let height = req.viewport.1.max(1);
        self.ensure_targets(width, height);

        let settings = req.settings.clone().unwrap_or_else(|| self.settings.clone());
        let aspect = width as f32 / height as f32;
        let view_proj = req.camera.view_projection(aspect);
        let inv_view_proj = view_proj.inverse();

        let mut sun_dir = Vec3::from_array(settings.sun_dir).normalize_or_zero();
        if sun_dir == Vec3::ZERO {
            sun_dir = Vec3::Y;
        }
        let shadow_on = settings.shadow_strength > 0.01 && settings.shadow_distance > 1.0;
        let r = settings.shadow_distance.max(5.0);
        let shadow_texel = 2.0 * r / SHADOW_SIZE as f32;
        let (light_vp, light_vp_snap) = if shadow_on {
            let up = if sun_dir.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
            let focus = req.shadow_focus;
            let lv0 = Mat4::look_at_rh(focus + sun_dir * 260.0, focus, up);
            let fv = lv0.transform_point3(focus);
            let fv_snap = Vec3::new(
                (fv.x / shadow_texel).floor() * shadow_texel,
                (fv.y / shadow_texel).floor() * shadow_texel,
                fv.z,
            );
            let focus_snap = lv0.inverse().transform_point3(fv_snap);
            let lv = Mat4::look_at_rh(focus_snap + sun_dir * 260.0, focus_snap, up);
            let lp = Mat4::orthographic_rh(-r, r, -r, r, 1.0, 520.0);
            let lvp = lp * lv;
            (lvp, lvp)
        } else {
            (Mat4::IDENTITY, Mat4::IDENTITY)
        };

        let mut light_pos = [[0.0f32; 4]; MAX_POINT_LIGHTS];
        let mut light_col = [[0.0f32; 4]; MAX_POINT_LIGHTS];
        let light_count = req.lights.len().min(MAX_POINT_LIGHTS);
        for (i, l) in req.lights.iter().take(MAX_POINT_LIGHTS).enumerate() {
            light_pos[i] = [l.pos[0], l.pos[1], l.pos[2], l.radius.max(0.05)];
            light_col[i] = [
                l.color[0] * l.intensity,
                l.color[1] * l.intensity,
                l.color[2] * l.intensity,
                0.0,
            ];
        }
        let scene_u = SceneUniform {
            view_proj: view_proj.to_cols_array_2d(),
            inv_view_proj: inv_view_proj.to_cols_array_2d(),
            light_view_proj: light_vp_snap.to_cols_array_2d(),
            cam_pos: [req.camera.eye.x, req.camera.eye.y, req.camera.eye.z, req.time],
            sun_dir: [sun_dir.x, sun_dir.y, sun_dir.z, settings.sun_intensity],
            sun_color: [settings.sun_color[0], settings.sun_color[1], settings.sun_color[2], settings.night],
            ambient_sky: [settings.ambient_sky[0], settings.ambient_sky[1], settings.ambient_sky[2], settings.clouds],
            ambient_ground: [
                settings.ambient_ground[0],
                settings.ambient_ground[1],
                settings.ambient_ground[2],
                settings.fog_density,
            ],
            sky_top: [settings.sky_top[0], settings.sky_top[1], settings.sky_top[2], settings.exposure],
            sky_horizon: [settings.sky_horizon[0], settings.sky_horizon[1], settings.sky_horizon[2], 0.0],
            sky_ground: [settings.sky_ground[0], settings.sky_ground[1], settings.sky_ground[2], 0.0],
            fog_color: [settings.fog_color[0], settings.fog_color[1], settings.fog_color[2], settings.shadow_strength],
            water_color: [settings.water_color[0], settings.water_color[1], settings.water_color[2], 1.0 / SHADOW_SIZE as f32],
            misc: [settings.ambient_intensity, aspect, 1.0 / SHADOW_SIZE as f32, 0.0],
            light_pos,
            light_col,
            light_meta: [light_count as f32, 0.0, 0.0, 0.0],
        };
        self.queue.write_buffer(&self.scene_uniform_buf, 0, bytemuck::bytes_of(&scene_u));
        let shadow_u = ShadowUniform {
            light_view_proj: light_vp.to_cols_array_2d(),
        };
        self.queue.write_buffer(&self.shadow_uniform_buf, 0, bytemuck::bytes_of(&shadow_u));

        // --- Prepare dynamic draw slots ----------------------------------------
        struct DynDraw<'a> {
            mesh: &'a GpuMesh,
            material: &'a GpuMaterial,
            slot: usize,
            triangle_count: u64,
            cast_shadow: bool,
            alpha: f32,
        }
        let mut dyn_draws: Vec<DynDraw> = Vec::with_capacity(req.draws.len());
        let base_slot = self.static_slot_count;
        let default_mat = self.materials.get("default").expect("default material");
        let mut missing_meshes: Vec<&str> = Vec::new();
        for (i, d) in req.draws.iter().enumerate() {
            let slot = base_slot + i;
            if slot >= MAX_SLOTS {
                log::warn!("dynamic draw limit ({}) reached; dropping extra draws", MAX_SLOTS - base_slot);
                break;
            }
            let Some(gpu_mesh) = self.gpu_meshes.get(&d.mesh) else {
                missing_meshes.push(&d.mesh);
                continue;
            };
            let mat_name = if d.material.is_empty() { "default" } else { d.material.as_str() };
            let gpu_mat = self.materials.get(mat_name).unwrap_or(default_mat);
            let mat = &gpu_mat.material;
            let em = d.emissive.unwrap_or(mat.emissive);
            let u = DrawUniform {
                model: d.transform.to_cols_array_2d(),
                tint: [
                    srgb_to_linear(mat.base_color[0] * d.tint[0]),
                    srgb_to_linear(mat.base_color[1] * d.tint[1]),
                    srgb_to_linear(mat.base_color[2] * d.tint[2]),
                    mat.base_color[3] * d.tint[3],
                ],
                emissive: [
                    srgb_to_linear(em[0]),
                    srgb_to_linear(em[1]),
                    srgb_to_linear(em[2]),
                    1.0,
                ],
                params: [mat.uv_scale[0], mat.uv_scale[1], mat.roughness, mat.metallic],
                flags: [
                    if mat.water { 1.0 } else { 0.0 },
                    if mat.unlit { 1.0 } else { 0.0 },
                    d.alpha.clamp(0.0, 1.0),
                    0.0,
                ],
            };
            let off = slot * SLOT_SIZE;
            self.cpu_slots[off..off + DRAW_UNIFORM_SIZE].copy_from_slice(&u.to_slot_bytes());
            dyn_draws.push(DynDraw {
                mesh: gpu_mesh,
                material: gpu_mat,
                slot,
                triangle_count: (gpu_mesh.index_count / 3) as u64,
                cast_shadow: d.cast_shadow && d.alpha >= 0.999,
                alpha: d.alpha.clamp(0.0, 1.0),
            });
        }
        if !missing_meshes.is_empty() {
            missing_meshes.sort_unstable();
            missing_meshes.dedup();
            log::warn!("dynamic draws reference unknown meshes: {missing_meshes:?}");
        }
        if !dyn_draws.is_empty() {
            let start = base_slot * SLOT_SIZE;
            let end = (base_slot + req.draws.len().min(MAX_SLOTS - base_slot)) * SLOT_SIZE;
            self.queue.write_buffer(&self.draw_uniform_buf, start as u64, &self.cpu_slots[start..end]);
        }

        let targets = self.targets.as_ref().expect("targets exist");
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("yantra-frame"),
        });

        // --- 1. Shadow pass ------------------------------------------------------
        let mut shadow_draws = 0usize;
        if shadow_on {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yantra-shadow-pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_bind_group(0, &self.shadow_bind_group, &[]);
            for b in &self.static_batches {
                pass.set_bind_group(1, &self.draw_bind_group, &[(b.slot * SLOT_SIZE) as u32]);
                pass.set_vertex_buffer(0, b.vbuf.slice(..));
                pass.set_index_buffer(b.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..b.index_count, 0, 0..1);
                shadow_draws += 1;
            }
            if !req.no_dynamic_shadows {
                for d in &dyn_draws {
                    if !d.cast_shadow {
                        continue;
                    }
                    pass.set_bind_group(1, &self.draw_bind_group, &[(d.slot * SLOT_SIZE) as u32]);
                    pass.set_vertex_buffer(0, d.mesh.vbuf.slice(..));
                    pass.set_index_buffer(d.mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
                    shadow_draws += 1;
                }
            }
        }

        // --- 2. Main pass (sky + opaque geometry) -------------------------------
        let mut draw_calls = 0usize;
        let mut triangles = 0u64;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yantra-main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa_color_view,
                    resolve_target: Some(&targets.color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: settings.fog_color[0] as f64,
                            g: settings.fog_color[1] as f64,
                            b: settings.fog_color[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.msaa_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            // Sky
            pass.set_pipeline(&self.sky_pipeline);
            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.draw(0..3, 0..1);
            // Geometry
            pass.set_pipeline(&self.main_pipeline);
            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            for b in &self.static_batches {
                let Some(mat) = self.materials.get(&b.material) else { continue };
                pass.set_bind_group(1, &self.draw_bind_group, &[(b.slot * SLOT_SIZE) as u32]);
                pass.set_bind_group(2, &mat.bind_group, &[]);
                pass.set_vertex_buffer(0, b.vbuf.slice(..));
                pass.set_index_buffer(b.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..b.index_count, 0, 0..1);
                draw_calls += 1;
                triangles += (b.index_count / 3) as u64;
            }
            for d in &dyn_draws {
                if d.alpha >= 0.999 {
                    pass.set_bind_group(1, &self.draw_bind_group, &[(d.slot * SLOT_SIZE) as u32]);
                    pass.set_bind_group(2, &d.material.bind_group, &[]);
                    pass.set_vertex_buffer(0, d.mesh.vbuf.slice(..));
                    pass.set_index_buffer(d.mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
                    draw_calls += 1;
                    triangles += d.triangle_count;
                }
            }
            // Transparent draws: alpha-blended, depth-tested, no depth writes,
            // in request order after all opaque geometry.
            pass.set_pipeline(&self.main_pipeline_blend);
            for d in &dyn_draws {
                if d.alpha >= 0.999 {
                    continue;
                }
                pass.set_bind_group(1, &self.draw_bind_group, &[(d.slot * SLOT_SIZE) as u32]);
                pass.set_bind_group(2, &d.material.bind_group, &[]);
                pass.set_vertex_buffer(0, d.mesh.vbuf.slice(..));
                pass.set_index_buffer(d.mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..d.mesh.index_count, 0, 0..1);
                draw_calls += 1;
                triangles += d.triangle_count;
            }
        }

        // --- 3. HUD pass --------------------------------------------------------
        if !req.hud.is_empty() {
            let hud = &req.hud;
            for img in &hud.images {
                if !self.hud_user_textures.contains_key(&img.id) && img.width > 0 && img.height > 0 {
                    let expected = (img.width * img.height * 4) as usize;
                    if img.rgba.len() >= expected {
                        let tex = make_texture(&self.device, &self.queue, "hud-user-image", &img.rgba[..expected], img.width, img.height, true);
                        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                        let bg = make_tex_bind_group(&self.device, &self.tex_layout, &view, &self.clamp_sampler, "hud-user-bg");
                        self.hud_user_textures.insert(img.id, (tex, bg));
                    }
                }
            }
            let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("hud-vbuf"),
                contents: bytemuck::cast_slice(&hud.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("hud-ibuf"),
                contents: bytemuck::cast_slice(&hud.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yantra-hud-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.msaa_color_view,
                    resolve_target: Some(&targets.color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.hud_pipeline);
            pass.set_vertex_buffer(0, vbuf.slice(..));
            pass.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);
            for cmd in &hud.commands {
                if cmd.index_count == 0 {
                    continue;
                }
                let bg = match cmd.tex {
                    HUD_TEX_WHITE => &self.white_hud_bg,
                    HUD_TEX_FONT => &self.font_hud_bg,
                    other => match self.hud_user_textures.get(&(other - 2)) {
                        Some((_, bg)) => bg,
                        None => &self.white_hud_bg,
                    },
                };
                pass.set_bind_group(0, bg, &[]);
                pass.draw_indexed(cmd.index_start..cmd.index_start + cmd.index_count, 0, 0..1);
            }
        }

        // --- 4. Optional readback for screenshots -------------------------------
        // The offscreen frame is first resolved through the post pipeline
        // (FXAA + grade + vignette) into a temporary texture, so screenshots
        // match what the window shows.
        let mut readback: Option<(wgpu::Buffer, u32, u32, u32)> = None;
        let mut capture_post_tex: Option<wgpu::Texture> = None;
        if let Some(path) = capture {
            let post = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("yantra-capture-post"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: COLOR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let post_view = post.create_view(&wgpu::TextureViewDescriptor::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("yantra-capture-post-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &post_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.post_pipeline);
                pass.set_bind_group(0, &targets.blit_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            let bytes_per_pixel = 4u32;
            let unpadded = width * bytes_per_pixel;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yantra-readback"),
                size: (padded * height) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::ImageCopyTexture {
                    texture: &post,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::ImageCopyBuffer {
                    buffer: &buffer,
                    layout: wgpu::ImageDataLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let _ = path;
            capture_post_tex = Some(post);
            readback = Some((buffer, width, height, padded));
        }

        // --- 5. Present to window surface ----------------------------------------
        let mut surface_frame: Option<wgpu::SurfaceTexture> = None;
        let mut surface_needs_reconfigure = false;
        if let (Some(surface), Some(config)) = (self.surface.as_ref(), self.surface_config.as_ref()) {
            match surface.get_current_texture() {
                Ok(frame) => {
                    let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("yantra-blit-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    pass.set_pipeline(if config.format.is_srgb() {
                        &self.blit_pipeline
                    } else {
                        &self.blit_gamma_pipeline
                    });
                    pass.set_bind_group(0, &targets.blit_bind_group, &[]);
                    pass.draw(0..3, 0..1);
                    drop(pass);
                    surface_frame = Some(frame);
                }
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Timeout) => {
                    surface_needs_reconfigure = true;
                }
                Err(wgpu::SurfaceError::OutOfMemory) => {
                    return Err(anyhow!("surface out of memory"));
                }
            }
        }
        if surface_needs_reconfigure {
            if let (Some(surface), Some(config)) = (self.surface.as_ref(), self.surface_config.as_ref()) {
                surface.configure(&self.device, config);
            }
        }

        self.queue.submit(Some(encoder.finish()));
        drop(capture_post_tex);
        if let Some(frame) = surface_frame {
            frame.present();
        }

        // --- 6. Save screenshot -------------------------------------------------
        if let Some((buffer, w, h, padded)) = readback {
            let path = capture.expect("capture path");
            let slice = buffer.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = self.device.poll(wgpu::Maintain::Wait);
            let map_res = rx.recv().map_err(|e| anyhow!("readback channel closed: {e}"))?;
            map_res.map_err(|e| anyhow!("readback map failed: {e:?}"))?;
            let data = slice.get_mapped_range();
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for row in 0..h {
                let start = (row * padded) as usize;
                out.extend_from_slice(&data[start..start + (w * 4) as usize]);
            }
            drop(data);
            buffer.unmap();
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).ok();
                }
            }
            let img = image::RgbaImage::from_raw(w, h, out).ok_or_else(|| anyhow!("bad readback buffer size"))?;
            img.save(path).with_context(|| format!("failed to save screenshot {}", path.display()))?;
        }

        self.stats = FrameStats {
            draw_calls,
            dynamic_draws: dyn_draws.len(),
            static_batches: self.static_batches.len(),
            triangles,
            shadow_draws,
        };
        Ok(())
    }

    /// Render to an offscreen target and save the result as a PNG.
    pub fn render_to_png(&mut self, req: &RenderRequest, path: impl AsRef<Path>) -> Result<()> {
        self.render_frame(req, Some(path.as_ref()))
    }
}

fn make_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: &[u8],
    width: u32,
    height: u32,
    srgb: bool,
) -> wgpu::Texture {
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    tex
}

/// Create an sRGB texture and upload a full CPU-generated mip chain (2x2 box
/// filter). Material albedo textures use this so minified surfaces stay stable
/// and anisotropic filtering has mip levels to sample.
fn make_texture_mipped(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> wgpu::Texture {
    let w = width.max(1);
    let h = height.max(1);
    let mip_count = (w.max(h).ilog2() + 1).min(16);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut level_w = w;
    let mut level_h = h;
    let mut data: Vec<u8> = rgba.to_vec();
    for level in 0..mip_count {
        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &tex,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &data,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(level_w * 4),
                rows_per_image: Some(level_h),
            },
            wgpu::Extent3d {
                width: level_w,
                height: level_h,
                depth_or_array_layers: 1,
            },
        );
        if level + 1 < mip_count {
            let (next, nw, nh) = downsample_mip(&data, level_w, level_h);
            data = next;
            level_w = nw;
            level_h = nh;
        }
    }
    tex
}

/// Halve an RGBA8 image with a 2x2 box filter (non power-of-two safe).
fn downsample_mip(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let x0 = (x * 2).min(w - 1);
            let x1 = (x * 2 + 1).min(w - 1);
            let y0 = (y * 2).min(h - 1);
            let y1 = (y * 2 + 1).min(h - 1);
            let mut acc = [0u32; 4];
            for (px, py) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                let o = ((py * w + px) * 4) as usize;
                for c in 0..4 {
                    acc[c] += src[o + c] as u32;
                }
            }
            let o = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = ((acc[c] + 2) / 4) as u8;
            }
        }
    }
    (out, nw, nh)
}

fn make_tex_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    label: &str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Convert an authored sRGB channel value to linear light.
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn load_rgba_image(path: &Path) -> Result<(Vec<u8>, u32, u32)> {
    let img = image::open(path)
        .with_context(|| format!("opening image {}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

/// Build the 128x64 RGBA bitmap-font atlas from `font8x8` (ASCII 32..127).
fn build_font_atlas() -> Vec<u8> {
    use font8x8::UnicodeFonts;
    let mut rgba = vec![0u8; (FONT_ATLAS_W * FONT_ATLAS_H * 4) as usize];
    for code in 32u32..128 {
        let idx = code - 32;
        let col = idx % 16;
        let row = idx / 16;
        let glyph = font8x8::BASIC_FONTS.get(char::from_u32(code).unwrap_or('?'));
        let Some(glyph) = glyph else { continue };
        for (gy, bits) in glyph.iter().enumerate() {
            for gx in 0..8usize {
                if (bits >> gx) & 1 == 1 {
                    let px = col * 8 + gx as u32;
                    let py = row * 8 + gy as u32;
                    let o = ((py * FONT_ATLAS_W + px) * 4) as usize;
                    rgba[o] = 255;
                    rgba[o + 1] = 255;
                    rgba[o + 2] = 255;
                    rgba[o + 3] = 255;
                }
            }
        }
    }
    rgba
}
