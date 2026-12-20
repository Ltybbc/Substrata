//! Configuration schema, presets, and TOML persistence for Substrata.

use crate::i18n::{detect_os_locale, tr, TextKey};
pub use crate::i18n::AppLocale;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// How multi-monitor desktops are mapped onto shader/video space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MonitorMode {
    /// Each monitor renders its own shader/video/palette independently.
    Independent,
    /// All monitors share a single continuous virtual coordinate space.
    #[default]
    UnifiedCanvas,
    /// Every monitor renders the same scene identically.
    Mirror,
    /// Monitors can run independent scenes (e.g. Video + Shader) while sharing synced palette colors.
    LinkedPair,
}

impl MonitorMode {
    pub fn display_name(self) -> &'static str {
        self.display_name_localized(AppLocale::En)
    }

    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Independent => tr(locale, TextKey::MonitorModeIndependent),
            Self::UnifiedCanvas => tr(locale, TextKey::MonitorModeUnifiedCanvas),
            Self::Mirror => tr(locale, TextKey::MonitorModeMirror),
            Self::LinkedPair => tr(locale, TextKey::MonitorModeLinkedPair),
        }
    }
}

/// How the native renderer hosts its surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// Embedded behind desktop icons via Windows WorkerW / Progman.
    #[default]
    DesktopWallpaper,
    /// Standard desktop windows for safe testing and debugging.
    WindowedPreview,
}

impl RenderMode {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::DesktopWallpaper => tr(locale, TextKey::RenderModeDesktopWallpaper),
            Self::WindowedPreview => tr(locale, TextKey::RenderModeWindowedPreview),
        }
    }
}

/// Built-in or user-loaded custom GPU shader identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum ShaderId {
    #[default]
    AuroraFlow,
    BioluminescentField,
    Physarum,
    ParticleVortex,
    Custom(String),
}

impl Serialize for ShaderId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::AuroraFlow => serializer.serialize_str("aurora_flow"),
            Self::BioluminescentField => serializer.serialize_str("bioluminescent_field"),
            Self::Physarum => serializer.serialize_str("physarum"),
            Self::ParticleVortex => serializer.serialize_str("particle_vortex"),
            Self::Custom(slug) => serializer.serialize_str(&format!("custom:{slug}")),
        }
    }
}

impl<'de> Deserialize<'de> for ShaderId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        match s.as_str() {
            "aurora_flow" => Ok(Self::AuroraFlow),
            "bioluminescent_field" => Ok(Self::BioluminescentField),
            "physarum" => Ok(Self::Physarum),
            "particle_vortex" => Ok(Self::ParticleVortex),
            other => {
                if let Some(slug) = other.strip_prefix("custom:") {
                    let trimmed = slug.trim();
                    if !trimmed.is_empty() {
                        return Ok(Self::Custom(trimmed.to_string()));
                    }
                }
                Err(serde::de::Error::custom(format!("Unknown shader id: {other}")))
            }
        }
    }
}

impl ShaderId {
    pub fn as_custom_slug(&self) -> Option<&str> {
        match self {
            Self::Custom(slug) => Some(slug.as_str()),
            _ => None,
        }
    }

    pub fn is_custom(&self) -> bool {
        matches!(self, Self::Custom(_))
    }

    pub fn display_name(&self) -> std::borrow::Cow<'_, str> {
        self.display_name_localized(AppLocale::En)
    }

    pub fn display_name_localized(&self, locale: AppLocale) -> std::borrow::Cow<'_, str> {
        match self {
            Self::AuroraFlow => std::borrow::Cow::Borrowed(tr(locale, TextKey::ShaderAuroraFlow)),
            Self::BioluminescentField => {
                std::borrow::Cow::Borrowed(tr(locale, TextKey::ShaderBioluminescentField))
            }
            Self::Physarum => std::borrow::Cow::Borrowed(tr(locale, TextKey::ShaderPhysarum)),
            Self::ParticleVortex => {
                std::borrow::Cow::Borrowed(tr(locale, TextKey::ShaderParticleVortex))
            }
            Self::Custom(slug) => std::borrow::Cow::Borrowed(slug.as_str()),
        }
    }
}

/// Interactive desktop brush mode read by GPU compute simulations and fragment shaders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CanvasBrushMode {
    #[default]
    Off,
    Vortex,
    Repel,
    Obstacle,
}

impl CanvasBrushMode {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Off => tr(locale, TextKey::BrushModeOff),
            Self::Vortex => tr(locale, TextKey::BrushModeVortex),
            Self::Repel => tr(locale, TextKey::BrushModeRepel),
            Self::Obstacle => tr(locale, TextKey::BrushModeObstacle),
        }
    }

    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Vortex => 1,
            Self::Repel => 2,
            Self::Obstacle => 3,
        }
    }
}

/// Configuration for interactive wallpaper painting and GPU simulation density.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasInteractionConfig {
    #[serde(default)]
    pub brush_mode: CanvasBrushMode,
    #[serde(default = "default_brush_size")]
    pub brush_size: f32,
    #[serde(default = "default_one")]
    pub sim_density: f32,
}

impl Default for CanvasInteractionConfig {
    fn default() -> Self {
        Self {
            brush_mode: CanvasBrushMode::Off,
            brush_size: default_brush_size(),
            sim_density: 1.0,
        }
    }
}

impl CanvasInteractionConfig {
    /// Clamps brush size and simulation density to safe GPU ranges.
    pub fn sanitized(&self) -> Self {
        Self {
            brush_mode: self.brush_mode,
            brush_size: self.brush_size.clamp(0.02, 0.18),
            sim_density: self.sim_density.clamp(0.5, 2.0),
        }
    }
}

/// Time-of-day atmosphere tinting mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimeOfDayMode {
    #[default]
    Auto,
    Morning,
    Day,
    Sunset,
    Night,
}

impl TimeOfDayMode {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Auto => tr(locale, TextKey::TimeOfDayAuto),
            Self::Morning => tr(locale, TextKey::TimeOfDayMorning),
            Self::Day => tr(locale, TextKey::TimeOfDayDay),
            Self::Sunset => tr(locale, TextKey::TimeOfDaySunset),
            Self::Night => tr(locale, TextKey::TimeOfDayNight),
        }
    }

    /// Resolves `Auto` using a local wall-clock hour in `0..=23`.
    pub const fn resolve_for_hour(self, hour_0_23: u32) -> TimeOfDayMode {
        match self {
            Self::Auto => match hour_0_23 % 24 {
                5..=10 => Self::Morning,
                11..=16 => Self::Day,
                17..=20 => Self::Sunset,
                _ => Self::Night,
            },
            other => other,
        }
    }
}

/// Dynamic weather atmosphere condition for palette tinting and `garjan` mix balancing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WeatherCondition {
    #[default]
    Clear,
    Rain,
    Storm,
}

impl WeatherCondition {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Clear => tr(locale, TextKey::WeatherClear),
            Self::Rain => tr(locale, TextKey::WeatherRain),
            Self::Storm => tr(locale, TextKey::WeatherStorm),
        }
    }
}

/// Default maximum number of active audio modulation matrix routes.
pub const MAX_MODULATION_ROUTES: usize = 8;

/// Optional GPU particle/simulation layer composited above the base scene (shader or video).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlaySimKind {
    #[default]
    None,
    Physarum,
    ParticleVortex,
}

impl OverlaySimKind {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::None => tr(locale, TextKey::OverlaySimNone),
            Self::Physarum => tr(locale, TextKey::OverlaySimPhysarum),
            Self::ParticleVortex => tr(locale, TextKey::OverlaySimParticleVortex),
        }
    }
}

/// Blending mode for compositing the overlay simulation layer over the base scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayerBlendMode {
    #[default]
    Additive,
    Screen,
    Alpha,
}

impl LayerBlendMode {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Additive => tr(locale, TextKey::BlendModeAdditive),
            Self::Screen => tr(locale, TextKey::BlendModeScreen),
            Self::Alpha => tr(locale, TextKey::BlendModeAlpha),
        }
    }

    pub const fn as_usize(self) -> usize {
        match self {
            Self::Additive => 0,
            Self::Screen => 1,
            Self::Alpha => 2,
        }
    }
}

fn default_overlay_opacity() -> f32 {
    0.70
}

fn default_bloom_threshold() -> f32 {
    0.65
}

fn default_mod_amount() -> f32 {
    0.35
}

fn default_mod_threshold() -> f32 {
    0.10
}

fn default_mod_smoothing() -> f32 {
    0.35
}

/// Overlay particle/simulation layer composited over the base shader or video scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayLayerConfig {
    #[serde(default)]
    pub overlay_sim: OverlaySimKind,
    #[serde(default)]
    pub blend_mode: LayerBlendMode,
    #[serde(default = "default_overlay_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub target_monitor: Option<usize>,
}

impl Default for OverlayLayerConfig {
    fn default() -> Self {
        Self {
            overlay_sim: OverlaySimKind::None,
            blend_mode: LayerBlendMode::Additive,
            opacity: default_overlay_opacity(),
            target_monitor: None,
        }
    }
}

impl OverlayLayerConfig {
    /// Clamps overlay opacity to `[0.0, 1.0]`.
    pub fn sanitized(&self) -> Self {
        let opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.0, 1.0)
        } else {
            default_overlay_opacity()
        };
        Self {
            overlay_sim: self.overlay_sim,
            blend_mode: self.blend_mode,
            opacity,
            target_monitor: self.target_monitor,
        }
    }

    /// Returns `true` when this overlay simulation is enabled, visible, and targets `monitor_index`.
    pub fn applies_to_monitor(&self, monitor_index: usize) -> bool {
        self.overlay_sim != OverlaySimKind::None
            && self.opacity > 0.001
            && self.target_monitor.map_or(true, |idx| idx == monitor_index)
    }
}

/// Configurable final Post-FX shader stack applied per monitor offscreen buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostFxConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub bloom_strength: f32,
    #[serde(default = "default_bloom_threshold")]
    pub bloom_threshold: f32,
    #[serde(default)]
    pub chromatic_aberration: f32,
    #[serde(default)]
    pub vignette: f32,
    #[serde(default)]
    pub film_grain: f32,
    #[serde(default)]
    pub hue_shift: f32,
    #[serde(default = "default_one")]
    pub saturation: f32,
    /// Opt-in internal render scale factor (`0.5..=1.0`, default `1.0`).
    #[serde(default = "default_one")]
    pub render_scale: f32,
    /// Opt-in AMD CAS / FSR 1.0 RCAS sharpening pass on final upscale.
    #[serde(default)]
    pub fsr_sharpening: bool,
    /// Sharpening strength (`0.0..=1.0`, default `0.5`).
    #[serde(default = "default_half")]
    pub fsr_sharpness: f32,
    /// Opt-in per-monitor occlusion pause when a window covers >= 95% of its work area.
    #[serde(default)]
    pub pause_occluded_monitors: bool,
    /// Opt-in half-resolution bloom threshold/blur pass.
    #[serde(default)]
    pub half_res_bloom: bool,
    /// Opt-in eco idle frame rate reduction after 30s without mouse/audio activity.
    #[serde(default)]
    pub eco_idle_enabled: bool,
    /// Target FPS during eco idle (`30` or `60`, default `30`).
    #[serde(default = "default_eco_idle_fps")]
    pub eco_idle_fps: u32,
}

fn default_half() -> f32 {
    0.5
}

fn default_eco_idle_fps() -> u32 {
    30
}

impl Default for PostFxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            bloom_strength: 0.0,
            bloom_threshold: default_bloom_threshold(),
            chromatic_aberration: 0.0,
            vignette: 0.0,
            film_grain: 0.0,
            hue_shift: 0.0,
            saturation: 1.0,
            render_scale: 1.0,
            fsr_sharpening: false,
            fsr_sharpness: 0.5,
            pause_occluded_monitors: false,
            half_res_bloom: false,
            eco_idle_enabled: false,
            eco_idle_fps: 30,
        }
    }
}

impl PostFxConfig {
    /// Clamps all Post-FX and GPU optimization parameters to safe ranges.
    pub fn sanitized(&self) -> Self {
        Self {
            enabled: self.enabled,
            bloom_strength: self.bloom_strength.clamp(0.0, 1.5),
            bloom_threshold: self.bloom_threshold.clamp(0.1, 1.2),
            chromatic_aberration: self.chromatic_aberration.clamp(0.0, 1.0),
            vignette: self.vignette.clamp(0.0, 1.0),
            film_grain: self.film_grain.clamp(0.0, 0.5),
            hue_shift: self.hue_shift.clamp(-180.0, 180.0),
            saturation: self.saturation.clamp(0.0, 2.0),
            render_scale: self.render_scale.clamp(0.5, 1.0),
            fsr_sharpening: self.fsr_sharpening,
            fsr_sharpness: self.fsr_sharpness.clamp(0.0, 1.0),
            pause_occluded_monitors: self.pause_occluded_monitors,
            half_res_bloom: self.half_res_bloom,
            eco_idle_enabled: self.eco_idle_enabled,
            eco_idle_fps: if self.eco_idle_fps >= 60 { 60 } else { 30 },
        }
    }
}

/// Computes the offscreen render buffer dimensions for a given swapchain extent and `render_scale`.
pub fn scaled_extent(width: u32, height: u32, scale: f32) -> (u32, u32) {
    let s = scale.clamp(0.5, 1.0);
    let w = ((width.max(1) as f32) * s).round().max(1.0) as u32;
    let h = ((height.max(1) as f32) * s).round().max(1.0) as u32;
    (w, h)
}

/// Pure state machine for opt-in Eco Idle FPS throttling.
///
/// After 30 seconds without mouse movement and with audio `overall < 1e-4`, smoothly ramps
/// down toward `eco_fps` (~1 s step). Immediately snaps back to `base_fps` on any activity.
#[derive(Debug, Clone)]
pub struct EcoIdleState {
    last_activity: std::time::Duration,
    last_ramp_step: std::time::Duration,
    current_fps: f32,
    initialized: bool,
}

impl Default for EcoIdleState {
    fn default() -> Self {
        Self::new()
    }
}

impl EcoIdleState {
    pub const IDLE_THRESHOLD: std::time::Duration = std::time::Duration::from_secs(30);
    pub const AUDIO_THRESHOLD: f32 = 1e-4;
    pub const RAMP_STEP: std::time::Duration = std::time::Duration::from_secs(1);

    pub fn new() -> Self {
        Self {
            last_activity: std::time::Duration::ZERO,
            last_ramp_step: std::time::Duration::ZERO,
            current_fps: 60.0,
            initialized: false,
        }
    }

    pub fn update(
        &mut self,
        now: std::time::Duration,
        base_fps: u32,
        eco_fps: u32,
        enabled: bool,
        mouse_moved: bool,
        audio_overall: f32,
    ) -> u32 {
        let base = base_fps.max(1);
        let eco = eco_fps.clamp(15, base);
        if !self.initialized {
            self.initialized = true;
            self.last_activity = now;
            self.last_ramp_step = now;
            self.current_fps = base as f32;
        }
        if !enabled {
            self.last_activity = now;
            self.last_ramp_step = now;
            self.current_fps = base as f32;
            return base;
        }
        if mouse_moved || audio_overall >= Self::AUDIO_THRESHOLD {
            self.last_activity = now;
            self.last_ramp_step = now;
            self.current_fps = base as f32;
            return base;
        }
        let idle_for = now.saturating_sub(self.last_activity);
        if idle_for >= Self::IDLE_THRESHOLD {
            if now.saturating_sub(self.last_ramp_step) >= Self::RAMP_STEP {
                self.last_ramp_step = now;
                let target = eco as f32;
                let next = self.current_fps + (target - self.current_fps) * 0.5;
                self.current_fps = if (next - target).abs() < 1.0 {
                    target
                } else {
                    next
                };
            }
            (self.current_fps.round() as u32).clamp(eco, base)
        } else {
            self.current_fps = base as f32;
            self.last_ramp_step = now;
            base
        }
    }
}

/// Real-time telemetry signal source for the Audio Modulation Matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModSource {
    SubBass,
    #[default]
    Bass,
    Mid,
    High,
    SpectralFlux,
    OverallRms,
    CursorSpeed,
}

impl ModSource {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::SubBass => tr(locale, TextKey::ModSourceSubBass),
            Self::Bass => tr(locale, TextKey::ModSourceBass),
            Self::Mid => tr(locale, TextKey::ModSourceMid),
            Self::High => tr(locale, TextKey::ModSourceHigh),
            Self::SpectralFlux => tr(locale, TextKey::ModSourceSpectralFlux),
            Self::OverallRms => tr(locale, TextKey::ModSourceOverallRms),
            Self::CursorSpeed => tr(locale, TextKey::ModSourceCursorSpeed),
        }
    }
}

/// Visual parameter target modulated on CPU once per frame before uniform upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModTarget {
    ShaderSpeed,
    ShaderIntensity,
    #[default]
    BloomStrength,
    ChromaticAberration,
    HueShift,
    OverlayOpacity,
    VortexForce,
}

impl ModTarget {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::ShaderSpeed => tr(locale, TextKey::ModTargetShaderSpeed),
            Self::ShaderIntensity => tr(locale, TextKey::ModTargetShaderIntensity),
            Self::BloomStrength => tr(locale, TextKey::ModTargetBloomStrength),
            Self::ChromaticAberration => tr(locale, TextKey::ModTargetChromaticAberration),
            Self::HueShift => tr(locale, TextKey::ModTargetHueShift),
            Self::OverlayOpacity => tr(locale, TextKey::ModTargetOverlayOpacity),
            Self::VortexForce => tr(locale, TextKey::ModTargetVortexForce),
        }
    }
}

/// Single routing entry in the Audio Modulation Matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModulationRoute {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub source: ModSource,
    #[serde(default)]
    pub target: ModTarget,
    #[serde(default = "default_mod_amount")]
    pub amount: f32,
    #[serde(default = "default_mod_threshold")]
    pub threshold: f32,
    #[serde(default = "default_mod_smoothing")]
    pub smoothing: f32,
}

impl Default for ModulationRoute {
    fn default() -> Self {
        Self {
            id: "route-1".to_string(),
            enabled: true,
            source: ModSource::Bass,
            target: ModTarget::BloomStrength,
            amount: default_mod_amount(),
            threshold: default_mod_threshold(),
            smoothing: default_mod_smoothing(),
        }
    }
}

impl ModulationRoute {
    /// Clamps routing parameters to safe ranges.
    pub fn sanitized(&self) -> Self {
        Self {
            id: self.id.trim().to_string(),
            enabled: self.enabled,
            source: self.source,
            target: self.target,
            amount: self.amount.clamp(-1.0, 1.0),
            threshold: self.threshold.clamp(0.0, 0.8),
            smoothing: self.smoothing.clamp(0.0, 0.95),
        }
    }
}

/// Sanitizes and caps modulation routes to [`MAX_MODULATION_ROUTES`].
pub fn sanitize_modulation_routes(routes: &[ModulationRoute]) -> Vec<ModulationRoute> {
    routes
        .iter()
        .take(MAX_MODULATION_ROUTES)
        .enumerate()
        .map(|(i, r)| {
            let mut s = r.sanitized();
            if s.id.is_empty() {
                s.id = format!("route-{}", i + 1);
            }
            s
        })
        .collect()
}

/// Optional dynamic Day/Night & Weather atmosphere cycle configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AtmosphereCycleConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub time_of_day: TimeOfDayMode,
    #[serde(default)]
    pub weather: WeatherCondition,
}

/// Harmonic voicing for [`AudioSourceKind::AmbientPad`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PadChord {
    #[default]
    Minor9,
    Major9,
    Sus2,
    FifthDrone,
}

/// Precipitation intensity for `garjan`-based [`AudioSourceKind::ProceduralRain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RainIntensity {
    Light,
    #[default]
    Moderate,
    Heavy,
    Storm,
}

impl RainIntensity {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Light => tr(locale, TextKey::RainIntensityLight),
            Self::Moderate => tr(locale, TextKey::RainIntensityModerate),
            Self::Heavy => tr(locale, TextKey::RainIntensityHeavy),
            Self::Storm => tr(locale, TextKey::RainIntensityStorm),
        }
    }
}

/// Environment profile for `garjan`-based [`AudioSourceKind::ProceduralAmbience`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AmbienceEnvironment {
    #[default]
    Forest,
    Ocean,
    Night,
    City,
    Cave,
}

impl AmbienceEnvironment {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Forest => tr(locale, TextKey::AmbienceForest),
            Self::Ocean => tr(locale, TextKey::AmbienceOcean),
            Self::Night => tr(locale, TextKey::AmbienceNight),
            Self::City => tr(locale, TextKey::AmbienceCity),
            Self::Cave => tr(locale, TextKey::AmbienceCave),
        }
    }
}

/// Type of visual scene rendered on a monitor or across the virtual canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisualSceneKind {
    #[default]
    Shader,
    Video,
}

/// Scaling mode for local video wallpapers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoScaleMode {
    #[default]
    Cover,
    Fit,
    Stretch,
}

impl VideoScaleMode {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::Cover => tr(locale, TextKey::VideoScaleCover),
            Self::Fit => tr(locale, TextKey::VideoScaleFit),
            Self::Stretch => tr(locale, TextKey::VideoScaleStretch),
        }
    }
}

/// Configuration for a looping local video wallpaper rendered via Media Foundation + `wgpu`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSceneConfig {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub scale_mode: VideoScaleMode,
    #[serde(default = "default_one")]
    pub playback_rate: f32,
    #[serde(default = "default_one")]
    pub brightness: f32,
    #[serde(default = "default_one")]
    pub saturation: f32,
}

impl Default for VideoSceneConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            scale_mode: VideoScaleMode::Cover,
            playback_rate: 1.0,
            brightness: 1.0,
            saturation: 1.0,
        }
    }
}

/// Source feeding the real-time 64-band FFT spectrum analyzer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AudioReactivitySource {
    #[default]
    Auto,
    SystemLoopback,
    InternalAmbient,
}

impl AudioReactivitySource {
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::SystemLoopback => 1,
            Self::InternalAmbient => 2,
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::SystemLoopback,
            2 => Self::InternalAmbient,
            _ => Self::Auto,
        }
    }
}

/// Smart audio ducking strategy when external system music is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DuckingMode {
    Off,
    DuckAll,
    #[default]
    DuckPadOnly,
}

/// Reaction mode when Performance Guard detects a fullscreen game or heavy app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceGuardAction {
    #[default]
    PauseAll,
    PauseCoveredMonitor,
    ThrottleFps,
}

impl PerformanceGuardAction {
    pub fn display_name_localized(self, locale: AppLocale) -> &'static str {
        match self {
            Self::PauseAll => tr(locale, TextKey::PerfGuardActionPauseAll),
            Self::PauseCoveredMonitor => tr(locale, TextKey::PerfGuardActionPauseCoveredMonitor),
            Self::ThrottleFps => tr(locale, TextKey::PerfGuardActionThrottleFps),
        }
    }
}

/// Configuration for automatic pausing / throttling during fullscreen games and apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerformanceGuardConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub action: PerformanceGuardAction,
    #[serde(default)]
    pub pause_audio_on_fullscreen: bool,
    #[serde(default)]
    pub whitelist_processes: Vec<String>,
    #[serde(default)]
    pub blacklist_processes: Vec<String>,
}

impl Default for PerformanceGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            action: PerformanceGuardAction::PauseAll,
            pause_audio_on_fullscreen: false,
            whitelist_processes: Vec::new(),
            blacklist_processes: Vec::new(),
        }
    }
}

/// Clock display format for the Desktop HUD Clock widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClockFormat {
    #[default]
    H24,
    H12,
}

/// Placement and appearance settings for a single Desktop HUD widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudWidgetConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub monitor_index: Option<usize>,
    #[serde(default)]
    pub x_percent: f32,
    #[serde(default)]
    pub y_percent: f32,
    #[serde(default = "default_one")]
    pub scale: f32,
    #[serde(default = "default_hud_opacity")]
    pub opacity: f32,
}

impl Default for HudWidgetConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            monitor_index: None,
            x_percent: 5.0,
            y_percent: 6.0,
            scale: 1.0,
            opacity: default_hud_opacity(),
        }
    }
}

impl HudWidgetConfig {
    /// Clamps numeric fields to safe rendering ranges.
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            monitor_index: self.monitor_index,
            x_percent: self.x_percent.clamp(0.0, 100.0),
            y_percent: self.y_percent.clamp(0.0, 100.0),
            scale: self.scale.clamp(0.5, 2.0),
            opacity: self.opacity.clamp(0.15, 1.0),
        }
    }
}

fn default_hud_clock() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 5.0,
        y_percent: 6.0,
        scale: 1.0,
        opacity: 0.90,
    }
}

fn default_hud_now_playing() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 5.0,
        y_percent: 88.0,
        scale: 1.0,
        opacity: 0.90,
    }
}

fn default_hud_mini_spectrum() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 50.0,
        y_percent: 92.0,
        scale: 1.0,
        opacity: 0.88,
    }
}

fn default_hud_system_monitor() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 95.0,
        y_percent: 6.0,
        scale: 1.0,
        opacity: 0.88,
    }
}

fn default_hud_scene_badge() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 95.0,
        y_percent: 90.0,
        scale: 1.0,
        opacity: 0.88,
    }
}

fn default_hud_brush_controls() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 50.0,
        y_percent: 6.0,
        scale: 1.0,
        opacity: 0.90,
    }
}

fn default_hud_interactive_toggle() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 96.0,
        y_percent: 50.0,
        scale: 1.0,
        opacity: 0.92,
    }
}

fn default_hud_mood_wave() -> HudWidgetConfig {
    HudWidgetConfig {
        enabled: false,
        monitor_index: None,
        x_percent: 50.0,
        y_percent: 78.0,
        scale: 1.0,
        opacity: 0.90,
    }
}

/// Built-in 2-color mood preset IDs that cannot be deleted by the user.
pub const BUILTIN_MOOD_PRESET_IDS: [&str; 5] = [
    "crimson-obsidian",
    "gold-turquoise",
    "ivory-indigo",
    "emerald-noir",
    "amber-violet",
];

/// Palette synthesis mode used by `MusicMoodDetector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MoodPaletteMode {
    /// Automatically derives palettes across the entire 360° hue wheel + monochrome.
    #[default]
    FullSpectrumAuto,
    /// Builds dynamic 4-color palettes around a user-selected 2-color pair.
    TwoColorPreset,
}

/// User-selectable 2-color anchor pair for the dynamic Mood palette engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoodTwoColorPreset {
    pub id: String,
    pub name: String,
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
}

impl MoodTwoColorPreset {
    pub fn sanitized(&self) -> Self {
        let clamp_rgba = |c: [f32; 4]| {
            [
                c[0].clamp(0.0, 1.0),
                c[1].clamp(0.0, 1.0),
                c[2].clamp(0.0, 1.0),
                1.0,
            ]
        };
        Self {
            id: self.id.trim().to_string(),
            name: self.name.trim().to_string(),
            color_a: clamp_rgba(self.color_a),
            color_b: clamp_rgba(self.color_b),
        }
    }
}

/// Built-in curated 2-color mood preset pairs.
pub fn builtin_mood_presets() -> Vec<MoodTwoColorPreset> {
    vec![
        MoodTwoColorPreset {
            id: "crimson-obsidian".to_string(),
            name: "Crimson & Obsidian".to_string(),
            color_a: [0.90, 0.12, 0.18, 1.0],
            color_b: [0.05, 0.05, 0.07, 1.0],
        },
        MoodTwoColorPreset {
            id: "gold-turquoise".to_string(),
            name: "Gold & Turquoise".to_string(),
            color_a: [0.96, 0.72, 0.16, 1.0],
            color_b: [0.08, 0.80, 0.78, 1.0],
        },
        MoodTwoColorPreset {
            id: "ivory-indigo".to_string(),
            name: "Ivory & Indigo".to_string(),
            color_a: [0.94, 0.94, 0.98, 1.0],
            color_b: [0.22, 0.24, 0.78, 1.0],
        },
        MoodTwoColorPreset {
            id: "emerald-noir".to_string(),
            name: "Emerald & Noir".to_string(),
            color_a: [0.10, 0.82, 0.48, 1.0],
            color_b: [0.05, 0.07, 0.08, 1.0],
        },
        MoodTwoColorPreset {
            id: "amber-violet".to_string(),
            name: "Amber & Violet".to_string(),
            color_a: [0.98, 0.56, 0.14, 1.0],
            color_b: [0.56, 0.22, 0.92, 1.0],
        },
    ]
}

fn default_mood_preset_id() -> String {
    "crimson-obsidian".to_string()
}

/// Configuration for the full-spectrum Music Mood engine and 2-color presets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioMoodConfig {
    #[serde(default)]
    pub mode: MoodPaletteMode,
    #[serde(default = "default_mood_preset_id")]
    pub active_preset_id: String,
    #[serde(default = "builtin_mood_presets")]
    pub custom_presets: Vec<MoodTwoColorPreset>,
}

impl Default for AudioMoodConfig {
    fn default() -> Self {
        Self {
            mode: MoodPaletteMode::FullSpectrumAuto,
            active_preset_id: default_mood_preset_id(),
            custom_presets: builtin_mood_presets(),
        }
    }
}

impl AudioMoodConfig {
    /// Ensures built-in presets exist, clamps colors, and validates `active_preset_id`.
    pub fn sanitized(&self) -> Self {
        let mut presets: Vec<MoodTwoColorPreset> = self
            .custom_presets
            .iter()
            .filter(|p| !p.id.trim().is_empty())
            .map(MoodTwoColorPreset::sanitized)
            .collect();
        for builtin in builtin_mood_presets() {
            if !presets.iter().any(|p| p.id == builtin.id) {
                presets.push(builtin);
            }
        }
        let active_preset_id = if presets.iter().any(|p| p.id == self.active_preset_id) {
            self.active_preset_id.clone()
        } else {
            default_mood_preset_id()
        };
        Self {
            mode: self.mode,
            active_preset_id,
            custom_presets: presets,
        }
    }

    /// Returns the currently selected `(color_a, color_b)` pair.
    pub fn active_two_color_pair(&self) -> ([f32; 4], [f32; 4]) {
        if let Some(p) = self
            .custom_presets
            .iter()
            .find(|p| p.id == self.active_preset_id)
        {
            return (p.color_a, p.color_b);
        }
        if let Some(first) = self.custom_presets.first() {
            return (first.color_a, first.color_b);
        }
        ([0.90, 0.12, 0.18, 1.0], [0.05, 0.05, 0.07, 1.0])
    }
}

/// Collection of all Desktop HUD widget configurations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudConfig {
    #[serde(default = "default_hud_clock")]
    pub clock: HudWidgetConfig,
    #[serde(default)]
    pub clock_format: ClockFormat,
    #[serde(default = "default_hud_now_playing")]
    pub now_playing: HudWidgetConfig,
    #[serde(default)]
    pub now_playing_expanded: bool,
    #[serde(default = "default_hud_mini_spectrum")]
    pub mini_spectrum: HudWidgetConfig,
    #[serde(default = "default_hud_system_monitor")]
    pub system_monitor: HudWidgetConfig,
    #[serde(default = "default_hud_scene_badge")]
    pub scene_badge: HudWidgetConfig,
    #[serde(default = "default_hud_brush_controls")]
    pub brush_controls: HudWidgetConfig,
    #[serde(default = "default_hud_interactive_toggle")]
    pub interactive_toggle: HudWidgetConfig,
    #[serde(default = "default_hud_mood_wave")]
    pub mood_wave: HudWidgetConfig,
    #[serde(default = "default_true")]
    pub widgets_interactive: bool,
    #[serde(default = "default_true")]
    pub prevent_overlap: bool,
    #[serde(default = "default_true")]
    pub lock_positions: bool,
}

impl Default for HudConfig {
    fn default() -> Self {
        Self {
            clock: default_hud_clock(),
            clock_format: ClockFormat::H24,
            now_playing: default_hud_now_playing(),
            now_playing_expanded: false,
            mini_spectrum: default_hud_mini_spectrum(),
            system_monitor: default_hud_system_monitor(),
            scene_badge: default_hud_scene_badge(),
            brush_controls: default_hud_brush_controls(),
            interactive_toggle: default_hud_interactive_toggle(),
            mood_wave: default_hud_mood_wave(),
            widgets_interactive: true,
            prevent_overlap: true,
            lock_positions: true,
        }
    }
}

impl HudConfig {
    /// Returns `true` when at least one clickable Desktop HUD widget is enabled.
    pub fn has_interactive_widgets(&self) -> bool {
        self.brush_controls.enabled || (self.now_playing.enabled && self.now_playing_expanded)
    }

    /// Returns `true` when the master control pill (`interactive_toggle`) must remain visible
    /// (either interactive widgets are enabled or desktop widget dragging is unlocked).
    pub fn needs_toggle_pill(&self) -> bool {
        self.has_interactive_widgets() || !self.lock_positions
    }

    /// Returns a copy with all widget parameters clamped to safe ranges and enforces
    /// the mandatory Master Interactive Toggle invariant whenever required.
    pub fn sanitized(&self) -> Self {
        let mut interactive_toggle = self.interactive_toggle.clamped();
        if self.needs_toggle_pill() {
            interactive_toggle.enabled = true;
        }
        Self {
            clock: self.clock.clamped(),
            clock_format: self.clock_format,
            now_playing: self.now_playing.clamped(),
            now_playing_expanded: self.now_playing_expanded,
            mini_spectrum: self.mini_spectrum.clamped(),
            system_monitor: self.system_monitor.clamped(),
            scene_badge: self.scene_badge.clamped(),
            brush_controls: self.brush_controls.clamped(),
            interactive_toggle,
            mood_wave: self.mood_wave.clamped(),
            widgets_interactive: self.widgets_interactive,
            prevent_overlap: self.prevent_overlap,
            lock_positions: self.lock_positions,
        }
    }
}

/// Kind of 3D-spatialized audio source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioSourceKind {
    ProceduralRain {
        #[serde(default)]
        intensity: RainIntensity,
    },
    ProceduralWind {
        #[serde(default = "default_wind_speed")]
        speed: f32,
        #[serde(default = "default_wind_gustiness")]
        gustiness: f32,
    },
    ProceduralFire {
        #[serde(default = "default_fire_intensity")]
        intensity: f32,
    },
    ProceduralAmbience {
        #[serde(default)]
        environment: AmbienceEnvironment,
    },
    AmbientPad {
        #[serde(default = "default_root_midi")]
        root_midi: u8,
        #[serde(default)]
        chord: PadChord,
    },
    AudioFile {
        path: String,
    },
}

fn default_root_midi() -> u8 {
    48 // C3
}

fn default_one() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

fn default_audio_sensitivity() -> f32 {
    1.5
}

fn default_hud_opacity() -> f32 {
    0.90
}

fn default_wind_speed() -> f32 {
    0.45
}

fn default_wind_gustiness() -> f32 {
    0.40
}

fn default_fire_intensity() -> f32 {
    0.60
}

fn default_brush_size() -> f32 {
    0.06
}

fn default_ducking_depth() -> f32 {
    0.70
}

/// Visual parameters passed to WGSL/GLSL shaders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderParams {
    /// Four RGBA colors (`[r, g, b, a]`, `0.0..=1.0`) forming the shader palette.
    pub palette: [[f32; 4]; 4],
    /// Animation speed multiplier.
    pub speed: f32,
    /// Visual brightness / density multiplier.
    pub intensity: f32,
    /// Strength of mouse cursor ripple/attraction (`0.0..=2.0`).
    pub cursor_reactivity: f32,
    /// Strength of audio energy modulation (`0.0..=2.0`).
    pub audio_reactivity: f32,
    /// 16 generic float channels (`4 x vec4`) bound to user-defined custom shader inputs.
    #[serde(default)]
    pub custom_params: [[f32; 4]; 4],
}

impl Default for ShaderParams {
    fn default() -> Self {
        Self {
            palette: [
                [0.02, 0.04, 0.09, 1.0],
                [0.05, 0.55, 0.52, 1.0],
                [0.24, 0.85, 0.62, 1.0],
                [0.52, 0.36, 0.92, 1.0],
            ],
            speed: 1.0,
            intensity: 1.0,
            cursor_reactivity: 1.0,
            audio_reactivity: 1.0,
            custom_params: [[0.0; 4]; 4],
        }
    }
}

fn finite_clamp(val: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        fallback
    }
}

/// Returns `true` if `path` is a Windows/POSIX network UNC path (`\\server\share`, `//server/share`,
/// `\\?\UNC\...`, or `\\.\UNC\...`).
pub fn is_unc_path(path: &str) -> bool {
    let trimmed = path.trim_start();
    if trimmed.starts_with("//") {
        return true;
    }
    if trimmed.starts_with(r"\\") {
        if let Some(rest) = trimmed
            .strip_prefix(r"\\?\")
            .or_else(|| trimmed.strip_prefix(r"\\.\"))
        {
            return rest.len() >= 4 && rest[..4].eq_ignore_ascii_case(r"UNC\");
        }
        return true;
    }
    false
}

/// Trims a media path and clears it if it points to a disallowed UNC network share.
pub fn sanitize_media_path(path: &str) -> String {
    let trimmed = path.trim();
    if is_unc_path(trimmed) {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// Resolved storage locations for Substrata configuration, snapshots, and custom shaders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStoragePaths {
    pub config_path: PathBuf,
    pub snapshots_dir: PathBuf,
    pub shaders_dir: PathBuf,
    pub is_portable: bool,
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(
        ".substrata_write_probe_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Resolves config and snapshot directories using the hybrid Portable / `%APPDATA%` scheme.
pub fn resolve_app_paths(
    explicit_config: Option<&Path>,
    exe_dir: Option<&Path>,
    appdata_dir: Option<&Path>,
    userprofile_dir: Option<&Path>,
) -> AppStoragePaths {
    let standard_snapshots = |fallback_parent: Option<&Path>| {
        if let Some(profile) = userprofile_dir {
            profile.join("Pictures").join("Substrata")
        } else if let Some(parent) = fallback_parent.filter(|p| !p.as_os_str().is_empty()) {
            parent.join("snapshots")
        } else {
            PathBuf::from("snapshots")
        }
    };

    let dir_shaders = |parent: Option<&Path>| {
        if let Some(p) = parent.filter(|p| !p.as_os_str().is_empty()) {
            p.join("shaders")
        } else {
            PathBuf::from("shaders")
        }
    };

    if let Some(explicit) = explicit_config {
        let parent = explicit.parent();
        return AppStoragePaths {
            config_path: explicit.to_path_buf(),
            snapshots_dir: standard_snapshots(parent),
            shaders_dir: dir_shaders(parent),
            is_portable: false,
        };
    }

    if let Some(dir) = exe_dir {
        let portable_cfg = dir.join("substrata.toml");
        if portable_cfg.is_file() && is_dir_writable(dir) {
            return AppStoragePaths {
                config_path: portable_cfg,
                snapshots_dir: dir.join("snapshots"),
                shaders_dir: dir.join("shaders"),
                is_portable: true,
            };
        }
    }

    let config_path = if let Some(appdata) = appdata_dir {
        appdata.join("Substrata").join("substrata.toml")
    } else if let Some(dir) = exe_dir {
        dir.join("substrata.toml")
    } else {
        PathBuf::from("substrata.toml")
    };

    let snapshots_dir = standard_snapshots(config_path.parent());
    let shaders_dir = dir_shaders(config_path.parent());
    AppStoragePaths {
        config_path,
        snapshots_dir,
        shaders_dir,
        is_portable: false,
    }
}

/// Resolves default application paths from the current executable and Windows environment variables.
pub fn resolve_default_app_paths(explicit_config: Option<&Path>) -> AppStoragePaths {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let appdata_dir = std::env::var_os("APPDATA").map(PathBuf::from);
    let userprofile_dir = std::env::var_os("USERPROFILE").map(PathBuf::from);
    resolve_app_paths(
        explicit_config,
        exe_dir.as_deref(),
        appdata_dir.as_deref(),
        userprofile_dir.as_deref(),
    )
}

impl ShaderParams {
    /// Replaces non-finite floats with safe defaults and clamps all fields to valid GPU ranges.
    pub fn sanitized(&self) -> Self {
        let mut palette = self.palette;
        for color in &mut palette {
            color[0] = finite_clamp(color[0], 0.0, 0.0, 1.0);
            color[1] = finite_clamp(color[1], 0.0, 0.0, 1.0);
            color[2] = finite_clamp(color[2], 0.0, 0.0, 1.0);
            color[3] = finite_clamp(color[3], 1.0, 0.0, 1.0);
        }
        let mut custom_params = self.custom_params;
        for row in &mut custom_params {
            for val in row {
                *val = finite_clamp(*val, 0.0, -10_000.0, 10_000.0);
            }
        }
        Self {
            palette,
            speed: finite_clamp(self.speed, 1.0, 0.1, 3.0),
            intensity: finite_clamp(self.intensity, 1.0, 0.15, 2.5),
            cursor_reactivity: finite_clamp(self.cursor_reactivity, 0.75, 0.0, 2.0),
            audio_reactivity: finite_clamp(self.audio_reactivity, 0.85, 0.0, 2.0),
            custom_params,
        }
    }
}

/// Per-monitor shader/video override used when [`MonitorMode::Independent`] or [`MonitorMode::LinkedPair`] is active.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorShaderOverride {
    pub shader: ShaderId,
    pub params: ShaderParams,
    #[serde(default)]
    pub scene_kind: VisualSceneKind,
    #[serde(default)]
    pub video: Option<VideoSceneConfig>,
}

/// Positioned 3D audio source around the listener at `(0.0, 0.0)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSourceConfig {
    pub id: String,
    #[serde(flatten)]
    pub kind: AudioSourceKind,
    /// Horizontal position in `[-1.0, 1.0]` (left to right).
    pub x: f32,
    /// Depth position in `[-1.0, 1.0]` (behind to front).
    pub y: f32,
    /// Perceived distance in `[0.1, 4.0]` (controls attenuation, LPF muffling, and reverb send).
    pub distance: f32,
    /// Linear gain in `[0.0, 2.0]`.
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
}

/// Complete audiovisual atmosphere preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtmospherePreset {
    pub id: String,
    pub name: String,
    pub shader: ShaderId,
    pub shader_params: ShaderParams,
    #[serde(default)]
    pub scene_kind: VisualSceneKind,
    #[serde(default)]
    pub video: Option<VideoSceneConfig>,
    /// Per-monitor shader/video overrides keyed by monitor index as string (e.g. `"0"`, `"1"`),
    /// ensuring compatibility with TOML table keys.
    #[serde(default)]
    pub per_monitor_shaders: BTreeMap<String, MonitorShaderOverride>,
    #[serde(default)]
    pub audio_sources: Vec<AudioSourceConfig>,
}

/// Top-level `substrata.toml` configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubstrataConfig {
    #[serde(default)]
    pub locale: AppLocale,
    pub active_preset: String,
    #[serde(default)]
    pub monitor_mode: MonitorMode,
    #[serde(default)]
    pub render_mode: RenderMode,
    #[serde(default = "default_target_fps")]
    pub target_fps: u32,
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    #[serde(default)]
    pub master_muted: bool,
    #[serde(default = "default_snapshots_dir")]
    pub snapshots_dir: String,
    #[serde(default)]
    pub audio_reactivity_source: AudioReactivitySource,
    #[serde(default)]
    pub music_palette_sync: bool,
    #[serde(default)]
    pub ducking_mode: DuckingMode,
    #[serde(default = "default_ducking_depth")]
    pub ducking_depth: f32,
    #[serde(default = "default_audio_sensitivity")]
    pub audio_sensitivity: f32,
    #[serde(default = "default_true")]
    pub audio_auto_gain: bool,
    #[serde(default)]
    pub audio_mood_palette: bool,
    #[serde(default)]
    pub audio_mood_config: AudioMoodConfig,
    #[serde(default)]
    pub performance_guard: PerformanceGuardConfig,
    #[serde(default)]
    pub hud: HudConfig,
    #[serde(default)]
    pub canvas_interaction: CanvasInteractionConfig,
    #[serde(default)]
    pub atmosphere_cycle: AtmosphereCycleConfig,
    #[serde(default)]
    pub overlay_layer: OverlayLayerConfig,
    #[serde(default)]
    pub post_fx: PostFxConfig,
    #[serde(default)]
    pub modulation_routes: Vec<ModulationRoute>,
    #[serde(default = "crate::automation::default_automation_rules")]
    pub automation_rules: Vec<crate::automation::AutomationRule>,
    pub presets: Vec<AtmospherePreset>,
}

fn default_target_fps() -> u32 {
    60
}

fn default_master_volume() -> f32 {
    0.85
}

fn default_snapshots_dir() -> String {
    "snapshots".to_string()
}

impl Default for SubstrataConfig {
    fn default() -> Self {
        Self::default_with_presets()
    }
}

impl SubstrataConfig {
    /// Builds the out-of-the-box configuration with three curated audiovisual presets.
    pub fn default_with_presets() -> Self {
        let night_rain_aurora = AtmospherePreset {
            id: "night-rain-aurora".to_string(),
            name: "Night Rain & Aurora".to_string(),
            shader: ShaderId::AuroraFlow,
            shader_params: ShaderParams {
                palette: [
                    [0.015, 0.03, 0.075, 1.0],
                    [0.06, 0.62, 0.56, 1.0],
                    [0.20, 0.92, 0.64, 1.0],
                    [0.54, 0.34, 0.94, 1.0],
                ],
                speed: 0.9,
                intensity: 1.05,
                cursor_reactivity: 1.0,
                audio_reactivity: 1.15,
                custom_params: [[0.0; 4]; 4],
            },
            scene_kind: VisualSceneKind::Shader,
            video: None,
            per_monitor_shaders: BTreeMap::from([
                (
                    "0".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::AuroraFlow,
                        params: ShaderParams::default(),
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
                (
                    "1".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::BioluminescentField,
                        params: ShaderParams {
                            palette: [
                                [0.015, 0.025, 0.07, 1.0],
                                [0.08, 0.48, 0.78, 1.0],
                                [0.18, 0.88, 0.84, 1.0],
                                [0.46, 0.38, 0.95, 1.0],
                            ],
                            speed: 0.85,
                            intensity: 1.0,
                            cursor_reactivity: 1.1,
                            audio_reactivity: 1.1,
                            custom_params: [[0.0; 4]; 4],
                        },
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
            ]),
            audio_sources: vec![
                AudioSourceConfig {
                    id: "window-rain-left".to_string(),
                    kind: AudioSourceKind::ProceduralRain {
                        intensity: RainIntensity::Moderate,
                    },
                    x: -0.45,
                    y: 0.45,
                    distance: 0.75,
                    volume: 0.95,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "breeze-right".to_string(),
                    kind: AudioSourceKind::ProceduralWind {
                        speed: 0.35,
                        gustiness: 0.35,
                    },
                    x: 0.65,
                    y: 0.30,
                    distance: 1.65,
                    volume: 0.35,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "aurora-pad".to_string(),
                    kind: AudioSourceKind::AmbientPad {
                        root_midi: 57,
                        chord: PadChord::Minor9,
                    },
                    x: 0.0,
                    y: 0.35,
                    distance: 1.85,
                    volume: 0.16,
                    muted: false,
                },
            ],
        };

        let deep_space_wind = AtmospherePreset {
            id: "deep-space-wind".to_string(),
            name: "Deep Space Wind".to_string(),
            shader: ShaderId::BioluminescentField,
            shader_params: ShaderParams {
                palette: [
                    [0.01, 0.015, 0.05, 1.0],
                    [0.07, 0.32, 0.78, 1.0],
                    [0.14, 0.82, 0.95, 1.0],
                    [0.72, 0.26, 0.88, 1.0],
                ],
                speed: 0.75,
                intensity: 1.15,
                cursor_reactivity: 1.25,
                audio_reactivity: 1.2,
                custom_params: [[0.0; 4]; 4],
            },
            scene_kind: VisualSceneKind::Shader,
            video: None,
            per_monitor_shaders: BTreeMap::from([
                (
                    "0".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::BioluminescentField,
                        params: ShaderParams {
                            palette: [
                                [0.01, 0.015, 0.05, 1.0],
                                [0.07, 0.32, 0.78, 1.0],
                                [0.14, 0.82, 0.95, 1.0],
                                [0.72, 0.26, 0.88, 1.0],
                            ],
                            speed: 0.75,
                            intensity: 1.15,
                            cursor_reactivity: 1.25,
                            audio_reactivity: 1.2,
                            custom_params: [[0.0; 4]; 4],
                        },
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
                (
                    "1".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::AuroraFlow,
                        params: ShaderParams {
                            palette: [
                                [0.01, 0.02, 0.06, 1.0],
                                [0.10, 0.28, 0.72, 1.0],
                                [0.35, 0.65, 0.98, 1.0],
                                [0.80, 0.30, 0.85, 1.0],
                            ],
                            speed: 0.65,
                            intensity: 0.95,
                            cursor_reactivity: 1.0,
                            audio_reactivity: 1.15,
                            custom_params: [[0.0; 4]; 4],
                        },
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
            ]),
            audio_sources: vec![
                AudioSourceConfig {
                    id: "solar-wind-left".to_string(),
                    kind: AudioSourceKind::ProceduralWind {
                        speed: 0.55,
                        gustiness: 0.55,
                    },
                    x: -0.75,
                    y: 0.1,
                    distance: 1.1,
                    volume: 0.56,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "cavern-bed".to_string(),
                    kind: AudioSourceKind::ProceduralAmbience {
                        environment: AmbienceEnvironment::Cave,
                    },
                    x: 0.35,
                    y: -0.35,
                    distance: 1.80,
                    volume: 0.40,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "nebula-pad".to_string(),
                    kind: AudioSourceKind::AmbientPad {
                        root_midi: 57,
                        chord: PadChord::Sus2,
                    },
                    x: 0.35,
                    y: 0.4,
                    distance: 1.6,
                    volume: 0.22,
                    muted: false,
                },
            ],
        };

        let warm_drift = AtmospherePreset {
            id: "warm-drift".to_string(),
            name: "Warm Drift".to_string(),
            shader: ShaderId::AuroraFlow,
            shader_params: ShaderParams {
                palette: [
                    [0.05, 0.025, 0.04, 1.0],
                    [0.72, 0.30, 0.22, 1.0],
                    [0.95, 0.64, 0.28, 1.0],
                    [0.58, 0.24, 0.56, 1.0],
                ],
                speed: 0.65,
                intensity: 0.95,
                cursor_reactivity: 0.9,
                audio_reactivity: 1.0,
                custom_params: [[0.0; 4]; 4],
            },
            scene_kind: VisualSceneKind::Shader,
            video: None,
            per_monitor_shaders: BTreeMap::from([
                (
                    "0".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::AuroraFlow,
                        params: ShaderParams {
                            palette: [
                                [0.05, 0.025, 0.04, 1.0],
                                [0.72, 0.30, 0.22, 1.0],
                                [0.95, 0.64, 0.28, 1.0],
                                [0.58, 0.24, 0.56, 1.0],
                            ],
                            speed: 0.65,
                            intensity: 0.95,
                            cursor_reactivity: 0.9,
                            audio_reactivity: 1.0,
                            custom_params: [[0.0; 4]; 4],
                        },
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
                (
                    "1".to_string(),
                    MonitorShaderOverride {
                        shader: ShaderId::BioluminescentField,
                        params: ShaderParams {
                            palette: [
                                [0.045, 0.02, 0.04, 1.0],
                                [0.78, 0.38, 0.18, 1.0],
                                [0.98, 0.74, 0.36, 1.0],
                                [0.68, 0.26, 0.48, 1.0],
                            ],
                            speed: 0.70,
                            intensity: 1.0,
                            cursor_reactivity: 1.05,
                            audio_reactivity: 1.0,
                            custom_params: [[0.0; 4]; 4],
                        },
                        scene_kind: VisualSceneKind::Shader,
                        video: None,
                    },
                ),
            ]),
            audio_sources: vec![
                AudioSourceConfig {
                    id: "hearth-fire".to_string(),
                    kind: AudioSourceKind::ProceduralFire { intensity: 0.60 },
                    x: -0.30,
                    y: 0.55,
                    distance: 0.85,
                    volume: 0.85,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "night-forest".to_string(),
                    kind: AudioSourceKind::ProceduralAmbience {
                        environment: AmbienceEnvironment::Night,
                    },
                    x: 0.60,
                    y: -0.25,
                    distance: 1.45,
                    volume: 0.55,
                    muted: false,
                },
                AudioSourceConfig {
                    id: "warm-pad-center".to_string(),
                    kind: AudioSourceKind::AmbientPad {
                        root_midi: 60,
                        chord: PadChord::Major9,
                    },
                    x: -0.2,
                    y: 0.5,
                    distance: 1.65,
                    volume: 0.18,
                    muted: false,
                },
            ],
        };

        Self {
            locale: AppLocale::default(),
            active_preset: night_rain_aurora.id.clone(),
            monitor_mode: MonitorMode::UnifiedCanvas,
            render_mode: RenderMode::DesktopWallpaper,
            target_fps: default_target_fps(),
            master_volume: default_master_volume(),
            master_muted: false,
            snapshots_dir: default_snapshots_dir(),
            audio_reactivity_source: AudioReactivitySource::Auto,
            music_palette_sync: false,
            ducking_mode: DuckingMode::DuckPadOnly,
            ducking_depth: default_ducking_depth(),
            audio_sensitivity: default_audio_sensitivity(),
            audio_auto_gain: true,
            audio_mood_palette: false,
            audio_mood_config: AudioMoodConfig::default(),
            performance_guard: PerformanceGuardConfig::default(),
            hud: HudConfig::default(),
            canvas_interaction: CanvasInteractionConfig::default(),
            atmosphere_cycle: AtmosphereCycleConfig::default(),
            automation_rules: crate::automation::default_automation_rules(),
            overlay_layer: OverlayLayerConfig::default(),
            post_fx: PostFxConfig::default(),
            modulation_routes: Vec::new(),
            presets: vec![night_rain_aurora, deep_space_wind, warm_drift],
        }
    }

    /// Sanitizes all numeric fields, shader parameters, and strips disallowed UNC media paths.
    pub fn sanitize(&mut self) {
        if self.presets.is_empty() {
            self.presets = Self::default_with_presets().presets;
        }
        if self.find_preset(&self.active_preset).is_none() {
            self.active_preset = self.presets[0].id.clone();
        }
        self.target_fps = self.target_fps.clamp(15, 240);
        self.master_volume = finite_clamp(self.master_volume, default_master_volume(), 0.0, 2.0);
        self.ducking_depth = finite_clamp(self.ducking_depth, default_ducking_depth(), 0.0, 0.95);
        self.audio_sensitivity =
            finite_clamp(self.audio_sensitivity, default_audio_sensitivity(), 0.5, 4.0);
        self.hud = self.hud.sanitized();
        self.canvas_interaction = self.canvas_interaction.sanitized();
        self.audio_mood_config = self.audio_mood_config.sanitized();
        self.overlay_layer = self.overlay_layer.sanitized();
        self.post_fx = self.post_fx.sanitized();
        self.modulation_routes = sanitize_modulation_routes(&self.modulation_routes);

        for preset in &mut self.presets {
            preset.shader_params = preset.shader_params.sanitized();
            if let Some(video) = preset.video.as_mut() {
                if is_unc_path(&video.path) {
                    tracing::warn!(
                        preset_id = %preset.id,
                        path = %video.path,
                        "Cleared disallowed UNC video path from config"
                    );
                    video.path.clear();
                }
            }
            for ov in preset.per_monitor_shaders.values_mut() {
                ov.params = ov.params.sanitized();
                if let Some(video) = ov.video.as_mut() {
                    if is_unc_path(&video.path) {
                        tracing::warn!(
                            preset_id = %preset.id,
                            path = %video.path,
                            "Cleared disallowed UNC per-monitor video path from config"
                        );
                        video.path.clear();
                    }
                }
            }
            for src in &mut preset.audio_sources {
                if let AudioSourceKind::AudioFile { path } = &mut src.kind {
                    if is_unc_path(path) {
                        tracing::warn!(
                            preset_id = %preset.id,
                            source_id = %src.id,
                            path = %path,
                            "Cleared disallowed UNC audio path from config"
                        );
                        path.clear();
                    }
                }
            }
        }
    }

    /// Loads `substrata.toml` from `path`, or writes and returns the default config if missing.
    ///
    /// If the existing file is corrupted TOML, it is backed up to `<path>.bak` and replaced
    /// with the default configuration so the daemon recovers cleanly.
    pub fn load_or_create(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        if path.exists() {
            let content = fs::read_to_string(path)?;
            let mut config: Self = match toml::from_str(&content) {
                Ok(cfg) => cfg,
                Err(err) => {
                    let bak_name = match path.file_name() {
                        Some(name) => {
                            let mut os = name.to_os_string();
                            os.push(".bak");
                            os
                        }
                        None => std::ffi::OsString::from("substrata.toml.bak"),
                    };
                    let bak_path = path.with_file_name(bak_name);
                    if let Err(rename_err) = fs::rename(path, &bak_path) {
                        let _ = fs::copy(path, &bak_path);
                        tracing::warn!(
                            error = %rename_err,
                            bak = %bak_path.display(),
                            "Rename failed when backing up corrupted config; copied instead"
                        );
                    }
                    tracing::error!(
                        path = %path.display(),
                        bak = %bak_path.display(),
                        error = %err,
                        "Corrupted substrata.toml backed up; falling back to defaults"
                    );
                    let mut fallback = Self::default_with_presets();
                    fallback.locale = detect_os_locale();
                    fallback.save(path)?;
                    return Ok(fallback);
                }
            };
            config.sanitize();
            Ok(config)
        } else {
            let mut config = Self::default_with_presets();
            config.locale = detect_os_locale();
            config.save(path)?;
            Ok(config)
        }
    }

    /// Persists the configuration to disk atomically in pretty TOML format
    /// (`<filename>.tmp` -> `sync_all` -> `rename`).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use std::io::Write;

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let body = toml::to_string_pretty(self)?;
        let tmp_name = match path.file_name() {
            Some(name) => {
                let mut os = name.to_os_string();
                os.push(".tmp");
                os
            }
            None => std::ffi::OsString::from("substrata.toml.tmp"),
        };
        let tmp_path = path.with_file_name(tmp_name);

        {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
        }

        let mut last_err = None;
        for attempt in 0..4u32 {
            match fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && attempt < 3 => {
                    last_err = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(err) => {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(err.into());
                }
            }
        }
        let _ = fs::remove_file(&tmp_path);
        Err(last_err.expect("retry loop recorded error").into())
    }

    /// Finds a preset by `id`.
    pub fn find_preset(&self, id: &str) -> Option<&AtmospherePreset> {
        self.presets.iter().find(|p| p.id == id)
    }

    /// Returns the currently active preset (falling back to the first preset if needed).
    pub fn active_preset_or_first(&self) -> &AtmospherePreset {
        self.find_preset(&self.active_preset)
            .unwrap_or(&self.presets[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_toml_roundtrip() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.locale = AppLocale::Ru;
        let serialized = toml::to_string_pretty(&cfg).expect("serialize toml");
        let parsed: SubstrataConfig = toml::from_str(&serialized).expect("deserialize toml");
        assert_eq!(cfg, parsed);
        assert_eq!(parsed.locale, AppLocale::Ru);
        assert_eq!(parsed.presets.len(), 3);
    }

    #[test]
    fn legacy_config_without_locale_defaults_to_en() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.locale = AppLocale::En;
        let serialized = toml::to_string_pretty(&cfg).expect("serialize toml");
        let without_locale: String = serialized
            .lines()
            .filter(|l| !l.starts_with("locale ="))
            .collect::<Vec<_>>()
            .join("\n");
        let parsed: SubstrataConfig =
            toml::from_str(&without_locale).expect("deserialize legacy toml");
        assert_eq!(parsed.locale, AppLocale::En);
    }

    #[test]
    fn atomic_save_overwrites_cleanly_without_tmp_leftover() {
        let dir = std::env::temp_dir().join(format!(
            "substrata_atomic_save_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let path = dir.join("substrata.toml");
        let tmp_path = dir.join("substrata.toml.tmp");

        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.target_fps = 60;
        cfg.save(&path).expect("initial save");
        assert!(path.exists());
        assert!(!tmp_path.exists());

        cfg.target_fps = 120;
        cfg.save(&path).expect("overwrite save");
        assert!(path.exists());
        assert!(!tmp_path.exists());

        let reloaded = SubstrataConfig::load_or_create(&path).expect("reload");
        assert_eq!(reloaded.target_fps, 120);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage3_fields_and_legacy_audio_sources_roundtrip() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.monitor_mode = MonitorMode::LinkedPair;
        cfg.audio_reactivity_source = AudioReactivitySource::SystemLoopback;
        cfg.music_palette_sync = true;
        cfg.ducking_mode = DuckingMode::DuckAll;
        cfg.ducking_depth = 0.65;
        cfg.presets[0].scene_kind = VisualSceneKind::Video;
        cfg.presets[0].video = Some(VideoSceneConfig {
            path: "C:\\videos\\aurora.mp4".to_string(),
            scale_mode: VideoScaleMode::Cover,
            playback_rate: 1.25,
            brightness: 1.1,
            saturation: 0.9,
        });
        cfg.presets[0].audio_sources.push(AudioSourceConfig {
            id: "fire-test".to_string(),
            kind: AudioSourceKind::ProceduralFire { intensity: 0.8 },
            x: 0.1,
            y: 0.2,
            distance: 1.0,
            volume: 0.7,
            muted: false,
        });
        cfg.presets[0].audio_sources.push(AudioSourceConfig {
            id: "ocean-test".to_string(),
            kind: AudioSourceKind::ProceduralAmbience {
                environment: AmbienceEnvironment::Ocean,
            },
            x: -0.2,
            y: 0.3,
            distance: 1.5,
            volume: 0.6,
            muted: false,
        });

        let toml_str = toml::to_string_pretty(&cfg).expect("serialize stage3 toml");
        let parsed: SubstrataConfig = toml::from_str(&toml_str).expect("deserialize stage3 toml");
        assert_eq!(parsed, cfg);

        // Verify legacy bare procedural_rain / procedural_wind deserialize with defaults.
        let legacy_src = r#"
id = "old-rain"
type = "procedural_rain"
x = -0.5
y = 0.5
distance = 1.0
volume = 0.9
muted = false
"#;
        let rain: AudioSourceConfig = toml::from_str(legacy_src).expect("legacy rain");
        assert_eq!(
            rain.kind,
            AudioSourceKind::ProceduralRain {
                intensity: RainIntensity::Moderate
            }
        );

        let legacy_wind = r#"
id = "old-wind"
type = "procedural_wind"
x = 0.5
y = 0.3
distance = 1.5
volume = 0.4
muted = false
"#;
        let wind: AudioSourceConfig = toml::from_str(legacy_wind).expect("legacy wind");
        assert_eq!(
            wind.kind,
            AudioSourceKind::ProceduralWind {
                speed: default_wind_speed(),
                gustiness: default_wind_gustiness(),
            }
        );
    }

    #[test]
    fn stage4_hud_performance_guard_and_audio_agc_roundtrip() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.audio_sensitivity = 2.75;
        cfg.audio_auto_gain = false;
        cfg.audio_mood_palette = true;
        cfg.performance_guard = PerformanceGuardConfig {
            enabled: true,
            action: PerformanceGuardAction::PauseCoveredMonitor,
            pause_audio_on_fullscreen: true,
            whitelist_processes: vec!["chrome.exe".to_string()],
            blacklist_processes: vec!["cyberpunk2077.exe".to_string()],
        };
        cfg.hud = HudConfig {
            clock: HudWidgetConfig {
                enabled: true,
                monitor_index: Some(0),
                x_percent: 8.0,
                y_percent: 10.0,
                scale: 1.25,
                opacity: 0.85,
            },
            clock_format: ClockFormat::H12,
            now_playing: HudWidgetConfig {
                enabled: true,
                monitor_index: Some(1),
                x_percent: 5.0,
                y_percent: 85.0,
                scale: 0.9,
                opacity: 0.95,
            },
            mini_spectrum: HudWidgetConfig {
                enabled: true,
                monitor_index: None,
                x_percent: 50.0,
                y_percent: 94.0,
                scale: 1.4,
                opacity: 0.75,
            },
            system_monitor: HudWidgetConfig {
                enabled: true,
                monitor_index: Some(0),
                x_percent: 92.0,
                y_percent: 8.0,
                scale: 1.0,
                opacity: 0.8,
            },
            scene_badge: default_hud_scene_badge(),
            ..HudConfig::default()
        };

        let toml_str = toml::to_string_pretty(&cfg).expect("serialize stage4 toml");
        let parsed: SubstrataConfig = toml::from_str(&toml_str).expect("deserialize stage4 toml");
        assert_eq!(parsed, cfg);

        // Legacy config missing Stage 4 fields must populate defaults cleanly.
        let mut skipping_section = false;
        let legacy: String = toml_str
            .lines()
            .filter(|l| {
                if l.starts_with('[') {
                    skipping_section =
                        l.starts_with("[performance_guard]") || l.starts_with("[hud");
                }
                if skipping_section {
                    return false;
                }
                !l.starts_with("audio_sensitivity =")
                    && !l.starts_with("audio_auto_gain =")
                    && !l.starts_with("audio_mood_palette =")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let legacy_parsed: SubstrataConfig =
            toml::from_str(&legacy).expect("deserialize legacy without stage4");
        assert!((legacy_parsed.audio_sensitivity - 1.5).abs() < 1e-6);
        assert!(legacy_parsed.audio_auto_gain);
        assert!(!legacy_parsed.audio_mood_palette);
        assert!(legacy_parsed.performance_guard.enabled);
        assert_eq!(
            legacy_parsed.performance_guard.action,
            PerformanceGuardAction::PauseAll
        );
        assert!(!legacy_parsed.hud.clock.enabled);
        assert_eq!(legacy_parsed.hud.clock_format, ClockFormat::H24);
    }

    #[test]
    fn stage5_config_roundtrip_and_legacy_defaults() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.presets[0].shader = ShaderId::Physarum;
        cfg.presets[1].shader = ShaderId::ParticleVortex;
        cfg.canvas_interaction = CanvasInteractionConfig {
            brush_mode: CanvasBrushMode::Obstacle,
            brush_size: 0.09,
            sim_density: 1.5,
        };
        cfg.atmosphere_cycle = AtmosphereCycleConfig {
            enabled: true,
            time_of_day: TimeOfDayMode::Sunset,
            weather: WeatherCondition::Storm,
        };
        cfg.hud.scene_badge.enabled = true;

        let serialized = toml::to_string_pretty(&cfg).expect("serialize stage5 toml");
        let parsed: SubstrataConfig = toml::from_str(&serialized).expect("deserialize stage5 toml");
        assert_eq!(parsed, cfg);

        // Verify TimeOfDayMode::Auto resolution across clock hours.
        assert_eq!(TimeOfDayMode::Auto.resolve_for_hour(7), TimeOfDayMode::Morning);
        assert_eq!(TimeOfDayMode::Auto.resolve_for_hour(13), TimeOfDayMode::Day);
        assert_eq!(TimeOfDayMode::Auto.resolve_for_hour(19), TimeOfDayMode::Sunset);
        assert_eq!(TimeOfDayMode::Auto.resolve_for_hour(2), TimeOfDayMode::Night);
        assert_eq!(TimeOfDayMode::Morning.resolve_for_hour(23), TimeOfDayMode::Morning);

        // Legacy config missing Stage 5 sections must deserialize cleanly with defaults.
        let mut skipping = false;
        let legacy: String = serialized
            .lines()
            .filter(|l| {
                if l.starts_with('[') {
                    skipping = l.starts_with("[canvas_interaction]")
                        || l.starts_with("[atmosphere_cycle]")
                        || l.starts_with("[hud.scene_badge]");
                }
                !skipping
            })
            .collect::<Vec<_>>()
            .join("\n");
        let legacy_parsed: SubstrataConfig =
            toml::from_str(&legacy).expect("deserialize legacy without stage5");
        assert_eq!(legacy_parsed.canvas_interaction.brush_mode, CanvasBrushMode::Off);
        assert!((legacy_parsed.canvas_interaction.brush_size - 0.06).abs() < 1e-6);
        assert!((legacy_parsed.canvas_interaction.sim_density - 1.0).abs() < 1e-6);
        assert!(!legacy_parsed.atmosphere_cycle.enabled);
        assert_eq!(legacy_parsed.atmosphere_cycle.time_of_day, TimeOfDayMode::Auto);
        assert_eq!(legacy_parsed.atmosphere_cycle.weather, WeatherCondition::Clear);
        assert!(!legacy_parsed.hud.scene_badge.enabled);
    }

    #[test]
    fn hud_sanitized_enforces_mandatory_interactive_toggle() {
        let mut hud = HudConfig::default();
        assert!(!hud.has_interactive_widgets());
        assert!(!hud.sanitized().interactive_toggle.enabled);

        // Enabling brush_controls forces interactive_toggle on while preserving coordinates.
        hud.brush_controls.enabled = true;
        hud.interactive_toggle.enabled = false;
        hud.interactive_toggle.x_percent = 12.0;
        hud.interactive_toggle.y_percent = 34.0;
        let s1 = hud.sanitized();
        assert!(s1.has_interactive_widgets());
        assert!(s1.interactive_toggle.enabled);
        assert!((s1.interactive_toggle.x_percent - 12.0).abs() < 1e-5);
        assert!((s1.interactive_toggle.y_percent - 34.0).abs() < 1e-5);

        // Expanded now_playing without now_playing.enabled does NOT require toggle.
        hud.brush_controls.enabled = false;
        hud.now_playing.enabled = false;
        hud.now_playing_expanded = true;
        hud.interactive_toggle.enabled = false;
        let s2 = hud.sanitized();
        assert!(!s2.has_interactive_widgets());
        assert!(!s2.interactive_toggle.enabled);

        // Enabling now_playing alongside now_playing_expanded forces toggle on.
        hud.now_playing.enabled = true;
        let s3 = hud.sanitized();
        assert!(s3.has_interactive_widgets());
        assert!(s3.interactive_toggle.enabled);

        // Unlocking desktop widget dragging also forces the toggle pill on.
        let mut unlocked_hud = HudConfig::default();
        unlocked_hud.lock_positions = false;
        assert!(unlocked_hud.needs_toggle_pill());
        assert!(unlocked_hud.sanitized().interactive_toggle.enabled);
    }

    #[test]
    fn stage6a_mood_config_and_hud_fields_roundtrip_and_defaults() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.audio_mood_config = AudioMoodConfig {
            mode: MoodPaletteMode::TwoColorPreset,
            active_preset_id: "my-neon".to_string(),
            custom_presets: vec![MoodTwoColorPreset {
                id: "my-neon".to_string(),
                name: "My Neon".to_string(),
                color_a: [1.0, 0.2, 0.4, 1.0],
                color_b: [0.1, 0.9, 1.0, 1.0],
            }],
        }
        .sanitized();
        cfg.hud.mood_wave.enabled = true;
        cfg.hud.prevent_overlap = false;
        cfg.hud.lock_positions = false;

        let serialized = toml::to_string_pretty(&cfg).expect("serialize stage6a toml");
        let parsed: SubstrataConfig = toml::from_str(&serialized).expect("deserialize stage6a");
        assert_eq!(parsed.audio_mood_config.mode, MoodPaletteMode::TwoColorPreset);
        assert_eq!(parsed.audio_mood_config.active_preset_id, "my-neon");
        assert!(parsed.hud.mood_wave.enabled);
        assert!(!parsed.hud.prevent_overlap);
        assert!(!parsed.hud.lock_positions);
        assert!(parsed.audio_mood_config.custom_presets.len() >= 6);

        // Legacy TOML missing Stage 6A fields populates defaults cleanly.
        let mut skipping = false;
        let legacy: String = serialized
            .lines()
            .filter(|l| {
                if l.starts_with('[') {
                    skipping = l.starts_with("[audio_mood_config")
                        || l.starts_with("[[audio_mood_config")
                        || l.starts_with("[hud.mood_wave]");
                }
                if skipping {
                    return false;
                }
                !l.starts_with("prevent_overlap =") && !l.starts_with("lock_positions =")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let legacy_parsed: SubstrataConfig =
            toml::from_str(&legacy).expect("deserialize legacy without stage6a");
        assert_eq!(
            legacy_parsed.audio_mood_config.mode,
            MoodPaletteMode::FullSpectrumAuto
        );
        assert!(!legacy_parsed.hud.mood_wave.enabled);
        assert!(legacy_parsed.hud.prevent_overlap);
        assert!(legacy_parsed.hud.lock_positions);
    }

    #[test]
    fn stage6b_layers_post_fx_and_modulation_roundtrip_and_sanitize() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.overlay_layer = OverlayLayerConfig {
            overlay_sim: OverlaySimKind::ParticleVortex,
            blend_mode: LayerBlendMode::Screen,
            opacity: 0.65,
            target_monitor: Some(1),
        };
        cfg.post_fx = PostFxConfig {
            enabled: true,
            bloom_strength: 0.45,
            bloom_threshold: 0.55,
            chromatic_aberration: 0.25,
            vignette: 0.30,
            film_grain: 0.08,
            hue_shift: -24.0,
            saturation: 1.15,
            ..PostFxConfig::default()
        };
        cfg.modulation_routes = vec![
            ModulationRoute {
                id: "kick-ca".to_string(),
                enabled: true,
                source: ModSource::SpectralFlux,
                target: ModTarget::ChromaticAberration,
                amount: 0.7,
                threshold: 0.2,
                smoothing: 0.25,
            },
            ModulationRoute {
                id: "bass-speed".to_string(),
                enabled: true,
                source: ModSource::Bass,
                target: ModTarget::ShaderSpeed,
                amount: -0.4,
                threshold: 0.1,
                smoothing: 0.5,
            },
        ];

        let serialized = toml::to_string_pretty(&cfg).expect("serialize stage6b toml");
        let parsed: SubstrataConfig = toml::from_str(&serialized).expect("deserialize stage6b");
        assert_eq!(parsed.overlay_layer, cfg.overlay_layer);
        assert_eq!(parsed.post_fx, cfg.post_fx);
        assert_eq!(parsed.modulation_routes, cfg.modulation_routes);

        // Sanitization clamps out-of-range values and caps routes to MAX_MODULATION_ROUTES.
        let bad_fx = PostFxConfig {
            enabled: true,
            bloom_strength: 9.0,
            bloom_threshold: -1.0,
            chromatic_aberration: 5.0,
            vignette: -0.5,
            film_grain: 2.0,
            hue_shift: 360.0,
            saturation: 5.0,
            render_scale: 0.1,
            fsr_sharpening: true,
            fsr_sharpness: 2.0,
            pause_occluded_monitors: true,
            half_res_bloom: true,
            eco_idle_enabled: true,
            eco_idle_fps: 45,
        }
        .sanitized();
        assert_eq!(bad_fx.render_scale, 0.5);
        assert_eq!(bad_fx.fsr_sharpness, 1.0);
        assert_eq!(bad_fx.eco_idle_fps, 30);
        assert_eq!(bad_fx.bloom_strength, 1.5);
        assert_eq!(bad_fx.bloom_threshold, 0.1);
        assert_eq!(bad_fx.chromatic_aberration, 1.0);
        assert_eq!(bad_fx.vignette, 0.0);
        assert_eq!(bad_fx.film_grain, 0.5);
        assert_eq!(bad_fx.hue_shift, 180.0);
        assert_eq!(bad_fx.saturation, 2.0);

        let too_many: Vec<ModulationRoute> = (0..12)
            .map(|i| ModulationRoute {
                id: String::new(),
                enabled: true,
                source: ModSource::Bass,
                target: ModTarget::BloomStrength,
                amount: 3.0 - i as f32 * 0.5,
                threshold: 2.0,
                smoothing: 1.5,
            })
            .collect();
        let capped = sanitize_modulation_routes(&too_many);
        assert_eq!(capped.len(), MAX_MODULATION_ROUTES);
        assert_eq!(capped[0].id, "route-1");
        assert_eq!(capped[0].amount, 1.0);
        assert_eq!(capped[0].threshold, 0.8);
        assert_eq!(capped[0].smoothing, 0.95);

        // Legacy TOML without Stage 6B fields populates safe defaults.
        let mut skipping = false;
        let legacy: String = serialized
            .lines()
            .filter(|l| {
                if l.starts_with('[') {
                    skipping = l.starts_with("[overlay_layer]")
                        || l.starts_with("[post_fx]")
                        || l.starts_with("[[modulation_routes]]");
                }
                !skipping
            })
            .collect::<Vec<_>>()
            .join("\n");
        let legacy_parsed: SubstrataConfig =
            toml::from_str(&legacy).expect("deserialize legacy without stage6b");
        assert_eq!(legacy_parsed.overlay_layer.overlay_sim, OverlaySimKind::None);
        assert_eq!(legacy_parsed.overlay_layer.target_monitor, None);
        assert!(legacy_parsed.post_fx.enabled);
        assert_eq!(legacy_parsed.post_fx.bloom_strength, 0.0);
        assert!(legacy_parsed.modulation_routes.is_empty());
    }

    #[test]
    fn overlay_layer_target_monitor_matching() {
        let mut layer = OverlayLayerConfig {
            overlay_sim: OverlaySimKind::Physarum,
            blend_mode: LayerBlendMode::Additive,
            opacity: 0.5,
            target_monitor: None,
        };
        assert!(layer.applies_to_monitor(0));
        assert!(layer.applies_to_monitor(1));

        layer.target_monitor = Some(1);
        assert!(!layer.applies_to_monitor(0));
        assert!(layer.applies_to_monitor(1));

        layer.opacity = 0.0;
        assert!(!layer.applies_to_monitor(1));
    }

    #[test]
    fn shader_params_sanitized_clamps_and_replaces_non_finite() {
        let bad = ShaderParams {
            palette: [
                [f32::NAN, -1.0, 2.0, f32::INFINITY],
                [0.5, 0.5, 0.5, f32::NEG_INFINITY],
                [0.1, 0.2, 0.3, 1.0],
                [1.0, 0.0, 0.0, 1.0],
            ],
            speed: f32::NAN,
            intensity: 99.0,
            cursor_reactivity: -2.0,
            audio_reactivity: f32::INFINITY,
            custom_params: [
                [f32::NAN, 999_999.0, -999_999.0, 0.5],
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
            ],
        };
        let clean = bad.sanitized();
        assert_eq!(clean.palette[0], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(clean.palette[1][3], 1.0);
        assert_eq!(clean.speed, 1.0);
        assert_eq!(clean.intensity, 2.5);
        assert_eq!(clean.cursor_reactivity, 0.0);
        assert_eq!(clean.audio_reactivity, 0.85);
        assert_eq!(clean.custom_params[0], [0.0, 10_000.0, -10_000.0, 0.5]);
    }

    #[test]
    fn unc_path_detection_blocks_network_shares() {
        assert!(is_unc_path(r"\\server\share\clip.mp4"));
        assert!(is_unc_path(r"//server/share/rain.wav"));
        assert!(is_unc_path(r"\\?\UNC\server\share\clip.mp4"));
        assert!(is_unc_path(r"\\.\unc\server\share\clip.mp4"));
        assert!(!is_unc_path(r"C:\Videos\clip.mp4"));
        assert!(!is_unc_path(r"\\?\C:\Videos\clip.mp4"));
        assert!(!is_unc_path("assets/rain.ogg"));
        assert_eq!(sanitize_media_path(r"\\server\share\clip.mp4"), "");
        assert_eq!(sanitize_media_path(r" C:\clip.mp4 "), r"C:\clip.mp4");
    }

    #[test]
    fn hybrid_app_paths_and_corrupted_toml_bak_recovery() {
        let base = std::env::temp_dir().join(format!(
            "substrata_stage7a_paths_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let exe_dir = base.join("exe");
        let appdata = base.join("appdata");
        let profile = base.join("profile");
        fs::create_dir_all(&exe_dir).expect("mkdir exe_dir");

        // Standard mode when no portable substrata.toml exists next to exe.
        let std_paths = resolve_app_paths(None, Some(&exe_dir), Some(&appdata), Some(&profile));
        assert!(!std_paths.is_portable);
        assert_eq!(std_paths.config_path, appdata.join("Substrata").join("substrata.toml"));
        assert_eq!(std_paths.snapshots_dir, profile.join("Pictures").join("Substrata"));
        assert_eq!(std_paths.shaders_dir, appdata.join("Substrata").join("shaders"));

        // Portable mode when substrata.toml exists in writable exe_dir.
        let portable_cfg = exe_dir.join("substrata.toml");
        fs::write(&portable_cfg, "[[broken toml").expect("write corrupted toml");
        let port_paths = resolve_app_paths(None, Some(&exe_dir), Some(&appdata), Some(&profile));
        assert!(port_paths.is_portable);
        assert_eq!(port_paths.config_path, portable_cfg);
        assert_eq!(port_paths.snapshots_dir, exe_dir.join("snapshots"));
        assert_eq!(port_paths.shaders_dir, exe_dir.join("shaders"));

        // Explicit --config overrides both.
        let explicit = base.join("custom.toml");
        let exp_paths =
            resolve_app_paths(Some(&explicit), Some(&exe_dir), Some(&appdata), Some(&profile));
        assert!(!exp_paths.is_portable);
        assert_eq!(exp_paths.config_path, explicit);
        assert_eq!(exp_paths.shaders_dir, base.join("shaders"));

        // Corrupted TOML is backed up to .bak and replaced with valid defaults.
        let recovered = SubstrataConfig::load_or_create(&portable_cfg).expect("recover config");
        assert!(!recovered.presets.is_empty());
        assert!(exe_dir.join("substrata.toml.bak").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn shader_id_custom_and_custom_params_roundtrip() {
        let built_in_cases = [
            (ShaderId::AuroraFlow, "\"aurora_flow\""),
            (ShaderId::BioluminescentField, "\"bioluminescent_field\""),
            (ShaderId::Physarum, "\"physarum\""),
            (ShaderId::ParticleVortex, "\"particle_vortex\""),
        ];
        for (id, expected_json) in built_in_cases {
            let encoded = serde_json::to_string(&id).expect("serialize builtin");
            assert_eq!(encoded, expected_json);
            let decoded: ShaderId = serde_json::from_str(&encoded).expect("deserialize builtin");
            assert_eq!(decoded, id);
        }

        let custom = ShaderId::Custom("audio_horizon".to_string());
        let encoded = serde_json::to_string(&custom).expect("serialize custom");
        assert_eq!(encoded, "\"custom:audio_horizon\"");
        let decoded: ShaderId = serde_json::from_str(&encoded).expect("deserialize custom");
        assert_eq!(decoded, custom);
        assert_eq!(decoded.as_custom_slug(), Some("audio_horizon"));
        assert!(decoded.is_custom());
        assert!(serde_json::from_str::<ShaderId>("\"custom:   \"").is_err());
        assert!(serde_json::from_str::<ShaderId>("\"does_not_exist\"").is_err());

        // Legacy ShaderParams JSON missing custom_params defaults to zeroes.
        let legacy_json = r#"{
            "palette": [[0,0,0,1],[0,1,0,1],[0,0,1,1],[1,1,1,1]],
            "speed": 1.0,
            "intensity": 1.0,
            "cursor_reactivity": 0.5,
            "audio_reactivity": 0.8
        }"#;
        let parsed: ShaderParams = serde_json::from_str(legacy_json).expect("legacy ShaderParams");
        assert_eq!(parsed.custom_params, [[0.0; 4]; 4]);

        // TOML round-trip with ShaderId::Custom and populated custom_params.
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.presets[0].shader = custom.clone();
        cfg.presets[0].shader_params.custom_params[0] = [2.5, 0.75, 1.0, 0.25];
        cfg.presets[0].shader_params.custom_params[3][2] = 0.9;
        let toml_str = toml::to_string_pretty(&cfg).expect("serialize custom shader toml");
        let parsed_cfg: SubstrataConfig = toml::from_str(&toml_str).expect("deserialize toml");
        assert_eq!(parsed_cfg.presets[0].shader, custom);
        assert_eq!(
            parsed_cfg.presets[0].shader_params.custom_params[0],
            [2.5, 0.75, 1.0, 0.25]
        );
        assert_eq!(parsed_cfg.presets[0].shader_params.custom_params[3][2], 0.9);
    }
}
