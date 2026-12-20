import {
  formatSnapshotSaved,
  getLocale,
  localizedPresetName,
  setLocaleState,
  t,
} from './i18n/index.svelte';
import {
  applyNativeWindowTheme,
  fetchFullState,
  isTauriRuntime,
  sendDaemonCommand,
  setAutostartNative,
  setTelemetryPausedNative,
  startTelemetryChannel,
  syncNativeLocale,
} from './tauri.svelte';
import type {
  AppLocale,
  AtmosphereCycleConfig,
  AtmospherePreset,
  AudioMoodConfig,
  AudioMoodInfo,
  AudioReactivitySource,
  AudioSourceConfig,
  AutomationRule,
  CanvasInteractionConfig,
  DuckingMode,
  FullStateSnapshot,
  HudConfig,
  ModulationRoute,
  MonitorMode,
  NavTab,
  NowPlayingInfo,
  OverlayLayerConfig,
  PerformanceGuardConfig,
  PerformanceGuardStatus,
  PostFxConfig,
  RenderMode,
  ShaderId,
  ShaderParams,
  TelemetryFrame,
  UiTheme,
  VideoSceneConfig,
  VisualSceneKind,
} from './types';

export interface ToastItem {
  id: number;
  message: string;
  tone: 'info' | 'success' | 'error';
  actionLabel?: string;
  actionPath?: string;
}

export type EditableDomain =
  | 'hud'
  | 'canvas_interaction'
  | 'atmosphere_cycle'
  | 'overlay_layer'
  | 'post_fx'
  | 'modulation'
  | 'shader'
  | 'video'
  | 'audio';

const EDIT_SETTLE_GRACE_MS = 450;

import { createTrailingThrottle } from './throttle';

const THEME_STORAGE_KEY = 'substrata.controlCenter.theme';

function loadSavedTheme(): UiTheme {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === 'oled' || raw === 'glass' || raw === 'slate') {
      return raw;
    }
  } catch {
    // ignore storage errors
  }
  return 'oled';
}

function emptyTelemetry(): TelemetryFrame {
  return {
    bass: 0,
    mid: 0,
    high: 0,
    overall: 0,
    spectral_flux: 0,
    master_muted: false,
    active_source_loopback: false,
    spectrum: new Array<number>(64).fill(0),
    cursor_norm_x: 0.5,
    cursor_norm_y: 0.5,
    timestamp_us: 0,
  };
}

function emptyNowPlaying(): NowPlayingInfo {
  return {
    available: false,
    title: '',
    artist: '',
    album: '',
    status: 'stopped',
    thumbnail_data_url: null,
    extracted_palette: null,
  };
}

function emptyPerfGuardStatus(): PerformanceGuardStatus {
  return {
    state: 'active',
    active_process: null,
    covered_monitor_index: null,
    audio_paused: false,
  };
}

function emptyAudioMood(): AudioMoodInfo {
  return {
    state: 'disabled',
    confidence: 0,
    latched_palette: null,
    mood_id: null,
    mood_index: null,
  };
}

class ControlCenterStore {
  connected = $state(false);
  loading = $state(true);
  connectionError = $state<string | null>(null);
  state = $state<FullStateSnapshot | null>(null);
  telemetry = $state<TelemetryFrame>(emptyTelemetry());
  nowPlaying = $state<NowPlayingInfo>(emptyNowPlaying());
  performanceGuardStatus = $state<PerformanceGuardStatus>(emptyPerfGuardStatus());
  audioMood = $state<AudioMoodInfo>(emptyAudioMood());
  activeTab = $state<NavTab>('atmospheres');
  theme = $state<UiTheme>(loadSavedTheme());
  selectedMonitorIndex = $state(0);
  selectedSourceId = $state<string | null>(null);
  soloSourceId = $state<string | null>(null);
  compactMode = $state(false);
  toasts = $state<ToastItem[]>([]);

  private preSoloMuteState = new Map<string, boolean>();
  private activeEdits = new Map<EditableDomain, number>();
  private lastLocalEditAt = new Map<EditableDomain, number>();
  private domainVersions = new Map<EditableDomain, number>();
  private toastCounter = 1;
  private lastDragErrorAt = 0;
  private reconnectTimer: ReturnType<typeof setInterval> | null = null;
  private nowPlayingTimer: ReturnType<typeof setInterval> | null = null;
  private pendingTimeouts = new Set<ReturnType<typeof setTimeout>>();
  private telemetryStarted = false;
  private visibilityListener: (() => void) | null = null;

  private scheduleTimeout(fn: () => void, ms: number): void {
    const id = setTimeout(() => {
      this.pendingTimeouts.delete(id);
      fn();
    }, ms);
    this.pendingTimeouts.add(id);
  }

  private syncTelemetryPaused(): void {
    const hidden = typeof document !== 'undefined' && document.hidden;
    const tabNeedsTelemetry = this.activeTab === 'soundscape' || this.activeTab === 'system';
    void setTelemetryPausedNative(hidden || !tabNeedsTelemetry);
  }

  setActiveTab(tab: NavTab): void {
    this.activeTab = tab;
    this.syncTelemetryPaused();
  }

  private masterVolThrottle = createTrailingThrottle((volume: number) => {
    void sendDaemonCommand({ cmd: 'set_master_volume', volume }).catch(() => {
      // ignore transient drag error
    });
  }, 36);

  private sensitivityThrottle = createTrailingThrottle(
    (sensitivity: number, autoGain: boolean, version: number) => {
      void sendDaemonCommand({
        cmd: 'set_audio_sensitivity',
        sensitivity,
        auto_gain: autoGain,
      })
        .then((resp) => this.applyResponse(resp, 'audio', version))
        .catch((err) => this.reportDragError('setAudioSensitivity', err));
    },
    36
  );

  private duckingThrottle = createTrailingThrottle(
    (mode: DuckingMode, depth: number, version: number) => {
      void sendDaemonCommand({ cmd: 'set_ducking_config', mode, depth })
        .then((resp) => this.applyResponse(resp, 'audio', version))
        .catch((err) => this.pushToast(String(err), 'error'));
    },
    40
  );

  private customParamThrottle = createTrailingThrottle(
    (monitorIndex: number | null, slug: string, slot: number, values: number[]) => {
      void sendDaemonCommand({
        cmd: 'set_custom_shader_param',
        monitor_index: monitorIndex,
        slug,
        slot,
        values,
      }).catch((err) => this.reportDragError('setCustomShaderParam', err));
    },
    32
  );

  beginEdit(domain: EditableDomain): void {
    this.activeEdits.set(domain, (this.activeEdits.get(domain) ?? 0) + 1);
    this.lastLocalEditAt.set(domain, performance.now());
  }

  endEdit(domain: EditableDomain): void {
    const next = Math.max(0, (this.activeEdits.get(domain) ?? 0) - 1);
    this.activeEdits.set(domain, next);
    this.lastLocalEditAt.set(domain, performance.now());
  }

  private bumpDomainVersion(domain: EditableDomain): number {
    const next = (this.domainVersions.get(domain) ?? 0) + 1;
    this.domainVersions.set(domain, next);
    this.lastLocalEditAt.set(domain, performance.now());
    return next;
  }

  isDomainLocked(domain: EditableDomain): boolean {
    if ((this.activeEdits.get(domain) ?? 0) > 0) {
      return true;
    }
    const lastAt = this.lastLocalEditAt.get(domain);
    return lastAt !== undefined && performance.now() - lastAt < EDIT_SETTLE_GRACE_MS;
  }

  activePreset = $derived.by<AtmospherePreset | null>(() => {
    if (!this.state) return null;
    return (
      this.state.config.presets.find((p) => p.id === this.state?.config.active_preset) ??
      this.state.config.presets[0] ??
      null
    );
  });

  selectedSource = $derived.by<AudioSourceConfig | null>(() => {
    if (!this.state) return null;
    const sources = this.state.audio_sources;
    if (sources.length === 0) return null;
    return sources.find((s) => s.id === this.selectedSourceId) ?? sources[0];
  });

  linkedPairMode = $derived(this.state?.config.monitor_mode === 'linked_pair');

  async init(): Promise<void> {
    this.applyThemeToDocument(this.theme);
    await syncNativeLocale(getLocale());
    await applyNativeWindowTheme(this.theme);
    await this.refreshState();

    if (typeof document !== 'undefined' && !this.visibilityListener) {
      this.visibilityListener = () => this.syncTelemetryPaused();
      document.addEventListener('visibilitychange', this.visibilityListener);
    }
    this.syncTelemetryPaused();

    if (isTauriRuntime() && !this.telemetryStarted) {
      this.telemetryStarted = true;
      startTelemetryChannel((frame) => {
        this.telemetry = frame;
      }).catch(() => {
        this.telemetryStarted = false;
      });
    }

    if (!this.reconnectTimer) {
      this.reconnectTimer = setInterval(() => {
        if (!this.connected) {
          void this.refreshState();
        }
      }, 3000);
    }

    if (!this.nowPlayingTimer) {
      this.nowPlayingTimer = setInterval(() => {
        if (this.connected) {
          void this.refreshRuntimeStatus();
        }
      }, 1000);
    }
  }

  destroy(): void {
    this.masterVolThrottle.cancel();
    this.sensitivityThrottle.cancel();
    this.duckingThrottle.cancel();
    this.customParamThrottle.cancel();
    if (this.reconnectTimer) {
      clearInterval(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.nowPlayingTimer) {
      clearInterval(this.nowPlayingTimer);
      this.nowPlayingTimer = null;
    }
    for (const id of this.pendingTimeouts) {
      clearTimeout(id);
    }
    this.pendingTimeouts.clear();
    if (this.visibilityListener && typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', this.visibilityListener);
      this.visibilityListener = null;
    }
  }

  async refreshState(): Promise<void> {
    try {
      const snap = await fetchFullState();
      this.state = snap;
      this.nowPlaying = snap.now_playing ?? emptyNowPlaying();
      this.performanceGuardStatus = snap.performance_guard_status ?? emptyPerfGuardStatus();
      this.audioMood = snap.audio_mood ?? emptyAudioMood();
      this.connected = true;
      this.connectionError = null;
      this.loading = false;
      setLocaleState(snap.config.locale);
      void syncNativeLocale(snap.config.locale);

      if (snap.monitors.length > 0 && !snap.monitors.some((m) => m.index === this.selectedMonitorIndex)) {
        this.selectedMonitorIndex = snap.monitors[0].index;
      }
      if (snap.audio_sources.length > 0 && !snap.audio_sources.some((s) => s.id === this.selectedSourceId)) {
        this.selectedSourceId = snap.audio_sources[0].id;
      }
    } catch (err) {
      this.connected = false;
      this.loading = false;
      this.connectionError = err instanceof Error ? err.message : String(err);
    }
  }

  async refreshRuntimeStatus(): Promise<void> {
    if (!isTauriRuntime() || !this.connected) return;
    const hudVer = this.domainVersions.get('hud') ?? 0;
    const canvasVer = this.domainVersions.get('canvas_interaction') ?? 0;
    const cycleVer = this.domainVersions.get('atmosphere_cycle') ?? 0;
    try {
      const resp = await sendDaemonCommand({ cmd: 'get_runtime_status' });
      if (resp.status === 'runtime_status') {
        this.nowPlaying = resp.now_playing;
        this.performanceGuardStatus = resp.performance_guard_status;
        this.audioMood = resp.audio_mood;
        if (
          this.state &&
          resp.canvas_interaction &&
          !this.isDomainLocked('canvas_interaction') &&
          (this.domainVersions.get('canvas_interaction') ?? 0) === canvasVer
        ) {
          this.state.config.canvas_interaction = resp.canvas_interaction;
        }
        if (
          this.state &&
          resp.atmosphere_cycle &&
          !this.isDomainLocked('atmosphere_cycle') &&
          (this.domainVersions.get('atmosphere_cycle') ?? 0) === cycleVer
        ) {
          this.state.config.atmosphere_cycle = resp.atmosphere_cycle;
        }
        if (
          this.state &&
          resp.hud &&
          !this.isDomainLocked('hud') &&
          (this.domainVersions.get('hud') ?? 0) === hudVer
        ) {
          this.state.config.hud = resp.hud;
        }
        if (this.state && resp.custom_shaders) {
          this.state.custom_shaders = resp.custom_shaders;
        }
      }
    } catch {
      // ignore transient poll failures
    }
  }

  async refreshNowPlaying(): Promise<void> {
    await this.refreshRuntimeStatus();
  }

  async setTheme(next: UiTheme): Promise<void> {
    this.theme = next;
    try {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      // ignore
    }
    this.applyThemeToDocument(next);
    await applyNativeWindowTheme(next);
  }

  private applyThemeToDocument(theme: UiTheme): void {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute('data-theme', theme);
    }
  }

  pushToast(
    message: string,
    tone: ToastItem['tone'] = 'info',
    actionLabel?: string,
    actionPath?: string
  ): void {
    const id = this.toastCounter++;
    this.toasts = [...this.toasts.slice(-2), { id, message, tone, actionLabel, actionPath }];
    this.scheduleTimeout(() => {
      this.toasts = this.toasts.filter((tItem) => tItem.id !== id);
    }, 4500);
  }

  dismissToast(id: number): void {
    this.toasts = this.toasts.filter((tItem) => tItem.id !== id);
  }

  private reportDragError(context: string, err: unknown): void {
    console.error(`[Substrata] ${context}:`, err);
    const now = performance.now();
    if (now - this.lastDragErrorAt >= 2500) {
      this.lastDragErrorAt = now;
      this.pushToast(err instanceof Error ? err.message : String(err), 'error');
    }
  }

  private applyResponse(
    resp: Awaited<ReturnType<typeof sendDaemonCommand>>,
    guardedDomain?: EditableDomain,
    expectedVersion?: number
  ): boolean {
    if (resp.status === 'error') {
      this.pushToast(resp.message, 'error');
      return false;
    }
    if (resp.status === 'full_state') {
      if (
        guardedDomain !== undefined &&
        (this.isDomainLocked(guardedDomain) ||
          (expectedVersion !== undefined &&
            (this.domainVersions.get(guardedDomain) ?? 0) !== expectedVersion))
      ) {
        return true;
      }
      this.state = resp.state;
      this.nowPlaying = resp.state.now_playing ?? this.nowPlaying;
      this.performanceGuardStatus =
        resp.state.performance_guard_status ?? this.performanceGuardStatus;
      this.audioMood = resp.state.audio_mood ?? this.audioMood;
      this.connected = true;
      this.connectionError = null;
      setLocaleState(resp.state.config.locale);
      void syncNativeLocale(resp.state.config.locale);
      if (
        resp.state.audio_sources.length > 0 &&
        !resp.state.audio_sources.some((s) => s.id === this.selectedSourceId)
      ) {
        this.selectedSourceId = resp.state.audio_sources[0].id;
      }
      return true;
    }
    if (resp.status === 'now_playing') {
      this.nowPlaying = resp.info;
      return true;
    }
    if (resp.status === 'custom_shaders') {
      if (this.state) {
        this.state.custom_shaders = resp.shaders;
        this.state.shaders_dir_abs = resp.shaders_dir_abs;
      }
      return true;
    }
    if (resp.status === 'runtime_status') {
      this.nowPlaying = resp.now_playing;
      this.performanceGuardStatus = resp.performance_guard_status;
      this.audioMood = resp.audio_mood;
      if (
        this.state &&
        resp.canvas_interaction &&
        !this.isDomainLocked('canvas_interaction')
      ) {
        this.state.config.canvas_interaction = resp.canvas_interaction;
      }
      if (this.state && resp.atmosphere_cycle && !this.isDomainLocked('atmosphere_cycle')) {
        this.state.config.atmosphere_cycle = resp.atmosphere_cycle;
      }
      if (this.state && resp.hud && !this.isDomainLocked('hud')) {
        this.state.config.hud = resp.hud;
      }
      if (this.state && resp.custom_shaders) {
        this.state.custom_shaders = resp.custom_shaders;
      }
      return true;
    }
    return true;
  }

  async applyPreset(presetId: string): Promise<void> {
    this.soloSourceId = null;
    this.preSoloMuteState.clear();
    try {
      const resp = await sendDaemonCommand({ cmd: 'apply_preset', preset_id: presetId });
      if (this.applyResponse(resp)) {
        const preset = this.state?.config.presets.find((p) => p.id === presetId);
        const name = preset ? localizedPresetName(preset.id, preset.name) : presetId;
        this.pushToast(t('toasts.appliedPreset', { name }), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async savePreset(name: string): Promise<boolean> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'save_preset', name, id: null });
      const ok = this.applyResponse(resp);
      if (ok) {
        this.pushToast(t('toasts.savedPreset', { name }), 'success');
      }
      return ok;
    } catch (err) {
      this.pushToast(String(err), 'error');
      return false;
    }
  }

  async deletePreset(presetId: string): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'delete_preset', preset_id: presetId });
      if (this.applyResponse(resp)) {
        this.pushToast(t('toasts.deletedPreset'), 'info');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async toggleMasterMute(): Promise<void> {
    if (!this.state) return;
    const muted = !this.state.config.master_muted;
    this.state.config.master_muted = muted;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_master_mute', muted });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  setMasterVolume(volume: number, flush = false): void {
    if (!this.state) return;
    const clamped = Math.max(0, Math.min(2, volume));
    this.state.config.master_volume = clamped;
    if (flush) {
      this.masterVolThrottle.flush(clamped);
    } else {
      this.masterVolThrottle.call(clamped);
    }
  }

  async updateAudioSource(source: AudioSourceConfig, commit = false): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(source) as AudioSourceConfig;
    this.bumpDomainVersion('audio');
    this.state.audio_sources = this.state.audio_sources.map((s) =>
      s.id === plain.id ? plain : s
    );
    try {
      await sendDaemonCommand({ cmd: 'update_audio_source', source: plain });
      if (commit && this.activePreset) {
        this.activePreset.audio_sources = this.state.audio_sources.map(
          (s) => $state.snapshot(s) as AudioSourceConfig
        );
      }
    } catch {
      // ignore transient drag error
    }
  }

  async addAudioSource(source: AudioSourceConfig): Promise<void> {
    const plain = $state.snapshot(source) as AudioSourceConfig;
    try {
      const resp = await sendDaemonCommand({ cmd: 'add_audio_source', source: plain });
      if (this.applyResponse(resp)) {
        const added = this.state?.audio_sources[this.state.audio_sources.length - 1];
        if (added) {
          this.selectedSourceId = added.id;
        }
        this.pushToast(t('toasts.addedAudioLayer'), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async removeAudioSource(sourceId: string): Promise<void> {
    if (this.soloSourceId === sourceId) {
      this.soloSourceId = null;
      this.preSoloMuteState.clear();
    }
    try {
      const resp = await sendDaemonCommand({ cmd: 'remove_audio_source', source_id: sourceId });
      if (this.applyResponse(resp)) {
        this.pushToast(t('toasts.removedAudioLayer'), 'info');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async toggleSoloSource(sourceId: string): Promise<void> {
    if (!this.state) return;
    if (this.soloSourceId === sourceId) {
      const restored = this.state.audio_sources.map((src) => ({
        ...src,
        muted: this.preSoloMuteState.get(src.id) ?? false,
      }));
      this.soloSourceId = null;
      this.preSoloMuteState.clear();
      this.state.audio_sources = restored;
      await Promise.all(
        restored.map((s) => sendDaemonCommand({ cmd: 'update_audio_source', source: s }))
      );
      return;
    }

    this.preSoloMuteState.clear();
    for (const src of this.state.audio_sources) {
      this.preSoloMuteState.set(src.id, src.muted);
    }
    this.soloSourceId = sourceId;
    const updated = this.state.audio_sources.map((src) => ({
      ...src,
      muted: src.id !== sourceId,
    }));
    this.state.audio_sources = updated;
    await Promise.all(
      updated.map((s) => sendDaemonCommand({ cmd: 'update_audio_source', source: s }))
    );
  }

  async setAudioReactivitySource(source: AudioReactivitySource): Promise<void> {
    if (!this.state) return;
    this.state.config.audio_reactivity_source = source;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_audio_reactivity_source', source });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setMusicPaletteSync(enabled: boolean): Promise<void> {
    if (!this.state) return;
    this.state.config.music_palette_sync = enabled;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_music_palette_sync', enabled });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  setDuckingConfig(mode: DuckingMode, depth: number, flush = false): void {
    if (!this.state) return;
    const clamped = Math.max(0, Math.min(0.95, depth));
    const version = this.bumpDomainVersion('audio');
    this.state.config.ducking_mode = mode;
    this.state.config.ducking_depth = clamped;
    if (flush) {
      this.duckingThrottle.flush(mode, clamped, version);
    } else {
      this.duckingThrottle.call(mode, clamped, version);
    }
  }

  setAudioSensitivity(sensitivity: number, autoGain: boolean, flush = false): void {
    if (!this.state) return;
    const clamped = Math.max(0.5, Math.min(4.0, sensitivity));
    const version = this.bumpDomainVersion('audio');
    this.state.config.audio_sensitivity = clamped;
    this.state.config.audio_auto_gain = autoGain;
    if (flush) {
      this.sensitivityThrottle.flush(clamped, autoGain, version);
    } else {
      this.sensitivityThrottle.call(clamped, autoGain, version);
    }
  }

  async setAudioMoodPalette(enabled: boolean): Promise<void> {
    if (!this.state) return;
    this.state.config.audio_mood_palette = enabled;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_audio_mood_palette', enabled });
      this.applyResponse(resp);
    } catch (err) {
      console.error('[Substrata] setAudioMoodPalette:', err);
      this.pushToast(String(err), 'error');
    }
  }

  async setAudioMoodConfig(config: AudioMoodConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as AudioMoodConfig;
    this.state.config.audio_mood_config = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_audio_mood_config', config: plain });
      this.applyResponse(resp);
    } catch (err) {
      console.error('[Substrata] setAudioMoodConfig:', err);
      this.pushToast(String(err), 'error');
    }
  }

  async setPerformanceGuardConfig(config: PerformanceGuardConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as PerformanceGuardConfig;
    this.state.config.performance_guard = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_performance_guard_config', config: plain });
      this.applyResponse(resp);
    } catch (err) {
      console.error('[Substrata] setPerformanceGuardConfig:', err);
      this.pushToast(String(err), 'error');
    }
  }

  previewHudConfig(config: HudConfig): HudConfig {
    const plain = $state.snapshot(config) as HudConfig;
    this.bumpDomainVersion('hud');
    if (this.state) {
      this.state.config.hud = plain;
    }
    return plain;
  }

  async setHudConfig(config: HudConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as HudConfig;
    const version = this.bumpDomainVersion('hud');
    this.state.config.hud = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_hud_config', config: plain });
      this.applyResponse(resp, 'hud', version);
    } catch (err) {
      this.reportDragError('setHudConfig', err);
    }
  }

  previewCanvasInteraction(config: CanvasInteractionConfig): CanvasInteractionConfig {
    const plain = $state.snapshot(config) as CanvasInteractionConfig;
    this.bumpDomainVersion('canvas_interaction');
    if (this.state) {
      this.state.config.canvas_interaction = plain;
    }
    return plain;
  }

  async setCanvasInteraction(config: CanvasInteractionConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as CanvasInteractionConfig;
    const version = this.bumpDomainVersion('canvas_interaction');
    this.state.config.canvas_interaction = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_canvas_interaction', config: plain });
      this.applyResponse(resp, 'canvas_interaction', version);
    } catch (err) {
      this.reportDragError('setCanvasInteraction', err);
    }
  }

  async clearCanvas(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'clear_canvas' });
      if (this.applyResponse(resp)) {
        this.pushToast(t('toasts.clearCanvasToast'), 'info');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setAtmosphereCycle(config: AtmosphereCycleConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as AtmosphereCycleConfig;
    const version = this.bumpDomainVersion('atmosphere_cycle');
    this.state.config.atmosphere_cycle = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_atmosphere_cycle', config: plain });
      this.applyResponse(resp, 'atmosphere_cycle', version);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  previewOverlayLayer(config: OverlayLayerConfig): OverlayLayerConfig {
    const plain = $state.snapshot(config) as OverlayLayerConfig;
    this.bumpDomainVersion('overlay_layer');
    if (this.state) {
      this.state.config.overlay_layer = plain;
    }
    return plain;
  }

  async setOverlayLayer(config: OverlayLayerConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as OverlayLayerConfig;
    const version = this.bumpDomainVersion('overlay_layer');
    this.state.config.overlay_layer = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_overlay_layer', config: plain });
      this.applyResponse(resp, 'overlay_layer', version);
    } catch (err) {
      this.reportDragError('setOverlayLayer', err);
    }
  }

  previewPostFx(config: PostFxConfig): PostFxConfig {
    const plain = $state.snapshot(config) as PostFxConfig;
    this.bumpDomainVersion('post_fx');
    if (this.state) {
      this.state.config.post_fx = plain;
    }
    return plain;
  }

  async setPostFx(config: PostFxConfig): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(config) as PostFxConfig;
    const version = this.bumpDomainVersion('post_fx');
    this.state.config.post_fx = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_post_fx', config: plain });
      this.applyResponse(resp, 'post_fx', version);
    } catch (err) {
      this.reportDragError('setPostFx', err);
    }
  }

  previewModulationRoutes(routes: ModulationRoute[]): ModulationRoute[] {
    const plain = $state.snapshot(routes) as ModulationRoute[];
    this.bumpDomainVersion('modulation');
    if (this.state) {
      this.state.config.modulation_routes = plain;
    }
    return plain;
  }

  async setModulationRoutes(routes: ModulationRoute[]): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(routes) as ModulationRoute[];
    const version = this.bumpDomainVersion('modulation');
    this.state.config.modulation_routes = plain;
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_modulation_routes', routes: plain });
      this.applyResponse(resp, 'modulation', version);
    } catch (err) {
      this.reportDragError('setModulationRoutes', err);
    }
  }

  async cyclePreset(delta: -1 | 1): Promise<void> {
    if (!this.state || this.state.config.presets.length === 0) return;
    const list = this.state.config.presets;
    const idx = Math.max(
      0,
      list.findIndex((p) => p.id === this.state?.config.active_preset)
    );
    const nextIdx = (idx + delta + list.length) % list.length;
    await this.applyPreset(list[nextIdx].id);
  }

  async mediaPlayPause(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'media_play_pause' });
      if (resp.status === 'error') this.pushToast(resp.message, 'error');
      this.scheduleTimeout(() => void this.refreshNowPlaying(), 200);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async mediaNext(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'media_next' });
      if (resp.status === 'error') this.pushToast(resp.message, 'error');
      this.scheduleTimeout(() => void this.refreshNowPlaying(), 280);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async mediaPrevious(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'media_previous' });
      if (resp.status === 'error') this.pushToast(resp.message, 'error');
      this.scheduleTimeout(() => void this.refreshNowPlaying(), 280);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setMonitorMode(mode: MonitorMode): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_monitor_mode', mode });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  previewShader(monitorIndex: number | null, shader: ShaderId, params: ShaderParams): ShaderParams {
    const plainParams = $state.snapshot(params) as ShaderParams;
    this.bumpDomainVersion('shader');
    if (!this.state) return plainParams;
    if (monitorIndex === null) {
      this.state.active_shader = shader;
      this.state.active_shader_params = plainParams;
    } else {
      const existing = this.state.per_monitor_shaders[String(monitorIndex)];
      if (existing?.scene_kind === 'video') return plainParams;
      this.state.per_monitor_shaders[String(monitorIndex)] = {
        shader,
        params: plainParams,
        scene_kind: 'shader',
        video: existing?.video ? ($state.snapshot(existing.video) as VideoSceneConfig) : null,
      };
    }
    return plainParams;
  }

  async setShader(
    monitorIndex: number | null,
    shader: ShaderId,
    params: ShaderParams
  ): Promise<void> {
    if (!this.state) return;
    const plainParams = $state.snapshot(params) as ShaderParams;
    const version = this.bumpDomainVersion('shader');
    if (monitorIndex === null) {
      this.state.active_shader = shader;
      this.state.active_shader_params = plainParams;
      if (this.state.active_scene_kind !== 'video') {
        this.state.active_scene_kind = 'shader';
      }
      for (const key of Object.keys(this.state.per_monitor_shaders)) {
        const existing = this.state.per_monitor_shaders[key];
        // Never overwrite/reset monitors currently showing a Video wallpaper.
        if (existing?.scene_kind === 'video') continue;
        this.state.per_monitor_shaders[key] = {
          shader,
          params: plainParams,
          scene_kind: 'shader',
          video: existing?.video ? ($state.snapshot(existing.video) as VideoSceneConfig) : null,
        };
      }
      try {
        const resp = await sendDaemonCommand({
          cmd: 'set_shader',
          monitor_index: null,
          shader,
          params: plainParams,
        });
        this.applyResponse(resp, 'shader', version);
      } catch (err) {
        this.reportDragError('setShader', err);
      }
      return;
    }

    const existing = this.state.per_monitor_shaders[String(monitorIndex)];
    if (existing?.scene_kind === 'video') {
      return;
    }
    this.state.per_monitor_shaders[String(monitorIndex)] = {
      shader,
      params: plainParams,
      scene_kind: 'shader',
      video: existing?.video ? ($state.snapshot(existing.video) as VideoSceneConfig) : null,
    };
    try {
      const resp = await sendDaemonCommand({
        cmd: 'set_shader',
        monitor_index: monitorIndex,
        shader,
        params: plainParams,
      });
      this.applyResponse(resp, 'shader', version);
    } catch (err) {
      this.reportDragError('setShader', err);
    }

    if (this.linkedPairMode) {
      for (const mon of this.state.monitors) {
        if (mon.index === monitorIndex) continue;
        const mKey = String(mon.index);
        const cur = this.state.per_monitor_shaders[mKey];
        // In LinkedPair, only sync palette to monitors whose active scene is a Shader.
        if (cur && cur.scene_kind === 'video') continue;
        const base = cur ?? {
          shader: this.state.active_shader,
          params: $state.snapshot(this.state.active_shader_params) as ShaderParams,
          scene_kind: 'shader' as VisualSceneKind,
          video: null,
        };
        const syncedParams: ShaderParams = {
          ...($state.snapshot(base.params) as ShaderParams),
          palette: $state.snapshot(plainParams.palette) as ShaderParams['palette'],
        };
        this.state.per_monitor_shaders[mKey] = {
          ...base,
          scene_kind: 'shader',
          params: syncedParams,
        };
        try {
          const resp = await sendDaemonCommand({
            cmd: 'set_shader',
            monitor_index: mon.index,
            shader: base.shader,
            params: syncedParams,
          });
          this.applyResponse(resp, 'shader', version);
        } catch (err) {
          this.reportDragError('setShader(linked)', err);
        }
      }
    }
  }

  async importCustomShader(sourcePath: string): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'import_custom_shader', source_path: sourcePath });
      if (this.applyResponse(resp)) {
        const name = sourcePath.split(/[\\/]/).pop() ?? sourcePath;
        this.pushToast(t('toasts.customShaderImported', { name }), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async reloadCustomShaders(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'reload_custom_shaders' });
      if (this.applyResponse(resp)) {
        const count = this.state?.custom_shaders?.length ?? 0;
        this.pushToast(t('toasts.customShadersReloaded', { count }), 'info');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  setCustomShaderParam(
    monitorIndex: number | null,
    slug: string,
    slot: number,
    values: number[],
    flush = false
  ): void {
    if (!this.state) return;
    this.bumpDomainVersion('shader');
    const apply = (params: ShaderParams) => {
      const matrix: [[number, number, number, number], [number, number, number, number], [number, number, number, number], [number, number, number, number]] =
        params.custom_params
          ? [
              [...params.custom_params[0]] as [number, number, number, number],
              [...params.custom_params[1]] as [number, number, number, number],
              [...params.custom_params[2]] as [number, number, number, number],
              [...params.custom_params[3]] as [number, number, number, number],
            ]
          : [
              [0, 0, 0, 0],
              [0, 0, 0, 0],
              [0, 0, 0, 0],
              [0, 0, 0, 0],
            ];
      for (let i = 0; i < values.length; i++) {
        const idx = slot + i;
        if (idx < 0 || idx >= 16) continue;
        const val = values[i];
        matrix[Math.floor(idx / 4)][idx % 4] = Number.isFinite(val) ? Math.max(-10000, Math.min(10000, val)) : 0;
      }
      params.custom_params = matrix;
    };

    if (monitorIndex === null) {
      apply(this.state.active_shader_params);
      for (const ov of Object.values(this.state.per_monitor_shaders)) {
        if (ov.scene_kind === 'shader' && ov.shader === `custom:${slug}`) {
          apply(ov.params);
        }
      }
    } else {
      const key = String(monitorIndex);
      const ov = this.state.per_monitor_shaders[key];
      if (ov) {
        apply(ov.params);
      } else {
        const cloned = $state.snapshot(this.state.active_shader_params) as ShaderParams;
        apply(cloned);
        this.state.per_monitor_shaders[key] = {
          shader: `custom:${slug}`,
          params: cloned,
          scene_kind: 'shader',
          video: this.state.active_video
            ? ($state.snapshot(this.state.active_video) as VideoSceneConfig)
            : null,
        };
      }
    }

    const plainValues = values.map((v) => (Number.isFinite(v) ? v : 0));
    if (flush) {
      this.customParamThrottle.flush(monitorIndex, slug, slot, plainValues);
    } else {
      this.customParamThrottle.call(monitorIndex, slug, slot, plainValues);
    }
  }

  previewVideoScene(monitorIndex: number | null, video: VideoSceneConfig): VideoSceneConfig {
    const plainVideo = $state.snapshot(video) as VideoSceneConfig;
    this.bumpDomainVersion('video');
    if (!this.state) return plainVideo;
    if (monitorIndex === null) {
      this.state.active_scene_kind = 'video';
      this.state.active_video = plainVideo;
    } else {
      const key = String(monitorIndex);
      const existing = this.state.per_monitor_shaders[key] ?? {
        shader: this.state.active_shader,
        params: $state.snapshot(this.state.active_shader_params) as ShaderParams,
        scene_kind: 'video' as VisualSceneKind,
        video: null,
      };
      this.state.per_monitor_shaders[key] = {
        ...existing,
        scene_kind: 'video',
        video: plainVideo,
      };
    }
    return plainVideo;
  }

  async setVideoScene(monitorIndex: number | null, video: VideoSceneConfig): Promise<void> {
    if (!this.state) return;
    const plainVideo = $state.snapshot(video) as VideoSceneConfig;
    const version = this.bumpDomainVersion('video');
    if (monitorIndex === null) {
      this.state.active_scene_kind = 'video';
      this.state.active_video = plainVideo;
    } else {
      const key = String(monitorIndex);
      const existing = this.state.per_monitor_shaders[key] ?? {
        shader: this.state.active_shader,
        params: $state.snapshot(this.state.active_shader_params) as ShaderParams,
        scene_kind: 'video' as VisualSceneKind,
        video: null,
      };
      this.state.per_monitor_shaders[key] = {
        ...existing,
        scene_kind: 'video',
        video: plainVideo,
      };
    }
    try {
      const resp = await sendDaemonCommand({
        cmd: 'set_video_scene',
        monitor_index: monitorIndex,
        video: plainVideo,
      });
      this.applyResponse(resp, 'video', version);
    } catch (err) {
      console.error('[Substrata] setVideoScene:', err);
      this.pushToast(String(err), 'error');
    }
  }

  async setSceneKind(monitorIndex: number | null, kind: VisualSceneKind): Promise<void> {
    if (!this.state) return;
    if (monitorIndex === null) {
      this.state.active_scene_kind = kind;
    } else {
      const key = String(monitorIndex);
      const existing = this.state.per_monitor_shaders[key] ?? {
        shader: this.state.active_shader,
        params: $state.snapshot(this.state.active_shader_params) as ShaderParams,
        scene_kind: kind,
        video: this.state.active_video
          ? ($state.snapshot(this.state.active_video) as VideoSceneConfig)
          : null,
      };
      this.state.per_monitor_shaders[key] = {
        ...existing,
        scene_kind: kind,
      };
    }
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_scene_kind', monitor_index: monitorIndex, kind });
      this.applyResponse(resp);
    } catch (err) {
      console.error('[Substrata] setSceneKind:', err);
      this.pushToast(String(err), 'error');
    }
  }

  async takeSnapshot(): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'take_snapshot', output_dir: null });
      if (resp.status === 'snapshot_saved') {
        const count = resp.paths.length;
        this.pushToast(
          formatSnapshotSaved(count),
          'success',
          t('common.openFolder'),
          this.state?.snapshots_dir_abs ?? 'snapshots'
        );
      } else if (resp.status === 'error') {
        this.pushToast(resp.message, 'error');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setRenderMode(mode: RenderMode): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_render_mode', mode });
      if (this.applyResponse(resp)) {
        this.pushToast(
          mode === 'desktop_wallpaper'
            ? t('toasts.switchedDesktopWallpaper')
            : t('toasts.switchedWindowedPreview'),
          'success'
        );
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setTargetFps(fps: number): Promise<void> {
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_target_fps', fps });
      if (this.applyResponse(resp)) {
        this.pushToast(t('toasts.targetFpsSet', { fps }), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setLocale(next: AppLocale): Promise<void> {
    setLocaleState(next);
    await syncNativeLocale(next);
    if (this.state) {
      this.state.config.locale = next;
    }
    if (!this.connected) {
      this.pushToast(t('toasts.languageChanged'), 'info');
      return;
    }
    try {
      const resp = await sendDaemonCommand({ cmd: 'set_locale', locale: next });
      if (this.applyResponse(resp)) {
        this.pushToast(t('toasts.languageChanged'), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setAutostart(enabled: boolean): Promise<void> {
    try {
      const resp = await setAutostartNative(enabled);
      if (this.applyResponse(resp)) {
        this.pushToast(
          enabled ? t('toasts.autostartEnabled') : t('toasts.autostartDisabled'),
          'success'
        );
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async recordClip(monitorIndex: number, durationSecs: number): Promise<void> {
    try {
      const resp = await sendDaemonCommand({
        cmd: 'record_clip',
        monitor_index: monitorIndex,
        duration_secs: durationSecs,
      });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(t('stage7c.clipError', { err: String(err) }), 'error');
    }
  }

  async exportPreset(presetId: string, path: string): Promise<void> {
    try {
      const resp = await sendDaemonCommand({
        cmd: 'export_preset',
        preset_id: presetId,
        path,
      });
      if (this.applyResponse(resp)) {
        this.pushToast(t('stage7c.presetExported', { path }), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async importPreset(path: string): Promise<void> {
    try {
      const resp = await sendDaemonCommand({
        cmd: 'import_preset',
        path,
      });
      if (this.applyResponse(resp)) {
        const list = this.state?.config.presets ?? [];
        const name = list[list.length - 1]?.name ?? path;
        this.pushToast(t('stage7c.presetImported', { name }), 'success');
      }
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }

  async setAutomationRules(rules: AutomationRule[]): Promise<void> {
    if (!this.state) return;
    const plain = $state.snapshot(rules) as AutomationRule[];
    this.state.config.automation_rules = plain;
    try {
      const resp = await sendDaemonCommand({
        cmd: 'set_automation_rules',
        rules: plain,
      });
      this.applyResponse(resp);
    } catch (err) {
      this.pushToast(String(err), 'error');
    }
  }
}

export const store = new ControlCenterStore();
