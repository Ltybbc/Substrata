//! Platform-agnostic scene state, smooth palette morphing, and GPU uniform construction.

use crate::domain::hud::{HudMoodState, HudNowPlayingState, HudSceneInfoState};
use bytemuck::{Pod, Zeroable};
use chrono::{Datelike, Timelike};
use shared_protocol::config::{
    AppLocale, AtmosphereCycleConfig, AtmospherePreset, CanvasInteractionConfig, HudConfig,
    HudWidgetConfig, ModSource, ModTarget, ModulationRoute, MonitorMode, MonitorShaderOverride,
    OverlayLayerConfig, PostFxConfig, ShaderId, ShaderParams, SubstrataConfig, TimeOfDayMode,
    VideoScaleMode, VideoSceneConfig, VisualSceneKind, WeatherCondition, MAX_MODULATION_ROUTES,
};
use shared_protocol::hud_layout::{widget_config, HudWidgetId};
use shared_protocol::shm::{TelemetrySnapshot, SPECTRUM_BANDS};
use shared_protocol::topology::{
    compute_virtual_bounds, cursor_to_monitor_uv, cursor_to_sim_brush_uv, monitor_uv_region,
    MonitorRect, VirtualDesktopBounds,
};
use std::collections::BTreeMap;

/// Default smooth palette transition duration in seconds (silky, seamless color morphing).
pub const PALETTE_MORPH_DURATION_SEC: f32 = 2.6;

/// 16-byte aligned uniform block shared identically with `aurora_flow.wgsl`,
/// `bioluminescent_field.wgsl`, compute shaders, and native custom `.wgsl` shaders.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ShaderUniforms {
    pub palette: [[f32; 4]; 4],
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub cursor_uv: [f32; 2],
    pub resolution: [f32; 2],
    pub time: f32,
    pub aspect: f32,
    pub speed: f32,
    pub intensity: f32,
    pub cursor_reactivity: f32,
    pub audio_reactivity: f32,
    pub audio_bass: f32,
    pub audio_mid: f32,
    pub audio_high: f32,
    pub audio_overall: f32,
    pub monitor_index: u32,
    pub _pad: f32,
    pub spectrum: [[f32; 4]; 16],
    pub custom_params: [[f32; 4]; 4],
}

/// 16-byte aligned Shadertoy/ISF uniform block bound to custom `.glsl` / `.wgsl` shaders.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ShadertoyUniforms {
    pub i_resolution: [f32; 4],
    pub i_time: f32,
    pub i_time_delta: f32,
    pub i_frame: i32,
    pub i_frame_rate: f32,
    pub i_mouse: [f32; 4],
    pub i_date: [f32; 4],
    pub custom_params: [[f32; 4]; 4],
    pub palette: [[f32; 4]; 4],
    pub audio_bands: [f32; 4],
}

/// 16-byte aligned uniform block shared identically with `video_wallpaper.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct VideoUniforms {
    pub uv_offset: [f32; 2],
    pub uv_scale: [f32; 2],
    pub video_aspect: f32,
    pub canvas_aspect: f32,
    pub scale_mode: u32,
    pub pixel_format: u32,
    pub brightness: f32,
    pub saturation: f32,
    pub _pad: [f32; 2],
}

/// 16-byte aligned uniform block shared across compute & fragment shaders for Canvas Interaction.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct InteractionUniforms {
    pub brush_uv: [f32; 2],
    pub prev_brush_uv: [f32; 2],
    pub brush_mode: u32,
    pub paint_flags: u32,
    pub brush_size: f32,
    pub sim_density: f32,
    pub dt_sec: f32,
    pub time: f32,
    pub sim_width: u32,
    pub sim_height: u32,
    pub active_count: u32,
    pub overlay_opacity: f32,
    pub vortex_force: f32,
    pub _pad2: u32,
}

/// 16-byte aligned uniform block shared identically with `post_fx.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct PostFxUniforms {
    pub resolution: [f32; 2],
    pub time: f32,
    pub enabled: u32,
    pub bloom_strength: f32,
    pub bloom_threshold: f32,
    pub chromatic_aberration: f32,
    pub vignette: f32,
    pub film_grain: f32,
    pub hue_shift_rad: f32,
    pub saturation: f32,
    pub _pad: f32,
    pub sharpen_enabled: u32,
    pub sharpness: f32,
    pub half_res_bloom: u32,
    pub _pad2: f32,
}

/// Real-time normalized source values sampled once per frame for the Modulation Matrix.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModSourceInputs {
    pub sub_bass: f32,
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub spectral_flux: f32,
    pub overall_rms: f32,
    pub cursor_speed: f32,
}

impl ModSourceInputs {
    #[inline]
    pub fn get(self, source: ModSource) -> f32 {
        let raw = match source {
            ModSource::SubBass => self.sub_bass,
            ModSource::Bass => self.bass,
            ModSource::Mid => self.mid,
            ModSource::High => self.high,
            ModSource::SpectralFlux => self.spectral_flux,
            ModSource::OverallRms => self.overall_rms,
            ModSource::CursorSpeed => self.cursor_speed,
        };
        raw.clamp(0.0, 1.0)
    }
}

/// Effective modulated parameters computed once per frame on CPU (zero allocations).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatedValues {
    pub speed_delta: f32,
    pub intensity_delta: f32,
    pub bloom_strength: f32,
    pub chromatic_aberration: f32,
    pub hue_shift_deg: f32,
    pub overlay_opacity: f32,
    pub vortex_force: f32,
}

impl Default for ModulatedValues {
    fn default() -> Self {
        Self {
            speed_delta: 0.0,
            intensity_delta: 0.0,
            bloom_strength: 0.0,
            chromatic_aberration: 0.0,
            hue_shift_deg: 0.0,
            overlay_opacity: 0.70,
            vortex_force: 1.0,
        }
    }
}

/// Zero-allocation per-frame Audio Modulation Matrix evaluator with fixed smoothing slots.
#[derive(Debug, Clone)]
pub struct ModulationEvaluator {
    smoothed_routes: [f32; MAX_MODULATION_ROUTES],
}

impl Default for ModulationEvaluator {
    fn default() -> Self {
        Self {
            smoothed_routes: [0.0; MAX_MODULATION_ROUTES],
        }
    }
}

impl ModulationEvaluator {
    pub fn evaluate(
        &mut self,
        routes: &[ModulationRoute],
        inputs: ModSourceInputs,
        dt_sec: f32,
        base_post_fx: &PostFxConfig,
        base_overlay: &OverlayLayerConfig,
    ) -> ModulatedValues {
        let mut speed_delta = 0.0f32;
        let mut intensity_delta = 0.0f32;
        let mut bloom_delta = 0.0f32;
        let mut ca_delta = 0.0f32;
        let mut hue_delta = 0.0f32;
        let mut overlay_delta = 0.0f32;
        let mut vortex_delta = 0.0f32;

        let dt_norm = (dt_sec * 60.0).clamp(0.1, 4.0);

        for i in 0..MAX_MODULATION_ROUTES {
            let Some(route) = routes.get(i) else {
                self.smoothed_routes[i] = 0.0;
                continue;
            };
            if !route.enabled {
                self.smoothed_routes[i] = 0.0;
                continue;
            }
            let raw = inputs.get(route.source);
            let t = route.threshold.clamp(0.0, 0.8);
            let gated = if raw <= t {
                0.0
            } else {
                ((raw - t) / (1.0 - t).max(0.05)).clamp(0.0, 1.0)
            };

            let s = route.smoothing.clamp(0.0, 0.95);
            let alpha = if s <= 0.0001 {
                1.0
            } else {
                (1.0 - s.powf(dt_norm)).clamp(0.0, 1.0)
            };
            let prev = self.smoothed_routes[i];
            let smoothed = prev + (gated - prev) * alpha;
            self.smoothed_routes[i] = smoothed;

            let contrib = smoothed * route.amount.clamp(-1.0, 1.0);
            match route.target {
                ModTarget::ShaderSpeed => speed_delta += contrib,
                ModTarget::ShaderIntensity => intensity_delta += contrib,
                ModTarget::BloomStrength => bloom_delta += contrib,
                ModTarget::ChromaticAberration => ca_delta += contrib,
                ModTarget::HueShift => hue_delta += contrib,
                ModTarget::OverlayOpacity => overlay_delta += contrib,
                ModTarget::VortexForce => vortex_delta += contrib,
            }
        }

        ModulatedValues {
            speed_delta,
            intensity_delta,
            bloom_strength: (base_post_fx.bloom_strength + bloom_delta * 1.0).clamp(0.0, 1.5),
            chromatic_aberration: (base_post_fx.chromatic_aberration + ca_delta * 0.85)
                .clamp(0.0, 1.0),
            hue_shift_deg: (base_post_fx.hue_shift + hue_delta * 180.0).clamp(-180.0, 180.0),
            overlay_opacity: (base_overlay.opacity + overlay_delta * 1.0).clamp(0.0, 1.0),
            vortex_force: (1.0 + vortex_delta * 1.5).clamp(0.1, 3.0),
        }
    }
}

/// Applies subtle Day/Night & Weather tinting to a 4-color RGBA palette.
pub fn apply_atmosphere_tint(
    palette: [[f32; 4]; 4],
    cycle: &AtmosphereCycleConfig,
    hour_0_23: u32,
) -> [[f32; 4]; 4] {
    if !cycle.enabled {
        return palette;
    }
    let tod = cycle.time_of_day.resolve_for_hour(hour_0_23);
    let (tod_tint, tod_strength) = match tod {
        TimeOfDayMode::Morning => ([0.95, 0.78, 0.62], 0.16f32),
        TimeOfDayMode::Day => ([0.72, 0.86, 1.0], 0.14f32),
        TimeOfDayMode::Sunset => ([0.98, 0.50, 0.34], 0.22f32),
        TimeOfDayMode::Night | TimeOfDayMode::Auto => ([0.14, 0.20, 0.42], 0.20f32),
    };
    let (wx_tint, wx_strength) = match cycle.weather {
        WeatherCondition::Clear => ([1.0, 1.0, 1.0], 0.0f32),
        WeatherCondition::Rain => ([0.36, 0.50, 0.66], 0.18f32),
        WeatherCondition::Storm => ([0.24, 0.30, 0.48], 0.26f32),
    };

    let mut out = palette;
    for (i, color) in out.iter_mut().enumerate() {
        // Keep deep background stop subtly tinted while preserving contrast.
        let stop_scale = if i == 0 { 0.45 } else { 1.0 };
        for c in 0..3 {
            let mut v = color[c];
            v = v * (1.0 - tod_strength * stop_scale) + tod_tint[c] * (tod_strength * stop_scale);
            if wx_strength > 0.0 {
                v = v * (1.0 - wx_strength * stop_scale) + wx_tint[c] * (wx_strength * stop_scale);
            }
            color[c] = v.clamp(0.0, 1.0);
        }
        color[3] = 1.0;
    }
    out
}

/// Smoothly interpolates a 4-color RGBA palette using a cubic smoothstep curve.
#[derive(Debug, Clone, PartialEq)]
pub struct PaletteMorpher {
    start: [[f32; 4]; 4],
    current: [[f32; 4]; 4],
    target: [[f32; 4]; 4],
    progress: f32,
    duration_sec: f32,
}

impl PaletteMorpher {
    pub fn new(initial: [[f32; 4]; 4], duration_sec: f32) -> Self {
        Self {
            start: initial,
            current: initial,
            target: initial,
            progress: 1.0,
            duration_sec: duration_sec.max(0.05),
        }
    }

    /// Starts a smooth transition to `next` unless `next` already matches the active target.
    pub fn set_target(&mut self, next: [[f32; 4]; 4]) {
        if palettes_approx_eq(&self.target, &next) {
            return;
        }
        self.start = self.current;
        self.target = next;
        self.progress = 0.0;
    }

    /// Advances interpolation by `dt_sec` seconds.
    pub fn advance(&mut self, dt_sec: f32) {
        if self.progress >= 1.0 || dt_sec <= 0.0 {
            return;
        }
        self.progress = (self.progress + dt_sec / self.duration_sec).clamp(0.0, 1.0);
        if self.progress >= 1.0 {
            self.current = self.target;
            return;
        }
        let t = self.progress;
        let s = t * t * (3.0 - 2.0 * t); // cubic smoothstep
        for i in 0..4 {
            for c in 0..4 {
                self.current[i][c] = self.start[i][c] + (self.target[i][c] - self.start[i][c]) * s;
            }
        }
    }

    pub fn current(&self) -> [[f32; 4]; 4] {
        self.current
    }
}

fn palettes_approx_eq(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> bool {
    for i in 0..4 {
        for c in 0..4 {
            if (a[i][c] - b[i][c]).abs() > 1e-4 {
                return false;
            }
        }
    }
    true
}

/// Resolved visual scene for one monitor surface.
#[derive(Debug, Clone)]
pub enum MonitorResolvedScene<'a> {
    Shader {
        shader: &'a ShaderId,
        _params: &'a ShaderParams,
    },
    Video {
        video: &'a VideoSceneConfig,
    },
}

/// Active rendering configuration across all monitors.
#[derive(Debug, Clone)]
pub struct SceneState {
    pub monitor_mode: MonitorMode,
    pub default_shader: ShaderId,
    pub default_params: ShaderParams,
    pub default_scene_kind: VisualSceneKind,
    pub default_video: Option<VideoSceneConfig>,
    pub per_monitor_shaders: BTreeMap<String, MonitorShaderOverride>,
    pub palette_override: Option<[[f32; 4]; 4]>,
    pub global_morph: PaletteMorpher,
    pub per_monitor_morphs: BTreeMap<usize, PaletteMorpher>,
    pub snapshots_dir: String,
    pub monitors: Vec<MonitorRect>,
    pub bounds: VirtualDesktopBounds,
    pub locale: AppLocale,
    pub hud_config: HudConfig,
    pub hud_visual_pos: [(f32, f32); 8],
    pub hud_now_playing: HudNowPlayingState,
    pub hud_scene_info: HudSceneInfoState,
    pub hud_mood: HudMoodState,
    pub canvas_interaction: CanvasInteractionConfig,
    pub atmosphere_cycle: AtmosphereCycleConfig,
    pub overlay_layer: OverlayLayerConfig,
    pub post_fx: PostFxConfig,
    pub modulation_routes: Vec<ModulationRoute>,
    mod_evaluator: ModulationEvaluator,
    pub modulated: ModulatedValues,
    prev_cursor_norm: [f32; 2],
    smoothed_cursor_speed: f32,
    last_atmosphere_hour: u32,
    pub perf_paused_all: bool,
    pub perf_paused_monitors: Vec<usize>,
    pub perf_throttle_fps: Option<u32>,
    smoothed_bass: f32,
    smoothed_mid: f32,
    smoothed_high: f32,
    smoothed_overall: f32,
}

impl SceneState {
    pub fn from_config(config: &SubstrataConfig, monitors: Vec<MonitorRect>) -> Self {
        let preset = config.active_preset_or_first();
        let bounds = compute_virtual_bounds(&monitors);
        let hour = chrono::Local::now().hour();
        let mut per_monitor_morphs = BTreeMap::new();
        for (k, ov) in &preset.per_monitor_shaders {
            if let Ok(idx) = k.parse::<usize>() {
                let initial = apply_atmosphere_tint(ov.params.palette, &config.atmosphere_cycle, hour);
                per_monitor_morphs.insert(
                    idx,
                    PaletteMorpher::new(initial, PALETTE_MORPH_DURATION_SEC),
                );
            }
        }
        let global_initial =
            apply_atmosphere_tint(preset.shader_params.palette, &config.atmosphere_cycle, hour);
        let mut hud_visual_pos = [(0.0f32, 0.0f32); 8];
        for id in HudWidgetId::ALL {
            let c = widget_config(&config.hud, id);
            hud_visual_pos[id.as_index()] = (c.x_percent, c.y_percent);
        }
        Self {
            monitor_mode: config.monitor_mode,
            default_shader: preset.shader.clone(),
            default_params: preset.shader_params.clone(),
            default_scene_kind: preset.scene_kind,
            default_video: preset.video.clone(),
            per_monitor_shaders: preset.per_monitor_shaders.clone(),
            palette_override: None,
            global_morph: PaletteMorpher::new(global_initial, PALETTE_MORPH_DURATION_SEC),
            per_monitor_morphs,
            snapshots_dir: config.snapshots_dir.clone(),
            monitors,
            bounds,
            locale: config.locale,
            hud_config: config.hud.clone(),
            hud_visual_pos,
            hud_now_playing: HudNowPlayingState::default(),
            hud_scene_info: HudSceneInfoState {
                preset_id: preset.id.clone(),
                preset_name: preset.name.clone(),
                active_voices: preset.audio_sources.len(),
            },
            hud_mood: HudMoodState {
                palette: global_initial,
                ..HudMoodState::default()
            },
            canvas_interaction: config.canvas_interaction.clone(),
            atmosphere_cycle: config.atmosphere_cycle.clone(),
            overlay_layer: config.overlay_layer.clone(),
            post_fx: config.post_fx.clone(),
            modulation_routes: config.modulation_routes.clone(),
            mod_evaluator: ModulationEvaluator::default(),
            modulated: ModulatedValues {
                bloom_strength: config.post_fx.bloom_strength,
                chromatic_aberration: config.post_fx.chromatic_aberration,
                hue_shift_deg: config.post_fx.hue_shift,
                overlay_opacity: config.overlay_layer.opacity,
                ..ModulatedValues::default()
            },
            prev_cursor_norm: [0.5, 0.5],
            smoothed_cursor_speed: 0.0,
            last_atmosphere_hour: hour,
            perf_paused_all: false,
            perf_paused_monitors: Vec::new(),
            perf_throttle_fps: None,
            smoothed_bass: 0.0,
            smoothed_mid: 0.0,
            smoothed_high: 0.0,
            smoothed_overall: 0.0,
        }
    }

    pub fn update_monitors(&mut self, monitors: Vec<MonitorRect>) {
        self.bounds = compute_virtual_bounds(&monitors);
        self.monitors = monitors;
    }

    pub fn active_palette_accent(&self, monitor_index: usize) -> ([f32; 4], [f32; 4]) {
        let pal = self.effective_palette_for_monitor(monitor_index);
        (pal[1], pal[2])
    }

    fn tinted_target(&self, base: [[f32; 4]; 4], hour: u32) -> [[f32; 4]; 4] {
        apply_atmosphere_tint(base, &self.atmosphere_cycle, hour)
    }

    fn refresh_all_morph_targets(&mut self, hour: u32) {
        let global_base = self.palette_override.unwrap_or(self.default_params.palette);
        let global_target = self.tinted_target(global_base, hour);
        self.global_morph.set_target(global_target);

        let cycle = self.atmosphere_cycle.clone();
        let pal_override = self.palette_override;
        for (k, ov) in &self.per_monitor_shaders {
            if let Ok(idx) = k.parse::<usize>() {
                let base = pal_override.unwrap_or(ov.params.palette);
                let target = apply_atmosphere_tint(base, &cycle, hour);
                self.per_monitor_morphs
                    .entry(idx)
                    .and_modify(|m| m.set_target(target))
                    .or_insert_with(|| PaletteMorpher::new(target, PALETTE_MORPH_DURATION_SEC));
            }
        }
    }

    pub fn set_atmosphere_cycle(&mut self, cycle: AtmosphereCycleConfig) {
        self.atmosphere_cycle = cycle;
        let hour = chrono::Local::now().hour();
        self.last_atmosphere_hour = hour;
        self.refresh_all_morph_targets(hour);
    }

    pub fn refresh_atmosphere_cycle_if_needed(&mut self) {
        if !self.atmosphere_cycle.enabled || self.atmosphere_cycle.time_of_day != TimeOfDayMode::Auto
        {
            return;
        }
        let hour = chrono::Local::now().hour();
        if hour != self.last_atmosphere_hour {
            self.last_atmosphere_hour = hour;
            self.refresh_all_morph_targets(hour);
        }
    }

    pub fn apply_preset(&mut self, preset: &AtmospherePreset) {
        self.default_shader = preset.shader.clone();
        self.default_params = preset.shader_params.clone();
        self.default_scene_kind = preset.scene_kind;
        self.default_video = preset.video.clone();
        self.per_monitor_shaders = preset.per_monitor_shaders.clone();
        self.hud_scene_info = HudSceneInfoState {
            preset_id: preset.id.clone(),
            preset_name: preset.name.clone(),
            active_voices: preset.audio_sources.len(),
        };

        let hour = chrono::Local::now().hour();
        self.last_atmosphere_hour = hour;
        self.refresh_all_morph_targets(hour);
    }

    pub fn set_shader(
        &mut self,
        monitor_index: Option<usize>,
        shader: ShaderId,
        params: ShaderParams,
    ) {
        let hour = chrono::Local::now().hour();
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                if let Some(existing) = self.per_monitor_shaders.get(&key) {
                    // Never clobber or reset an active Video monitor when updating shader params.
                    if existing.scene_kind == VisualSceneKind::Video {
                        return;
                    }
                }
                let existing_video = self
                    .per_monitor_shaders
                    .get(&key)
                    .and_then(|ov| ov.video.clone());
                let base_pal = self.palette_override.unwrap_or(params.palette);
                let target_pal = self.tinted_target(base_pal, hour);
                self.per_monitor_shaders.insert(
                    key,
                    MonitorShaderOverride {
                        shader,
                        params: params.clone(),
                        scene_kind: VisualSceneKind::Shader,
                        video: existing_video,
                    },
                );
                self.per_monitor_morphs
                    .entry(idx)
                    .and_modify(|m| m.set_target(target_pal))
                    .or_insert_with(|| PaletteMorpher::new(target_pal, PALETTE_MORPH_DURATION_SEC));
            }
            None => {
                self.default_shader = shader.clone();
                self.default_params = params.clone();
                if self.default_scene_kind != VisualSceneKind::Video {
                    self.default_scene_kind = VisualSceneKind::Shader;
                }
                let base_pal = self.palette_override.unwrap_or(params.palette);
                let target_pal = self.tinted_target(base_pal, hour);
                self.global_morph.set_target(target_pal);

                for (k, ov) in &mut self.per_monitor_shaders {
                    // Only update monitors currently running a Shader scene.
                    if ov.scene_kind != VisualSceneKind::Shader {
                        continue;
                    }
                    ov.shader = shader.clone();
                    ov.params = params.clone();
                    if let Ok(idx) = k.parse::<usize>() {
                        self.per_monitor_morphs
                            .entry(idx)
                            .and_modify(|m| m.set_target(target_pal))
                            .or_insert_with(|| {
                                PaletteMorpher::new(target_pal, PALETTE_MORPH_DURATION_SEC)
                            });
                    }
                }
            }
        }
    }

    pub fn set_video_scene(&mut self, monitor_index: Option<usize>, video: VideoSceneConfig) {
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                let entry = self
                    .per_monitor_shaders
                    .entry(key)
                    .or_insert_with(|| MonitorShaderOverride {
                        shader: self.default_shader.clone(),
                        params: self.default_params.clone(),
                        scene_kind: VisualSceneKind::Video,
                        video: None,
                    });
                entry.scene_kind = VisualSceneKind::Video;
                entry.video = Some(video);
            }
            None => {
                self.default_scene_kind = VisualSceneKind::Video;
                self.default_video = Some(video.clone());
                for ov in self.per_monitor_shaders.values_mut() {
                    ov.scene_kind = VisualSceneKind::Video;
                    ov.video = Some(video.clone());
                }
            }
        }
    }

    pub fn set_scene_kind(&mut self, monitor_index: Option<usize>, kind: VisualSceneKind) {
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                let entry = self
                    .per_monitor_shaders
                    .entry(key)
                    .or_insert_with(|| MonitorShaderOverride {
                        shader: self.default_shader.clone(),
                        params: self.default_params.clone(),
                        scene_kind: kind,
                        video: self.default_video.clone(),
                    });
                entry.scene_kind = kind;
            }
            None => {
                self.default_scene_kind = kind;
                for ov in self.per_monitor_shaders.values_mut() {
                    ov.scene_kind = kind;
                }
            }
        }
    }

    /// Sets or clears a live album-art palette override; shaders morph smoothly toward the target.
    pub fn set_palette_override(&mut self, palette: Option<[[f32; 4]; 4]>) {
        self.palette_override = palette;
        let hour = chrono::Local::now().hour();
        self.last_atmosphere_hour = hour;
        self.refresh_all_morph_targets(hour);
    }

    /// Snaps a widget's smoothed visual coordinates immediately to its target (e.g. while dragging).
    pub fn snap_hud_visual_pos(&mut self, id: HudWidgetId) {
        let c = widget_config(&self.hud_config, id);
        self.hud_visual_pos[id.as_index()] = (c.x_percent, c.y_percent);
    }

    /// Returns a widget config with smoothly eased `(x_percent, y_percent)` for rendering.
    pub fn visual_hud_widget_config(&self, id: HudWidgetId) -> HudWidgetConfig {
        let mut cfg = widget_config(&self.hud_config, id).clone();
        let (vx, vy) = self.hud_visual_pos[id.as_index()];
        cfg.x_percent = vx;
        cfg.y_percent = vy;
        cfg
    }

    /// Advances smooth palette morphing and HUD widget easing by `dt_sec`.
    pub fn advance(&mut self, dt_sec: f32) {
        self.global_morph.advance(dt_sec);
        for morph in self.per_monitor_morphs.values_mut() {
            morph.advance(dt_sec);
        }
        if dt_sec > 0.0 {
            let ease = (1.0 - (-dt_sec * 14.0).exp()).clamp(0.0, 1.0);
            for id in HudWidgetId::ALL {
                let target = widget_config(&self.hud_config, id);
                let slot = &mut self.hud_visual_pos[id.as_index()];
                let dx = target.x_percent - slot.0;
                let dy = target.y_percent - slot.1;
                if dx.abs() < 0.04 && dy.abs() < 0.04 {
                    slot.0 = target.x_percent;
                    slot.1 = target.y_percent;
                } else {
                    slot.0 += dx * ease;
                    slot.1 += dy * ease;
                }
            }
        }
    }

    /// Updates smoothed audio telemetry once per rendered frame.
    pub fn update_telemetry(&mut self, telemetry: &TelemetrySnapshot) {
        let (tb, tm, th, to) = if telemetry.master_muted {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (
                telemetry.bass,
                telemetry.mid,
                telemetry.high,
                telemetry.overall,
            )
        };
        self.smoothed_bass = self.smoothed_bass * 0.72 + tb * 0.28;
        self.smoothed_mid = self.smoothed_mid * 0.72 + tm * 0.28;
        self.smoothed_high = self.smoothed_high * 0.72 + th * 0.28;
        self.smoothed_overall = self.smoothed_overall * 0.72 + to * 0.28;
    }

    /// Evaluates the Audio Modulation Matrix once per frame on CPU (zero allocation).
    pub fn update_modulation(
        &mut self,
        cursor_pos: (i32, i32),
        dt_sec: f32,
        telemetry: &TelemetrySnapshot,
    ) {
        let cur_norm =
            shared_protocol::topology::cursor_to_normalized(cursor_pos.0, cursor_pos.1, &self.bounds);
        let dx = cur_norm[0] - self.prev_cursor_norm[0];
        let dy = cur_norm[1] - self.prev_cursor_norm[1];
        self.prev_cursor_norm = cur_norm;
        let inst_speed = ((dx * dx + dy * dy).sqrt() / dt_sec.max(0.004) * 0.45).clamp(0.0, 1.0);
        self.smoothed_cursor_speed = if inst_speed > self.smoothed_cursor_speed {
            self.smoothed_cursor_speed * 0.35 + inst_speed * 0.65
        } else {
            self.smoothed_cursor_speed * 0.85 + inst_speed * 0.15
        };

        let (sub_bass, bass, mid, high, flux, overall) = if telemetry.master_muted {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            let sub = (telemetry.spectrum[0]
                + telemetry.spectrum[1]
                + telemetry.spectrum[2]
                + telemetry.spectrum[3])
                * 0.25;
            (
                sub.clamp(0.0, 1.0),
                telemetry.bass.clamp(0.0, 1.0),
                telemetry.mid.clamp(0.0, 1.0),
                telemetry.high.clamp(0.0, 1.0),
                telemetry.spectral_flux.clamp(0.0, 1.0),
                telemetry.overall.clamp(0.0, 1.0),
            )
        };

        let inputs = ModSourceInputs {
            sub_bass,
            bass,
            mid,
            high,
            spectral_flux: flux,
            overall_rms: overall,
            cursor_speed: self.smoothed_cursor_speed,
        };
        self.modulated = self.mod_evaluator.evaluate(
            &self.modulation_routes,
            inputs,
            dt_sec,
            &self.post_fx,
            &self.overlay_layer,
        );
    }

    /// Builds GPU uniforms for the final per-monitor `post_fx.wgsl` pass.
    pub fn post_fx_uniforms(&self, width: u32, height: u32, time_sec: f32) -> PostFxUniforms {
        PostFxUniforms {
            resolution: [width.max(1) as f32, height.max(1) as f32],
            time: time_sec,
            enabled: u32::from(self.post_fx.enabled),
            bloom_strength: self.modulated.bloom_strength,
            bloom_threshold: self.post_fx.bloom_threshold.clamp(0.1, 1.2),
            chromatic_aberration: self.modulated.chromatic_aberration,
            vignette: self.post_fx.vignette.clamp(0.0, 1.0),
            film_grain: self.post_fx.film_grain.clamp(0.0, 0.5),
            hue_shift_rad: self.modulated.hue_shift_deg.to_radians(),
            saturation: self.post_fx.saturation.clamp(0.0, 2.0),
            _pad: 0.0,
            sharpen_enabled: u32::from(self.post_fx.fsr_sharpening),
            sharpness: self.post_fx.fsr_sharpness.clamp(0.0, 1.0),
            half_res_bloom: u32::from(self.post_fx.half_res_bloom),
            _pad2: 0.0,
        }
    }

    fn uses_per_monitor_overrides(&self) -> bool {
        matches!(
            self.monitor_mode,
            MonitorMode::Independent | MonitorMode::LinkedPair
        )
    }

    /// Resolves `(&ShaderId, &ShaderParams)` for a given monitor index under the current `MonitorMode`.
    pub fn shader_for_monitor(&self, monitor_index: usize) -> (&ShaderId, &ShaderParams) {
        if self.uses_per_monitor_overrides() {
            if let Some(ov) = self.per_monitor_shaders.get(&monitor_index.to_string()) {
                return (&ov.shader, &ov.params);
            }
        }
        (&self.default_shader, &self.default_params)
    }

    /// Resolves the active visual scene (Shader or Video) for `monitor_index`.
    pub fn scene_for_monitor(&self, monitor_index: usize) -> MonitorResolvedScene<'_> {
        if self.uses_per_monitor_overrides() {
            if let Some(ov) = self.per_monitor_shaders.get(&monitor_index.to_string()) {
                if ov.scene_kind == VisualSceneKind::Video {
                    if let Some(ref video) = ov.video {
                        if !video.path.trim().is_empty() {
                            return MonitorResolvedScene::Video { video };
                        }
                    }
                }
                return MonitorResolvedScene::Shader {
                    shader: &ov.shader,
                    _params: &ov.params,
                };
            }
        }

        if self.default_scene_kind == VisualSceneKind::Video {
            if let Some(ref video) = self.default_video {
                if !video.path.trim().is_empty() {
                    return MonitorResolvedScene::Video { video };
                }
            }
        }

        MonitorResolvedScene::Shader {
            shader: &self.default_shader,
            _params: &self.default_params,
        }
    }

    /// Collects all unique active video configurations referenced by any monitor.
    pub fn active_video_configs(&self) -> Vec<&VideoSceneConfig> {
        let mut out: Vec<&VideoSceneConfig> = Vec::new();
        for mon in &self.monitors {
            if let MonitorResolvedScene::Video { video } = self.scene_for_monitor(mon.index) {
                if !out.iter().any(|existing| existing.path == video.path) {
                    out.push(video);
                }
            }
        }
        out
    }

    pub fn effective_palette_for_monitor(&self, monitor_index: usize) -> [[f32; 4]; 4] {
        if self.uses_per_monitor_overrides() {
            if let Some(morph) = self.per_monitor_morphs.get(&monitor_index) {
                return morph.current();
            }
        }
        self.global_morph.current()
    }

    /// Builds GPU uniforms for a specific monitor surface.
    pub fn uniforms_for_monitor(
        &self,
        monitor: &MonitorRect,
        cursor_pos: (i32, i32),
        time_sec: f32,
        telemetry: &TelemetrySnapshot,
    ) -> ShaderUniforms {
        let (_, params) = self.shader_for_monitor(monitor.index);
        let region = monitor_uv_region(monitor, &self.bounds, self.monitor_mode);
        let cursor_uv =
            cursor_to_monitor_uv(cursor_pos.0, cursor_pos.1, monitor, &self.bounds, self.monitor_mode);

        let mut spectrum = [[0.0f32; 4]; 16];
        if !telemetry.master_muted {
            for i in 0..SPECTRUM_BANDS {
                spectrum[i / 4][i % 4] = telemetry.spectrum[i];
            }
        }

        ShaderUniforms {
            palette: self.effective_palette_for_monitor(monitor.index),
            uv_offset: region.uv_offset,
            uv_scale: region.uv_scale,
            cursor_uv,
            resolution: [monitor.width.max(1) as f32, monitor.height.max(1) as f32],
            time: time_sec,
            aspect: region.aspect,
            speed: (params.speed + self.modulated.speed_delta * 1.5).clamp(0.1, 3.0),
            intensity: (params.intensity + self.modulated.intensity_delta * 1.0).clamp(0.15, 2.5),
            cursor_reactivity: params.cursor_reactivity,
            audio_reactivity: params.audio_reactivity,
            audio_bass: self.smoothed_bass,
            audio_mid: self.smoothed_mid,
            audio_high: self.smoothed_high,
            audio_overall: self.smoothed_overall,
            monitor_index: monitor.index as u32,
            _pad: 0.0,
            spectrum,
            custom_params: params.custom_params,
        }
    }

    /// Builds Shadertoy/ISF-compatible GPU uniforms for custom GLSL/WGSL shaders.
    #[allow(clippy::too_many_arguments)]
    pub fn shadertoy_uniforms_for_monitor(
        &self,
        monitor: &MonitorRect,
        cursor_pos: (i32, i32),
        pointer_down: bool,
        dt_sec: f32,
        time_sec: f32,
        frame_index: i32,
        local_now: &chrono::DateTime<chrono::Local>,
        telemetry: &TelemetrySnapshot,
    ) -> ShadertoyUniforms {
        let (_, params) = self.shader_for_monitor(monitor.index);
        let region = monitor_uv_region(monitor, &self.bounds, self.monitor_mode);
        let cursor_uv =
            cursor_to_monitor_uv(cursor_pos.0, cursor_pos.1, monitor, &self.bounds, self.monitor_mode);
        let w = monitor.width.max(1) as f32;
        let h = monitor.height.max(1) as f32;
        let mx = cursor_uv[0] * w;
        let my = (1.0 - cursor_uv[1]) * h;
        let secs = local_now.num_seconds_from_midnight() as f32
            + local_now.nanosecond() as f32 * 1e-9;
        let fps = if dt_sec > 1e-4 {
            (1.0 / dt_sec).clamp(1.0, 240.0)
        } else {
            60.0
        };
        let (bass, mid, high, overall) = if telemetry.master_muted {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (
                self.smoothed_bass,
                self.smoothed_mid,
                self.smoothed_high,
                self.smoothed_overall,
            )
        };
        ShadertoyUniforms {
            i_resolution: [w, h, region.aspect, 0.0],
            i_time: time_sec * params.speed.clamp(0.1, 3.0),
            i_time_delta: dt_sec.max(0.0),
            i_frame: frame_index,
            i_frame_rate: fps,
            i_mouse: [
                mx,
                my,
                if pointer_down { mx } else { -mx },
                if pointer_down { my } else { -my },
            ],
            i_date: [
                local_now.year() as f32,
                local_now.month() as f32,
                local_now.day() as f32,
                secs,
            ],
            custom_params: params.custom_params,
            palette: self.effective_palette_for_monitor(monitor.index),
            audio_bands: [bass, mid, high, overall],
        }
    }

    /// Builds GPU uniforms for a specific compute simulation shader, pulling `ShaderParams`
    /// from the first monitor running `shader_id` (falling back to `default_params`).
    pub fn uniforms_for_compute_sim(
        &self,
        shader_id: &ShaderId,
        cursor_pos: (i32, i32),
        time_sec: f32,
        telemetry: &TelemetrySnapshot,
        target_width: u32,
        target_height: u32,
    ) -> ShaderUniforms {
        let mut params = &self.default_params;
        if self.uses_per_monitor_overrides() {
            for mon in &self.monitors {
                if self.perf_paused_monitors.contains(&mon.index) {
                    continue;
                }
                if let Some(ov) = self.per_monitor_shaders.get(&mon.index.to_string()) {
                    if ov.scene_kind == VisualSceneKind::Shader && &ov.shader == shader_id {
                        params = &ov.params;
                        break;
                    }
                }
            }
        }

        let (cursor_uv, _) = cursor_to_sim_brush_uv(
            cursor_pos.0,
            cursor_pos.1,
            &self.monitors,
            &self.bounds,
            self.monitor_mode,
        );
        let mut spectrum = [[0.0f32; 4]; 16];
        if !telemetry.master_muted {
            for i in 0..SPECTRUM_BANDS {
                spectrum[i / 4][i % 4] = telemetry.spectrum[i];
            }
        }

        let w = target_width.max(1) as f32;
        let h = target_height.max(1) as f32;

        ShaderUniforms {
            palette: self.global_morph.current(),
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            cursor_uv,
            resolution: [w, h],
            time: time_sec,
            aspect: w / h,
            speed: (params.speed + self.modulated.speed_delta * 1.5).clamp(0.1, 3.0),
            intensity: (params.intensity + self.modulated.intensity_delta * 1.0).clamp(0.15, 2.5),
            cursor_reactivity: params.cursor_reactivity,
            audio_reactivity: params.audio_reactivity,
            audio_bass: self.smoothed_bass,
            audio_mid: self.smoothed_mid,
            audio_high: self.smoothed_high,
            audio_overall: self.smoothed_overall,
            monitor_index: 0,
            _pad: 0.0,
            spectrum,
            custom_params: params.custom_params,
        }
    }

    /// Builds GPU uniforms covering the entire virtual desktop for a unified snapshot.
    pub fn uniforms_for_unified_canvas(
        &self,
        cursor_pos: (i32, i32),
        time_sec: f32,
        telemetry: &TelemetrySnapshot,
        target_width: u32,
        target_height: u32,
    ) -> ShaderUniforms {
        let cursor_uv =
            shared_protocol::topology::cursor_to_normalized(cursor_pos.0, cursor_pos.1, &self.bounds);
        let mut spectrum = [[0.0f32; 4]; 16];
        if !telemetry.master_muted {
            for i in 0..SPECTRUM_BANDS {
                spectrum[i / 4][i % 4] = telemetry.spectrum[i];
            }
        }

        let w = target_width.max(1) as f32;
        let h = target_height.max(1) as f32;

        ShaderUniforms {
            palette: self.global_morph.current(),
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            cursor_uv,
            resolution: [w, h],
            time: time_sec,
            aspect: w / h,
            speed: (self.default_params.speed + self.modulated.speed_delta * 1.5).clamp(0.1, 3.0),
            intensity: (self.default_params.intensity + self.modulated.intensity_delta * 1.0)
                .clamp(0.15, 2.5),
            cursor_reactivity: self.default_params.cursor_reactivity,
            audio_reactivity: self.default_params.audio_reactivity,
            audio_bass: self.smoothed_bass,
            audio_mid: self.smoothed_mid,
            audio_high: self.smoothed_high,
            audio_overall: self.smoothed_overall,
            monitor_index: 0,
            _pad: 0.0,
            spectrum,
            custom_params: self.default_params.custom_params,
        }
    }

    /// Builds GPU video uniforms for a specific monitor surface.
    pub fn video_uniforms_for_monitor(
        &self,
        monitor: &MonitorRect,
        video: &VideoSceneConfig,
        video_width: u32,
        video_height: u32,
        is_nv12: bool,
    ) -> VideoUniforms {
        let region = monitor_uv_region(monitor, &self.bounds, self.monitor_mode);
        let video_aspect = video_width.max(1) as f32 / video_height.max(1) as f32;
        let scale_mode = match video.scale_mode {
            VideoScaleMode::Cover => 0u32,
            VideoScaleMode::Fit => 1u32,
            VideoScaleMode::Stretch => 2u32,
        };
        VideoUniforms {
            uv_offset: region.uv_offset,
            uv_scale: region.uv_scale,
            video_aspect,
            canvas_aspect: region.aspect,
            scale_mode,
            pixel_format: u32::from(is_nv12),
            brightness: video.brightness.clamp(0.1, 2.5),
            saturation: video.saturation.clamp(0.0, 2.5),
            _pad: [0.0, 0.0],
        }
    }

    /// Builds GPU video uniforms covering the full virtual desktop canvas.
    pub fn video_uniforms_for_unified_canvas(
        &self,
        video: &VideoSceneConfig,
        video_width: u32,
        video_height: u32,
        is_nv12: bool,
        target_width: u32,
        target_height: u32,
    ) -> VideoUniforms {
        let video_aspect = video_width.max(1) as f32 / video_height.max(1) as f32;
        let canvas_aspect = target_width.max(1) as f32 / target_height.max(1) as f32;
        let scale_mode = match video.scale_mode {
            VideoScaleMode::Cover => 0u32,
            VideoScaleMode::Fit => 1u32,
            VideoScaleMode::Stretch => 2u32,
        };
        VideoUniforms {
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            video_aspect,
            canvas_aspect,
            scale_mode,
            pixel_format: u32::from(is_nv12),
            brightness: video.brightness.clamp(0.1, 2.5),
            saturation: video.saturation.clamp(0.0, 2.5),
            _pad: [0.0, 0.0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_uniforms_matches_wgsl_size_and_alignment() {
        assert_eq!(std::mem::size_of::<ShaderUniforms>(), 464);
        assert_eq!(std::mem::size_of::<ShaderUniforms>() % 16, 0);
    }

    #[test]
    fn shadertoy_uniforms_matches_glsl_size_and_alignment() {
        assert_eq!(std::mem::size_of::<ShadertoyUniforms>(), 208);
        assert_eq!(std::mem::size_of::<ShadertoyUniforms>() % 16, 0);
    }

    #[test]
    fn video_uniforms_matches_wgsl_size_and_alignment() {
        assert_eq!(std::mem::size_of::<VideoUniforms>(), 48);
        assert_eq!(std::mem::size_of::<VideoUniforms>() % 16, 0);
    }

    #[test]
    fn interaction_uniforms_matches_wgsl_size_and_alignment() {
        assert_eq!(std::mem::size_of::<InteractionUniforms>(), 64);
        assert_eq!(std::mem::size_of::<InteractionUniforms>() % 16, 0);
    }

    #[test]
    fn post_fx_uniforms_matches_wgsl_size_and_alignment() {
        assert_eq!(std::mem::size_of::<PostFxUniforms>(), 64);
        assert_eq!(std::mem::size_of::<PostFxUniforms>() % 16, 0);
    }

    #[test]
    fn modulation_matrix_handles_threshold_inversion_smoothing_and_clamping() {
        let mut eval = ModulationEvaluator::default();
        let base_fx = PostFxConfig {
            enabled: true,
            bloom_strength: 0.4,
            chromatic_aberration: 0.2,
            hue_shift: 10.0,
            ..PostFxConfig::default()
        };
        let base_overlay = OverlayLayerConfig {
            overlay_sim: shared_protocol::config::OverlaySimKind::ParticleVortex,
            blend_mode: shared_protocol::config::LayerBlendMode::Additive,
            opacity: 0.5,
            target_monitor: None,
        };

        let routes = vec![
            // 1. Threshold gating (<= 0.35 -> 0.0)
            ModulationRoute {
                id: "r1".into(),
                enabled: true,
                source: ModSource::SpectralFlux,
                target: ModTarget::ChromaticAberration,
                amount: 1.0,
                threshold: 0.35,
                smoothing: 0.0,
            },
            // 2. Negative amount inversion reduces bloom when bass rises
            ModulationRoute {
                id: "r2".into(),
                enabled: true,
                source: ModSource::Bass,
                target: ModTarget::BloomStrength,
                amount: -0.8,
                threshold: 0.0,
                smoothing: 0.0,
            },
            // 3. Disabled route must have zero effect
            ModulationRoute {
                id: "r3".into(),
                enabled: false,
                source: ModSource::High,
                target: ModTarget::HueShift,
                amount: 1.0,
                threshold: 0.0,
                smoothing: 0.0,
            },
            // 4. Clamping check on overlay opacity
            ModulationRoute {
                id: "r4".into(),
                enabled: true,
                source: ModSource::OverallRms,
                target: ModTarget::OverlayOpacity,
                amount: 1.0,
                threshold: 0.0,
                smoothing: 0.0,
            },
            // 5. Smoothing check on vortex force
            ModulationRoute {
                id: "r5".into(),
                enabled: true,
                source: ModSource::CursorSpeed,
                target: ModTarget::VortexForce,
                amount: 1.0,
                threshold: 0.0,
                smoothing: 0.8,
            },
        ];

        // Below threshold for spectral_flux, zero bass/rms/cursor.
        let m1 = eval.evaluate(
            &routes,
            ModSourceInputs {
                spectral_flux: 0.30,
                ..ModSourceInputs::default()
            },
            1.0 / 60.0,
            &base_fx,
            &base_overlay,
        );
        assert!((m1.chromatic_aberration - 0.2).abs() < 1e-5);
        assert!((m1.bloom_strength - 0.4).abs() < 1e-5);
        assert!((m1.hue_shift_deg - 10.0).abs() < 1e-5);
        assert!((m1.overlay_opacity - 0.5).abs() < 1e-5);

        // Full inputs: CA rises, inverted bloom drops & clamps >= 0.0, disabled hue stays 10.0,
        // overlay opacity clamps at 1.0, smoothed vortex force steps partway from 1.0 toward 2.5.
        let m2 = eval.evaluate(
            &routes,
            ModSourceInputs {
                sub_bass: 1.0,
                bass: 1.0,
                mid: 1.0,
                high: 1.0,
                spectral_flux: 1.0,
                overall_rms: 1.0,
                cursor_speed: 1.0,
            },
            1.0 / 60.0,
            &base_fx,
            &base_overlay,
        );
        assert!((m2.chromatic_aberration - 1.0).abs() < 1e-5, "CA should clamp at 1.0");
        assert!((m2.bloom_strength - 0.0).abs() < 1e-5, "Inverted bloom should clamp at 0.0");
        assert!((m2.hue_shift_deg - 10.0).abs() < 1e-5, "Disabled route must not shift hue");
        assert!((m2.overlay_opacity - 1.0).abs() < 1e-5, "Overlay opacity should clamp at 1.0");
        assert!(
            m2.vortex_force > 1.1 && m2.vortex_force < 2.0,
            "Smoothed vortex force should step partway (got {})",
            m2.vortex_force
        );
    }

    #[test]
    fn independent_mode_selects_per_monitor_shader() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.monitor_mode = MonitorMode::Independent;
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
        assert_eq!(scene.shader_for_monitor(0).0, &ShaderId::AuroraFlow);
        assert_eq!(scene.shader_for_monitor(1).0, &ShaderId::BioluminescentField);

        scene.monitor_mode = MonitorMode::Mirror;
        assert_eq!(scene.shader_for_monitor(1).0, &ShaderId::AuroraFlow);
    }

    #[test]
    fn palette_morpher_smoothly_interpolates_over_duration() {
        let start = [[0.0, 0.0, 0.0, 1.0]; 4];
        let target = [[1.0, 0.5, 0.2, 1.0]; 4];
        let mut morph = PaletteMorpher::new(start, 2.0);
        morph.set_target(target);
        assert_eq!(morph.current(), start);

        morph.advance(1.0); // t = 0.5 -> smoothstep(0.5) = 0.5
        let mid = morph.current();
        assert!((mid[0][0] - 0.5).abs() < 1e-5);
        assert!((mid[0][1] - 0.25).abs() < 1e-5);
        assert!((mid[0][2] - 0.1).abs() < 1e-5);

        morph.advance(1.5); // clamped to 1.0
        assert_eq!(morph.current(), target);
    }

    #[test]
    fn linked_pair_video_and_shader_resolve_correctly() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.monitor_mode = MonitorMode::LinkedPair;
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
        scene.set_video_scene(
            Some(0),
            VideoSceneConfig {
                path: "C:\\clip.mp4".into(),
                ..VideoSceneConfig::default()
            },
        );
        assert!(matches!(
            scene.scene_for_monitor(0),
            MonitorResolvedScene::Video { .. }
        ));
        assert!(matches!(
            scene.scene_for_monitor(1),
            MonitorResolvedScene::Shader {
                shader: ShaderId::BioluminescentField,
                ..
            }
        ));

        let music_pal = [
            [0.05, 0.02, 0.08, 1.0],
            [0.9, 0.1, 0.4, 1.0],
            [0.2, 0.8, 1.0, 1.0],
            [1.0, 0.7, 0.1, 1.0],
        ];
        scene.set_palette_override(Some(music_pal));
        scene.advance(PALETTE_MORPH_DURATION_SEC + 0.1);
        assert_eq!(scene.effective_palette_for_monitor(1), music_pal);
    }

    #[test]
    fn linked_pair_set_shader_preserves_video_on_other_monitor() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.monitor_mode = MonitorMode::LinkedPair;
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
        scene.set_video_scene(
            Some(0),
            VideoSceneConfig {
                path: "C:\\clip.mp4".into(),
                ..VideoSceneConfig::default()
            },
        );

        let mut updated = ShaderParams::default();
        updated.speed = 1.9;
        updated.intensity = 1.4;

        // Updating monitor 1 shader must keep monitor 0 on Video.
        scene.set_shader(Some(1), ShaderId::Physarum, updated.clone());
        assert!(matches!(
            scene.scene_for_monitor(0),
            MonitorResolvedScene::Video { video } if video.path == "C:\\clip.mp4"
        ));
        assert!(matches!(
            scene.scene_for_monitor(1),
            MonitorResolvedScene::Shader { shader: ShaderId::Physarum, .. }
        ));

        // Even a stray SetShader targeting monitor 0 or None must NOT reset monitor 0 from Video.
        scene.set_shader(Some(0), ShaderId::Physarum, updated.clone());
        assert!(matches!(
            scene.scene_for_monitor(0),
            MonitorResolvedScene::Video { video } if video.path == "C:\\clip.mp4"
        ));

        scene.set_shader(None, ShaderId::ParticleVortex, updated);
        assert!(matches!(
            scene.scene_for_monitor(0),
            MonitorResolvedScene::Video { video } if video.path == "C:\\clip.mp4"
        ));
        assert!(matches!(
            scene.scene_for_monitor(1),
            MonitorResolvedScene::Shader { shader: ShaderId::ParticleVortex, .. }
        ));
    }
}
