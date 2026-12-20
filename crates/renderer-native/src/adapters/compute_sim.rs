//! GPU Compute simulation engine for `physarum`, `particle_vortex`, and the
//! shared interactive desktop obstacle/funnel canvas.
//!
//! Heavy GPU buffers for `Physarum` and `ParticleVortex` (~54 MiB VRAM combined)
//! are initialized lazily on first activation.

use crate::domain::scene::{InteractionUniforms, ShaderUniforms};
use bytemuck::{Pod, Zeroable};
use wgpu::util::{BufferInitDescriptor, DeviceExt};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    Buffer, BufferBindingType, BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites,
    CommandEncoder, ComputePassDescriptor, ComputePipeline, ComputePipelineDescriptor, Device,
    Extent3d, FilterMode, FragmentState, MultisampleState, PipelineCompilationOptions,
    PipelineLayout, PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPipeline,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StorageTextureAccess, Texture,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, TextureViewDimension, VertexState,
};

pub const SIM_WIDTH: u32 = 1280;
pub const SIM_HEIGHT: u32 = 720;
pub const MAX_PHYSARUM_AGENTS: u32 = 500_000;
pub const MAX_VORTEX_PARTICLES: u32 = 300_000;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PhysarumAgent {
    pos: [f32; 2],
    angle: f32,
    species: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VortexParticle {
    pos: [f32; 2],
    vel: [f32; 2],
    life: f32,
    energy: f32,
    seed: f32,
    _pad: f32,
}

struct PingPongTexture {
    _tex: [Texture; 2],
    views: [TextureView; 2],
    front: usize,
}

impl PingPongTexture {
    fn new(device: &Device, width: u32, height: u32, label: &str) -> Self {
        let make = |idx: usize| {
            let tex = device.create_texture(&TextureDescriptor {
                label: Some(&format!("{label} {idx}")),
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba16Float,
                usage: TextureUsages::TEXTURE_BINDING
                    | TextureUsages::STORAGE_BINDING
                    | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = tex.create_view(&TextureViewDescriptor::default());
            (tex, view)
        };
        let (t0, v0) = make(0);
        let (t1, v1) = make(1);
        Self {
            _tex: [t0, t1],
            views: [v0, v1],
            front: 0,
        }
    }

    fn read_view(&self) -> &TextureView {
        &self.views[self.front]
    }

    fn swap(&mut self) {
        self.front = 1 - self.front;
    }
}

fn lcg_next(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*state >> 8) & 0x00FF_FFFF) as f32 / 16_777_216.0
}

pub struct PhysarumGpu {
    _agents_buf: Buffer,
    _deposit_buf: Buffer,
    trail: PingPongTexture,
    compute_g0_bgs: [[BindGroup; 2]; 2],
    compute_g1_bgs: [BindGroup; 2],
    agents_pipeline: ComputePipeline,
    diffuse_pipeline: ComputePipeline,
    pub offscreen_pipeline: RenderPipeline,
    pub direct_pipeline: RenderPipeline,
    pub overlay_pipelines: [RenderPipeline; 3],
    pub snapshot_pipeline: RenderPipeline,
}

pub struct VortexGpu {
    _particles_buf: Buffer,
    _deposit_buf: Buffer,
    trail: PingPongTexture,
    compute_g0_bgs: [[BindGroup; 2]; 2],
    compute_g1_bgs: [BindGroup; 2],
    particles_pipeline: ComputePipeline,
    fade_pipeline: ComputePipeline,
    pub offscreen_pipeline: RenderPipeline,
    pub direct_pipeline: RenderPipeline,
    pub overlay_pipelines: [RenderPipeline; 3],
    pub snapshot_pipeline: RenderPipeline,
}

pub struct ComputeSimEngine {
    pub fragment_interact_bgl: BindGroupLayout,
    pub lin_sampler: Sampler,
    pub interaction_buf: Buffer,
    vortex_interaction_buf: Buffer,
    sim_shader_uniform_buf: Buffer,
    vortex_shader_uniform_buf: Buffer,

    obstacles: PingPongTexture,
    brush_bgs: [BindGroup; 2],
    brush_pipeline: ComputePipeline,

    sim_g0_bgl: BindGroupLayout,
    sim_g1_bgl: BindGroupLayout,
    sim_compute_pl: PipelineLayout,
    sim_render_pl: PipelineLayout,
    offscreen_format: TextureFormat,
    direct_surface_format: TextureFormat,
    snapshot_format: TextureFormat,

    pub physarum: Option<PhysarumGpu>,
    pub vortex: Option<VortexGpu>,

    prev_brush_uv: [f32; 2],
    prev_brush_monitor: Option<usize>,
}

impl ComputeSimEngine {
    pub fn new(
        device: &Device,
        offscreen_format: TextureFormat,
        direct_surface_format: TextureFormat,
        snapshot_format: TextureFormat,
    ) -> Self {
        let lin_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Sim Linear Sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });

        let interaction_buf = device.create_buffer(&BufferDescriptor {
            label: Some("InteractionUniforms Buffer"),
            size: std::mem::size_of::<InteractionUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let vortex_interaction_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Vortex InteractionUniforms Buffer"),
            size: std::mem::size_of::<InteractionUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sim_shader_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Physarum Sim ShaderUniforms Buffer"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let vortex_shader_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Vortex Sim ShaderUniforms Buffer"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let fragment_interact_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Fragment Interact BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let obstacles = PingPongTexture::new(device, SIM_WIDTH, SIM_HEIGHT, "Obstacle Mask");

        let brush_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Canvas Brush BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let brush_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Canvas Brush PL"),
            bind_group_layouts: &[Some(&brush_bgl)],
            immediate_size: 0,
        });
        let brush_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("canvas_brush.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/canvas_brush.wgsl").into()),
        });
        let brush_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Canvas Brush Compute Pipeline"),
            layout: Some(&brush_pl),
            module: &brush_mod,
            entry_point: Some("cs_brush"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });

        let sim_g0_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Sim Group 0 BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::COMPUTE | ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let sim_g1_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Sim Group 1 Compute BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });

        let sim_compute_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Sim Compute PL"),
            bind_group_layouts: &[Some(&sim_g0_bgl), Some(&sim_g1_bgl)],
            immediate_size: 0,
        });
        let sim_render_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Sim Render PL"),
            bind_group_layouts: &[Some(&sim_g0_bgl)],
            immediate_size: 0,
        });

        let make_brush_bg = |front: usize| {
            device.create_bind_group(&BindGroupDescriptor {
                label: Some("Canvas Brush BG"),
                layout: &brush_bgl,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: interaction_buf.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(&obstacles.views[front]),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(&obstacles.views[1 - front]),
                    },
                ],
            })
        };
        let brush_bgs = [make_brush_bg(0), make_brush_bg(1)];

        Self {
            fragment_interact_bgl,
            lin_sampler,
            interaction_buf,
            vortex_interaction_buf,
            sim_shader_uniform_buf,
            vortex_shader_uniform_buf,
            obstacles,
            brush_bgs,
            brush_pipeline,
            sim_g0_bgl,
            sim_g1_bgl,
            sim_compute_pl,
            sim_render_pl,
            offscreen_format,
            direct_surface_format,
            snapshot_format,
            physarum: None,
            vortex: None,
            prev_brush_uv: [0.5, 0.5],
            prev_brush_monitor: None,
        }
    }

    /// Lazily allocates Physarum GPU buffers & pipelines on first activation.
    /// Returns `true` if newly initialized this call.
    pub fn ensure_physarum_initialized(&mut self, device: &Device) -> bool {
        if self.physarum.is_some() {
            return false;
        }
        let mut rng = 0x51A7_EEDDu32;
        let mut agents = Vec::with_capacity(MAX_PHYSARUM_AGENTS as usize);
        let aspect = SIM_WIDTH as f32 / SIM_HEIGHT as f32;
        for _ in 0..MAX_PHYSARUM_AGENTS {
            let angle_pos = lcg_next(&mut rng) * std::f32::consts::TAU;
            let radius = 0.08 + lcg_next(&mut rng).sqrt() * 0.36;
            let px = (0.5 + angle_pos.cos() * radius / aspect).clamp(0.02, 0.98);
            let py = (0.5 + angle_pos.sin() * radius).clamp(0.02, 0.98);
            agents.push(PhysarumAgent {
                pos: [px, py],
                angle: angle_pos + std::f32::consts::PI,
                species: lcg_next(&mut rng),
            });
        }
        let agents_buf = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Physarum Agents Storage"),
            contents: bytemuck::cast_slice(&agents),
            usage: BufferUsages::STORAGE,
        });
        drop(agents);

        let deposit_size = (SIM_WIDTH as u64) * (SIM_HEIGHT as u64) * 4;
        let deposit_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Physarum Deposit Atomic"),
            size: deposit_size,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let trail = PingPongTexture::new(device, SIM_WIDTH, SIM_HEIGHT, "Physarum Trail");

        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("physarum.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/physarum.wgsl").into()),
        });
        let agents_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Physarum Agents Compute"),
            layout: Some(&self.sim_compute_pl),
            module: &module,
            entry_point: Some("cs_agents"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let diffuse_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Physarum Diffuse Compute"),
            layout: Some(&self.sim_compute_pl),
            module: &module,
            entry_point: Some("cs_diffuse"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let offscreen_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.offscreen_format,
            "Physarum Offscreen",
        );
        let direct_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.direct_surface_format,
            "Physarum Direct Surface",
        );
        let overlay_pipelines = [
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                0,
                "Physarum Overlay Additive",
            ),
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                1,
                "Physarum Overlay Screen",
            ),
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                2,
                "Physarum Overlay Alpha",
            ),
        ];
        let snapshot_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.snapshot_format,
            "Physarum Snapshot",
        );

        let compute_g0_bgs = [
            [
                self.create_sim_g0_bg_views(
                    device,
                    &self.sim_shader_uniform_buf,
                    &self.interaction_buf,
                    &trail.views[0],
                    &self.obstacles.views[0],
                    "Physarum Compute G0 [0][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    &self.sim_shader_uniform_buf,
                    &self.interaction_buf,
                    &trail.views[0],
                    &self.obstacles.views[1],
                    "Physarum Compute G0 [0][1]",
                ),
            ],
            [
                self.create_sim_g0_bg_views(
                    device,
                    &self.sim_shader_uniform_buf,
                    &self.interaction_buf,
                    &trail.views[1],
                    &self.obstacles.views[0],
                    "Physarum Compute G0 [1][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    &self.sim_shader_uniform_buf,
                    &self.interaction_buf,
                    &trail.views[1],
                    &self.obstacles.views[1],
                    "Physarum Compute G0 [1][1]",
                ),
            ],
        ];
        let compute_g1_bgs = [
            self.create_sim_g1_bg(
                device,
                &agents_buf,
                &deposit_buf,
                &trail.views[1],
                "Physarum Compute G1 [0]",
            ),
            self.create_sim_g1_bg(
                device,
                &agents_buf,
                &deposit_buf,
                &trail.views[0],
                "Physarum Compute G1 [1]",
            ),
        ];

        self.physarum = Some(PhysarumGpu {
            _agents_buf: agents_buf,
            _deposit_buf: deposit_buf,
            trail,
            compute_g0_bgs,
            compute_g1_bgs,
            agents_pipeline,
            diffuse_pipeline,
            offscreen_pipeline,
            direct_pipeline,
            overlay_pipelines,
            snapshot_pipeline,
        });
        tracing::info!("Lazily initialized Physarum GPU compute buffers");
        true
    }

    /// Lazily allocates ParticleVortex GPU buffers & pipelines on first activation.
    /// Returns `true` if newly initialized this call.
    pub fn ensure_vortex_initialized(&mut self, device: &Device) -> bool {
        if self.vortex.is_some() {
            return false;
        }
        let mut rng = 0x7027_EA41u32;
        let mut particles = Vec::with_capacity(MAX_VORTEX_PARTICLES as usize);
        for _ in 0..MAX_VORTEX_PARTICLES {
            let px = lcg_next(&mut rng);
            let py = lcg_next(&mut rng);
            particles.push(VortexParticle {
                pos: [px, py],
                vel: [
                    (lcg_next(&mut rng) - 0.5) * 0.08,
                    (lcg_next(&mut rng) - 0.5) * 0.08,
                ],
                life: 0.25 + lcg_next(&mut rng) * 0.95,
                energy: 0.2,
                seed: lcg_next(&mut rng),
                _pad: 0.0,
            });
        }
        let particles_buf = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Vortex Particles Storage"),
            contents: bytemuck::cast_slice(&particles),
            usage: BufferUsages::STORAGE,
        });
        drop(particles);

        let deposit_size = (SIM_WIDTH as u64) * (SIM_HEIGHT as u64) * 4;
        let deposit_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Vortex Deposit Atomic"),
            size: deposit_size,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let trail = PingPongTexture::new(device, SIM_WIDTH, SIM_HEIGHT, "Vortex Trail");

        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("particle_vortex.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/particle_vortex.wgsl").into()),
        });
        let particles_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Vortex Particles Compute"),
            layout: Some(&self.sim_compute_pl),
            module: &module,
            entry_point: Some("cs_particles"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let fade_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Vortex Trail Fade Compute"),
            layout: Some(&self.sim_compute_pl),
            module: &module,
            entry_point: Some("cs_trail_fade"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let offscreen_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.offscreen_format,
            "Vortex Offscreen",
        );
        let direct_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.direct_surface_format,
            "Vortex Direct Surface",
        );
        let overlay_pipelines = [
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                0,
                "Vortex Overlay Additive",
            ),
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                1,
                "Vortex Overlay Screen",
            ),
            make_sim_overlay_pipeline(
                device,
                &self.sim_render_pl,
                &module,
                self.offscreen_format,
                2,
                "Vortex Overlay Alpha",
            ),
        ];
        let snapshot_pipeline = make_sim_render_pipeline(
            device,
            &self.sim_render_pl,
            &module,
            self.snapshot_format,
            "Vortex Snapshot",
        );

        let compute_g0_bgs = [
            [
                self.create_sim_g0_bg_views(
                    device,
                    &self.vortex_shader_uniform_buf,
                    &self.vortex_interaction_buf,
                    &trail.views[0],
                    &self.obstacles.views[0],
                    "Vortex Compute G0 [0][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    &self.vortex_shader_uniform_buf,
                    &self.vortex_interaction_buf,
                    &trail.views[0],
                    &self.obstacles.views[1],
                    "Vortex Compute G0 [0][1]",
                ),
            ],
            [
                self.create_sim_g0_bg_views(
                    device,
                    &self.vortex_shader_uniform_buf,
                    &self.vortex_interaction_buf,
                    &trail.views[1],
                    &self.obstacles.views[0],
                    "Vortex Compute G0 [1][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    &self.vortex_shader_uniform_buf,
                    &self.vortex_interaction_buf,
                    &trail.views[1],
                    &self.obstacles.views[1],
                    "Vortex Compute G0 [1][1]",
                ),
            ],
        ];
        let compute_g1_bgs = [
            self.create_sim_g1_bg(
                device,
                &particles_buf,
                &deposit_buf,
                &trail.views[1],
                "Vortex Compute G1 [0]",
            ),
            self.create_sim_g1_bg(
                device,
                &particles_buf,
                &deposit_buf,
                &trail.views[0],
                "Vortex Compute G1 [1]",
            ),
        ];

        self.vortex = Some(VortexGpu {
            _particles_buf: particles_buf,
            _deposit_buf: deposit_buf,
            trail,
            compute_g0_bgs,
            compute_g1_bgs,
            particles_pipeline,
            fade_pipeline,
            offscreen_pipeline,
            direct_pipeline,
            overlay_pipelines,
            snapshot_pipeline,
        });
        tracing::info!("Lazily initialized ParticleVortex GPU compute buffers");
        true
    }

    #[inline]
    pub fn obstacles_front(&self) -> usize {
        self.obstacles.front
    }

    #[inline]
    pub fn physarum_front(&self) -> usize {
        self.physarum.as_ref().map(|p| p.trail.front).unwrap_or(0)
    }

    #[inline]
    pub fn vortex_front(&self) -> usize {
        self.vortex.as_ref().map(|v| v.trail.front).unwrap_or(0)
    }

    pub fn create_fragment_interact_bgs(
        &self,
        device: &Device,
        interact_buf: &Buffer,
    ) -> [BindGroup; 2] {
        let make = |obs_idx: usize| {
            device.create_bind_group(&BindGroupDescriptor {
                label: Some("Fragment Interact Cached BG"),
                layout: &self.fragment_interact_bgl,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: interact_buf.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(&self.lin_sampler),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(&self.obstacles.views[obs_idx]),
                    },
                ],
            })
        };
        [make(0), make(1)]
    }

    pub fn create_physarum_render_bgs(
        &self,
        device: &Device,
        uniform_buf: &Buffer,
        interact_buf: &Buffer,
    ) -> Option<[[BindGroup; 2]; 2]> {
        let p = self.physarum.as_ref()?;
        Some([
            [
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &p.trail.views[0],
                    &self.obstacles.views[0],
                    "Physarum Render BG [0][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &p.trail.views[0],
                    &self.obstacles.views[1],
                    "Physarum Render BG [0][1]",
                ),
            ],
            [
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &p.trail.views[1],
                    &self.obstacles.views[0],
                    "Physarum Render BG [1][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &p.trail.views[1],
                    &self.obstacles.views[1],
                    "Physarum Render BG [1][1]",
                ),
            ],
        ])
    }

    pub fn create_vortex_render_bgs(
        &self,
        device: &Device,
        uniform_buf: &Buffer,
        interact_buf: &Buffer,
    ) -> Option<[[BindGroup; 2]; 2]> {
        let v = self.vortex.as_ref()?;
        Some([
            [
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &v.trail.views[0],
                    &self.obstacles.views[0],
                    "Vortex Render BG [0][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &v.trail.views[0],
                    &self.obstacles.views[1],
                    "Vortex Render BG [0][1]",
                ),
            ],
            [
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &v.trail.views[1],
                    &self.obstacles.views[0],
                    "Vortex Render BG [1][0]",
                ),
                self.create_sim_g0_bg_views(
                    device,
                    uniform_buf,
                    interact_buf,
                    &v.trail.views[1],
                    &self.obstacles.views[1],
                    "Vortex Render BG [1][1]",
                ),
            ],
        ])
    }

    pub fn create_fragment_interact_bg(&self, device: &Device) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("Fragment Interact BG"),
            layout: &self.fragment_interact_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: self.interaction_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.lin_sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(self.obstacles.read_view()),
                },
            ],
        })
    }

    pub fn create_physarum_render_bg(&self, device: &Device, uniform_buf: &Buffer) -> Option<BindGroup> {
        let p = self.physarum.as_ref()?;
        Some(self.create_sim_g0_bg_views(
            device,
            uniform_buf,
            &self.interaction_buf,
            p.trail.read_view(),
            self.obstacles.read_view(),
            "Physarum Render BG",
        ))
    }

    pub fn create_vortex_render_bg(&self, device: &Device, uniform_buf: &Buffer) -> Option<BindGroup> {
        let v = self.vortex.as_ref()?;
        Some(self.create_sim_g0_bg_views(
            device,
            uniform_buf,
            &self.vortex_interaction_buf,
            v.trail.read_view(),
            self.obstacles.read_view(),
            "Vortex Render BG",
        ))
    }

    fn create_sim_g0_bg_views(
        &self,
        device: &Device,
        uniform_buf: &Buffer,
        interact_buf: &Buffer,
        trail_view: &TextureView,
        obs_view: &TextureView,
        label: &str,
    ) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout: &self.sim_g0_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: interact_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&self.lin_sampler),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(trail_view),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::TextureView(obs_view),
                },
            ],
        })
    }

    fn create_sim_g1_bg(
        &self,
        device: &Device,
        agents_buf: &Buffer,
        deposit_buf: &Buffer,
        write_view: &TextureView,
        label: &str,
    ) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout: &self.sim_g1_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: agents_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: deposit_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(write_view),
                },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_simulations(
        &mut self,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        physarum_uniforms: Option<&ShaderUniforms>,
        vortex_uniforms: Option<&ShaderUniforms>,
        brush_uv: [f32; 2],
        active_brush_monitor: Option<usize>,
        brush_mode: u32,
        brush_size: f32,
        sim_density: f32,
        overlay_opacity: f32,
        vortex_force: f32,
        paint_flags: u32,
        dt_sec: f32,
        time_sec: f32,
        run_physarum: bool,
        run_vortex: bool,
    ) {
        let do_brush = (paint_flags & 6) != 0;
        let do_physarum = run_physarum && self.physarum.is_some();
        let do_vortex = run_vortex && self.vortex.is_some();

        if !do_brush && !do_physarum && !do_vortex {
            self.prev_brush_uv = brush_uv;
            self.prev_brush_monitor = active_brush_monitor;
            return;
        }

        // Prevent cross-monitor diagonal obstacle streaks when cursor hops between displays.
        let prev_uv = if (paint_flags & 2) != 0 && self.prev_brush_monitor == active_brush_monitor {
            self.prev_brush_uv
        } else {
            brush_uv
        };
        let physarum_count =
            ((250_000.0 * sim_density).clamp(125_000.0, MAX_PHYSARUM_AGENTS as f32)) as u32;
        let vortex_count =
            ((150_000.0 * sim_density).clamp(75_000.0, MAX_VORTEX_PARTICLES as f32)) as u32;

        let mut interact = InteractionUniforms {
            brush_uv,
            prev_brush_uv: prev_uv,
            brush_mode,
            paint_flags,
            brush_size: brush_size.clamp(0.02, 0.18),
            sim_density: sim_density.clamp(0.5, 2.0),
            dt_sec: dt_sec.clamp(0.004, 0.033),
            time: time_sec,
            sim_width: SIM_WIDTH,
            sim_height: SIM_HEIGHT,
            active_count: physarum_count,
            overlay_opacity: overlay_opacity.clamp(0.0, 1.0),
            vortex_force: vortex_force.clamp(0.1, 3.0),
            _pad2: 0,
        };

        if do_brush || do_physarum {
            queue.write_buffer(&self.interaction_buf, 0, bytemuck::bytes_of(&interact));
        }
        if do_physarum {
            if let Some(u) = physarum_uniforms {
                queue.write_buffer(&self.sim_shader_uniform_buf, 0, bytemuck::bytes_of(u));
            }
        }
        if do_vortex {
            if let Some(u) = vortex_uniforms {
                queue.write_buffer(&self.vortex_shader_uniform_buf, 0, bytemuck::bytes_of(u));
            }
        }

        // Pass 0: Obstacle brush / ClearCanvas compute pass (only when active).
        if do_brush {
            let brush_bg = &self.brush_bgs[self.obstacles.front];
            {
                let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("Canvas Brush Pass"),
                    timestamp_writes: None,
                });
                cpass.set_pipeline(&self.brush_pipeline);
                cpass.set_bind_group(0, brush_bg, &[]);
                cpass.dispatch_workgroups(SIM_WIDTH.div_ceil(8), SIM_HEIGHT.div_ceil(8), 1);
            }
            self.obstacles.swap();
        }
        self.prev_brush_uv = brush_uv;
        self.prev_brush_monitor = active_brush_monitor;

        let obs_front = self.obstacles.front;

        // Pass 1: Physarum Slime Mold simulation (agents + diffusion).
        if do_physarum {
            if let Some(ref mut p) = self.physarum {
                let p_front = p.trail.front;
                let g0 = &p.compute_g0_bgs[p_front][obs_front];
                let g1 = &p.compute_g1_bgs[p_front];
                {
                    let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                        label: Some("Physarum Agents Pass"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&p.agents_pipeline);
                    cpass.set_bind_group(0, g0, &[]);
                    cpass.set_bind_group(1, g1, &[]);
                    cpass.dispatch_workgroups(physarum_count.div_ceil(256), 1, 1);
                }
                {
                    let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                        label: Some("Physarum Diffuse Pass"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&p.diffuse_pipeline);
                    cpass.set_bind_group(0, g0, &[]);
                    cpass.set_bind_group(1, g1, &[]);
                    cpass.dispatch_workgroups(SIM_WIDTH.div_ceil(8), SIM_HEIGHT.div_ceil(8), 1);
                }
                p.trail.swap();
            }
        }

        // Pass 2: Particle Vortex simulation (curl-noise particles + trail fade).
        if do_vortex {
            interact.active_count = vortex_count;
            queue.write_buffer(
                &self.vortex_interaction_buf,
                0,
                bytemuck::bytes_of(&interact),
            );
            if let Some(ref mut v) = self.vortex {
                let v_front = v.trail.front;
                let g0 = &v.compute_g0_bgs[v_front][obs_front];
                let g1 = &v.compute_g1_bgs[v_front];
                {
                    let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                        label: Some("Vortex Particles Pass"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&v.particles_pipeline);
                    cpass.set_bind_group(0, g0, &[]);
                    cpass.set_bind_group(1, g1, &[]);
                    cpass.dispatch_workgroups(vortex_count.div_ceil(256), 1, 1);
                }
                {
                    let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                        label: Some("Vortex Fade Pass"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&v.fade_pipeline);
                    cpass.set_bind_group(0, g0, &[]);
                    cpass.set_bind_group(1, g1, &[]);
                    cpass.dispatch_workgroups(SIM_WIDTH.div_ceil(8), SIM_HEIGHT.div_ceil(8), 1);
                }
                v.trail.swap();
            }
        }
    }
}

fn make_sim_render_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    module: &wgpu::ShaderModule,
    format: TextureFormat,
    label: &str,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        fragment: Some(FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: Some(BlendState::REPLACE),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn make_sim_overlay_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    module: &wgpu::ShaderModule,
    format: TextureFormat,
    blend_mode: usize,
    label: &str,
) -> RenderPipeline {
    let blend = match blend_mode {
        // Additive: src.rgb + dst.rgb
        0 => BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        // Screen (premultiplied): src.rgb + dst.rgb * (1 - src.rgb)
        1 => BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        // Alpha (premultiplied): src.rgb + dst.rgb * (1 - src.a)
        _ => BlendState::PREMULTIPLIED_ALPHA_BLENDING,
    };

    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        fragment: Some(FragmentState {
            module,
            entry_point: Some("fs_overlay"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
