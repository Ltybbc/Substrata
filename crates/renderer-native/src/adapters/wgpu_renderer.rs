//! `wgpu` 31 DirectX 12 multi-monitor renderer + video wallpaper compositor + offscreen PNG snapshotter.

use crate::adapters::compute_sim::ComputeSimEngine;
use crate::adapters::custom_shader::{
    CustomShaderLayouts, CustomShaderManager, CustomShaderPipelines, FULLSCREEN_VS_WGSL,
};
use crate::adapters::hud_rasterizer::{
    build_brush_controls_key, build_clock_card_key, build_interactive_toggle_key,
    build_mood_wave_key, build_now_playing_expanded_key, build_now_playing_key,
    build_scene_badge_key, build_system_monitor_key, format_clock_strings,
    rasterize_brush_controls_card, rasterize_clock_card, rasterize_interactive_toggle_card,
    rasterize_mood_wave_card, rasterize_now_playing_card, rasterize_now_playing_expanded_card,
    rasterize_scene_badge_card, rasterize_system_monitor_card,
};
use crate::adapters::mf_video_decoder::VideoDecoderHandle;
use crate::adapters::shader_watcher::ShaderWatchEvent;
use crate::adapters::system_metrics::SystemMetricsSampler;
use crate::adapters::win32_display::PointerInputState;
use crate::adapters::win32_window::Win32RenderWindow;
use crate::domain::hud::{
    compute_widget_rect_uv, widget_visible_on_monitor, HudHoverTarget, HudOverlayUniforms,
    HudWidgetId, HUD_BRUSH_BASE_H, HUD_BRUSH_BASE_W, HUD_CLOCK_BASE_H, HUD_CLOCK_BASE_W,
    HUD_MOOD_WAVE_BASE_H, HUD_MOOD_WAVE_BASE_W, HUD_NOW_PLAYING_BASE_H, HUD_NOW_PLAYING_BASE_W,
    HUD_NOW_PLAYING_EXPANDED_H, HUD_NOW_PLAYING_EXPANDED_W, HUD_SCENE_BASE_H, HUD_SCENE_BASE_W,
    HUD_SPECTRUM_BASE_H, HUD_SPECTRUM_BASE_W, HUD_SYSTEM_BASE_H, HUD_SYSTEM_BASE_W,
    HUD_TOGGLE_BASE_H, HUD_TOGGLE_BASE_W,
};
use crate::domain::scene::{
    InteractionUniforms, MonitorResolvedScene, PostFxUniforms, SceneState, ShaderUniforms,
    ShadertoyUniforms, VideoUniforms,
};
use shared_protocol::topology::{cursor_to_brush_uv, cursor_to_sim_brush_uv};
use crate::ports::VideoPixelFormat;
use anyhow::{anyhow, Context};
use chrono::{DateTime, Local, Timelike};
use shared_protocol::config::{MonitorMode, OverlaySimKind, ShaderId, VideoSceneConfig};
use shared_protocol::ipc::CustomShaderDiagnostic;
use shared_protocol::shm::{SPECTRUM_BANDS, WAVEFORM_SAMPLES};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use wgpu::{
    Adapter, AddressMode, Backends, BindGroup, BindGroupDescriptor, BindGroupEntry,
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendState, Buffer, BufferBindingType, BufferDescriptor, BufferUsages, Color,
    ColorTargetState, ColorWrites, CommandEncoderDescriptor, CurrentSurfaceTexture, Device,
    DeviceDescriptor, Extent3d, Features, FilterMode, FragmentState, Instance, InstanceDescriptor,
    Limits, LoadOp, MultisampleState, Operations, Origin3d, PipelineCompilationOptions,
    PipelineLayout, PipelineLayoutDescriptor, PowerPreference, PresentMode, PrimitiveState, Queue,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    RequestAdapterOptions, Sampler, SamplerBindingType, SamplerDescriptor, ShaderModule,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, Surface, SurfaceConfiguration,
    SurfaceTargetUnsafe, TexelCopyBufferInfo, TexelCopyBufferLayout, TexelCopyTextureInfo,
    Texture, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension, VertexState,
};

const SCENE_OFFSCREEN_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// Returns `true` when the overlay particle layer is enabled, visible, and targets `monitor_index`.
#[inline]
pub(crate) fn overlay_active_for_monitor(scene: &SceneState, monitor_index: usize) -> bool {
    scene.overlay_layer.overlay_sim != OverlaySimKind::None
        && scene
            .overlay_layer
            .target_monitor
            .map_or(true, |idx| idx == monitor_index)
        && scene.modulated.overlay_opacity > 0.005
}

/// Returns `true` when `monitor_index` can render directly to the swapchain, bypassing both
/// the `Rgba16Float` offscreen render target and the `post_fx.wgsl` pass.
pub(crate) fn is_post_fx_identity(scene: &SceneState, monitor_index: usize) -> bool {
    if overlay_active_for_monitor(scene, monitor_index) {
        return false;
    }
    if scene.post_fx.render_scale < 0.999 || scene.post_fx.fsr_sharpening {
        return false;
    }
    if !scene.post_fx.enabled {
        return true;
    }
    scene.modulated.bloom_strength.abs() < 1e-4
        && scene.modulated.chromatic_aberration.abs() < 1e-4
        && scene.post_fx.vignette.abs() < 1e-4
        && scene.post_fx.film_grain.abs() < 1e-4
        && scene.modulated.hue_shift_deg.abs() < 1e-3
        && (scene.post_fx.saturation - 1.0).abs() < 1e-4
}

#[inline]
fn hash_hud_static_uniforms(u: &HudOverlayUniforms) -> u64 {
    let mut h = DefaultHasher::new();
    for v in u.rect_uv {
        v.to_bits().hash(&mut h);
    }
    for v in u.accent_primary {
        v.to_bits().hash(&mut h);
    }
    for v in u.accent_secondary {
        v.to_bits().hash(&mut h);
    }
    u.opacity.to_bits().hash(&mut h);
    u.mode.hash(&mut h);
    u.bar_count.hash(&mut h);
    h.finish()
}

struct MonitorSurfaceGpu {
    // SAFETY: `surface` (DXGI swapchain) must be dropped strictly before `window` (`DestroyWindow`).
    surface: Surface<'static>,
    window: Win32RenderWindow,
    config: SurfaceConfiguration,
    uniform_buf: Buffer,
    bind_group: BindGroup,
    video_uniform_buf: Buffer,
    dummy_video_bg: BindGroup,
    cached_video_bg: Option<(String, u64, BindGroup)>,
    interact_buf: Buffer,
    frag_interact_bgs: [BindGroup; 2],
    physarum_render_bgs: Option<[[BindGroup; 2]; 2]>,
    vortex_render_bgs: Option<[[BindGroup; 2]; 2]>,
    _offscreen_tex: Texture,
    offscreen_view: TextureView,
    offscreen_extent: (u32, u32),
    bloom_tex: Texture,
    bloom_view: TextureView,
    bloom_extent: (u32, u32),
    bloom_input_bg: BindGroup,
    post_fx_buf: Buffer,
    post_fx_bg: BindGroup,
    shadertoy_buf: Buffer,
    shadertoy_bg: BindGroup,
    hud_clock_buf: Buffer,
    hud_clock_bg: BindGroup,
    hud_np_buf: Buffer,
    hud_np_bg: BindGroup,
    hud_np_expanded_bg: BindGroup,
    hud_spec_buf: Buffer,
    hud_spec_bg: BindGroup,
    hud_sys_buf: Buffer,
    hud_sys_bg: BindGroup,
    hud_scene_buf: Buffer,
    hud_scene_bg: BindGroup,
    hud_brush_buf: Buffer,
    hud_brush_bg: BindGroup,
    hud_toggle_buf: Buffer,
    hud_toggle_bg: BindGroup,
    hud_mood_wave_buf: Buffer,
    hud_mood_wave_bg: BindGroup,
    // Dirty hashes for Mode 0 static HUD cards: [Clock, NowPlaying, System, Scene, Brush, Toggle].
    hud_uniform_hashes: [Option<u64>; 6],
    consecutive_lost: u32,
}

struct HudTextureSlot {
    _tex: Texture,
    view: TextureView,
    width: u32,
    height: u32,
    last_key: Option<u64>,
}

struct VideoGpuSlot {
    decoder: VideoDecoderHandle,
    tex_primary: Texture,
    view_primary: TextureView,
    tex_uv: Option<Texture>,
    view_uv: Option<TextureView>,
    width: u32,
    height: u32,
    format: VideoPixelFormat,
    texture_gen: u64,
    last_sequence: u64,
    failed_once: bool,
}

pub struct WgpuRenderer {
    // Declare dependent GPU/window resources strictly before `compute_sim`, `queue`, `device`,
    // `adapter`, and `instance` so Rust drops them in reverse-construction order.
    video_slots: HashMap<String, VideoGpuSlot>,
    monitors: Vec<MonitorSurfaceGpu>,
    hud_clock_tex: HudTextureSlot,
    hud_np_tex: HudTextureSlot,
    hud_np_expanded_tex: HudTextureSlot,
    hud_sys_tex: HudTextureSlot,
    hud_scene_tex: HudTextureSlot,
    hud_brush_tex: HudTextureSlot,
    hud_toggle_tex: HudTextureSlot,
    hud_mood_wave_tex: HudTextureSlot,
    hud_bind_group_layout: BindGroupLayout,
    hud_pipeline: RenderPipeline,
    compute_sim: ComputeSimEngine,
    aurora_surface_pipeline: RenderPipeline,
    bio_surface_pipeline: RenderPipeline,
    video_surface_pipeline: RenderPipeline,
    aurora_direct_pipeline: RenderPipeline,
    bio_direct_pipeline: RenderPipeline,
    video_direct_pipeline: RenderPipeline,
    post_fx_bind_group_layout: BindGroupLayout,
    post_fx_pipeline: RenderPipeline,
    bloom_bind_group_layout: BindGroupLayout,
    bloom_pipeline: RenderPipeline,
    aurora_snapshot_pipeline: RenderPipeline,
    bio_snapshot_pipeline: RenderPipeline,
    video_snapshot_pipeline: RenderPipeline,
    custom_wgsl_pl: PipelineLayout,
    custom_glsl_pl: PipelineLayout,
    custom_channel_bgl: BindGroupLayout,
    fullscreen_vs_mod: ShaderModule,
    ichannel0_tex: Texture,
    ichannel0_view: TextureView,
    ichannel0_sampler: Sampler,
    ichannel0_staging: [u8; 512 * 2],
    custom_shaders: CustomShaderManager,
    frame_counter: i32,
    bind_group_layout: BindGroupLayout,
    video_bind_group_layout: BindGroupLayout,
    video_sampler: Sampler,
    _dummy_primary_tex: Texture,
    dummy_primary_view: TextureView,
    _dummy_uv_tex: Texture,
    dummy_uv_view: TextureView,
    surface_format: TextureFormat,
    clip_recorder: Option<crate::adapters::mf_clip_recorder::ClipRecorder>,
    clip_readback_ring: [Option<(Buffer, u32, u32, u32, std::sync::Arc<std::sync::atomic::AtomicBool>)>; 3],
    clip_ring_cursor: usize,
    clip_last_capture: Instant,
    clip_pending_result: Option<(Option<String>, Option<String>)>,
    clear_canvas_requested: bool,
    next_video_texture_gen: u64,
    sys_metrics: SystemMetricsSampler,
    hwnd_cache: Vec<windows::Win32::Foundation::HWND>,
    cached_local_now: DateTime<Local>,
    cached_local_now_at: Instant,
    device_lost: Arc<AtomicBool>,
    queue: Queue,
    device: Device,
    adapter: Adapter,
    instance: Instance,
}

impl WgpuRenderer {
    /// Initializes DX12 `wgpu` device, compiles all WGSL shaders, loads custom shaders,
    /// and configures all monitor surfaces.
    pub fn new(windows: Vec<Win32RenderWindow>, shaders_dir: PathBuf) -> anyhow::Result<Self> {
        if windows.is_empty() {
            return Err(anyhow!("No monitor windows provided to WgpuRenderer"));
        }

        let mut desc = InstanceDescriptor::new_without_display_handle();
        desc.backends = Backends::DX12;
        let instance = Instance::new(desc);

        let mut surfaces = Vec::with_capacity(windows.len());
        for win in &windows {
            let raw_window = win.raw_window_handle()?;
            let raw_display = win.raw_display_handle();
            // SAFETY: `win` outlives the surface and owns a valid Win32 HWND.
            let surface = unsafe {
                instance.create_surface_unsafe(SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(raw_display),
                    raw_window_handle: raw_window,
                })
            }
            .context("Failed to create wgpu surface from HWND")?;
            surfaces.push(surface);
        }

        let adapter: Adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::LowPower,
            compatible_surface: surfaces.first(),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .context("Failed to find DX12 wgpu adapter")?;

        let adapter_info = adapter.get_info();
        info!(
            adapter = %adapter_info.name,
            backend = ?adapter_info.backend,
            "Initialized wgpu GPU adapter"
        );

        let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
            label: Some("Substrata DX12 Device"),
            required_features: Features::empty(),
            required_limits: Limits::default(),
            ..Default::default()
        }))
        .context("Failed to request wgpu device")?;

        let device_lost = Arc::new(AtomicBool::new(false));
        let lost_flag = Arc::clone(&device_lost);
        device.set_device_lost_callback(move |reason, msg| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                error!(
                    ?reason,
                    %msg,
                    "wgpu DX12 device lost (TDR); triggering clean exit for supervisor restart"
                );
                lost_flag.store(true, Ordering::Release);
            }
        });

        let caps = surfaces[0].get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == TextureFormat::Bgra8Unorm || *f == TextureFormat::Rgba8Unorm)
            .unwrap_or(caps.formats[0]);

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("ShaderUniforms BGL"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let video_bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("VideoWallpaper BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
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
                BindGroupLayoutEntry {
                    binding: 3,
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

        let video_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Video Linear Sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });

        let dummy_primary_tex = create_video_texture(&device, 1, 1, TextureFormat::Bgra8Unorm, "Dummy Video Primary");
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &dummy_primary_tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &[0u8, 0, 0, 255],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let dummy_primary_view = dummy_primary_tex.create_view(&TextureViewDescriptor::default());

        let dummy_uv_tex = create_video_texture(&device, 1, 1, TextureFormat::Rg8Unorm, "Dummy Video UV");
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &dummy_uv_tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &[128u8, 128],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2),
                rows_per_image: Some(1),
            },
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let dummy_uv_view = dummy_uv_tex.create_view(&TextureViewDescriptor::default());

        let snapshot_format = TextureFormat::Rgba8Unorm;
        let compute_sim = ComputeSimEngine::new(
            &device,
            SCENE_OFFSCREEN_FORMAT,
            surface_format,
            snapshot_format,
        );

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Substrata Pipeline Layout"),
            bind_group_layouts: &[
                Some(&bind_group_layout),
                Some(&compute_sim.fragment_interact_bgl),
            ],
            immediate_size: 0,
        });

        let video_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Substrata Video Pipeline Layout"),
            bind_group_layouts: &[Some(&video_bind_group_layout)],
            immediate_size: 0,
        });

        let aurora_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("aurora_flow.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/aurora_flow.wgsl").into()),
        });
        let bio_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("bioluminescent_field.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/bioluminescent_field.wgsl").into()),
        });
        let video_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("video_wallpaper.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/video_wallpaper.wgsl").into()),
        });

        let aurora_surface_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &aurora_mod, SCENE_OFFSCREEN_FORMAT, "Aurora Surface");
        let bio_surface_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &bio_mod, SCENE_OFFSCREEN_FORMAT, "Bio Surface");
        let video_surface_pipeline =
            create_fullscreen_pipeline(&device, &video_pipeline_layout, &video_mod, SCENE_OFFSCREEN_FORMAT, "Video Surface");
        let aurora_direct_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &aurora_mod, surface_format, "Aurora Direct Surface");
        let bio_direct_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &bio_mod, surface_format, "Bio Direct Surface");
        let video_direct_pipeline =
            create_fullscreen_pipeline(&device, &video_pipeline_layout, &video_mod, surface_format, "Video Direct Surface");

        let bloom_bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("BloomThreshold BGL"),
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
        let post_fx_bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("PostFX BGL"),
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
                BindGroupLayoutEntry {
                    binding: 3,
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
        let bloom_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Substrata Bloom Threshold Pipeline Layout"),
            bind_group_layouts: &[Some(&bloom_bind_group_layout)],
            immediate_size: 0,
        });
        let post_fx_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Substrata PostFX Pipeline Layout"),
            bind_group_layouts: &[Some(&post_fx_bind_group_layout)],
            immediate_size: 0,
        });
        let post_fx_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("post_fx.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/post_fx.wgsl").into()),
        });
        let post_fx_pipeline =
            create_fullscreen_pipeline(&device, &post_fx_pl, &post_fx_mod, surface_format, "PostFX Surface");
        let bloom_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Substrata Half-Res Bloom Pipeline"),
            layout: Some(&bloom_pl),
            vertex: VertexState {
                module: &post_fx_mod,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &post_fx_mod,
                entry_point: Some("fs_bloom_threshold"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: SCENE_OFFSCREEN_FORMAT,
                    blend: Some(BlendState::REPLACE),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let aurora_snapshot_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &aurora_mod, snapshot_format, "Aurora Snapshot");
        let bio_snapshot_pipeline =
            create_fullscreen_pipeline(&device, &pipeline_layout, &bio_mod, snapshot_format, "Bio Snapshot");
        let video_snapshot_pipeline =
            create_fullscreen_pipeline(&device, &video_pipeline_layout, &video_mod, snapshot_format, "Video Snapshot");

        let hud_bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("HudOverlay BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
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
        let hud_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Substrata HUD Pipeline Layout"),
            bind_group_layouts: &[Some(&hud_bind_group_layout)],
            immediate_size: 0,
        });
        let hud_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("hud_overlay.wgsl"),
            source: ShaderSource::Wgsl(include_str!("../shaders/hud_overlay.wgsl").into()),
        });
        let hud_pipeline = create_alpha_overlay_pipeline(
            &device,
            &hud_pipeline_layout,
            &hud_mod,
            surface_format,
            "HUD Overlay Pipeline",
        );

        let hud_clock_tex = create_hud_texture_slot(&device, HUD_CLOCK_BASE_W, HUD_CLOCK_BASE_H, "HUD Clock Tex");
        let hud_np_tex = create_hud_texture_slot(&device, HUD_NOW_PLAYING_BASE_W, HUD_NOW_PLAYING_BASE_H, "HUD NowPlaying Tex");
        let hud_np_expanded_tex = create_hud_texture_slot(&device, HUD_NOW_PLAYING_EXPANDED_W, HUD_NOW_PLAYING_EXPANDED_H, "HUD NowPlaying Expanded Tex");
        let hud_sys_tex = create_hud_texture_slot(&device, HUD_SYSTEM_BASE_W, HUD_SYSTEM_BASE_H, "HUD System Tex");
        let hud_scene_tex = create_hud_texture_slot(&device, HUD_SCENE_BASE_W, HUD_SCENE_BASE_H, "HUD Scene Tex");
        let hud_brush_tex = create_hud_texture_slot(&device, HUD_BRUSH_BASE_W, HUD_BRUSH_BASE_H, "HUD Brush Tex");
        let hud_toggle_tex = create_hud_texture_slot(&device, HUD_TOGGLE_BASE_W, HUD_TOGGLE_BASE_H, "HUD Toggle Tex");
        let hud_mood_wave_tex = create_hud_texture_slot(&device, HUD_MOOD_WAVE_BASE_W, HUD_MOOD_WAVE_BASE_H, "HUD MoodWave Tex");

        // Custom shader resources: 512x2 R8Unorm iChannel0 (row 0 = FFT spectrum, row 1 = waveform).
        let ichannel0_tex = create_video_texture(
            &device,
            512,
            2,
            TextureFormat::R8Unorm,
            "Custom Shader iChannel0",
        );
        let ichannel0_view = ichannel0_tex.create_view(&TextureViewDescriptor::default());
        let ichannel0_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Custom Shader iChannel0 Sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let mut ichannel0_staging = [0u8; 512 * 2];
        ichannel0_staging[512..].fill(128);
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &ichannel0_tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &ichannel0_staging,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(512),
                rows_per_image: Some(2),
            },
            Extent3d {
                width: 512,
                height: 2,
                depth_or_array_layers: 1,
            },
        );

        let custom_channel_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Custom Shader Channel BGL"),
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
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let custom_wgsl_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Custom WGSL Pipeline Layout"),
            bind_group_layouts: &[
                Some(&bind_group_layout),
                Some(&compute_sim.fragment_interact_bgl),
                Some(&custom_channel_bgl),
            ],
            immediate_size: 0,
        });
        let custom_glsl_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Custom GLSL Pipeline Layout"),
            bind_group_layouts: &[Some(&custom_channel_bgl)],
            immediate_size: 0,
        });
        let fullscreen_vs_mod = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("custom_fullscreen_vs.wgsl"),
            source: ShaderSource::Wgsl(FULLSCREEN_VS_WGSL.into()),
        });

        let mut custom_shaders = CustomShaderManager::new(shaders_dir);
        custom_shaders.reload_all(
            &device,
            &CustomShaderLayouts {
                wgsl_pipeline_layout: &custom_wgsl_pl,
                glsl_pipeline_layout: &custom_glsl_pl,
                fullscreen_vs_module: &fullscreen_vs_mod,
                offscreen_format: SCENE_OFFSCREEN_FORMAT,
                surface_format,
                snapshot_format,
            },
        );

        let mut renderer = Self {
            video_slots: HashMap::new(),
            monitors: Vec::with_capacity(windows.len()),
            hud_clock_tex,
            hud_np_tex,
            hud_np_expanded_tex,
            hud_sys_tex,
            hud_scene_tex,
            hud_brush_tex,
            hud_toggle_tex,
            hud_mood_wave_tex,
            hud_bind_group_layout,
            hud_pipeline,
            compute_sim,
            aurora_surface_pipeline,
            bio_surface_pipeline,
            video_surface_pipeline,
            aurora_direct_pipeline,
            bio_direct_pipeline,
            video_direct_pipeline,
            post_fx_bind_group_layout,
            post_fx_pipeline,
            bloom_bind_group_layout,
            bloom_pipeline,
            aurora_snapshot_pipeline,
            bio_snapshot_pipeline,
            video_snapshot_pipeline,
            custom_wgsl_pl,
            custom_glsl_pl,
            custom_channel_bgl,
            fullscreen_vs_mod,
            ichannel0_tex,
            ichannel0_view,
            ichannel0_sampler,
            ichannel0_staging,
            custom_shaders,
            frame_counter: 0,
            bind_group_layout,
            video_bind_group_layout,
            video_sampler,
            _dummy_primary_tex: dummy_primary_tex,
            dummy_primary_view,
            _dummy_uv_tex: dummy_uv_tex,
            dummy_uv_view,
            surface_format,
            clip_recorder: None,
            clip_readback_ring: [None, None, None],
            clip_ring_cursor: 0,
            clip_last_capture: Instant::now(),
            clip_pending_result: None,
            clear_canvas_requested: false,
            next_video_texture_gen: 1,
            sys_metrics: SystemMetricsSampler::new(),
            hwnd_cache: Vec::with_capacity(windows.len()),
            cached_local_now: Local::now(),
            cached_local_now_at: Instant::now() - Duration::from_secs(1),
            device_lost,
            queue,
            device,
            adapter,
            instance,
        };

        for (win, surface) in windows.into_iter().zip(surfaces.into_iter()) {
            let gpu = renderer.build_monitor_surface_gpu(win, surface)?;
            renderer.monitors.push(gpu);
        }
        renderer.hwnd_cache = renderer.monitors.iter().map(|m| m.window.hwnd).collect();

        Ok(renderer)
    }

    pub fn is_device_lost(&self) -> bool {
        self.device_lost.load(Ordering::Acquire)
    }

    /// Drops existing monitor swapchains before creating new Win32 windows and reconfiguring
    /// DX12 surfaces (used on display changes, DPI changes, and Explorer `TaskbarCreated`).
    pub fn reconfigure_monitors<F>(&mut self, build_windows: F) -> anyhow::Result<()>
    where
        F: FnOnce() -> anyhow::Result<Vec<Win32RenderWindow>>,
    {
        // Drop old surfaces and windows first so old WorkerW children detach cleanly.
        self.monitors.clear();

        let windows = build_windows()?;
        if windows.is_empty() {
            return Err(anyhow!("No monitor windows returned during reconfigure"));
        }

        let mut rebuilt = Vec::with_capacity(windows.len());
        for win in windows {
            let raw_window = win.raw_window_handle()?;
            let raw_display = win.raw_display_handle();
            // SAFETY: `win` outlives the surface and is stored after `surface` in `MonitorSurfaceGpu`.
            let surface = unsafe {
                self.instance
                    .create_surface_unsafe(SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: Some(raw_display),
                        raw_window_handle: raw_window,
                    })
            }
            .context("Failed to create wgpu surface during reconfigure")?;
            rebuilt.push(self.build_monitor_surface_gpu(win, surface)?);
        }
        self.monitors = rebuilt;
        self.hwnd_cache = self.monitors.iter().map(|m| m.window.hwnd).collect();
        Ok(())
    }

    fn build_monitor_surface_gpu(
        &self,
        win: Win32RenderWindow,
        surface: Surface<'static>,
    ) -> anyhow::Result<MonitorSurfaceGpu> {
        let (w, h) = win.client_size();
        let caps = surface.get_capabilities(&self.adapter);
        let mut config = surface
            .get_default_config(&self.adapter, w.max(1), h.max(1))
            .ok_or_else(|| anyhow!("Surface does not support adapter"))?;
        config.format = self.surface_format;
        if caps.usages.contains(TextureUsages::COPY_SRC) {
            config.usage |= TextureUsages::COPY_SRC;
        }
        config.present_mode = if caps.present_modes.contains(&PresentMode::Mailbox) {
            PresentMode::Mailbox
        } else if caps.present_modes.contains(&PresentMode::Immediate) {
            PresentMode::Immediate
        } else {
            PresentMode::Fifo
        };
        surface.configure(&self.device, &config);

        let uniform_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Monitor Uniform Buffer"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let video_uniform_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Monitor Video Uniform Buffer"),
            size: std::mem::size_of::<VideoUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let dummy_video_bg = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Monitor Dummy Video BindGroup"),
            layout: &self.video_bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: video_uniform_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.video_sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(&self.dummy_primary_view),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(&self.dummy_uv_view),
                },
            ],
        });

        let interact_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Monitor Interaction Uniform Buffer"),
            size: std::mem::size_of::<InteractionUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let frag_interact_bgs = self
            .compute_sim
            .create_fragment_interact_bgs(&self.device, &interact_buf);
        let physarum_render_bgs = self.compute_sim.create_physarum_render_bgs(
            &self.device,
            &uniform_buf,
            &interact_buf,
        );
        let vortex_render_bgs = self.compute_sim.create_vortex_render_bgs(
            &self.device,
            &uniform_buf,
            &interact_buf,
        );

        let create_hud_buf = |label: &str| {
            self.device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<HudOverlayUniforms>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let create_hud_bg = |buf: &Buffer, tex_view: &TextureView, label: &str| {
            self.device.create_bind_group(&BindGroupDescriptor {
                label: Some(label),
                layout: &self.hud_bind_group_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(&self.video_sampler),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(tex_view),
                    },
                ],
            })
        };

        let hud_clock_buf = create_hud_buf("HUD Clock Uniforms");
        let hud_clock_bg =
            create_hud_bg(&hud_clock_buf, &self.hud_clock_tex.view, "HUD Clock BG");
        let hud_np_buf = create_hud_buf("HUD NowPlaying Uniforms");
        let hud_np_bg = create_hud_bg(&hud_np_buf, &self.hud_np_tex.view, "HUD NowPlaying BG");
        let hud_np_expanded_bg = create_hud_bg(
            &hud_np_buf,
            &self.hud_np_expanded_tex.view,
            "HUD NowPlaying Expanded BG",
        );
        let hud_spec_buf = create_hud_buf("HUD Spectrum Uniforms");
        let hud_spec_bg =
            create_hud_bg(&hud_spec_buf, &self.dummy_primary_view, "HUD Spectrum BG");
        let hud_sys_buf = create_hud_buf("HUD System Uniforms");
        let hud_sys_bg = create_hud_bg(&hud_sys_buf, &self.hud_sys_tex.view, "HUD System BG");
        let hud_scene_buf = create_hud_buf("HUD Scene Uniforms");
        let hud_scene_bg =
            create_hud_bg(&hud_scene_buf, &self.hud_scene_tex.view, "HUD Scene BG");
        let hud_brush_buf = create_hud_buf("HUD Brush Uniforms");
        let hud_brush_bg =
            create_hud_bg(&hud_brush_buf, &self.hud_brush_tex.view, "HUD Brush BG");
        let hud_toggle_buf = create_hud_buf("HUD Toggle Uniforms");
        let hud_toggle_bg =
            create_hud_bg(&hud_toggle_buf, &self.hud_toggle_tex.view, "HUD Toggle BG");
        let hud_mood_wave_buf = create_hud_buf("HUD MoodWave Uniforms");
        let hud_mood_wave_bg =
            create_hud_bg(&hud_mood_wave_buf, &self.hud_mood_wave_tex.view, "HUD MoodWave BG");

        let post_fx_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Monitor PostFX Uniform Buffer"),
            size: std::mem::size_of::<PostFxUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadertoy_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Monitor Shadertoy Uniform Buffer"),
            size: std::mem::size_of::<ShadertoyUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadertoy_bg = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Monitor Shadertoy BindGroup"),
            layout: &self.custom_channel_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: shadertoy_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&self.ichannel0_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&self.ichannel0_sampler),
                },
            ],
        });
        let initial_off_extent = (config.width.max(1), config.height.max(1));
        let (bloom_tex, bloom_view) = create_bloom_texture(&self.device, 1, 1);
        let (offscreen_tex, offscreen_view, post_fx_bg, bloom_input_bg) =
            create_monitor_offscreen_resources(
                &self.device,
                &self.post_fx_bind_group_layout,
                &self.bloom_bind_group_layout,
                &self.video_sampler,
                initial_off_extent.0,
                initial_off_extent.1,
                &post_fx_buf,
                &bloom_view,
            );

        let bind_group = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Monitor Bind Group"),
            layout: &self.bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        Ok(MonitorSurfaceGpu {
            surface,
            window: win,
            config,
            uniform_buf,
            bind_group,
            video_uniform_buf,
            dummy_video_bg,
            cached_video_bg: None,
            interact_buf,
            frag_interact_bgs,
            physarum_render_bgs,
            vortex_render_bgs,
            _offscreen_tex: offscreen_tex,
            offscreen_view,
            offscreen_extent: initial_off_extent,
            bloom_tex,
            bloom_view,
            bloom_extent: (1, 1),
            bloom_input_bg,
            post_fx_buf,
            post_fx_bg,
            shadertoy_buf,
            shadertoy_bg,
            hud_clock_buf,
            hud_clock_bg,
            hud_np_buf,
            hud_np_bg,
            hud_np_expanded_bg,
            hud_spec_buf,
            hud_spec_bg,
            hud_sys_buf,
            hud_sys_bg,
            hud_scene_buf,
            hud_scene_bg,
            hud_brush_buf,
            hud_brush_bg,
            hud_toggle_buf,
            hud_toggle_bg,
            hud_mood_wave_buf,
            hud_mood_wave_bg,
            hud_uniform_hashes: [None; 6],
            consecutive_lost: 0,
        })
    }

    pub fn set_all_videos_paused(&self, paused: bool) {
        for slot in self.video_slots.values() {
            slot.decoder.set_paused(paused);
        }
    }

    pub fn request_clear_canvas(&mut self) {
        self.clear_canvas_requested = true;
    }

    pub fn hwnds(&self) -> &[windows::Win32::Foundation::HWND] {
        &self.hwnd_cache
    }

    pub fn custom_shader_diagnostics(&self) -> Vec<CustomShaderDiagnostic> {
        self.custom_shaders.diagnostics()
    }

    pub fn reload_all_custom_shaders(&mut self) -> Vec<CustomShaderDiagnostic> {
        self.custom_shaders.reload_all(
            &self.device,
            &CustomShaderLayouts {
                wgsl_pipeline_layout: &self.custom_wgsl_pl,
                glsl_pipeline_layout: &self.custom_glsl_pl,
                fullscreen_vs_module: &self.fullscreen_vs_mod,
                offscreen_format: SCENE_OFFSCREEN_FORMAT,
                surface_format: self.surface_format,
                snapshot_format: TextureFormat::Rgba8Unorm,
            },
        );
        self.custom_shaders.diagnostics()
    }

    pub fn handle_shader_watch_event(&mut self, evt: ShaderWatchEvent) -> bool {
        let layouts = CustomShaderLayouts {
            wgsl_pipeline_layout: &self.custom_wgsl_pl,
            glsl_pipeline_layout: &self.custom_glsl_pl,
            fullscreen_vs_module: &self.fullscreen_vs_mod,
            offscreen_format: SCENE_OFFSCREEN_FORMAT,
            surface_format: self.surface_format,
            snapshot_format: TextureFormat::Rgba8Unorm,
        };
        match evt {
            ShaderWatchEvent::Changed(path) => {
                self.custom_shaders.reload_file(&path, &self.device, &layouts);
                true
            }
            ShaderWatchEvent::Removed(path) => self.custom_shaders.remove_by_path(&path),
        }
    }

    fn upload_ichannel0_audio(&mut self, telemetry: &shared_protocol::shm::TelemetrySnapshot) {
        if telemetry.master_muted {
            self.ichannel0_staging[..512].fill(0);
            self.ichannel0_staging[512..].fill(128);
        } else {
            // Row 0: linearly upsample 64 FFT bands to 512 R8Unorm texels.
            for x in 0..512usize {
                let pos = (x as f32 / 511.0) * (SPECTRUM_BANDS - 1) as f32;
                let idx0 = pos.floor() as usize;
                let idx1 = (idx0 + 1).min(SPECTRUM_BANDS - 1);
                let frac = pos - idx0 as f32;
                let val = telemetry.spectrum[idx0] * (1.0 - frac) + telemetry.spectrum[idx1] * frac;
                self.ichannel0_staging[x] = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            // Row 1: 512-byte unsigned PCM waveform (`128` = silence).
            self.ichannel0_staging[512..512 + WAVEFORM_SAMPLES]
                .copy_from_slice(&telemetry.waveform);
        }
        self.queue.write_texture(
            TexelCopyTextureInfo {
                texture: &self.ichannel0_tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &self.ichannel0_staging,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(512),
                rows_per_image: Some(2),
            },
            Extent3d {
                width: 512,
                height: 2,
                depth_or_array_layers: 1,
            },
        );
    }

    fn upload_hud_texture(queue: &Queue, slot: &HudTextureSlot, rgba: &[u8]) {
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &slot._tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            rgba,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(slot.width * 4),
                rows_per_image: Some(slot.height),
            },
            Extent3d {
                width: slot.width,
                height: slot.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn sync_hud_textures(&mut self, scene: &SceneState, hovered: Option<HudHoverTarget>) {
        let effective_pal = scene.effective_palette_for_monitor(0);
        let primary_accent = effective_pal[1];
        let np_accent = if scene.palette_override.is_some() {
            primary_accent
        } else {
            scene.hud_now_playing.accent_color.unwrap_or(primary_accent)
        };
        let interactive = scene.hud_config.widgets_interactive;

        if scene.hud_config.clock.enabled || scene.hud_config.scene_badge.enabled {
            if self.cached_local_now_at.elapsed() >= Duration::from_millis(250) {
                self.cached_local_now = Local::now();
                self.cached_local_now_at = Instant::now();
            }
        }

        if scene.hud_config.clock.enabled {
            let key = build_clock_card_key(
                &self.cached_local_now,
                scene.locale,
                scene.hud_config.clock_format,
                primary_accent,
            );
            if self.hud_clock_tex.last_key != Some(key) {
                let (time_str, date_str) = format_clock_strings(
                    &self.cached_local_now,
                    scene.locale,
                    scene.hud_config.clock_format,
                );
                let card = rasterize_clock_card(&time_str, &date_str, primary_accent);
                Self::upload_hud_texture(&self.queue, &self.hud_clock_tex, &card.rgba);
                self.hud_clock_tex.last_key = Some(key);
            }
        }

        if scene.hud_config.now_playing.enabled {
            if scene.hud_config.now_playing_expanded {
                let key = build_now_playing_expanded_key(
                    scene.locale,
                    &scene.hud_now_playing,
                    hovered,
                    interactive,
                    np_accent,
                    effective_pal,
                );
                if self.hud_np_expanded_tex.last_key != Some(key) {
                    let card = rasterize_now_playing_expanded_card(
                        scene.locale,
                        &scene.hud_now_playing,
                        hovered,
                        interactive,
                        np_accent,
                    );
                    Self::upload_hud_texture(&self.queue, &self.hud_np_expanded_tex, &card.rgba);
                    self.hud_np_expanded_tex.last_key = Some(key);
                }
            } else {
                let key = build_now_playing_key(
                    scene.locale,
                    &scene.hud_now_playing,
                    np_accent,
                    effective_pal,
                );
                if self.hud_np_tex.last_key != Some(key) {
                    let card =
                        rasterize_now_playing_card(scene.locale, &scene.hud_now_playing, np_accent);
                    Self::upload_hud_texture(&self.queue, &self.hud_np_tex, &card.rgba);
                    self.hud_np_tex.last_key = Some(key);
                }
            }
        }

        if scene.hud_config.brush_controls.enabled {
            let key = build_brush_controls_key(
                scene.locale,
                scene.canvas_interaction.brush_mode,
                hovered,
                interactive,
                primary_accent,
            );
            if self.hud_brush_tex.last_key != Some(key) {
                let card = rasterize_brush_controls_card(
                    scene.locale,
                    scene.canvas_interaction.brush_mode,
                    hovered,
                    interactive,
                    primary_accent,
                );
                Self::upload_hud_texture(&self.queue, &self.hud_brush_tex, &card.rgba);
                self.hud_brush_tex.last_key = Some(key);
            }
        }

        let show_toggle_any =
            scene.hud_config.interactive_toggle.enabled || scene.hud_config.needs_toggle_pill();
        if show_toggle_any {
            let lock_positions = scene.hud_config.lock_positions;
            let key = build_interactive_toggle_key(
                scene.locale,
                interactive,
                lock_positions,
                hovered,
                primary_accent,
            );
            if self.hud_toggle_tex.last_key != Some(key) {
                let card = rasterize_interactive_toggle_card(
                    scene.locale,
                    interactive,
                    lock_positions,
                    hovered,
                    primary_accent,
                );
                Self::upload_hud_texture(&self.queue, &self.hud_toggle_tex, &card.rgba);
                self.hud_toggle_tex.last_key = Some(key);
            }
        }

        if scene.hud_config.mood_wave.enabled {
            let mut live_pal = scene.hud_mood.palette;
            if scene.palette_override.is_some()
                || scene.hud_mood.state == shared_protocol::ipc::AudioMoodState::MusicDetectedLatched
            {
                let (p1, p2) = scene.active_palette_accent(0);
                live_pal[1] = p1;
                live_pal[2] = p2;
            }
            let key = build_mood_wave_key(scene.locale, &scene.hud_mood, live_pal);
            if self.hud_mood_wave_tex.last_key != Some(key) {
                let card = rasterize_mood_wave_card(scene.locale, &scene.hud_mood, live_pal);
                Self::upload_hud_texture(&self.queue, &self.hud_mood_wave_tex, &card.rgba);
                self.hud_mood_wave_tex.last_key = Some(key);
            }
        }

        if scene.hud_config.system_monitor.enabled {
            let metrics = self.sys_metrics.sample_if_due();
            let key = build_system_monitor_key(scene.locale, metrics);
            if self.hud_sys_tex.last_key != Some(key) {
                let card = rasterize_system_monitor_card(scene.locale, metrics);
                Self::upload_hud_texture(&self.queue, &self.hud_sys_tex, &card.rgba);
                self.hud_sys_tex.last_key = Some(key);
            }
        }

        if scene.hud_config.scene_badge.enabled {
            let (shader, _) = scene.shader_for_monitor(0);
            let key = build_scene_badge_key(
                self.cached_local_now.hour(),
                scene.locale,
                &scene.hud_scene_info,
                shader,
                &scene.atmosphere_cycle,
                primary_accent,
            );
            if self.hud_scene_tex.last_key != Some(key) {
                let card = rasterize_scene_badge_card(
                    scene.locale,
                    &scene.hud_scene_info,
                    shader,
                    &scene.atmosphere_cycle,
                    primary_accent,
                );
                Self::upload_hud_texture(&self.queue, &self.hud_scene_tex, &card.rgba);
                self.hud_scene_tex.last_key = Some(key);
            }
        }
    }

    fn sync_video_slots(&mut self, scene: &SceneState) {
        let active_videos = scene.active_video_configs();
        let active_paths: Vec<&str> = active_videos.iter().map(|v| v.path.as_str()).collect();

        // Free decoders and GPU textures for videos no longer assigned to any monitor
        // without blocking the main render loop on `worker.join()`.
        let stale_paths: Vec<String> = self
            .video_slots
            .keys()
            .filter(|path| !active_paths.contains(&path.as_str()))
            .cloned()
            .collect();
        for path in stale_paths {
            if let Some(mut slot) = self.video_slots.remove(&path) {
                slot.decoder.stop_async();
            }
        }

        // Open new decoders and push playback_rate + pause updates.
        for cfg in active_videos {
            let all_using_paused = scene.perf_paused_all
                || scene.monitors.iter().all(|m| {
                    let uses_this = matches!(
                        scene.scene_for_monitor(m.index),
                        MonitorResolvedScene::Video { video } if video.path == cfg.path
                    );
                    !uses_this || scene.perf_paused_monitors.contains(&m.index)
                });
            if let Some(slot) = self.video_slots.get_mut(&cfg.path) {
                slot.decoder.set_playback_rate(cfg.playback_rate);
                slot.decoder.set_paused(all_using_paused);
            } else {
                match VideoDecoderHandle::open(&cfg.path, cfg.playback_rate) {
                    Ok(decoder) => {
                        let tex_primary = create_video_texture(
                            &self.device,
                            1,
                            1,
                            TextureFormat::Bgra8Unorm,
                            "Video Primary Placeholder",
                        );
                        let view_primary = tex_primary.create_view(&TextureViewDescriptor::default());
                        let texture_gen = self.next_video_texture_gen;
                        self.next_video_texture_gen = self.next_video_texture_gen.wrapping_add(1).max(1);
                        self.video_slots.insert(
                            cfg.path.clone(),
                            VideoGpuSlot {
                                decoder,
                                tex_primary,
                                view_primary,
                                tex_uv: None,
                                view_uv: None,
                                width: 1,
                                height: 1,
                                format: VideoPixelFormat::Bgra8,
                                texture_gen,
                                last_sequence: 0,
                                failed_once: false,
                            },
                        );
                    }
                    Err(err) => {
                        warn!(path = %cfg.path, "Could not open video wallpaper: {err:#}");
                    }
                }
            }
        }

        // Upload any newly decoded video frame to its GPU texture(s).
        for slot in self.video_slots.values_mut() {
            let Some(frame) = slot.decoder.latest_frame() else {
                continue;
            };
            if frame.sequence == slot.last_sequence {
                continue;
            }

            let dims_changed = frame.width != slot.width
                || frame.height != slot.height
                || frame.format != slot.format;

            if dims_changed {
                match frame.format {
                    VideoPixelFormat::Bgra8 => {
                        let tex = create_video_texture(
                            &self.device,
                            frame.width,
                            frame.height,
                            TextureFormat::Bgra8Unorm,
                            "Video BGRA Texture",
                        );
                        slot.view_primary = tex.create_view(&TextureViewDescriptor::default());
                        slot.tex_primary = tex;
                        slot.tex_uv = None;
                        slot.view_uv = None;
                    }
                    VideoPixelFormat::Nv12 => {
                        let tex_y = create_video_texture(
                            &self.device,
                            frame.width,
                            frame.height,
                            TextureFormat::R8Unorm,
                            "Video NV12 Y Texture",
                        );
                        let uv_w = (frame.width / 2).max(1);
                        let uv_h = (frame.height / 2).max(1);
                        let tex_uv = create_video_texture(
                            &self.device,
                            uv_w,
                            uv_h,
                            TextureFormat::Rg8Unorm,
                            "Video NV12 UV Texture",
                        );
                        slot.view_primary = tex_y.create_view(&TextureViewDescriptor::default());
                        slot.view_uv = Some(tex_uv.create_view(&TextureViewDescriptor::default()));
                        slot.tex_primary = tex_y;
                        slot.tex_uv = Some(tex_uv);
                    }
                }
                slot.width = frame.width;
                slot.height = frame.height;
                slot.format = frame.format;
                slot.texture_gen = self.next_video_texture_gen;
                self.next_video_texture_gen = self.next_video_texture_gen.wrapping_add(1).max(1);
                slot.failed_once = false;
            }

            match frame.format {
                VideoPixelFormat::Bgra8 => {
                    let expected = (frame.width as usize) * (frame.height as usize) * 4;
                    if frame.data.len() >= expected {
                        self.queue.write_texture(
                            TexelCopyTextureInfo {
                                texture: &slot.tex_primary,
                                mip_level: 0,
                                origin: Origin3d::ZERO,
                                aspect: TextureAspect::All,
                            },
                            &frame.data[..expected],
                            TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(frame.width * 4),
                                rows_per_image: Some(frame.height),
                            },
                            Extent3d {
                                width: frame.width,
                                height: frame.height,
                                depth_or_array_layers: 1,
                            },
                        );
                        slot.last_sequence = frame.sequence;
                    } else if !slot.failed_once {
                        warn!("BGRA video frame buffer shorter than expected");
                        slot.failed_once = true;
                    }
                }
                VideoPixelFormat::Nv12 => {
                    let y_len = (frame.width as usize) * (frame.height as usize);
                    let uv_w = (frame.width / 2).max(1);
                    let uv_h = (frame.height / 2).max(1);
                    let uv_row = uv_w * 2;
                    let uv_len = (uv_row as usize) * (uv_h as usize);
                    if frame.data.len() >= y_len + uv_len {
                        self.queue.write_texture(
                            TexelCopyTextureInfo {
                                texture: &slot.tex_primary,
                                mip_level: 0,
                                origin: Origin3d::ZERO,
                                aspect: TextureAspect::All,
                            },
                            &frame.data[..y_len],
                            TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(frame.width),
                                rows_per_image: Some(frame.height),
                            },
                            Extent3d {
                                width: frame.width,
                                height: frame.height,
                                depth_or_array_layers: 1,
                            },
                        );
                        if let Some(ref tex_uv) = slot.tex_uv {
                            self.queue.write_texture(
                                TexelCopyTextureInfo {
                                    texture: tex_uv,
                                    mip_level: 0,
                                    origin: Origin3d::ZERO,
                                    aspect: TextureAspect::All,
                                },
                                &frame.data[y_len..y_len + uv_len],
                                TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(uv_row),
                                    rows_per_image: Some(uv_h),
                                },
                                Extent3d {
                                    width: uv_w,
                                    height: uv_h,
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                        slot.last_sequence = frame.sequence;
                    } else if !slot.failed_once {
                        warn!("NV12 video frame buffer shorter than expected");
                        slot.failed_once = true;
                    }
                }
            }
        }
    }

    /// Renders one frame across all monitor surfaces using a single `CommandEncoder` & `queue.submit()`.
    pub fn render_frame(
        &mut self,
        scene: &SceneState,
        pointer: PointerInputState,
        hovered: Option<HudHoverTarget>,
        dt_sec: f32,
        time_sec: f32,
        telemetry: &shared_protocol::shm::TelemetrySnapshot,
    ) {
        self.sync_video_slots(scene);
        self.sync_hud_textures(scene, hovered);

        let cursor_pos = pointer.cursor_pos;
        let (sim_brush_uv, active_brush_monitor) = cursor_to_sim_brush_uv(
            cursor_pos.0,
            cursor_pos.1,
            &scene.monitors,
            &scene.bounds,
            scene.monitor_mode,
        );

        let mut run_physarum = false;
        let mut run_vortex = false;
        let mut any_custom = false;
        for mon_gpu in &self.monitors {
            let idx = mon_gpu.window.monitor.index;
            if scene.perf_paused_monitors.contains(&idx) {
                continue;
            }
            if overlay_active_for_monitor(scene, idx) {
                match scene.overlay_layer.overlay_sim {
                    OverlaySimKind::Physarum => run_physarum = true,
                    OverlaySimKind::ParticleVortex => run_vortex = true,
                    OverlaySimKind::None => {}
                }
            }
            if let MonitorResolvedScene::Shader { shader, .. } = scene.scene_for_monitor(idx) {
                match shader {
                    ShaderId::Physarum => run_physarum = true,
                    ShaderId::ParticleVortex => run_vortex = true,
                    ShaderId::Custom(_) => any_custom = true,
                    ShaderId::AuroraFlow | ShaderId::BioluminescentField => {}
                }
            }
        }

        if any_custom {
            self.upload_ichannel0_audio(telemetry);
        }
        let frame_idx = self.frame_counter;
        self.frame_counter = self.frame_counter.wrapping_add(1);
        let local_now = if any_custom {
            if self.cached_local_now_at.elapsed() >= Duration::from_millis(250) {
                self.cached_local_now = Local::now();
                self.cached_local_now_at = Instant::now();
            }
            self.cached_local_now
        } else {
            self.cached_local_now
        };

        // Lazily allocate compute simulation buffers and per-monitor bind groups only when first activated.
        if run_physarum {
            self.compute_sim.ensure_physarum_initialized(&self.device);
            for mon_gpu in &mut self.monitors {
                if mon_gpu.physarum_render_bgs.is_none() {
                    mon_gpu.physarum_render_bgs = self.compute_sim.create_physarum_render_bgs(
                        &self.device,
                        &mon_gpu.uniform_buf,
                        &mon_gpu.interact_buf,
                    );
                }
            }
        }
        if run_vortex {
            self.compute_sim.ensure_vortex_initialized(&self.device);
            for mon_gpu in &mut self.monitors {
                if mon_gpu.vortex_render_bgs.is_none() {
                    mon_gpu.vortex_render_bgs = self.compute_sim.create_vortex_render_bgs(
                        &self.device,
                        &mon_gpu.uniform_buf,
                        &mon_gpu.interact_buf,
                    );
                }
            }
        }

        let brush_mode_u32 = scene.canvas_interaction.brush_mode.as_u32();
        let mut base_paint_flags = 0u32;
        if brush_mode_u32 != 0 && pointer.over_canvas {
            if brush_mode_u32 == 3 && (pointer.lmb_down || pointer.rmb_down) {
                base_paint_flags |= 2;
            } else if pointer.rmb_down {
                base_paint_flags |= 2;
            } else if pointer.lmb_down && (brush_mode_u32 == 1 || brush_mode_u32 == 2) {
                base_paint_flags |= 1;
            }
        }
        let clear_req = self.clear_canvas_requested;
        self.clear_canvas_requested = false;
        let sim_paint_flags = base_paint_flags | if clear_req { 4 } else { 0 };

        // Acquire swapchain textures for all unpaused monitors up front so we can encode everything
        // into one CommandEncoder and call queue.submit() once per frame.
        let mut acquired: Vec<(usize, wgpu::SurfaceTexture, TextureView)> =
            Vec::with_capacity(self.monitors.len());
        for (slot_idx, mon_gpu) in self.monitors.iter_mut().enumerate() {
            if self.device_lost.load(Ordering::Acquire) {
                return;
            }
            let mon_index = mon_gpu.window.monitor.index;
            if scene.perf_paused_monitors.contains(&mon_index) {
                continue;
            }
            let (cw, ch) = mon_gpu.window.client_size();
            let target_off = shared_protocol::config::scaled_extent(
                cw.max(1),
                ch.max(1),
                scene.post_fx.render_scale,
            );
            if cw != mon_gpu.config.width || ch != mon_gpu.config.height {
                mon_gpu.config.width = cw.max(1);
                mon_gpu.config.height = ch.max(1);
                mon_gpu.surface.configure(&self.device, &mon_gpu.config);
                mon_gpu.window.monitor.width = mon_gpu.config.width;
                mon_gpu.window.monitor.height = mon_gpu.config.height;
            }
            let want_half_bloom =
                scene.post_fx.half_res_bloom && scene.modulated.bloom_strength > 0.001;
            let target_bloom_extent = if want_half_bloom {
                ((target_off.0 / 2).max(1), (target_off.1 / 2).max(1))
            } else {
                (1, 1)
            };
            let bloom_resized = target_bloom_extent != mon_gpu.bloom_extent;
            if bloom_resized {
                let (btex, bview) = create_bloom_texture(
                    &self.device,
                    target_bloom_extent.0,
                    target_bloom_extent.1,
                );
                mon_gpu.bloom_tex = btex;
                mon_gpu.bloom_view = bview;
                mon_gpu.bloom_extent = target_bloom_extent;
            }
            if target_off != mon_gpu.offscreen_extent || bloom_resized {
                let (tex, oview, pbg, bbg) = create_monitor_offscreen_resources(
                    &self.device,
                    &self.post_fx_bind_group_layout,
                    &self.bloom_bind_group_layout,
                    &self.video_sampler,
                    target_off.0,
                    target_off.1,
                    &mon_gpu.post_fx_buf,
                    &mon_gpu.bloom_view,
                );
                mon_gpu._offscreen_tex = tex;
                mon_gpu.offscreen_view = oview;
                mon_gpu.offscreen_extent = target_off;
                mon_gpu.post_fx_bg = pbg;
                mon_gpu.bloom_input_bg = bbg;
            }

            let frame = match mon_gpu.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(tex) | CurrentSurfaceTexture::Suboptimal(tex) => {
                    mon_gpu.consecutive_lost = 0;
                    tex
                }
                CurrentSurfaceTexture::Outdated => {
                    mon_gpu.surface.configure(&self.device, &mon_gpu.config);
                    continue;
                }
                CurrentSurfaceTexture::Lost => {
                    mon_gpu.consecutive_lost = mon_gpu.consecutive_lost.saturating_add(1);
                    let _ = self.device.poll(wgpu::PollType::Poll);
                    if self.device_lost.load(Ordering::Acquire) || mon_gpu.consecutive_lost >= 10 {
                        error!(
                            consecutive_lost = mon_gpu.consecutive_lost,
                            "Surface lost repeatedly or DX12 device lost; halting render loop"
                        );
                        self.device_lost.store(true, Ordering::Release);
                        return;
                    }
                    mon_gpu.surface.configure(&self.device, &mon_gpu.config);
                    continue;
                }
                CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => {
                    let _ = self.device.poll(wgpu::PollType::Poll);
                    continue;
                }
                CurrentSurfaceTexture::Validation => {
                    warn!("wgpu surface validation warning; skipping frame");
                    continue;
                }
            };
            let view = frame
                .texture
                .create_view(&TextureViewDescriptor::default());
            acquired.push((slot_idx, frame, view));
        }

        let need_compute = run_physarum || run_vortex || (sim_paint_flags & 6) != 0;
        if acquired.is_empty() && !need_compute {
            return;
        }

        let sim_w = crate::adapters::compute_sim::SIM_WIDTH;
        let sim_h = crate::adapters::compute_sim::SIM_HEIGHT;
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("Substrata Frame Encoder"),
            });

        // Step GPU compute simulations & brush obstacle canvas only when active.
        if need_compute {
            let physarum_uniforms = if run_physarum {
                Some(scene.uniforms_for_compute_sim(
                    &ShaderId::Physarum,
                    cursor_pos,
                    time_sec,
                    telemetry,
                    sim_w,
                    sim_h,
                ))
            } else {
                None
            };
            let vortex_uniforms = if run_vortex {
                Some(scene.uniforms_for_compute_sim(
                    &ShaderId::ParticleVortex,
                    cursor_pos,
                    time_sec,
                    telemetry,
                    sim_w,
                    sim_h,
                ))
            } else {
                None
            };
            self.compute_sim.step_simulations(
                &self.queue,
                &mut encoder,
                physarum_uniforms.as_ref(),
                vortex_uniforms.as_ref(),
                sim_brush_uv,
                active_brush_monitor,
                brush_mode_u32,
                scene.canvas_interaction.brush_size,
                scene.canvas_interaction.sim_density,
                scene.modulated.overlay_opacity,
                scene.modulated.vortex_force,
                sim_paint_flags,
                dt_sec,
                time_sec,
                run_physarum,
                run_vortex,
            );
        }

        let mut spectrum_vec = [[0.0f32; 4]; 16];
        if !telemetry.master_muted {
            for i in 0..SPECTRUM_BANDS {
                spectrum_vec[i / 4][i % 4] = telemetry.spectrum[i];
            }
        }

        let obs_front = self.compute_sim.obstacles_front();
        let physarum_front = self.compute_sim.physarum_front();
        let vortex_front = self.compute_sim.vortex_front();

        for (slot_idx, _frame, view) in &acquired {
            let mon_gpu = &mut self.monitors[*slot_idx];
            let mon_index = mon_gpu.window.monitor.index;
            let resolved = scene.scene_for_monitor(mon_index);
            let mut is_video = false;
            let mut has_video_slot = false;

            match resolved {
                MonitorResolvedScene::Video { video } => {
                    is_video = true;
                    let (vw, vh, is_nv12, slot_gen) =
                        if let Some(slot) = self.video_slots.get(&video.path) {
                            (
                                slot.width,
                                slot.height,
                                slot.format == VideoPixelFormat::Nv12,
                                Some(slot.texture_gen),
                            )
                        } else {
                            (1, 1, false, None)
                        };

                    let uniforms = scene.video_uniforms_for_monitor(
                        &mon_gpu.window.monitor,
                        video,
                        vw,
                        vh,
                        is_nv12,
                    );
                    self.queue.write_buffer(
                        &mon_gpu.video_uniform_buf,
                        0,
                        bytemuck::bytes_of(&uniforms),
                    );

                    if let (Some(gen), Some(slot)) = (slot_gen, self.video_slots.get(&video.path)) {
                        has_video_slot = true;
                        let cache_matches = matches!(
                            &mon_gpu.cached_video_bg,
                            Some((cached_path, cached_gen, _))
                                if cached_path == &video.path && *cached_gen == gen
                        );
                        if !cache_matches {
                            let uv_view = slot.view_uv.as_ref().unwrap_or(&self.dummy_uv_view);
                            let bg = self.device.create_bind_group(&BindGroupDescriptor {
                                label: Some("Monitor Cached Video BindGroup"),
                                layout: &self.video_bind_group_layout,
                                entries: &[
                                    BindGroupEntry {
                                        binding: 0,
                                        resource: mon_gpu.video_uniform_buf.as_entire_binding(),
                                    },
                                    BindGroupEntry {
                                        binding: 1,
                                        resource: BindingResource::Sampler(&self.video_sampler),
                                    },
                                    BindGroupEntry {
                                        binding: 2,
                                        resource: BindingResource::TextureView(&slot.view_primary),
                                    },
                                    BindGroupEntry {
                                        binding: 3,
                                        resource: BindingResource::TextureView(uv_view),
                                    },
                                ],
                            });
                            mon_gpu.cached_video_bg = Some((video.path.clone(), gen, bg));
                        }
                    } else {
                        mon_gpu.cached_video_bg = None;
                    }
                }
                MonitorResolvedScene::Shader { .. } => {
                    mon_gpu.cached_video_bg = None;
                }
            }

            let overlay_active = overlay_active_for_monitor(scene, mon_index);
            let direct_fast_path = is_post_fx_identity(scene, mon_index);

            if !is_video || overlay_active {
                let uniforms = scene.uniforms_for_monitor(
                    &mon_gpu.window.monitor,
                    cursor_pos,
                    time_sec,
                    telemetry,
                );
                self.queue
                    .write_buffer(&mon_gpu.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

                let mon_brush_uv = cursor_to_brush_uv(
                    cursor_pos.0,
                    cursor_pos.1,
                    &mon_gpu.window.monitor,
                    &scene.bounds,
                    scene.monitor_mode,
                );
                let cursor_on_this_mon = match scene.monitor_mode {
                    MonitorMode::UnifiedCanvas => true,
                    MonitorMode::Independent | MonitorMode::LinkedPair | MonitorMode::Mirror => {
                        active_brush_monitor == Some(mon_index)
                    }
                };
                let mon_interact = InteractionUniforms {
                    brush_uv: mon_brush_uv,
                    prev_brush_uv: mon_brush_uv,
                    brush_mode: if cursor_on_this_mon {
                        brush_mode_u32
                    } else {
                        0
                    },
                    paint_flags: if cursor_on_this_mon {
                        base_paint_flags
                    } else {
                        0
                    },
                    brush_size: scene.canvas_interaction.brush_size.clamp(0.02, 0.18),
                    sim_density: scene.canvas_interaction.sim_density.clamp(0.5, 2.0),
                    dt_sec: dt_sec.clamp(0.004, 0.033),
                    time: time_sec,
                    sim_width: sim_w,
                    sim_height: sim_h,
                    active_count: 0,
                    overlay_opacity: scene.modulated.overlay_opacity,
                    vortex_force: scene.modulated.vortex_force,
                    _pad2: 0,
                };
                self.queue.write_buffer(
                    &mon_gpu.interact_buf,
                    0,
                    bytemuck::bytes_of(&mon_interact),
                );
            }

            // Pass 1: Render base scene directly to swapchain (fast-path) or offscreen Rgba16Float buffer.
            {
                let target_view = if direct_fast_path {
                    view
                } else {
                    &mon_gpu.offscreen_view
                };
                let (shader_id, _) = scene.shader_for_monitor(mon_index);
                if !is_video && shader_id.is_custom() {
                    let st = scene.shadertoy_uniforms_for_monitor(
                        &mon_gpu.window.monitor,
                        cursor_pos,
                        pointer.lmb_down,
                        dt_sec,
                        time_sec,
                        frame_idx,
                        &local_now,
                        telemetry,
                    );
                    self.queue
                        .write_buffer(&mon_gpu.shadertoy_buf, 0, bytemuck::bytes_of(&st));
                }
                let mut rpass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some(if direct_fast_path {
                        "Substrata Scene Direct Pass"
                    } else {
                        "Substrata Scene Offscreen Pass"
                    }),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(Color::BLACK),
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });

                if is_video {
                    let pipe = if direct_fast_path {
                        &self.video_direct_pipeline
                    } else {
                        &self.video_surface_pipeline
                    };
                    rpass.set_pipeline(pipe);
                    let vbg = if has_video_slot {
                        mon_gpu
                            .cached_video_bg
                            .as_ref()
                            .map(|(_, _, bg)| bg)
                            .unwrap_or(&mon_gpu.dummy_video_bg)
                    } else {
                        &mon_gpu.dummy_video_bg
                    };
                    rpass.set_bind_group(0, vbg, &[]);
                    rpass.draw(0..3, 0..1);
                } else {
                    match shader_id {
                        ShaderId::Physarum => {
                            if let (Some(ref p), Some(ref bgs)) = (
                                &self.compute_sim.physarum,
                                &mon_gpu.physarum_render_bgs,
                            ) {
                                let pipe = if direct_fast_path {
                                    &p.direct_pipeline
                                } else {
                                    &p.offscreen_pipeline
                                };
                                rpass.set_pipeline(pipe);
                                rpass.set_bind_group(0, &bgs[physarum_front][obs_front], &[]);
                                rpass.draw(0..3, 0..1);
                            }
                        }
                        ShaderId::ParticleVortex => {
                            if let (Some(ref v), Some(ref bgs)) = (
                                &self.compute_sim.vortex,
                                &mon_gpu.vortex_render_bgs,
                            ) {
                                let pipe = if direct_fast_path {
                                    &v.direct_pipeline
                                } else {
                                    &v.offscreen_pipeline
                                };
                                rpass.set_pipeline(pipe);
                                rpass.set_bind_group(0, &bgs[vortex_front][obs_front], &[]);
                                rpass.draw(0..3, 0..1);
                            }
                        }
                        ShaderId::AuroraFlow => {
                            let pipe = if direct_fast_path {
                                &self.aurora_direct_pipeline
                            } else {
                                &self.aurora_surface_pipeline
                            };
                            rpass.set_pipeline(pipe);
                            rpass.set_bind_group(0, &mon_gpu.bind_group, &[]);
                            rpass.set_bind_group(1, &mon_gpu.frag_interact_bgs[obs_front], &[]);
                            rpass.draw(0..3, 0..1);
                        }
                        ShaderId::BioluminescentField => {
                            let pipe = if direct_fast_path {
                                &self.bio_direct_pipeline
                            } else {
                                &self.bio_surface_pipeline
                            };
                            rpass.set_pipeline(pipe);
                            rpass.set_bind_group(0, &mon_gpu.bind_group, &[]);
                            rpass.set_bind_group(1, &mon_gpu.frag_interact_bgs[obs_front], &[]);
                            rpass.draw(0..3, 0..1);
                        }
                        ShaderId::Custom(slug) => {
                            match self.custom_shaders.get_pipelines(slug) {
                                Some(CustomShaderPipelines::Wgsl {
                                    offscreen, direct, ..
                                }) => {
                                    let pipe = if direct_fast_path { direct } else { offscreen };
                                    rpass.set_pipeline(pipe);
                                    rpass.set_bind_group(0, &mon_gpu.bind_group, &[]);
                                    rpass.set_bind_group(
                                        1,
                                        &mon_gpu.frag_interact_bgs[obs_front],
                                        &[],
                                    );
                                    rpass.set_bind_group(2, &mon_gpu.shadertoy_bg, &[]);
                                    rpass.draw(0..3, 0..1);
                                }
                                Some(CustomShaderPipelines::Glsl {
                                    offscreen, direct, ..
                                }) => {
                                    let pipe = if direct_fast_path { direct } else { offscreen };
                                    rpass.set_pipeline(pipe);
                                    rpass.set_bind_group(0, &mon_gpu.shadertoy_bg, &[]);
                                    rpass.draw(0..3, 0..1);
                                }
                                None => {
                                    // Soft fallback to AuroraFlow when a custom shader failed initial compile.
                                    let pipe = if direct_fast_path {
                                        &self.aurora_direct_pipeline
                                    } else {
                                        &self.aurora_surface_pipeline
                                    };
                                    rpass.set_pipeline(pipe);
                                    rpass.set_bind_group(0, &mon_gpu.bind_group, &[]);
                                    rpass.set_bind_group(
                                        1,
                                        &mon_gpu.frag_interact_bgs[obs_front],
                                        &[],
                                    );
                                    rpass.draw(0..3, 0..1);
                                }
                            }
                        }
                    }
                }
            }

            // Pass 2 & 3: Only executed when overlay is active on this monitor or Post-FX is non-identity.
            if !direct_fast_path {
                if overlay_active {
                    let blend_idx = scene.overlay_layer.blend_mode.as_usize();
                    let mut opass = encoder.begin_render_pass(&RenderPassDescriptor {
                        label: Some("Substrata Overlay Layer Pass"),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: &mon_gpu.offscreen_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: Operations {
                                load: LoadOp::Load,
                                store: StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    match scene.overlay_layer.overlay_sim {
                        OverlaySimKind::Physarum => {
                            if let (Some(ref p), Some(ref bgs)) = (
                                &self.compute_sim.physarum,
                                &mon_gpu.physarum_render_bgs,
                            ) {
                                opass.set_pipeline(&p.overlay_pipelines[blend_idx]);
                                opass.set_bind_group(0, &bgs[physarum_front][obs_front], &[]);
                                opass.draw(0..3, 0..1);
                            }
                        }
                        OverlaySimKind::ParticleVortex => {
                            if let (Some(ref v), Some(ref bgs)) = (
                                &self.compute_sim.vortex,
                                &mon_gpu.vortex_render_bgs,
                            ) {
                                opass.set_pipeline(&v.overlay_pipelines[blend_idx]);
                                opass.set_bind_group(0, &bgs[vortex_front][obs_front], &[]);
                                opass.draw(0..3, 0..1);
                            }
                        }
                        OverlaySimKind::None => {}
                    }
                }

                let pfx = scene.post_fx_uniforms(
                    mon_gpu.offscreen_extent.0,
                    mon_gpu.offscreen_extent.1,
                    time_sec,
                );
                self.queue
                    .write_buffer(&mon_gpu.post_fx_buf, 0, bytemuck::bytes_of(&pfx));

                if scene.post_fx.half_res_bloom && scene.modulated.bloom_strength > 0.001 {
                    let mut bpass = encoder.begin_render_pass(&RenderPassDescriptor {
                        label: Some("Substrata Half-Res Bloom Pass"),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: &mon_gpu.bloom_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: Operations {
                                load: LoadOp::Clear(Color::BLACK),
                                store: StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    bpass.set_pipeline(&self.bloom_pipeline);
                    bpass.set_bind_group(0, &mon_gpu.bloom_input_bg, &[]);
                    bpass.draw(0..3, 0..1);
                }

                let mut fxpass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("Substrata PostFX Pass"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(Color::BLACK),
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                fxpass.set_pipeline(&self.post_fx_pipeline);
                fxpass.set_bind_group(0, &mon_gpu.post_fx_bg, &[]);
                fxpass.draw(0..3, 0..1);
            }

            // Desktop HUD overlay pass (alpha-blended directly behind desktop icons).
            let mon = &mon_gpu.window.monitor;
            let show_clock =
                widget_visible_on_monitor(&scene.hud_config.clock, mon.index, mon.is_primary);
            let show_np =
                widget_visible_on_monitor(&scene.hud_config.now_playing, mon.index, mon.is_primary);
            let show_spec = widget_visible_on_monitor(
                &scene.hud_config.mini_spectrum,
                mon.index,
                mon.is_primary,
            );
            let show_sys = widget_visible_on_monitor(
                &scene.hud_config.system_monitor,
                mon.index,
                mon.is_primary,
            );
            let show_scene = widget_visible_on_monitor(
                &scene.hud_config.scene_badge,
                mon.index,
                mon.is_primary,
            );
            let show_brush = widget_visible_on_monitor(
                &scene.hud_config.brush_controls,
                mon.index,
                mon.is_primary,
            );
            let show_toggle = (scene.hud_config.interactive_toggle.enabled
                || scene.hud_config.needs_toggle_pill())
                && widget_visible_on_monitor(
                    &shared_protocol::config::HudWidgetConfig {
                        enabled: true,
                        ..scene.hud_config.interactive_toggle.clone()
                    },
                    mon.index,
                    mon.is_primary,
                );
            let show_mood_wave =
                widget_visible_on_monitor(&scene.hud_config.mood_wave, mon.index, mon.is_primary);

            if show_clock
                || show_np
                || show_spec
                || show_sys
                || show_scene
                || show_brush
                || show_toggle
                || show_mood_wave
            {
                let (acc_p, acc_s) = scene.active_palette_accent(mon.index);
                let np_expanded = scene.hud_config.now_playing_expanded;
                let v_clock = scene.visual_hud_widget_config(HudWidgetId::Clock);
                let v_np = scene.visual_hud_widget_config(HudWidgetId::NowPlaying);
                let v_spec = scene.visual_hud_widget_config(HudWidgetId::MiniSpectrum);
                let v_sys = scene.visual_hud_widget_config(HudWidgetId::SystemMonitor);
                let v_scene = scene.visual_hud_widget_config(HudWidgetId::SceneBadge);
                let v_brush = scene.visual_hud_widget_config(HudWidgetId::BrushControls);
                let v_toggle = scene.visual_hud_widget_config(HudWidgetId::InteractiveToggle);
                let v_mw = scene.visual_hud_widget_config(HudWidgetId::MoodWave);

                let queue = &self.queue;
                let mut write_static = |slot: usize, buf: &Buffer, u: HudOverlayUniforms| {
                    let h = hash_hud_static_uniforms(&u);
                    if mon_gpu.hud_uniform_hashes[slot] != Some(h) {
                        queue.write_buffer(buf, 0, bytemuck::bytes_of(&u));
                        mon_gpu.hud_uniform_hashes[slot] = Some(h);
                    }
                };

                if show_clock {
                    write_static(
                        0,
                        &mon_gpu.hud_clock_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(
                                mon.width,
                                mon.height,
                                HUD_CLOCK_BASE_W,
                                HUD_CLOCK_BASE_H,
                                &v_clock,
                            ),
                            accent_primary: acc_p,
                            accent_secondary: acc_s,
                            opacity: v_clock.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_np {
                    let (bw, bh) = if np_expanded {
                        (HUD_NOW_PLAYING_EXPANDED_W, HUD_NOW_PLAYING_EXPANDED_H)
                    } else {
                        (HUD_NOW_PLAYING_BASE_W, HUD_NOW_PLAYING_BASE_H)
                    };
                    write_static(
                        1,
                        &mon_gpu.hud_np_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(mon.width, mon.height, bw, bh, &v_np),
                            accent_primary: if scene.palette_override.is_some() {
                                acc_p
                            } else {
                                scene.hud_now_playing.accent_color.unwrap_or(acc_p)
                            },
                            accent_secondary: acc_s,
                            opacity: v_np.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_spec {
                    let u = HudOverlayUniforms {
                        rect_uv: compute_widget_rect_uv(
                            mon.width,
                            mon.height,
                            HUD_SPECTRUM_BASE_W,
                            HUD_SPECTRUM_BASE_H,
                            &v_spec,
                        ),
                        accent_primary: acc_p,
                        accent_secondary: acc_s,
                        opacity: v_spec.opacity.clamp(0.15, 1.0),
                        mode: 1,
                        bar_count: 32,
                        time_sec,
                        spectrum: spectrum_vec,
                    };
                    queue.write_buffer(&mon_gpu.hud_spec_buf, 0, bytemuck::bytes_of(&u));
                }

                if show_sys {
                    write_static(
                        2,
                        &mon_gpu.hud_sys_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(
                                mon.width,
                                mon.height,
                                HUD_SYSTEM_BASE_W,
                                HUD_SYSTEM_BASE_H,
                                &v_sys,
                            ),
                            accent_primary: acc_p,
                            accent_secondary: acc_s,
                            opacity: v_sys.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_scene {
                    write_static(
                        3,
                        &mon_gpu.hud_scene_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(
                                mon.width,
                                mon.height,
                                HUD_SCENE_BASE_W,
                                HUD_SCENE_BASE_H,
                                &v_scene,
                            ),
                            accent_primary: acc_p,
                            accent_secondary: acc_s,
                            opacity: v_scene.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_brush {
                    write_static(
                        4,
                        &mon_gpu.hud_brush_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(
                                mon.width,
                                mon.height,
                                HUD_BRUSH_BASE_W,
                                HUD_BRUSH_BASE_H,
                                &v_brush,
                            ),
                            accent_primary: acc_p,
                            accent_secondary: acc_s,
                            opacity: v_brush.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_toggle {
                    write_static(
                        5,
                        &mon_gpu.hud_toggle_buf,
                        HudOverlayUniforms {
                            rect_uv: compute_widget_rect_uv(
                                mon.width,
                                mon.height,
                                HUD_TOGGLE_BASE_W,
                                HUD_TOGGLE_BASE_H,
                                &v_toggle,
                            ),
                            accent_primary: acc_p,
                            accent_secondary: acc_s,
                            opacity: v_toggle.opacity.clamp(0.15, 1.0),
                            mode: 0,
                            bar_count: 0,
                            time_sec: 0.0,
                            spectrum: [[0.0; 4]; 16],
                        },
                    );
                }

                if show_mood_wave {
                    let u = HudOverlayUniforms {
                        rect_uv: compute_widget_rect_uv(
                            mon.width,
                            mon.height,
                            HUD_MOOD_WAVE_BASE_W,
                            HUD_MOOD_WAVE_BASE_H,
                            &v_mw,
                        ),
                        accent_primary: acc_p,
                        accent_secondary: acc_s,
                        opacity: v_mw.opacity.clamp(0.15, 1.0),
                        mode: 2,
                        bar_count: 64,
                        time_sec,
                        spectrum: spectrum_vec,
                    };
                    queue.write_buffer(&mon_gpu.hud_mood_wave_buf, 0, bytemuck::bytes_of(&u));
                }

                let mut hud_pass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("Substrata HUD Overlay Pass"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Load,
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                hud_pass.set_pipeline(&self.hud_pipeline);
                if show_clock {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_clock_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_np {
                    let np_bg = if np_expanded {
                        &mon_gpu.hud_np_expanded_bg
                    } else {
                        &mon_gpu.hud_np_bg
                    };
                    hud_pass.set_bind_group(0, np_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_spec {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_spec_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_sys {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_sys_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_scene {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_scene_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_brush {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_brush_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_toggle {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_toggle_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
                if show_mood_wave {
                    hud_pass.set_bind_group(0, &mon_gpu.hud_mood_wave_bg, &[]);
                    hud_pass.draw(0..6, 0..1);
                }
            }
        }

        // Non-blocking MP4 clip capture via 3-buffer readback ring inside the same CommandEncoder.
        let _ = self.device.poll(wgpu::PollType::Poll);
        let mut finish_clip = false;
        if let Some(ref rec) = self.clip_recorder {
            let rec_w = rec.width;
            let rec_h = rec.height;
            let rec_mon = rec.monitor_index;
            let rec_fps = rec.fps.max(1);
            let is_bgra = matches!(
                self.surface_format,
                TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb
            );
            // Drain any mapped ring buffers and push BGRA frames to the encoder thread.
            for slot in &mut self.clip_readback_ring {
                let ready = slot
                    .as_ref()
                    .map(|(_, _, _, _, flag)| flag.load(std::sync::atomic::Ordering::Acquire))
                    .unwrap_or(false);
                if ready {
                    if let Some((buf, w, h, padded_row, _)) = slot.take() {
                        let slice = buf.slice(..);
                        if let Ok(data) = slice.get_mapped_range() {
                            let row_bytes = (w as usize) * 4;
                            let mut frame = vec![0u8; row_bytes * (h as usize)];
                            for y in 0..(h as usize) {
                                let src_start = y * (padded_row as usize);
                                let dst_start = y * row_bytes;
                                if src_start + row_bytes <= data.len() {
                                    let src = &data[src_start..src_start + row_bytes];
                                    let dst = &mut frame[dst_start..dst_start + row_bytes];
                                    dst.copy_from_slice(src);
                                    if !is_bgra {
                                        for px in dst.chunks_exact_mut(4) {
                                            px.swap(0, 2);
                                        }
                                    }
                                }
                            }
                            drop(data);
                            rec.push_frame(frame);
                        }
                        buf.unmap();
                    }
                }
            }
            if rec.is_complete() {
                finish_clip = true;
            } else if self.clip_last_capture.elapsed()
                >= Duration::from_secs_f64(1.0 / (rec_fps as f64))
            {
                let ring_idx = self.clip_ring_cursor % 3;
                if self.clip_readback_ring[ring_idx].is_none() {
                    if let Some((slot_idx, frame, _)) = acquired
                        .iter()
                        .find(|(si, _, _)| self.monitors[*si].window.monitor.index == rec_mon)
                    {
                        let _ = slot_idx;
                        let row_bytes = rec_w * 4;
                        let padded_row = (row_bytes + 255) & !255;
                        let buf = self.device.create_buffer(&BufferDescriptor {
                            label: Some("Substrata Clip Readback Buffer"),
                            size: (padded_row as u64) * (rec_h as u64),
                            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        });
                        encoder.copy_texture_to_buffer(
                            frame.texture.as_image_copy(),
                            TexelCopyBufferInfo {
                                buffer: &buf,
                                layout: TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(padded_row),
                                    rows_per_image: Some(rec_h),
                                },
                            },
                            Extent3d {
                                width: rec_w.min(frame.texture.width()),
                                height: rec_h.min(frame.texture.height()),
                                depth_or_array_layers: 1,
                            },
                        );
                        self.clip_readback_ring[ring_idx] = Some((
                            buf,
                            rec_w,
                            rec_h,
                            padded_row,
                            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        ));
                        self.clip_ring_cursor = self.clip_ring_cursor.wrapping_add(1);
                        self.clip_last_capture = Instant::now();
                    }
                }
            }
        }

        // Single GPU queue submission for compute + all monitors + HUD (+ optional clip copy).
        self.queue.submit(std::iter::once(encoder.finish()));

        // Schedule non-blocking map_async on newly queued readback buffers.
        for slot in &mut self.clip_readback_ring {
            if let Some((buf, _, _, _, flag)) = slot {
                if !flag.load(std::sync::atomic::Ordering::Acquire) {
                    let f = std::sync::Arc::clone(flag);
                    buf.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                        if res.is_ok() {
                            f.store(true, std::sync::atomic::Ordering::Release);
                        }
                    });
                }
            }
        }
        if finish_clip {
            if let Some(mut rec) = self.clip_recorder.take() {
                let path = rec.out_path.display().to_string();
                rec.finish();
                let err = rec.take_error();
                self.clip_pending_result = if let Some(e) = err {
                    Some((None, Some(e)))
                } else {
                    Some((Some(path), None))
                };
            }
        }

        for (_, frame, view) in acquired {
            drop(view);
            self.queue.present(frame);
        }
    }

    pub fn start_clip_recording(
        &mut self,
        monitor_index: usize,
        duration_secs: u32,
    ) -> anyhow::Result<()> {
        let Some(mon_gpu) = self
            .monitors
            .iter()
            .find(|m| m.window.monitor.index == monitor_index)
        else {
            return Err(anyhow!("Monitor {monitor_index} not found for clip recording"));
        };
        let out_path =
            crate::adapters::mf_clip_recorder::default_clip_output_path(monitor_index);
        let rec = crate::adapters::mf_clip_recorder::ClipRecorder::start(
            monitor_index,
            mon_gpu.config.width,
            mon_gpu.config.height,
            30,
            duration_secs,
            out_path,
        )?;
        self.clip_recorder = Some(rec);
        self.clip_readback_ring = [None, None, None];
        self.clip_last_capture = Instant::now() - Duration::from_secs(1);
        self.clip_pending_result = None;
        Ok(())
    }

    pub fn take_clip_status(
        &mut self,
    ) -> (
        Option<shared_protocol::ipc::ClipProgress>,
        Option<String>,
        Option<String>,
        bool,
    ) {
        if let Some(ref rec) = self.clip_recorder {
            let (elapsed_ms, total_ms) = rec.progress_ms();
            return (
                Some(shared_protocol::ipc::ClipProgress {
                    monitor_index: rec.monitor_index,
                    elapsed_ms,
                    total_ms,
                }),
                None,
                None,
                true,
            );
        }
        if let Some((path, err)) = self.clip_pending_result.take() {
            return (None, path, err, true);
        }
        (None, None, None, false)
    }

    /// Renders clean native-resolution offscreen frame(s) (shader or video) and exports PNG files.
    pub fn take_snapshot(
        &mut self,
        scene: &SceneState,
        cursor_pos: (i32, i32),
        time_sec: f32,
        telemetry: &shared_protocol::shm::TelemetrySnapshot,
        output_dir: &Path,
    ) -> anyhow::Result<Vec<String>> {
        std::fs::create_dir_all(output_dir)?;
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        let mut saved_paths = Vec::new();

        if scene.monitor_mode == MonitorMode::UnifiedCanvas && self.monitors.len() > 1 {
            let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
            let width = scene.bounds.width.clamp(1, max_dim);
            let height = scene.bounds.height.clamp(1, max_dim);
            let file_path = output_dir.join(format!("substrata_{stamp}_unified.png"));

            match scene.scene_for_monitor(0) {
                MonitorResolvedScene::Video { video } => {
                    self.render_offscreen_video_png(scene, video, None, width, height, &file_path)?;
                }
                MonitorResolvedScene::Shader { .. } => {
                    let uniforms = scene.uniforms_for_unified_canvas(
                        cursor_pos,
                        time_sec,
                        telemetry,
                        width,
                        height,
                    );
                    let mut st_uniforms = scene.shadertoy_uniforms_for_monitor(
                        &self.monitors[0].window.monitor,
                        cursor_pos,
                        false,
                        1.0 / 60.0,
                        time_sec,
                        self.frame_counter,
                        &Local::now(),
                        telemetry,
                    );
                    st_uniforms.i_resolution = [width as f32, height as f32, width as f32 / height as f32, 0.0];
                    if scene.default_shader.is_custom() {
                        self.upload_ichannel0_audio(telemetry);
                    }
                    let shader_id = scene.default_shader.clone();
                    self.render_offscreen_shader_png(
                        &shader_id,
                        &uniforms,
                        &st_uniforms,
                        width,
                        height,
                        &file_path,
                    )?;
                }
            }
            saved_paths.push(file_path.to_string_lossy().into_owned());
        } else {
            for mon_idx in 0..self.monitors.len() {
                let mon = self.monitors[mon_idx].window.monitor.clone();
                let file_path =
                    output_dir.join(format!("substrata_{stamp}_mon{}.png", mon.index));
                match scene.scene_for_monitor(mon.index) {
                    MonitorResolvedScene::Video { video } => {
                        self.render_offscreen_video_png(
                            scene,
                            video,
                            Some(&mon),
                            mon.width.max(1),
                            mon.height.max(1),
                            &file_path,
                        )?;
                    }
                    MonitorResolvedScene::Shader { shader, .. } => {
                        let shader_id = shader.clone();
                        let uniforms =
                            scene.uniforms_for_monitor(&mon, cursor_pos, time_sec, telemetry);
                        let st_uniforms = scene.shadertoy_uniforms_for_monitor(
                            &mon,
                            cursor_pos,
                            false,
                            1.0 / 60.0,
                            time_sec,
                            self.frame_counter,
                            &Local::now(),
                            telemetry,
                        );
                        if shader_id.is_custom() {
                            self.upload_ichannel0_audio(telemetry);
                        }
                        self.render_offscreen_shader_png(
                            &shader_id,
                            &uniforms,
                            &st_uniforms,
                            mon.width.max(1),
                            mon.height.max(1),
                            &file_path,
                        )?;
                    }
                }
                saved_paths.push(file_path.to_string_lossy().into_owned());
            }
        }

        info!(?saved_paths, "Saved PNG snapshot(s)");
        Ok(saved_paths)
    }

    fn render_offscreen_shader_png(
        &mut self,
        shader_id: &ShaderId,
        uniforms: &ShaderUniforms,
        shadertoy_uniforms: &ShadertoyUniforms,
        width: u32,
        height: u32,
        path: &Path,
    ) -> anyhow::Result<()> {
        let uniform_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Snapshot Uniforms"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&uniform_buf, 0, bytemuck::bytes_of(uniforms));

        let bind_group = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Snapshot BindGroup"),
            layout: &self.bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        match shader_id {
            ShaderId::AuroraFlow => {
                let interact_bg = self.compute_sim.create_fragment_interact_bg(&self.device);
                self.render_pipeline_to_png_3(
                    &self.aurora_snapshot_pipeline,
                    &bind_group,
                    Some(&interact_bg),
                    None,
                    width,
                    height,
                    path,
                )
            }
            ShaderId::BioluminescentField => {
                let interact_bg = self.compute_sim.create_fragment_interact_bg(&self.device);
                self.render_pipeline_to_png_3(
                    &self.bio_snapshot_pipeline,
                    &bind_group,
                    Some(&interact_bg),
                    None,
                    width,
                    height,
                    path,
                )
            }
            ShaderId::Physarum => {
                self.compute_sim.ensure_physarum_initialized(&self.device);
                let sim_bg = self
                    .compute_sim
                    .create_physarum_render_bg(&self.device, &uniform_buf)
                    .ok_or_else(|| anyhow!("Physarum GPU resources not initialized"))?;
                let snap_pipe = &self
                    .compute_sim
                    .physarum
                    .as_ref()
                    .ok_or_else(|| anyhow!("Physarum GPU resources not initialized"))?
                    .snapshot_pipeline;
                self.render_pipeline_to_png(snap_pipe, &sim_bg, width, height, path)
            }
            ShaderId::ParticleVortex => {
                self.compute_sim.ensure_vortex_initialized(&self.device);
                let sim_bg = self
                    .compute_sim
                    .create_vortex_render_bg(&self.device, &uniform_buf)
                    .ok_or_else(|| anyhow!("Vortex GPU resources not initialized"))?;
                let snap_pipe = &self
                    .compute_sim
                    .vortex
                    .as_ref()
                    .ok_or_else(|| anyhow!("Vortex GPU resources not initialized"))?
                    .snapshot_pipeline;
                self.render_pipeline_to_png(snap_pipe, &sim_bg, width, height, path)
            }
            ShaderId::Custom(slug) => {
                let st_buf = self.device.create_buffer(&BufferDescriptor {
                    label: Some("Snapshot Shadertoy Uniforms"),
                    size: std::mem::size_of::<ShadertoyUniforms>() as u64,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.queue
                    .write_buffer(&st_buf, 0, bytemuck::bytes_of(shadertoy_uniforms));
                let st_bg = self.device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Snapshot Shadertoy BindGroup"),
                    layout: &self.custom_channel_bgl,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: st_buf.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::TextureView(&self.ichannel0_view),
                        },
                        BindGroupEntry {
                            binding: 2,
                            resource: BindingResource::Sampler(&self.ichannel0_sampler),
                        },
                    ],
                });
                match self.custom_shaders.get_pipelines(slug) {
                    Some(CustomShaderPipelines::Wgsl { snapshot, .. }) => {
                        let interact_bg =
                            self.compute_sim.create_fragment_interact_bg(&self.device);
                        self.render_pipeline_to_png_3(
                            snapshot,
                            &bind_group,
                            Some(&interact_bg),
                            Some(&st_bg),
                            width,
                            height,
                            path,
                        )
                    }
                    Some(CustomShaderPipelines::Glsl { snapshot, .. }) => {
                        self.render_pipeline_to_png_3(
                            snapshot, &st_bg, None, None, width, height, path,
                        )
                    }
                    None => {
                        let interact_bg =
                            self.compute_sim.create_fragment_interact_bg(&self.device);
                        self.render_pipeline_to_png_3(
                            &self.aurora_snapshot_pipeline,
                            &bind_group,
                            Some(&interact_bg),
                            None,
                            width,
                            height,
                            path,
                        )
                    }
                }
            }
        }
    }

    fn render_offscreen_video_png(
        &self,
        scene: &SceneState,
        video: &VideoSceneConfig,
        monitor: Option<&shared_protocol::topology::MonitorRect>,
        width: u32,
        height: u32,
        path: &Path,
    ) -> anyhow::Result<()> {
        let (vw, vh, is_nv12, primary_view, uv_view) =
            if let Some(slot) = self.video_slots.get(&video.path) {
                (
                    slot.width,
                    slot.height,
                    slot.format == VideoPixelFormat::Nv12,
                    &slot.view_primary,
                    slot.view_uv.as_ref().unwrap_or(&self.dummy_uv_view),
                )
            } else {
                (
                    1,
                    1,
                    false,
                    &self.dummy_primary_view,
                    &self.dummy_uv_view,
                )
            };

        let uniforms = match monitor {
            Some(mon) => scene.video_uniforms_for_monitor(mon, video, vw, vh, is_nv12),
            None => scene.video_uniforms_for_unified_canvas(video, vw, vh, is_nv12, width, height),
        };

        let uniform_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Snapshot Video Uniforms"),
            size: std::mem::size_of::<VideoUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let bind_group = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Snapshot Video BindGroup"),
            layout: &self.video_bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.video_sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(primary_view),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(uv_view),
                },
            ],
        });

        self.render_pipeline_to_png(&self.video_snapshot_pipeline, &bind_group, width, height, path)
    }

    fn render_pipeline_to_png(
        &self,
        pipeline: &RenderPipeline,
        bind_group: &BindGroup,
        width: u32,
        height: u32,
        path: &Path,
    ) -> anyhow::Result<()> {
        self.render_pipeline_to_png_3(pipeline, bind_group, None, None, width, height, path)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pipeline_to_png_3(
        &self,
        pipeline: &RenderPipeline,
        bind_group: &BindGroup,
        second_bind_group: Option<&BindGroup>,
        third_bind_group: Option<&BindGroup>,
        width: u32,
        height: u32,
        path: &Path,
    ) -> anyhow::Result<()> {
        let texture = self.device.create_texture(&TextureDescriptor {
            label: Some("Snapshot Texture"),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&TextureViewDescriptor::default());

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded_bytes_per_row = width * 4;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let buffer_size = (padded_bytes_per_row as u64) * (height as u64);

        let staging_buf = self.device.create_buffer(&BufferDescriptor {
            label: Some("Snapshot Readback Buffer"),
            size: buffer_size,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("Snapshot Encoder"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Snapshot Pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(pipeline);
            rpass.set_bind_group(0, bind_group, &[]);
            if let Some(bg2) = second_bind_group {
                rpass.set_bind_group(1, bg2, &[]);
            }
            if let Some(bg3) = third_bind_group {
                rpass.set_bind_group(2, bg3, &[]);
            }
            rpass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            TexelCopyBufferInfo {
                buffer: &staging_buf,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let idx = self.queue.submit(std::iter::once(encoder.finish()));

        let slice = staging_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: idx,
            timeout: None,
        });
        rx.recv()
            .context("Snapshot buffer map callback dropped")?
            .context("Failed to map snapshot buffer")?;

        let mapped = slice
            .get_mapped_range()
            .context("Failed to get mapped snapshot buffer range")?;
        let mut rgba = Vec::with_capacity((unpadded_bytes_per_row * height) as usize);
        for row in 0..height as usize {
            let start = row * padded_bytes_per_row as usize;
            let end = start + unpadded_bytes_per_row as usize;
            rgba.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        staging_buf.unmap();

        let file = File::create(path)?;
        let writer = BufWriter::new(file);
        let mut png_encoder = png::Encoder::new(writer, width, height);
        png_encoder.set_color(png::ColorType::Rgba);
        png_encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = png_encoder.write_header()?;
        png_writer.write_image_data(&rgba)?;

        let _ = self.surface_format;
        Ok(())
    }
}

fn create_bloom_texture(device: &Device, width: u32, height: u32) -> (Texture, TextureView) {
    let tex = device.create_texture(&TextureDescriptor {
        label: Some("Monitor Half-Res Bloom Buffer"),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: SCENE_OFFSCREEN_FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&TextureViewDescriptor::default());
    (tex, view)
}

fn create_monitor_offscreen_resources(
    device: &Device,
    post_fx_bgl: &BindGroupLayout,
    bloom_bgl: &BindGroupLayout,
    sampler: &Sampler,
    width: u32,
    height: u32,
    post_fx_buf: &Buffer,
    bloom_view: &TextureView,
) -> (Texture, TextureView, BindGroup, BindGroup) {
    let tex = device.create_texture(&TextureDescriptor {
        label: Some("Monitor Offscreen Scene Buffer"),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: SCENE_OFFSCREEN_FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&TextureViewDescriptor::default());
    let bg = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Monitor PostFX BindGroup"),
        layout: post_fx_bgl,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: post_fx_buf.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::TextureView(bloom_view),
            },
        ],
    });
    let bloom_input_bg = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Monitor Bloom Input BindGroup"),
        layout: bloom_bgl,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: post_fx_buf.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(&view),
            },
        ],
    });
    (tex, view, bg, bloom_input_bg)
}

fn create_video_texture(
    device: &Device,
    width: u32,
    height: u32,
    format: TextureFormat,
    label: &str,
) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn create_hud_texture_slot(device: &Device, width: u32, height: u32, label: &str) -> HudTextureSlot {
    let tex = create_video_texture(device, width, height, TextureFormat::Rgba8Unorm, label);
    let view = tex.create_view(&TextureViewDescriptor::default());
    HudTextureSlot {
        _tex: tex,
        view,
        width,
        height,
        last_key: None,
    }
}

fn create_alpha_overlay_pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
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
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_fullscreen_pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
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

#[cfg(test)]
mod tests {
    #[test]
    fn wgsl_shaders_parse_and_validate_with_naga() {
        let shaders = [
            ("aurora_flow.wgsl", include_str!("../shaders/aurora_flow.wgsl")),
            (
                "bioluminescent_field.wgsl",
                include_str!("../shaders/bioluminescent_field.wgsl"),
            ),
            (
                "physarum.wgsl",
                include_str!("../shaders/physarum.wgsl"),
            ),
            (
                "particle_vortex.wgsl",
                include_str!("../shaders/particle_vortex.wgsl"),
            ),
            (
                "canvas_brush.wgsl",
                include_str!("../shaders/canvas_brush.wgsl"),
            ),
            (
                "video_wallpaper.wgsl",
                include_str!("../shaders/video_wallpaper.wgsl"),
            ),
            (
                "hud_overlay.wgsl",
                include_str!("../shaders/hud_overlay.wgsl"),
            ),
            ("post_fx.wgsl", include_str!("../shaders/post_fx.wgsl")),
        ];

        for (name, src) in shaders {
            let module = wgpu::naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|err| panic!("Failed to parse {name}: {}", err.emit_to_string(src)));
            let mut validator = wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|err| panic!("Failed to validate {name}: {err:#?}"));
        }
    }

    #[test]
    fn post_fx_shader_contains_cas_and_bloom_threshold_and_validates() {
        let src = include_str!("../shaders/post_fx.wgsl");
        assert!(src.contains("fn apply_cas("));
        assert!(src.contains("fn fs_bloom_threshold("));
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|err| panic!("Failed to parse post_fx.wgsl: {}", err.emit_to_string(src)));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("post_fx.wgsl validation failed");
    }

    #[test]
    fn is_post_fx_identity_respects_overlay_target_monitor_and_fx_params() {
        use super::*;
        use shared_protocol::config::{LayerBlendMode, OverlayLayerConfig, PostFxConfig, SubstrataConfig};
        use shared_protocol::topology::MonitorRect;

        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.post_fx = PostFxConfig::default();
        cfg.overlay_layer = OverlayLayerConfig {
            overlay_sim: OverlaySimKind::ParticleVortex,
            blend_mode: LayerBlendMode::Additive,
            opacity: 0.7,
            target_monitor: Some(1),
        };
        let monitors = vec![
            MonitorRect {
                index: 0,
                name: "M0".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: true,
            },
            MonitorRect {
                index: 1,
                name: "M1".into(),
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: false,
            },
        ];
        let mut scene = SceneState::from_config(&cfg, monitors);
        scene.modulated.overlay_opacity = 0.7;

        assert!(is_post_fx_identity(&scene, 0), "Monitor 0 has no overlay and neutral Post-FX");
        assert!(!is_post_fx_identity(&scene, 1), "Monitor 1 has active overlay");

        scene.post_fx.bloom_strength = 0.25;
        scene.modulated.bloom_strength = 0.25;
        assert!(!is_post_fx_identity(&scene, 0), "Non-zero bloom disables fast-path");

        scene.post_fx.enabled = false;
        assert!(is_post_fx_identity(&scene, 0), "Disabled Post-FX restores fast-path on Monitor 0");
        assert!(!is_post_fx_identity(&scene, 1), "Overlay still disables fast-path on Monitor 1");
    }
}
