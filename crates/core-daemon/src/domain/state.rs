//! Pure domain state machine coordinating config, presets, shader selection,
//! monitor topology mode, audio sources, mute/volume, and IPC command generation.

use shared_protocol::config::{
    sanitize_modulation_routes, AppLocale, AtmosphereCycleConfig, AtmospherePreset,
    AudioMoodConfig, AudioReactivitySource, AudioSourceConfig, CanvasBrushMode,
    CanvasInteractionConfig, DuckingMode, HudConfig, ModulationRoute, MonitorMode,
    MonitorShaderOverride, OverlayLayerConfig, PerformanceGuardConfig, PostFxConfig, RenderMode,
    ShaderId, ShaderParams, SubstrataConfig, VideoSceneConfig, VisualSceneKind,
};
use shared_protocol::custom_shader::scan_custom_shaders_dir;
use shared_protocol::hud_layout::resolve_hud_overlaps;
use shared_protocol::i18n::{tr, tr_format, TextKey};
use shared_protocol::ipc::{
    AudioMoodInfo, AudioMoodState, CustomShaderDiagnostic, CustomShaderMeta, IpcCommand,
    MediaPlaybackStatus, NowPlayingInfo,
};
use shared_protocol::topology::MonitorRect;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Resolves the effective palette override (SMTC album art has priority over Audio Mood Palette)
/// and returns the adjusted [`AudioMoodInfo`] reflecting priority override state.
pub fn resolve_effective_palette(
    config: &SubstrataConfig,
    now_playing: &NowPlayingInfo,
    raw_mood: &AudioMoodInfo,
) -> (Option<[[f32; 4]; 4]>, AudioMoodInfo) {
    let smtc_has_cover = config.music_palette_sync
        && now_playing.available
        && now_playing.status == MediaPlaybackStatus::Playing
        && now_playing.extracted_palette.is_some();

    if smtc_has_cover {
        let mut mood = raw_mood.clone();
        if config.audio_mood_palette {
            mood.state = AudioMoodState::OverriddenByCoverArt;
        } else {
            mood.state = AudioMoodState::Disabled;
            mood.latched_palette = None;
            mood.confidence = 0.0;
            mood.mood_id = None;
            mood.mood_index = None;
        }
        return (now_playing.extracted_palette, mood);
    }

    if config.audio_mood_palette {
        let state = if raw_mood.latched_palette.is_some() {
            AudioMoodState::MusicDetectedLatched
        } else {
            AudioMoodState::WaitingForMusic
        };
        let mood = AudioMoodInfo {
            state,
            confidence: raw_mood.confidence,
            latched_palette: raw_mood.latched_palette,
            mood_id: raw_mood.mood_id.clone(),
            mood_index: raw_mood.mood_index,
        };
        return (raw_mood.latched_palette, mood);
    }

    (
        None,
        AudioMoodInfo {
            state: AudioMoodState::Disabled,
            confidence: 0.0,
            latched_palette: None,
            mood_id: None,
            mood_index: None,
        },
    )
}

/// Built-in preset IDs that cannot be deleted by the user.
pub const BUILTIN_PRESET_IDS: [&str; 3] = [
    "night-rain-aurora",
    "deep-space-wind",
    "warm-drift",
];

#[derive(Debug, Clone)]
pub struct DaemonState {
    pub config: SubstrataConfig,
    pub active_shader: ShaderId,
    pub active_shader_params: ShaderParams,
    pub active_scene_kind: VisualSceneKind,
    pub active_video: Option<VideoSceneConfig>,
    pub per_monitor_shaders: BTreeMap<String, MonitorShaderOverride>,
    pub audio_sources: Vec<AudioSourceConfig>,
    pub last_active_brush: CanvasBrushMode,
    pub shaders_dir: PathBuf,
    pub custom_shaders: Vec<CustomShaderMeta>,
    pub custom_shader_diagnostics: BTreeMap<String, CustomShaderDiagnostic>,
}

impl DaemonState {
    #[cfg(test)]
    pub fn new(config: SubstrataConfig) -> Self {
        Self::new_with_shaders_dir(config, PathBuf::from("shaders"))
    }

    pub fn new_with_shaders_dir(config: SubstrataConfig, shaders_dir: PathBuf) -> Self {
        let preset = config.active_preset_or_first().clone();
        let last_active_brush = match config.canvas_interaction.brush_mode {
            CanvasBrushMode::Off => CanvasBrushMode::Vortex,
            other => other,
        };
        let custom_shaders = scan_custom_shaders_dir(&shaders_dir);
        Self {
            config,
            active_shader: preset.shader,
            active_shader_params: preset.shader_params,
            active_scene_kind: preset.scene_kind,
            active_video: preset.video,
            per_monitor_shaders: preset.per_monitor_shaders,
            audio_sources: preset.audio_sources,
            last_active_brush,
            shaders_dir,
            custom_shaders,
            custom_shader_diagnostics: BTreeMap::new(),
        }
    }

    pub fn refresh_custom_shaders(&mut self) {
        let mut scanned = scan_custom_shaders_dir(&self.shaders_dir);
        for meta in &mut scanned {
            if let Some(diag) = self.custom_shader_diagnostics.get(&meta.slug) {
                meta.diagnostic = Some(diag.clone());
            }
        }
        self.custom_shaders = scanned;
    }

    pub fn update_custom_shader_diagnostics(&mut self, diagnostics: Vec<CustomShaderDiagnostic>) {
        self.custom_shader_diagnostics = diagnostics
            .into_iter()
            .map(|d| (d.slug.clone(), d))
            .collect();
        for meta in &mut self.custom_shaders {
            meta.diagnostic = self.custom_shader_diagnostics.get(&meta.slug).cloned();
        }
    }

    pub fn set_custom_shader_param(
        &mut self,
        monitor_index: Option<usize>,
        slug: &str,
        slot: usize,
        values: &[f32],
    ) -> IpcCommand {
        let apply = |params: &mut ShaderParams| {
            for (offset, &val) in values.iter().enumerate() {
                let idx = slot + offset;
                if idx >= 16 {
                    break;
                }
                let sanitized = if val.is_finite() {
                    val.clamp(-10_000.0, 10_000.0)
                } else {
                    0.0
                };
                params.custom_params[idx / 4][idx % 4] = sanitized;
            }
        };

        let target_shader = ShaderId::Custom(slug.to_string());
        let (out_shader, out_params) = match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                let entry = self
                    .per_monitor_shaders
                    .entry(key)
                    .or_insert_with(|| MonitorShaderOverride {
                        shader: target_shader.clone(),
                        params: self.active_shader_params.clone(),
                        scene_kind: VisualSceneKind::Shader,
                        video: self.active_video.clone(),
                    });
                apply(&mut entry.params);
                (entry.shader.clone(), entry.params.clone())
            }
            None => {
                apply(&mut self.active_shader_params);
                for ov in self.per_monitor_shaders.values_mut() {
                    if ov.scene_kind == VisualSceneKind::Shader
                        && ov.shader.as_custom_slug() == Some(slug)
                    {
                        apply(&mut ov.params);
                    }
                }
                (target_shader, self.active_shader_params.clone())
            }
        };
        self.sync_active_preset_visuals();
        IpcCommand::SetShader {
            monitor_index,
            shader: out_shader,
            params: out_params,
        }
    }

    #[cfg(test)]
    pub fn active_preset(&self) -> &AtmospherePreset {
        self.config.active_preset_or_first()
    }

    pub fn switch_preset(&mut self, preset_id: &str) -> Option<(AtmospherePreset, Vec<IpcCommand>)> {
        let preset = self.config.find_preset(preset_id)?.clone();
        self.config.active_preset = preset.id.clone();
        self.active_shader = preset.shader.clone();
        self.active_shader_params = preset.shader_params.clone();
        self.active_scene_kind = preset.scene_kind;
        self.active_video = preset.video.clone();
        self.per_monitor_shaders = preset.per_monitor_shaders.clone();
        self.audio_sources = preset.audio_sources.clone();

        let cmds = vec![IpcCommand::ApplyPreset {
            preset_id: preset.id.clone(),
        }];
        Some((preset, cmds))
    }

    pub fn switch_shader(&mut self, shader: ShaderId) -> IpcCommand {
        self.set_shader(None, shader, self.active_shader_params.clone())
    }

    pub fn set_shader(
        &mut self,
        monitor_index: Option<usize>,
        shader: ShaderId,
        params: ShaderParams,
    ) -> IpcCommand {
        let params = params.sanitized();
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                if let Some(existing) = self.per_monitor_shaders.get(&key) {
                    // Never reset an active Video monitor back to Shader.
                    if existing.scene_kind == VisualSceneKind::Video {
                        return IpcCommand::SetShader {
                            monitor_index,
                            shader,
                            params,
                        };
                    }
                }
                let existing_video = self
                    .per_monitor_shaders
                    .get(&key)
                    .and_then(|ov| ov.video.clone());
                self.per_monitor_shaders.insert(
                    key,
                    MonitorShaderOverride {
                        shader: shader.clone(),
                        params: params.clone(),
                        scene_kind: VisualSceneKind::Shader,
                        video: existing_video,
                    },
                );
            }
            None => {
                self.active_shader = shader.clone();
                self.active_shader_params = params.clone();
                if self.active_scene_kind != VisualSceneKind::Video {
                    self.active_scene_kind = VisualSceneKind::Shader;
                }
                for ov in self.per_monitor_shaders.values_mut() {
                    if ov.scene_kind == VisualSceneKind::Shader {
                        ov.shader = shader.clone();
                        ov.params = params.clone();
                    }
                }
            }
        }
        self.sync_active_preset_visuals();
        IpcCommand::SetShader {
            monitor_index,
            shader,
            params,
        }
    }

    pub fn set_video_scene(
        &mut self,
        monitor_index: Option<usize>,
        video: VideoSceneConfig,
    ) -> IpcCommand {
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                let entry = self
                    .per_monitor_shaders
                    .entry(key)
                    .or_insert_with(|| MonitorShaderOverride {
                        shader: self.active_shader.clone(),
                        params: self.active_shader_params.clone(),
                        scene_kind: VisualSceneKind::Video,
                        video: None,
                    });
                entry.scene_kind = VisualSceneKind::Video;
                entry.video = Some(video.clone());
            }
            None => {
                self.active_scene_kind = VisualSceneKind::Video;
                self.active_video = Some(video.clone());
                for ov in self.per_monitor_shaders.values_mut() {
                    ov.scene_kind = VisualSceneKind::Video;
                    ov.video = Some(video.clone());
                }
            }
        }
        self.sync_active_preset_visuals();
        IpcCommand::SetVideoScene {
            monitor_index,
            video,
        }
    }

    pub fn set_scene_kind(
        &mut self,
        monitor_index: Option<usize>,
        kind: VisualSceneKind,
    ) -> IpcCommand {
        match monitor_index {
            Some(idx) => {
                let key = idx.to_string();
                let entry = self
                    .per_monitor_shaders
                    .entry(key)
                    .or_insert_with(|| MonitorShaderOverride {
                        shader: self.active_shader.clone(),
                        params: self.active_shader_params.clone(),
                        scene_kind: kind,
                        video: self.active_video.clone(),
                    });
                entry.scene_kind = kind;
            }
            None => {
                self.active_scene_kind = kind;
                for ov in self.per_monitor_shaders.values_mut() {
                    ov.scene_kind = kind;
                }
            }
        }
        self.sync_active_preset_visuals();
        IpcCommand::SetSceneKind {
            monitor_index,
            kind,
        }
    }

    fn sync_active_preset_visuals(&mut self) {
        if let Some(preset) = self
            .config
            .presets
            .iter_mut()
            .find(|p| p.id == self.config.active_preset)
        {
            preset.shader = self.active_shader.clone();
            preset.shader_params = self.active_shader_params.clone();
            preset.scene_kind = self.active_scene_kind;
            preset.video = self.active_video.clone();
            preset.per_monitor_shaders = self.per_monitor_shaders.clone();
        }
    }

    pub fn switch_monitor_mode(&mut self, mode: MonitorMode) -> IpcCommand {
        self.config.monitor_mode = mode;
        IpcCommand::SetMonitorMode { mode }
    }

    /// Updates an audio source. Returns `true` if the generator `kind`/parameters changed
    /// (requiring a single-voice DSP rebuild) vs spatial-only coordinates/volume/mute.
    pub fn update_audio_source(&mut self, source: AudioSourceConfig) -> bool {
        if let Some(existing) = self.audio_sources.iter_mut().find(|s| s.id == source.id) {
            let kind_changed = existing.kind != source.kind;
            *existing = source;
            self.sync_active_preset_sources();
            kind_changed
        } else {
            self.audio_sources.push(source);
            self.sync_active_preset_sources();
            true
        }
    }

    pub fn add_audio_source(&mut self, mut source: AudioSourceConfig) -> Vec<AudioSourceConfig> {
        let base_id = if source.id.trim().is_empty() {
            "source".to_string()
        } else {
            source.id.trim().to_string()
        };
        let mut unique_id = base_id.clone();
        let mut counter = 2usize;
        while self.audio_sources.iter().any(|s| s.id == unique_id) {
            unique_id = format!("{base_id}-{counter}");
            counter += 1;
        }
        source.id = unique_id;
        self.audio_sources.push(source);
        self.sync_active_preset_sources();
        self.audio_sources.clone()
    }

    pub fn remove_audio_source(&mut self, source_id: &str) -> bool {
        let before = self.audio_sources.len();
        self.audio_sources.retain(|s| s.id != source_id);
        let removed = self.audio_sources.len() != before;
        if removed {
            self.sync_active_preset_sources();
        }
        removed
    }

    fn sync_active_preset_sources(&mut self) {
        if let Some(preset) = self
            .config
            .presets
            .iter_mut()
            .find(|p| p.id == self.config.active_preset)
        {
            preset.audio_sources = self.audio_sources.clone();
        }
    }

    pub fn set_locale(&mut self, locale: AppLocale) -> bool {
        let changed = self.config.locale != locale;
        self.config.locale = locale;
        changed
    }

    pub fn save_preset(&mut self, name: String, id: Option<String>) -> AtmospherePreset {
        let trimmed_name = name.trim();
        let final_name = if trimmed_name.is_empty() {
            tr(self.config.locale, TextKey::PresetDefaultCustomName).to_string()
        } else {
            trimmed_name.to_string()
        };

        let target_id = match id {
            Some(explicit) if !explicit.trim().is_empty() => explicit.trim().to_string(),
            _ => self.unique_preset_slug(&final_name),
        };

        let preset = AtmospherePreset {
            id: target_id.clone(),
            name: final_name,
            shader: self.active_shader.clone(),
            shader_params: self.active_shader_params.sanitized(),
            scene_kind: self.active_scene_kind,
            video: self.active_video.clone(),
            per_monitor_shaders: self.per_monitor_shaders.clone(),
            audio_sources: self.audio_sources.clone(),
        };

        if let Some(existing) = self.config.presets.iter_mut().find(|p| p.id == target_id) {
            *existing = preset.clone();
        } else {
            self.config.presets.push(preset.clone());
        }
        self.config.active_preset = target_id;
        preset
    }

    pub fn delete_preset(&mut self, preset_id: &str) -> Result<bool, String> {
        let locale = self.config.locale;
        if BUILTIN_PRESET_IDS.contains(&preset_id) {
            return Err(tr_format(
                locale,
                TextKey::ErrBuiltinPresetDelete,
                &[("id", preset_id)],
            ));
        }
        let before = self.config.presets.len();
        self.config.presets.retain(|p| p.id != preset_id);
        if self.config.presets.len() == before {
            return Err(tr_format(
                locale,
                TextKey::ErrPresetNotFound,
                &[("id", preset_id)],
            ));
        }

        let switched = if self.config.active_preset == preset_id {
            let fallback_id = self.config.presets[0].id.clone();
            self.switch_preset(&fallback_id);
            true
        } else {
            false
        };
        Ok(switched)
    }

    fn unique_preset_slug(&self, name: &str) -> String {
        let mut slug = String::new();
        let mut last_dash = false;
        for ch in name.chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                last_dash = false;
            } else if let Some(latin) = transliterate_cyrillic(ch) {
                if !latin.is_empty() {
                    slug.push_str(latin);
                    last_dash = false;
                }
            } else if !last_dash && !slug.is_empty() {
                slug.push('-');
                last_dash = true;
            }
        }
        let base = slug.trim_end_matches('-');
        let base = if base.is_empty() { "custom-preset" } else { base };

        let mut candidate = base.to_string();
        let mut counter = 2usize;
        while BUILTIN_PRESET_IDS.contains(&candidate.as_str())
            || self.config.presets.iter().any(|p| p.id == candidate)
        {
            candidate = format!("{base}-{counter}");
            counter += 1;
        }
        candidate
    }

    pub fn toggle_master_mute(&mut self) -> (bool, IpcCommand) {
        self.config.master_muted = !self.config.master_muted;
        let muted = self.config.master_muted;
        (muted, IpcCommand::SetMasterMute { muted })
    }

    pub fn set_master_mute(&mut self, muted: bool) -> IpcCommand {
        self.config.master_muted = muted;
        IpcCommand::SetMasterMute { muted }
    }

    pub fn set_master_volume(&mut self, volume: f32) -> f32 {
        let clamped = volume.clamp(0.0, 2.0);
        self.config.master_volume = clamped;
        clamped
    }

    pub fn toggle_render_mode(&mut self) -> RenderMode {
        self.config.render_mode = match self.config.render_mode {
            RenderMode::DesktopWallpaper => RenderMode::WindowedPreview,
            RenderMode::WindowedPreview => RenderMode::DesktopWallpaper,
        };
        self.config.render_mode
    }

    pub fn set_render_mode(&mut self, mode: RenderMode) -> bool {
        let changed = self.config.render_mode != mode;
        self.config.render_mode = mode;
        changed
    }

    pub fn set_target_fps(&mut self, fps: u32) -> IpcCommand {
        let clamped = fps.clamp(15, 240);
        self.config.target_fps = clamped;
        IpcCommand::SetTargetFps { fps: clamped }
    }

    pub fn set_audio_reactivity_source(&mut self, source: AudioReactivitySource) {
        self.config.audio_reactivity_source = source;
    }

    pub fn set_music_palette_sync(&mut self, enabled: bool) {
        self.config.music_palette_sync = enabled;
    }

    pub fn set_ducking_config(&mut self, mode: DuckingMode, depth: f32) -> (DuckingMode, f32) {
        let clamped = depth.clamp(0.0, 0.95);
        self.config.ducking_mode = mode;
        self.config.ducking_depth = clamped;
        (mode, clamped)
    }

    pub fn set_audio_sensitivity(&mut self, sensitivity: f32, auto_gain: bool) -> (f32, bool) {
        let clamped = sensitivity.clamp(0.5, 4.0);
        self.config.audio_sensitivity = clamped;
        self.config.audio_auto_gain = auto_gain;
        (clamped, auto_gain)
    }

    pub fn set_audio_mood_palette(&mut self, enabled: bool) {
        self.config.audio_mood_palette = enabled;
    }

    pub fn set_audio_mood_config(&mut self, config: AudioMoodConfig) -> AudioMoodConfig {
        let sanitized = config.sanitized();
        self.config.audio_mood_config = sanitized.clone();
        sanitized
    }

    pub fn set_performance_guard(&mut self, config: PerformanceGuardConfig) {
        self.config.performance_guard = config;
    }

    pub fn set_hud(&mut self, config: HudConfig, monitors: &[MonitorRect]) -> HudConfig {
        let mut sanitized = config.sanitized();
        if sanitized.prevent_overlap {
            resolve_hud_overlaps(&mut sanitized, monitors, None);
        }
        self.config.hud = sanitized.clone();
        sanitized
    }

    pub fn set_canvas_interaction(
        &mut self,
        config: CanvasInteractionConfig,
    ) -> CanvasInteractionConfig {
        let sanitized = config.sanitized();
        if sanitized.brush_mode != CanvasBrushMode::Off {
            self.last_active_brush = sanitized.brush_mode;
        }
        self.config.canvas_interaction = sanitized.clone();
        sanitized
    }

    pub fn toggle_canvas_brush(&mut self) -> CanvasInteractionConfig {
        let next_mode = if self.config.canvas_interaction.brush_mode == CanvasBrushMode::Off {
            self.last_active_brush
        } else {
            CanvasBrushMode::Off
        };
        self.config.canvas_interaction.brush_mode = next_mode;
        self.config.canvas_interaction.clone()
    }

    pub fn set_atmosphere_cycle(&mut self, config: AtmosphereCycleConfig) -> AtmosphereCycleConfig {
        self.config.atmosphere_cycle = config.clone();
        config
    }

    pub fn set_overlay_layer(&mut self, config: OverlayLayerConfig) -> OverlayLayerConfig {
        let sanitized = config.sanitized();
        self.config.overlay_layer = sanitized.clone();
        sanitized
    }

    pub fn set_post_fx(&mut self, config: PostFxConfig) -> PostFxConfig {
        let sanitized = config.sanitized();
        self.config.post_fx = sanitized.clone();
        sanitized
    }

    pub fn set_modulation_routes(&mut self, routes: Vec<ModulationRoute>) -> Vec<ModulationRoute> {
        let sanitized = sanitize_modulation_routes(&routes);
        self.config.modulation_routes = sanitized.clone();
        sanitized
    }

    pub fn hud_scene_info_command(&self) -> IpcCommand {
        let preset = self.config.active_preset_or_first();
        IpcCommand::SetHudSceneInfo {
            preset_id: preset.id.clone(),
            preset_name: preset.name.clone(),
            active_voices: self.audio_sources.len(),
        }
    }

    /// Produces initial synchronization commands to send right after a renderer connects.
    #[allow(clippy::too_many_arguments)]
    pub fn initial_sync_commands(
        &self,
        palette_override: Option<[[f32; 4]; 4]>,
        mood_info: &AudioMoodInfo,
        now_playing: &NowPlayingInfo,
        thumbnail_rgba_b64: Option<String>,
        system_volume: f32,
        paused_all: bool,
        paused_monitors: Vec<usize>,
        throttle_fps: Option<u32>,
    ) -> Vec<IpcCommand> {
        let effective_mood_pal = palette_override
            .or(mood_info.latched_palette)
            .unwrap_or(self.active_shader_params.palette);
        let mut cmds = vec![
            IpcCommand::SetLocale {
                locale: self.config.locale,
            },
            IpcCommand::ApplyPreset {
                preset_id: self.config.active_preset.clone(),
            },
            IpcCommand::SetMonitorMode {
                mode: self.config.monitor_mode,
            },
            IpcCommand::SetTargetFps {
                fps: self.config.target_fps,
            },
            IpcCommand::SetHudConfig {
                config: self.config.hud.clone(),
            },
            IpcCommand::SetHudMoodInfo {
                state: mood_info.state,
                mood_index: mood_info.mood_index,
                confidence: mood_info.confidence,
                palette: effective_mood_pal,
            },
            IpcCommand::SetHudNowPlaying {
                available: now_playing.available,
                title: now_playing.title.clone(),
                artist: now_playing.artist.clone(),
                status: now_playing.status,
                accent_color: now_playing.extracted_palette.map(|p| p[1]),
                thumbnail_rgba_b64,
                system_volume,
            },
            self.hud_scene_info_command(),
            IpcCommand::SetCanvasInteraction {
                config: self.config.canvas_interaction.clone(),
            },
            IpcCommand::SetAtmosphereCycle {
                config: self.config.atmosphere_cycle.clone(),
            },
            IpcCommand::SetOverlayLayer {
                config: self.config.overlay_layer.clone(),
            },
            IpcCommand::SetPostFx {
                config: self.config.post_fx.clone(),
            },
            IpcCommand::SetModulationRoutes {
                routes: self.config.modulation_routes.clone(),
            },
            IpcCommand::SetRenderPerformanceState {
                paused_all,
                paused_monitors,
                throttle_fps,
            },
        ];
        if self.active_scene_kind == VisualSceneKind::Video {
            if let Some(ref video) = self.active_video {
                cmds.push(IpcCommand::SetVideoScene {
                    monitor_index: None,
                    video: video.clone(),
                });
            }
        } else {
            cmds.push(IpcCommand::SetShader {
                monitor_index: None,
                shader: self.active_shader.clone(),
                params: self.active_shader_params.clone(),
            });
        }
        for (idx_str, ov) in &self.per_monitor_shaders {
            if let Ok(idx) = idx_str.parse::<usize>() {
                if ov.scene_kind == VisualSceneKind::Video {
                    if let Some(ref video) = ov.video {
                        cmds.push(IpcCommand::SetVideoScene {
                            monitor_index: Some(idx),
                            video: video.clone(),
                        });
                    }
                    cmds.push(IpcCommand::SetSceneKind {
                        monitor_index: Some(idx),
                        kind: VisualSceneKind::Video,
                    });
                } else {
                    cmds.push(IpcCommand::SetShader {
                        monitor_index: Some(idx),
                        shader: ov.shader.clone(),
                        params: ov.params.clone(),
                    });
                }
            }
        }
        if palette_override.is_some() || self.config.music_palette_sync || self.config.audio_mood_palette {
            cmds.push(IpcCommand::SetPaletteOverride {
                palette: palette_override,
            });
        }
        cmds
    }
}

fn transliterate_cyrillic(ch: char) -> Option<&'static str> {
    let lower = ch.to_lowercase().next()?;
    let mapped = match lower {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' => "",
        'ы' => "y",
        'ь' => "",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        _ => return None,
    };
    Some(mapped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_protocol::config::{AudioSourceKind, RainIntensity};

    #[test]
    fn daemon_state_transitions_update_config_and_emit_ipc() {
        let mut state = DaemonState::new(SubstrataConfig::default_with_presets());
        assert_eq!(state.active_preset().id, "night-rain-aurora");

        let (preset, cmds) = state
            .switch_preset("deep-space-wind")
            .expect("preset exists");
        assert_eq!(preset.id, "deep-space-wind");
        assert_eq!(state.active_shader, ShaderId::BioluminescentField);
        assert_eq!(
            cmds,
            vec![IpcCommand::ApplyPreset {
                preset_id: "deep-space-wind".to_string()
            }]
        );

        let (muted, mute_cmd) = state.toggle_master_mute();
        assert!(muted);
        assert_eq!(mute_cmd, IpcCommand::SetMasterMute { muted: true });

        assert_eq!(
            state.toggle_render_mode(),
            RenderMode::WindowedPreview
        );
    }

    #[test]
    fn save_and_delete_custom_presets_respects_builtin_protection() {
        let mut state = DaemonState::new(SubstrataConfig::default_with_presets());
        let saved = state.save_preset("Studio Dusk".to_string(), None);
        assert_eq!(saved.id, "studio-dusk");
        assert_eq!(state.config.active_preset, "studio-dusk");
        assert_eq!(state.config.presets.len(), 4);

        assert!(state.delete_preset("night-rain-aurora").is_err());
        let switched = state
            .delete_preset("studio-dusk")
            .expect("custom preset deletes");
        assert!(switched);
        assert_eq!(state.config.presets.len(), 3);
        assert_eq!(state.config.active_preset, "night-rain-aurora");
    }

    #[test]
    fn add_and_remove_audio_sources_deduplicates_ids() {
        let mut state = DaemonState::new(SubstrataConfig::default_with_presets());
        let initial_len = state.audio_sources.len();
        state.add_audio_source(AudioSourceConfig {
            id: "rain-layer".to_string(),
            kind: AudioSourceKind::ProceduralRain {
                intensity: RainIntensity::Moderate,
            },
            x: 0.2,
            y: 0.3,
            distance: 1.0,
            volume: 0.8,
            muted: false,
        });
        state.add_audio_source(AudioSourceConfig {
            id: "rain-layer".to_string(),
            kind: AudioSourceKind::ProceduralRain {
                intensity: RainIntensity::Heavy,
            },
            x: -0.2,
            y: 0.3,
            distance: 1.0,
            volume: 0.8,
            muted: false,
        });
        assert_eq!(state.audio_sources.len(), initial_len + 2);
        assert!(state.audio_sources.iter().any(|s| s.id == "rain-layer-2"));
        assert!(state.remove_audio_source("rain-layer-2"));
        assert_eq!(state.audio_sources.len(), initial_len + 1);
    }

    #[test]
    fn set_locale_persists_to_substrata_toml_and_localizes_errors() {
        let mut state = DaemonState::new(SubstrataConfig::default_with_presets());
        assert_eq!(state.config.locale, AppLocale::En);
        assert!(state.set_locale(AppLocale::Ru));
        assert!(!state.set_locale(AppLocale::Ru));

        let err = state
            .delete_preset("night-rain-aurora")
            .expect_err("builtin preset cannot be deleted");
        assert!(err.contains("нельзя удалить"), "unexpected error: {err}");

        let tmp_dir = std::env::temp_dir().join(format!(
            "substrata_locale_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let cfg_path = tmp_dir.join("substrata.toml");
        state.config.save(&cfg_path).expect("save substrata.toml");

        let reloaded = SubstrataConfig::load_or_create(&cfg_path).expect("reload substrata.toml");
        assert_eq!(reloaded.locale, AppLocale::Ru);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn resolve_effective_palette_priority_handles_browser_and_paused_smtc() {
        let mood_pal = [[0.05, 0.04, 0.09, 1.0]; 4];
        let cover_pal = [[0.10, 0.02, 0.04, 1.0]; 4];
        let raw_mood = AudioMoodInfo {
            state: AudioMoodState::MusicDetectedLatched,
            confidence: 0.78,
            latched_palette: Some(mood_pal),
            mood_id: Some("emerald_mist".to_string()),
            mood_index: Some(29),
        };

        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.audio_mood_palette = true;
        cfg.music_palette_sync = false;

        // 1. music_palette_sync disabled -> SMTC cover never blocks mood palette.
        let np_playing_cover = NowPlayingInfo {
            available: true,
            title: "Track".into(),
            artist: "Artist".into(),
            album: String::new(),
            status: MediaPlaybackStatus::Playing,
            thumbnail_data_url: None,
            extracted_palette: Some(cover_pal),
        };
        let (pal, mood) = resolve_effective_palette(&cfg, &np_playing_cover, &raw_mood);
        assert_eq!(pal, Some(mood_pal));
        assert_eq!(mood.state, AudioMoodState::MusicDetectedLatched);

        // 2. music_palette_sync enabled + browser SMTC playing WITHOUT cover art -> mood wins.
        cfg.music_palette_sync = true;
        let np_browser_no_cover = NowPlayingInfo {
            extracted_palette: None,
            ..np_playing_cover.clone()
        };
        let (pal, mood) = resolve_effective_palette(&cfg, &np_browser_no_cover, &raw_mood);
        assert_eq!(pal, Some(mood_pal));
        assert_eq!(mood.state, AudioMoodState::MusicDetectedLatched);

        // 3. music_palette_sync enabled + Spotify PAUSED with cover art -> mood wins (user is watching YouTube).
        let np_paused_cover = NowPlayingInfo {
            status: MediaPlaybackStatus::Paused,
            ..np_playing_cover.clone()
        };
        let (pal, mood) = resolve_effective_palette(&cfg, &np_paused_cover, &raw_mood);
        assert_eq!(pal, Some(mood_pal));
        assert_eq!(mood.state, AudioMoodState::MusicDetectedLatched);

        // 4. music_palette_sync enabled + SMTC PLAYING with cover art -> cover art takes priority.
        let (pal, mood) = resolve_effective_palette(&cfg, &np_playing_cover, &raw_mood);
        assert_eq!(pal, Some(cover_pal));
        assert_eq!(mood.state, AudioMoodState::OverriddenByCoverArt);
    }

    #[test]
    fn linked_pair_set_shader_never_resets_video_monitor() {
        let mut cfg = SubstrataConfig::default_with_presets();
        cfg.monitor_mode = MonitorMode::LinkedPair;
        let mut state = DaemonState::new(cfg);

        state.set_video_scene(
            Some(1),
            VideoSceneConfig {
                path: "C:\\loop.mp4".into(),
                ..VideoSceneConfig::default()
            },
        );
        let mut params = state.active_shader_params.clone();
        params.speed = 1.8;

        state.set_shader(Some(0), ShaderId::Physarum, params.clone());
        assert_eq!(state.per_monitor_shaders["1"].scene_kind, VisualSceneKind::Video);
        assert_eq!(
            state.per_monitor_shaders["1"].video.as_ref().map(|v| v.path.as_str()),
            Some("C:\\loop.mp4")
        );

        state.set_shader(None, ShaderId::ParticleVortex, params);
        assert_eq!(state.per_monitor_shaders["0"].shader, ShaderId::ParticleVortex);
        assert_eq!(state.per_monitor_shaders["1"].scene_kind, VisualSceneKind::Video);
        assert_eq!(
            state.per_monitor_shaders["1"].video.as_ref().map(|v| v.path.as_str()),
            Some("C:\\loop.mp4")
        );

        // Initial sync must not emit SetShader for the Video monitor before SetVideoScene.
        let cmds = state.initial_sync_commands(
            None,
            &AudioMoodInfo::default(),
            &NowPlayingInfo::default(),
            None,
            1.0,
            false,
            vec![],
            None,
        );
        assert!(!cmds.iter().any(|c| matches!(
            c,
            IpcCommand::SetShader { monitor_index: Some(1), .. }
        )));
    }

    #[test]
    fn unique_preset_slug_transliterates_cyrillic() {
        let mut state = DaemonState::new(SubstrataConfig::default_with_presets());
        let first = state.save_preset("Ночной дождь".to_string(), None);
        assert_eq!(first.id, "nochnoy-dozhd");

        let second = state.save_preset("Ночной дождь".to_string(), None);
        assert_eq!(second.id, "nochnoy-dozhd-2");

        let third = state.save_preset("Щелкунчик и Ёлка!".to_string(), None);
        assert_eq!(third.id, "shchelkunchik-i-yolka");
    }
}
