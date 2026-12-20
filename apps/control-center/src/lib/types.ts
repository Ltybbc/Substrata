export type AppLocale = 'en' | 'ru';
export type MonitorMode = 'independent' | 'unified_canvas' | 'mirror' | 'linked_pair';
export type RenderMode = 'desktop_wallpaper' | 'windowed_preview';
export type ShaderId =
  | 'aurora_flow'
  | 'bioluminescent_field'
  | 'physarum'
  | 'particle_vortex'
  | `custom:${string}`;
export type CustomShaderKind = 'wgsl' | 'glsl';
export type CustomParams4x4 = [
  [number, number, number, number],
  [number, number, number, number],
  [number, number, number, number],
  [number, number, number, number],
];
export type CustomShaderParamKind =
  | { type: 'float'; min: number; max: number; default: number }
  | { type: 'bool'; default: boolean }
  | { type: 'color'; default: RgbaColor };
export interface CustomShaderParamMeta {
  name: string;
  label: string;
  slot: number;
  kind: CustomShaderParamKind;
}
export interface CustomShaderDiagnostic {
  slug: string;
  file_name: string;
  line: number | null;
  column: number | null;
  message: string;
}
export interface CustomShaderMeta {
  slug: string;
  name: string;
  file_name: string;
  path: string;
  kind: CustomShaderKind;
  params: CustomShaderParamMeta[];
  default_custom_params: CustomParams4x4;
  diagnostic: CustomShaderDiagnostic | null;
}
export type CanvasBrushMode = 'off' | 'vortex' | 'repel' | 'obstacle';
export type OverlaySimKind = 'none' | 'physarum' | 'particle_vortex';
export type LayerBlendMode = 'additive' | 'screen' | 'alpha';
export type ModSource =
  | 'sub_bass'
  | 'bass'
  | 'mid'
  | 'high'
  | 'spectral_flux'
  | 'overall_rms'
  | 'cursor_speed';
export type ModTarget =
  | 'shader_speed'
  | 'shader_intensity'
  | 'bloom_strength'
  | 'chromatic_aberration'
  | 'hue_shift'
  | 'overlay_opacity'
  | 'vortex_force';
export type TimeOfDayMode = 'auto' | 'morning' | 'day' | 'sunset' | 'night';
export type WeatherCondition = 'clear' | 'rain' | 'storm';
export type PadChord = 'minor9' | 'major9' | 'sus2' | 'fifth_drone';
export type RainIntensity = 'light' | 'moderate' | 'heavy' | 'storm';
export type AmbienceEnvironment = 'forest' | 'ocean' | 'night' | 'city' | 'cave';
export type VisualSceneKind = 'shader' | 'video';
export type VideoScaleMode = 'cover' | 'fit' | 'stretch';
export type AudioReactivitySource = 'auto' | 'system_loopback' | 'internal_ambient';
export type DuckingMode = 'off' | 'duck_all' | 'duck_pad_only';
export type PerformanceGuardAction = 'pause_all' | 'pause_covered_monitor' | 'throttle_fps';
export type PerformanceGuardState =
  | 'active'
  | 'disabled'
  | 'paused_all'
  | 'paused_monitor'
  | 'throttled';
export type AudioMoodState =
  | 'disabled'
  | 'waiting_for_music'
  | 'music_detected_latched'
  | 'overridden_by_cover_art';
export type MoodPaletteMode = 'full_spectrum_auto' | 'two_color_preset';
export type ClockFormat = 'h24' | 'h12';
export type MediaPlaybackStatus = 'stopped' | 'playing' | 'paused';
export type UiTheme = 'oled' | 'glass' | 'slate';
export type NavTab = 'atmospheres' | 'soundscape' | 'displays' | 'hud' | 'system';

export type RgbaColor = [number, number, number, number];
export type Palette4 = [RgbaColor, RgbaColor, RgbaColor, RgbaColor];

export type AudioSourceKind =
  | { type: 'procedural_rain'; intensity: RainIntensity }
  | { type: 'procedural_wind'; speed: number; gustiness: number }
  | { type: 'procedural_fire'; intensity: number }
  | { type: 'procedural_ambience'; environment: AmbienceEnvironment }
  | { type: 'ambient_pad'; root_midi: number; chord: PadChord }
  | { type: 'audio_file'; path: string };

export type AudioSourceConfig = AudioSourceKind & {
  id: string;
  x: number;
  y: number;
  distance: number;
  volume: number;
  muted: boolean;
};

export interface ShaderParams {
  palette: Palette4;
  speed: number;
  intensity: number;
  cursor_reactivity: number;
  audio_reactivity: number;
  custom_params?: CustomParams4x4;
}

export interface VideoSceneConfig {
  path: string;
  scale_mode: VideoScaleMode;
  playback_rate: number;
  brightness: number;
  saturation: number;
}

export interface MonitorShaderOverride {
  shader: ShaderId;
  params: ShaderParams;
  scene_kind: VisualSceneKind;
  video: VideoSceneConfig | null;
}

export interface AtmospherePreset {
  id: string;
  name: string;
  shader: ShaderId;
  shader_params: ShaderParams;
  scene_kind: VisualSceneKind;
  video: VideoSceneConfig | null;
  per_monitor_shaders: Record<string, MonitorShaderOverride>;
  audio_sources: AudioSourceConfig[];
}

export interface PerformanceGuardConfig {
  enabled: boolean;
  action: PerformanceGuardAction;
  pause_audio_on_fullscreen: boolean;
  whitelist_processes: string[];
  blacklist_processes: string[];
}

export interface PerformanceGuardStatus {
  state: PerformanceGuardState;
  active_process: string | null;
  covered_monitor_index: number | null;
  audio_paused: boolean;
}

export interface AudioMoodInfo {
  state: AudioMoodState;
  confidence: number;
  latched_palette: Palette4 | null;
  mood_id?: string | null;
  mood_index?: number | null;
}

export interface MoodTwoColorPreset {
  id: string;
  name: string;
  color_a: RgbaColor;
  color_b: RgbaColor;
}

export interface AudioMoodConfig {
  mode: MoodPaletteMode;
  active_preset_id: string;
  custom_presets: MoodTwoColorPreset[];
}

export interface HudWidgetConfig {
  enabled: boolean;
  monitor_index: number | null;
  x_percent: number;
  y_percent: number;
  scale: number;
  opacity: number;
}

export interface CanvasInteractionConfig {
  brush_mode: CanvasBrushMode;
  brush_size: number;
  sim_density: number;
}

export interface AtmosphereCycleConfig {
  enabled: boolean;
  time_of_day: TimeOfDayMode;
  weather: WeatherCondition;
}

export interface OverlayLayerConfig {
  overlay_sim: OverlaySimKind;
  blend_mode: LayerBlendMode;
  opacity: number;
  target_monitor?: number | null;
}

export interface PostFxConfig {
  enabled: boolean;
  bloom_strength: number;
  bloom_threshold: number;
  chromatic_aberration: number;
  vignette: number;
  film_grain: number;
  hue_shift: number;
  saturation: number;
  render_scale?: number;
  fsr_sharpening?: boolean;
  fsr_sharpness?: number;
  pause_occluded_monitors?: boolean;
  half_res_bloom?: boolean;
  eco_idle_enabled?: boolean;
  eco_idle_fps?: number;
}

export type AutomationTrigger =
  | { type: 'process_running'; value: string }
  | { type: 'time_range'; value: { start_hour: number; end_hour: number } }
  | { type: 'music_playing'; value: boolean }
  | { type: 'on_battery' };

export type AutomationAction =
  | { type: 'switch_preset'; value: string }
  | { type: 'set_target_fps'; value: number }
  | { type: 'set_post_fx_intensity'; value: number }
  | { type: 'set_hud_visible'; value: boolean };

export interface AutomationRule {
  id: string;
  name: string;
  enabled: boolean;
  priority: number;
  trigger: AutomationTrigger;
  action: AutomationAction;
}

export interface ClipProgress {
  monitor_index: number;
  elapsed_ms: number;
  total_ms: number;
}

export interface ModulationRoute {
  id: string;
  enabled: boolean;
  source: ModSource;
  target: ModTarget;
  amount: number;
  threshold: number;
  smoothing: number;
}

export const MAX_MODULATION_ROUTES = 8;

export interface HudConfig {
  clock: HudWidgetConfig;
  clock_format: ClockFormat;
  now_playing: HudWidgetConfig;
  now_playing_expanded: boolean;
  mini_spectrum: HudWidgetConfig;
  system_monitor: HudWidgetConfig;
  scene_badge: HudWidgetConfig;
  brush_controls: HudWidgetConfig;
  interactive_toggle: HudWidgetConfig;
  mood_wave: HudWidgetConfig;
  widgets_interactive: boolean;
  prevent_overlap: boolean;
  lock_positions: boolean;
}

export interface SubstrataConfig {
  locale: AppLocale;
  active_preset: string;
  monitor_mode: MonitorMode;
  render_mode: RenderMode;
  target_fps: number;
  master_volume: number;
  master_muted: boolean;
  snapshots_dir: string;
  audio_reactivity_source: AudioReactivitySource;
  music_palette_sync: boolean;
  ducking_mode: DuckingMode;
  ducking_depth: number;
  audio_sensitivity: number;
  audio_auto_gain: boolean;
  audio_mood_palette: boolean;
  audio_mood_config: AudioMoodConfig;
  performance_guard: PerformanceGuardConfig;
  hud: HudConfig;
  canvas_interaction: CanvasInteractionConfig;
  atmosphere_cycle: AtmosphereCycleConfig;
  overlay_layer: OverlayLayerConfig;
  post_fx: PostFxConfig;
  modulation_routes: ModulationRoute[];
  automation_rules?: AutomationRule[];
  presets: AtmospherePreset[];
}

export interface MonitorRect {
  index: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  dpi_scale: number;
  is_primary: boolean;
}

export interface NowPlayingInfo {
  available: boolean;
  title: string;
  artist: string;
  album: string;
  status: MediaPlaybackStatus;
  thumbnail_data_url: string | null;
  extracted_palette: Palette4 | null;
}

export interface FullStateSnapshot {
  config: SubstrataConfig;
  active_shader: ShaderId;
  active_shader_params: ShaderParams;
  active_scene_kind: VisualSceneKind;
  active_video: VideoSceneConfig | null;
  per_monitor_shaders: Record<string, MonitorShaderOverride>;
  audio_sources: AudioSourceConfig[];
  monitors: MonitorRect[];
  renderer_connected: boolean;
  renderer_name: string;
  audio_enabled: boolean;
  snapshots_dir_abs: string;
  shaders_dir_abs?: string;
  custom_shaders?: CustomShaderMeta[];
  now_playing: NowPlayingInfo;
  performance_guard_status: PerformanceGuardStatus;
  audio_mood: AudioMoodInfo;
  autostart_enabled?: boolean;
  clip_recording?: ClipProgress | null;
  last_clip_path?: string | null;
  last_clip_error?: string | null;
}

export interface TelemetryFrame {
  bass: number;
  mid: number;
  high: number;
  overall: number;
  spectral_flux: number;
  master_muted: boolean;
  active_source_loopback: boolean;
  spectrum: number[];
  cursor_norm_x: number;
  cursor_norm_y: number;
  timestamp_us: number;
}

export type IpcCommand =
  | { cmd: 'get_full_state' }
  | { cmd: 'set_shader'; monitor_index: number | null; shader: ShaderId; params: ShaderParams }
  | { cmd: 'set_video_scene'; monitor_index: number | null; video: VideoSceneConfig }
  | { cmd: 'set_scene_kind'; monitor_index: number | null; kind: VisualSceneKind }
  | { cmd: 'set_palette_override'; palette: Palette4 | null }
  | { cmd: 'apply_preset'; preset_id: string }
  | { cmd: 'save_preset'; name: string; id: string | null }
  | { cmd: 'delete_preset'; preset_id: string }
  | { cmd: 'set_monitor_mode'; mode: MonitorMode }
  | { cmd: 'update_audio_source'; source: AudioSourceConfig }
  | { cmd: 'add_audio_source'; source: AudioSourceConfig }
  | { cmd: 'remove_audio_source'; source_id: string }
  | { cmd: 'set_master_mute'; muted: boolean }
  | { cmd: 'set_master_volume'; volume: number }
  | { cmd: 'set_audio_reactivity_source'; source: AudioReactivitySource }
  | { cmd: 'set_music_palette_sync'; enabled: boolean }
  | { cmd: 'set_ducking_config'; mode: DuckingMode; depth: number }
  | { cmd: 'set_audio_sensitivity'; sensitivity: number; auto_gain: boolean }
  | { cmd: 'set_audio_mood_palette'; enabled: boolean }
  | { cmd: 'set_audio_mood_config'; config: AudioMoodConfig }
  | { cmd: 'set_performance_guard_config'; config: PerformanceGuardConfig }
  | { cmd: 'list_custom_shaders' }
  | { cmd: 'import_custom_shader'; source_path: string }
  | { cmd: 'reload_custom_shaders' }
  | { cmd: 'set_custom_shader_param'; monitor_index: number | null; slug: string; slot: number; values: number[] }
  | { cmd: 'report_custom_shader_diagnostics'; diagnostics: CustomShaderDiagnostic[] }
  | { cmd: 'set_hud_config'; config: HudConfig }
  | { cmd: 'set_canvas_interaction'; config: CanvasInteractionConfig }
  | { cmd: 'clear_canvas' }
  | { cmd: 'set_atmosphere_cycle'; config: AtmosphereCycleConfig }
  | { cmd: 'set_overlay_layer'; config: OverlayLayerConfig }
  | { cmd: 'set_post_fx'; config: PostFxConfig }
  | { cmd: 'set_modulation_routes'; routes: ModulationRoute[] }
  | { cmd: 'get_runtime_status' }
  | { cmd: 'media_play_pause' }
  | { cmd: 'media_next' }
  | { cmd: 'media_previous' }
  | { cmd: 'get_now_playing' }
  | { cmd: 'take_snapshot'; output_dir: string | null }
  | { cmd: 'set_render_mode'; mode: RenderMode }
  | { cmd: 'set_target_fps'; fps: number }
  | { cmd: 'set_locale'; locale: AppLocale }
  | { cmd: 'set_autostart'; enabled: boolean }
  | { cmd: 'record_clip'; monitor_index: number; duration_secs: number }
  | { cmd: 'export_preset'; preset_id: string; path: string }
  | { cmd: 'import_preset'; path: string }
  | { cmd: 'set_automation_rules'; rules: AutomationRule[] }
  | { cmd: 'shutdown' };

export type IpcResponse =
  | { status: 'ack' }
  | { status: 'full_state'; state: FullStateSnapshot }
  | { status: 'now_playing'; info: NowPlayingInfo }
  | { status: 'custom_shaders'; shaders: CustomShaderMeta[]; shaders_dir_abs: string }
  | {
      status: 'runtime_status';
      now_playing: NowPlayingInfo;
      performance_guard_status: PerformanceGuardStatus;
      audio_mood: AudioMoodInfo;
      canvas_interaction?: CanvasInteractionConfig;
      atmosphere_cycle?: AtmosphereCycleConfig;
      hud?: HudConfig;
      custom_shaders?: CustomShaderMeta[];
    }
  | { status: 'snapshot_saved'; paths: string[] }
  | { status: 'error'; message: string };

export const BUILTIN_PRESET_IDS = ['night-rain-aurora', 'deep-space-wind', 'warm-drift'] as const;

export const BUILTIN_MOOD_PRESET_IDS = [
  'crimson-obsidian',
  'gold-turquoise',
  'ivory-indigo',
  'emerald-noir',
  'amber-violet',
] as const;
