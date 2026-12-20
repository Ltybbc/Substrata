<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icons from './Icons.svelte';
  import SpatialRadar from './SpatialRadar.svelte';
  import SpectrumVisualizer from './SpectrumVisualizer.svelte';
  import { hexToRgba, rgbaToHex } from '../color';
  import {
    localizedAmbienceEnvironment,
    localizedChordName,
    localizedMoodName,
    localizedMoodPresetName,
    localizedRainIntensity,
    localizedTimeOfDay,
    localizedWeather,
    t,
  } from '../i18n/index.svelte';
  import type { TranslationKey } from '../i18n/en';
  import { store } from '../store.svelte';
  import { pickAudioFile } from '../tauri.svelte';
  import {
    BUILTIN_MOOD_PRESET_IDS,
    type AmbienceEnvironment,
    type AtmosphereCycleConfig,
    type AudioMoodConfig,
    type AudioReactivitySource,
    type AudioSourceConfig,
    type DuckingMode,
    type MoodPaletteMode,
    type RainIntensity,
    type TimeOfDayMode,
    type WeatherCondition,
  } from '../types';

  let sources = $derived(store.state?.audio_sources ?? []);
  let selected = $derived(store.selectedSource);

  let audioEditActive = false;
  function startAudioDrag() {
    if (!audioEditActive) {
      audioEditActive = true;
      store.beginEdit('audio');
    }
  }
  function endAudioDrag() {
    if (audioEditActive) {
      audioEditActive = false;
      store.endEdit('audio');
    }
  }
  onDestroy(() => {
    endAudioDrag();
  });
  let masterVol = $derived(store.state?.config.master_volume ?? 0.85);
  let masterMuted = $derived(store.state?.config.master_muted ?? false);
  let reactivitySource = $derived<AudioReactivitySource>(
    store.state?.config.audio_reactivity_source ?? 'auto'
  );
  let paletteSync = $derived(store.state?.config.music_palette_sync ?? false);
  let audioSensitivity = $derived(store.state?.config.audio_sensitivity ?? 1.5);
  let audioAutoGain = $derived(store.state?.config.audio_auto_gain ?? true);
  let audioMoodPalette = $derived(store.state?.config.audio_mood_palette ?? false);
  let audioMood = $derived(store.audioMood);
  let audioMoodConfig = $derived<AudioMoodConfig>(
    store.state?.config.audio_mood_config ?? {
      mode: 'full_spectrum_auto',
      active_preset_id: 'crimson-obsidian',
      custom_presets: [],
    }
  );
  let newMoodName = $state('');
  let newMoodColorA = $state('#e61e2e');
  let newMoodColorB = $state('#121218');
  let detectedMoodLabel = $derived(localizedMoodName(audioMood.mood_id));

  function setMoodMode(mode: MoodPaletteMode) {
    void store.setAudioMoodConfig({ ...audioMoodConfig, mode });
  }

  function selectMoodPreset(id: string) {
    void store.setAudioMoodConfig({
      ...audioMoodConfig,
      mode: 'two_color_preset',
      active_preset_id: id,
    });
  }

  function addCustomMoodPreset() {
    const trimmed = newMoodName.trim();
    const label = trimmed || t('soundscape.moodPresetDefaultCustom');
    const baseSlug =
      label
        .toLowerCase()
        .replace(/[^a-z0-9а-яё]+/gi, '-')
        .replace(/^-|-$/g, '') || 'pair';
    let id = `custom-${baseSlug}`;
    let counter = 2;
    while (audioMoodConfig.custom_presets.some((p) => p.id === id)) {
      id = `custom-${baseSlug}-${counter}`;
      counter++;
    }
    const next: AudioMoodConfig = {
      mode: 'two_color_preset',
      active_preset_id: id,
      custom_presets: [
        ...audioMoodConfig.custom_presets,
        {
          id,
          name: label,
          color_a: hexToRgba(newMoodColorA),
          color_b: hexToRgba(newMoodColorB),
        },
      ],
    };
    newMoodName = '';
    void store.setAudioMoodConfig(next);
  }

  function removeCustomMoodPreset(id: string) {
    if ((BUILTIN_MOOD_PRESET_IDS as readonly string[]).includes(id)) return;
    const remaining = audioMoodConfig.custom_presets.filter((p) => p.id !== id);
    const active =
      audioMoodConfig.active_preset_id === id
        ? remaining[0]?.id ?? 'crimson-obsidian'
        : audioMoodConfig.active_preset_id;
    void store.setAudioMoodConfig({
      ...audioMoodConfig,
      active_preset_id: active,
      custom_presets: remaining,
    });
  }
  let duckingMode = $derived<DuckingMode>(store.state?.config.ducking_mode ?? 'duck_pad_only');
  let duckingDepth = $derived(store.state?.config.ducking_depth ?? 0.7);
  let np = $derived(store.nowPlaying);
  let atmosphereCycle = $derived<AtmosphereCycleConfig>(
    store.state?.config.atmosphere_cycle ?? {
      enabled: false,
      time_of_day: 'auto',
      weather: 'clear',
    }
  );

  const timeOfDayOptions: TimeOfDayMode[] = ['auto', 'morning', 'day', 'sunset', 'night'];
  const weatherOptions: WeatherCondition[] = ['clear', 'rain', 'storm'];

  function patchAtmosphereCycle(patch: Partial<AtmosphereCycleConfig>) {
    void store.setAtmosphereCycle({ ...atmosphereCycle, ...patch });
  }

  const rainIntensities: RainIntensity[] = ['light', 'moderate', 'heavy', 'storm'];
  const ambienceEnvs: AmbienceEnvironment[] = ['forest', 'ocean', 'night', 'city', 'cave'];

  const reactivityOptions: { id: AudioReactivitySource; labelKey: TranslationKey }[] = [
    { id: 'auto', labelKey: 'soundscape.reactivityAuto' },
    { id: 'system_loopback', labelKey: 'soundscape.reactivitySystem' },
    { id: 'internal_ambient', labelKey: 'soundscape.reactivityAmbient' },
  ];

  const duckingOptions: { id: DuckingMode; labelKey: TranslationKey }[] = [
    { id: 'off', labelKey: 'soundscape.duckingOff' },
    { id: 'duck_all', labelKey: 'soundscape.duckingAll' },
    { id: 'duck_pad_only', labelKey: 'soundscape.duckingPadOnly' },
  ];

  function calcLpfCutoff(src: AudioSourceConfig): number {
    const radial = Math.hypot(src.x, src.y);
    const eff = Math.max(0.1, src.distance + 0.35 * radial);
    const rear = src.y < 0 ? 1 + 0.35 * src.y : 1;
    const glassT = Math.max(0, Math.min(1, (src.distance - 1.35) / 0.45));
    const glassMul = 1 - 0.62 * glassT;
    const norm = Math.max(0, Math.min(1, (eff - 0.1) / 3.9));
    return Math.round(
      Math.max(
        240,
        Math.min(19000, 18000 * Math.pow(650 / 18000, Math.pow(norm, 0.85)) * rear * glassMul)
      )
    );
  }

  function sourceTitle(src: AudioSourceConfig): string {
    switch (src.type) {
      case 'procedural_rain':
        return t('soundscape.typeProceduralRain');
      case 'procedural_wind':
        return t('soundscape.typeProceduralWind');
      case 'procedural_fire':
        return t('soundscape.typeProceduralFire');
      case 'procedural_ambience':
        return t('soundscape.typeProceduralAmbience', {
          env: localizedAmbienceEnvironment(src.environment),
        });
      case 'ambient_pad':
        return t('soundscape.typeAmbientPad', { chord: localizedChordName(src.chord) });
      case 'audio_file': {
        const parts = src.path.split(/[\\/]/);
        return parts[parts.length - 1] ?? t('soundscape.typeCustomAudio');
      }
    }
  }

  async function handleAddCustomAudio() {
    const path = await pickAudioFile();
    if (!path) return;
    const fileName = path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, '') || 'audio-loop';
    const slug = fileName.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'custom';
    await store.addAudioSource({
      id: slug,
      type: 'audio_file',
      path,
      x: 0.35,
      y: 0.35,
      distance: 1.0,
      volume: 0.8,
      muted: false,
    });
  }

  async function addProcedural(
    kind:
      | 'procedural_rain'
      | 'procedural_wind'
      | 'procedural_fire'
      | 'procedural_ambience'
      | 'ambient_pad'
  ) {
    if (kind === 'procedural_rain') {
      await store.addAudioSource({
        id: 'rain-layer',
        type: 'procedural_rain',
        intensity: 'moderate',
        x: -0.4,
        y: 0.4,
        distance: 0.9,
        volume: 0.95,
        muted: false,
      });
    } else if (kind === 'procedural_wind') {
      await store.addAudioSource({
        id: 'wind-layer',
        type: 'procedural_wind',
        speed: 0.45,
        gustiness: 0.4,
        x: 0.55,
        y: 0.25,
        distance: 1.5,
        volume: 0.45,
        muted: false,
      });
    } else if (kind === 'procedural_fire') {
      await store.addAudioSource({
        id: 'fire-layer',
        type: 'procedural_fire',
        intensity: 0.6,
        x: -0.25,
        y: 0.55,
        distance: 0.85,
        volume: 0.85,
        muted: false,
      });
    } else if (kind === 'procedural_ambience') {
      await store.addAudioSource({
        id: 'nature-ambience',
        type: 'procedural_ambience',
        environment: 'forest',
        x: 0.5,
        y: -0.25,
        distance: 1.5,
        volume: 0.55,
        muted: false,
      });
    } else {
      await store.addAudioSource({
        id: 'ambient-pad',
        type: 'ambient_pad',
        root_midi: 57,
        chord: 'minor9',
        x: 0.0,
        y: 0.4,
        distance: 1.75,
        volume: 0.2,
        muted: false,
      });
    }
  }
</script>

<div class="flex min-h-full flex-col gap-4 pb-2">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h1 class="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
        {t('soundscape.title')}
      </h1>
      <p class="mt-0.5 text-xs text-[var(--text-secondary)]">
        {t('soundscape.subtitle')}
      </p>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() => void handleAddCustomAudio()}
        disabled={!store.connected}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 text-xs font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-45"
      >
        <Icons name="plus" size={14} />
        <span>{t('soundscape.addCustomAudio')}</span>
      </button>
    </div>
  </div>

  <div class="grid grid-cols-1 items-start gap-4 lg:grid-cols-[1.08fr_0.92fr]">
    <!-- Left column: Radar + Spectrum + Now Playing SMTC -->
    <div class="flex min-w-0 flex-col gap-4">
      <div class="studio-panel flex h-auto w-full shrink-0 self-start flex-col items-center justify-center overflow-hidden p-3">
        <div class="aspect-square w-full max-w-[520px]">
          <SpatialRadar
            {sources}
            selectedId={selected?.id ?? null}
            audioEnergy={store.telemetry.overall}
            {masterMuted}
            onSelect={(id) => (store.selectedSourceId = id)}
            onMove={(src, commit) => void store.updateAudioSource(src, commit)}
          />
        </div>
      </div>

      <div class="shrink-0">
        <SpectrumVisualizer telemetry={store.telemetry} />
      </div>

      <!-- Compact Now Playing (SMTC) Card -->
      <div class="studio-panel flex shrink-0 flex-col gap-2.5 p-3.5">
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
            <Icons name="music" size={14} class="text-[var(--accent)]" />
            <span>{t('soundscape.nowPlayingTitle')}</span>
          </div>
          {#if np.available}
            <span
              class="rounded-full px-2 py-0.5 text-[9.5px] font-semibold tracking-wider {np.status === 'playing'
                ? 'bg-[var(--ok)]/15 text-[var(--ok)]'
                : 'bg-[var(--bg-well)] text-[var(--text-muted)]'}"
            >
              {np.status === 'playing'
                ? t('soundscape.mediaStatusPlaying')
                : np.status === 'paused'
                  ? t('soundscape.mediaStatusPaused')
                  : t('soundscape.mediaStatusStopped')}
            </span>
          {/if}
        </div>

        <div class="flex items-center gap-3">
          <div class="flex h-12 w-12 shrink-0 items-center justify-center overflow-hidden rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)]">
            {#if np.thumbnail_data_url}
              <img
                src={np.thumbnail_data_url}
                alt={np.title || t('soundscape.nowPlayingTitle')}
                class="h-full w-full object-cover"
              />
            {:else}
              <Icons name="music" size={20} class="text-[var(--text-muted)]" />
            {/if}
          </div>

          <div class="min-w-0 flex-1">
            {#if np.available}
              <div class="truncate text-xs font-semibold text-[var(--text-primary)]">
                {np.title || t('common.unknownDash')}
              </div>
              <div class="truncate text-[11px] text-[var(--text-secondary)]">
                {np.artist || np.album || t('common.unknownDash')}
              </div>
              {#if np.extracted_palette}
                <div class="mt-1.5 flex items-center gap-1.5">
                  {#each np.extracted_palette as swatch, i}
                    {@const hex = rgbaToHex(swatch).toUpperCase()}
                    <span
                      class="h-3.5 w-3.5 rounded-full border border-white/25 shadow-sm"
                      style="background: {hex}"
                      title={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                      aria-label={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                    ></span>
                  {/each}
                </div>
              {/if}
            {:else}
              <div class="text-xs font-medium text-[var(--text-secondary)]">
                {t('soundscape.noMediaSession')}
              </div>
              <div class="truncate text-[10.5px] text-[var(--text-muted)]">
                {t('soundscape.noMediaSessionHint')}
              </div>
            {/if}
          </div>

          <div class="flex shrink-0 items-center gap-1">
            <button
              type="button"
              onclick={() => void store.mediaPrevious()}
              disabled={!store.connected || !np.available}
              aria-label={t('soundscape.mediaPrevAria')}
              class="flex h-8 w-8 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
            >
              <Icons name="skip-prev" size={13} />
            </button>
            <button
              type="button"
              onclick={() => void store.mediaPlayPause()}
              disabled={!store.connected || !np.available}
              aria-label={t('soundscape.mediaPlayPauseAria')}
              class="flex h-8 w-8 items-center justify-center rounded-md bg-[var(--accent)] text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-40"
            >
              <Icons name={np.status === 'playing' ? 'pause' : 'play'} size={13} />
            </button>
            <button
              type="button"
              onclick={() => void store.mediaNext()}
              disabled={!store.connected || !np.available}
              aria-label={t('soundscape.mediaNextAria')}
              class="flex h-8 w-8 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
            >
              <Icons name="skip-next" size={13} />
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- Right column: Master + Music Integration + Sources + Inspector -->
    <div class="flex min-w-0 flex-col gap-3.5">
      <!-- Master Gain -->
      <div class="studio-panel flex shrink-0 flex-col gap-2 p-3.5">
        <div class="flex items-center justify-between">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('soundscape.masterOutput')}
          </span>
          <span class="font-mono text-xs tabular-nums text-[var(--accent)]">
            {Math.round(masterVol * 100)}%
          </span>
        </div>
        <input
          type="range"
          min="0"
          max="1.5"
          step="0.01"
          value={masterVol}
          onpointerdown={startAudioDrag}
          onpointerup={endAudioDrag}
          onpointercancel={endAudioDrag}
          onblur={endAudioDrag}
          oninput={(e) => void store.setMasterVolume(parseFloat(e.currentTarget.value))}
          class="studio-slider w-full"
          aria-label={t('soundscape.masterVolumeAria')}
        />
      </div>

      <!-- Music Integration Controls -->
      <div class="studio-panel flex shrink-0 flex-col gap-3 p-3.5">
        <span class="text-xs font-semibold text-[var(--text-primary)]">
          {t('soundscape.musicIntegrationTitle')}
        </span>

        <!-- Reactivity Source -->
        <div class="flex flex-col gap-1.5">
          <span class="text-[11px] text-[var(--text-secondary)]">
            {t('soundscape.reactivitySourceLabel')}
          </span>
          <div class="grid grid-cols-3 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
            {#each reactivityOptions as opt}
              {@const active = reactivitySource === opt.id}
              <button
                type="button"
                onclick={() => void store.setAudioReactivitySource(opt.id)}
                class="rounded-md px-2 py-1 text-[10.5px] font-medium whitespace-nowrap transition-colors {active
                  ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {t(opt.labelKey)}
              </button>
            {/each}
          </div>
        </div>

        <!-- Sensitivity & Auto-Gain (AGC) -->
        <div class="flex flex-col gap-2.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2.5">
          <div>
            <div class="mb-1 flex items-center justify-between text-[11px]">
              <span class="font-medium text-[var(--text-primary)]">{t('soundscape.sensitivityLabel')}</span>
              <span class="font-mono tabular-nums text-[var(--accent)]">{audioSensitivity.toFixed(1)}×</span>
            </div>
            <input
              type="range"
              min="0.5"
              max="4.0"
              step="0.1"
              value={audioSensitivity}
              onpointerdown={startAudioDrag}
              onpointerup={endAudioDrag}
              onpointercancel={endAudioDrag}
              onblur={endAudioDrag}
              oninput={(e) =>
                void store.setAudioSensitivity(parseFloat(e.currentTarget.value), audioAutoGain)}
              class="studio-slider w-full"
              aria-label={t('soundscape.sensitivityLabel')}
            />
            <div class="mt-0.5 text-[10px] text-[var(--text-muted)]">
              {t('soundscape.sensitivityDesc')}
            </div>
          </div>

          <div class="flex items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-2">
            <div class="min-w-0">
              <div class="text-[11.5px] font-semibold text-[var(--text-primary)]">
                {t('soundscape.autoGainLabel')}
              </div>
              <div class="text-[10.5px] text-[var(--text-muted)]">
                {t('soundscape.autoGainDesc')}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={audioAutoGain}
              aria-label={t('soundscape.autoGainLabel')}
              onclick={() => void store.setAudioSensitivity(audioSensitivity, !audioAutoGain)}
              class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {audioAutoGain
                ? 'border-[var(--accent)] bg-[var(--accent)]'
                : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
            >
              <span
                class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {audioAutoGain
                  ? 'translate-x-4'
                  : 'translate-x-0.5'}"
              ></span>
            </button>
          </div>
        </div>

        <!-- Auto-Palette Switch -->
        <div class="flex flex-col gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2">
          <div class="flex items-center justify-between gap-3">
            <div class="min-w-0">
              <div class="text-[11.5px] font-semibold text-[var(--text-primary)]">
                {t('soundscape.autoPaletteLabel')}
              </div>
              <div class="text-[10.5px] text-[var(--text-muted)]">
                {t('soundscape.autoPaletteDesc')}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={paletteSync}
              aria-label={t('soundscape.autoPaletteLabel')}
              onclick={() => void store.setMusicPaletteSync(!paletteSync)}
              class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {paletteSync
                ? 'border-[var(--accent)] bg-[var(--accent)]'
                : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
            >
              <span
                class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {paletteSync
                  ? 'translate-x-4'
                  : 'translate-x-0.5'}"
              ></span>
            </button>
          </div>

          {#if np.extracted_palette}
            <div class="flex flex-col gap-1.5 border-t border-[var(--border-subtle)] pt-2">
              <span class="text-[10px] font-medium text-[var(--text-muted)]">
                {t('soundscape.extractedPaletteLabel')}
              </span>
              <div class="grid grid-cols-4 gap-1.5">
                {#each np.extracted_palette as swatch, i}
                  {@const hex = rgbaToHex(swatch).toUpperCase()}
                  <div
                    class="flex items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-1.5 py-1"
                    title={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                    aria-label={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                  >
                    <span
                      class="h-3.5 w-3.5 shrink-0 rounded-full border border-white/25 shadow-sm"
                      style="background: {hex}"
                    ></span>
                    <span class="truncate font-mono text-[9.5px] tabular-nums text-[var(--text-secondary)]">
                      {hex}
                    </span>
                  </div>
                {/each}
              </div>
            </div>
          {:else if paletteSync}
            <div class="border-t border-[var(--border-subtle)] pt-1.5 text-[10.5px] text-[var(--text-muted)]">
              {t('soundscape.extractedPaletteWaiting')}
            </div>
          {/if}
        </div>

        <!-- Audio Mood Palette (Music from any video/series) -->
        <div class="flex flex-col gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2">
          <div class="flex items-center justify-between gap-3">
            <div class="min-w-0">
              <div class="text-[11.5px] font-semibold text-[var(--text-primary)]">
                {t('soundscape.moodPaletteLabel')}
              </div>
              <div class="text-[10.5px] text-[var(--text-muted)]">
                {t('soundscape.moodPaletteDesc')}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={audioMoodPalette}
              aria-label={t('soundscape.moodPaletteLabel')}
              onclick={() => void store.setAudioMoodPalette(!audioMoodPalette)}
              class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {audioMoodPalette
                ? 'border-[var(--accent)] bg-[var(--accent)]'
                : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
            >
              <span
                class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {audioMoodPalette
                  ? 'translate-x-4'
                  : 'translate-x-0.5'}"
              ></span>
            </button>
          </div>

          {#if audioMoodPalette}
            <div class="flex flex-col gap-2.5 border-t border-[var(--border-subtle)] pt-2">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="flex flex-wrap items-center gap-1.5">
                  <span
                    class="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[10px] font-semibold {audioMood.state ===
                    'music_detected_latched'
                      ? 'bg-[var(--ok)]/15 text-[var(--ok)]'
                      : audioMood.state === 'overridden_by_cover_art'
                        ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                        : 'bg-[var(--bg-panel)] text-[var(--text-muted)]'}"
                  >
                    {audioMood.state === 'music_detected_latched'
                      ? t('soundscape.moodLatched')
                      : audioMood.state === 'overridden_by_cover_art'
                        ? t('soundscape.moodCoverPriority')
                        : audioMood.state === 'waiting_for_music'
                          ? t('soundscape.moodWaiting')
                          : t('soundscape.moodDisabled')}
                  </span>
                  {#if detectedMoodLabel}
                    <span
                      class="inline-flex items-center gap-1 rounded-full border border-[var(--accent)]/35 bg-[var(--accent-soft)] px-2 py-0.5 text-[10px] font-semibold text-[var(--text-primary)]"
                      title={t('soundscape.moodCurrentLabel')}
                    >
                      <Icons name="wave" size={11} class="text-[var(--accent)]" />
                      <span>{detectedMoodLabel}</span>
                    </span>
                  {/if}
                </div>
                {#if audioMood.latched_palette}
                  <div class="flex items-center gap-1" title={t('soundscape.moodPaletteSwatches')}>
                    {#each audioMood.latched_palette as swatch, i}
                      {@const hex = rgbaToHex(swatch).toUpperCase()}
                      <span
                        class="h-3.5 w-3.5 rounded-full border border-white/25 shadow-sm"
                        style="background: {hex}"
                        title={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                        aria-label={t('soundscape.paletteSwatchTooltip', { index: i + 1, hex })}
                      ></span>
                    {/each}
                  </div>
                {/if}
              </div>

              <!-- Mode Switcher: Full Spectrum (Auto) vs 2-Color Presets -->
              <div class="flex flex-col gap-1.5">
                <span class="text-[10.5px] text-[var(--text-secondary)]">
                  {t('soundscape.moodModeLabel')}
                </span>
                <div class="grid grid-cols-2 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-0.5">
                  <button
                    type="button"
                    onclick={() => setMoodMode('full_spectrum_auto')}
                    class="rounded-md px-2 py-1 text-[10.5px] font-medium whitespace-nowrap transition-colors {audioMoodConfig.mode ===
                    'full_spectrum_auto'
                      ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                  >
                    {t('soundscape.moodModeAuto')}
                  </button>
                  <button
                    type="button"
                    onclick={() => setMoodMode('two_color_preset')}
                    class="rounded-md px-2 py-1 text-[10.5px] font-medium whitespace-nowrap transition-colors {audioMoodConfig.mode ===
                    'two_color_preset'
                      ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                  >
                    {t('soundscape.moodModeTwoColor')}
                  </button>
                </div>
              </div>

              {#if audioMoodConfig.mode === 'two_color_preset'}
                <div class="flex flex-wrap gap-1.5">
                  {#each audioMoodConfig.custom_presets as preset (preset.id)}
                    {@const hexA = rgbaToHex(preset.color_a)}
                    {@const hexB = rgbaToHex(preset.color_b)}
                    {@const isActive = audioMoodConfig.active_preset_id === preset.id}
                    {@const isBuiltin = (BUILTIN_MOOD_PRESET_IDS as readonly string[]).includes(preset.id)}
                    {@const pLabel = localizedMoodPresetName(preset.id, preset.name)}
                    <div
                      class="flex items-center gap-1 rounded-md border px-1.5 py-1 transition-colors {isActive
                        ? 'border-[var(--accent)] bg-[var(--bg-active)] text-[var(--text-primary)]'
                        : 'border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]'}"
                    >
                      <button
                        type="button"
                        onclick={() => selectMoodPreset(preset.id)}
                        class="flex items-center gap-1.5 text-[10.5px] font-medium whitespace-nowrap"
                      >
                        <span
                          class="h-3.5 w-3.5 shrink-0 rounded-full border border-white/25"
                          style="background: linear-gradient(135deg, {hexA} 0%, {hexA} 48%, {hexB} 52%, {hexB} 100%)"
                        ></span>
                        <span>{pLabel}</span>
                      </button>
                      {#if !isBuiltin}
                        <button
                          type="button"
                          onclick={() => removeCustomMoodPreset(preset.id)}
                          aria-label={t('soundscape.moodDeletePresetAria', { name: pLabel })}
                          class="ml-0.5 rounded p-0.5 text-[var(--text-muted)] hover:text-[var(--danger)]"
                        >
                          <Icons name="close" size={10} />
                        </button>
                      {/if}
                    </div>
                  {/each}
                </div>

                <!-- Custom 2-color pair builder -->
                <div class="flex flex-wrap items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-2">
                  <input
                    type="text"
                    bind:value={newMoodName}
                    placeholder={t('soundscape.moodCustomNamePlaceholder')}
                    class="h-7 min-w-[120px] flex-1 rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 text-[11px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
                  />
                  <label class="flex items-center gap-1 text-[10px] text-[var(--text-secondary)]">
                    <span>{t('soundscape.moodColorALabel')}</span>
                    <input
                      type="color"
                      bind:value={newMoodColorA}
                      aria-label={t('soundscape.moodColorALabel')}
                      class="h-6 w-7 cursor-pointer rounded border border-[var(--border-subtle)] bg-transparent p-0"
                    />
                  </label>
                  <label class="flex items-center gap-1 text-[10px] text-[var(--text-secondary)]">
                    <span>{t('soundscape.moodColorBLabel')}</span>
                    <input
                      type="color"
                      bind:value={newMoodColorB}
                      aria-label={t('soundscape.moodColorBLabel')}
                      class="h-6 w-7 cursor-pointer rounded border border-[var(--border-subtle)] bg-transparent p-0"
                    />
                  </label>
                  <button
                    type="button"
                    onclick={addCustomMoodPreset}
                    class="h-7 rounded-md bg-[var(--accent)] px-2.5 text-[10.5px] font-semibold whitespace-nowrap text-[var(--accent-fg)] transition-opacity hover:opacity-90"
                  >
                    {t('soundscape.moodAddPresetBtn')}
                  </button>
                </div>
              {/if}
            </div>
          {/if}
        </div>

        <!-- Smart Ducking -->
        <div class="flex flex-col gap-2">
          <span class="text-[11px] text-[var(--text-secondary)]">
            {t('soundscape.duckingModeLabel')}
          </span>
          <div class="grid grid-cols-3 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
            {#each duckingOptions as opt}
              {@const active = duckingMode === opt.id}
              <button
                type="button"
                onclick={() => void store.setDuckingConfig(opt.id, duckingDepth)}
                class="rounded-md px-2 py-1 text-[10.5px] font-medium whitespace-nowrap transition-colors {active
                  ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {t(opt.labelKey)}
              </button>
            {/each}
          </div>

          {#if duckingMode !== 'off'}
            <div>
              <div class="mb-1 flex items-center justify-between text-[11px]">
                <span class="text-[var(--text-secondary)]">{t('soundscape.duckingDepthLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--accent)]">
                  {Math.round(duckingDepth * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="0.1"
                max="0.95"
                step="0.05"
                value={duckingDepth}
                onpointerdown={startAudioDrag}
                onpointerup={endAudioDrag}
                onpointercancel={endAudioDrag}
                onblur={endAudioDrag}
                oninput={(e) =>
                  void store.setDuckingConfig(duckingMode, parseFloat(e.currentTarget.value))}
                class="studio-slider w-full"
                aria-label={t('soundscape.duckingDepthLabel')}
              />
            </div>
          {/if}
        </div>
      </div>

      <!-- Layer selector & garjan quick-add -->
      <div class="studio-panel flex shrink-0 flex-col gap-2.5 p-3.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('soundscape.activeEmitters', { count: sources.length })}
          </span>
          <div class="flex flex-wrap items-center gap-1">
            <button
              type="button"
              onclick={() => void addProcedural('procedural_rain')}
              class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] whitespace-nowrap text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t('soundscape.quickAddRain')}
            </button>
            <button
              type="button"
              onclick={() => void addProcedural('procedural_wind')}
              class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] whitespace-nowrap text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t('soundscape.quickAddWind')}
            </button>
            <button
              type="button"
              onclick={() => void addProcedural('procedural_fire')}
              class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] whitespace-nowrap text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t('soundscape.quickAddFire')}
            </button>
            <button
              type="button"
              onclick={() => void addProcedural('procedural_ambience')}
              class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] whitespace-nowrap text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t('soundscape.quickAddAmbience')}
            </button>
            <button
              type="button"
              onclick={() => void addProcedural('ambient_pad')}
              class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] whitespace-nowrap text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t('soundscape.quickAddPad')}
            </button>
          </div>
        </div>

        <div class="studio-scroll flex max-h-28 flex-col gap-1.5 overflow-y-auto pr-1">
          {#each sources as src (src.id)}
            {@const isSel = selected?.id === src.id}
            <button
              type="button"
              onclick={() => (store.selectedSourceId = src.id)}
              class="flex items-center justify-between rounded-lg border px-2.5 py-1.5 text-left text-xs transition-colors {isSel
                ? 'border-[var(--accent)] bg-[var(--bg-active)] text-[var(--text-primary)]'
                : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]'}"
            >
              <span class="truncate font-medium">{src.id}</span>
              <span class="shrink-0 pl-2 font-mono text-[10.5px] tabular-nums text-[var(--text-muted)]">
                {src.muted ? t('soundscape.muteBadge') : `${Math.round(src.volume * 100)}%`}
              </span>
            </button>
          {/each}
        </div>
      </div>

      <!-- Selected Node Inspector -->
      {#if selected}
        <div class="studio-panel flex flex-1 flex-col gap-3 p-3.5">
          <div class="flex items-start justify-between gap-2">
            <div class="min-w-0">
              <h2 class="truncate text-sm font-semibold text-[var(--text-primary)]">
                {selected.id}
              </h2>
              <p class="truncate text-[11px] text-[var(--text-secondary)]">
                {sourceTitle(selected)}
              </p>
            </div>
            <div class="flex shrink-0 items-center gap-1.5">
              <button
                type="button"
                onclick={() =>
                  void store.updateAudioSource({ ...selected, muted: !selected.muted }, true)}
                class="h-7 rounded-md border px-2.5 text-[11px] font-semibold whitespace-nowrap transition-colors {selected.muted
                  ? 'border-[var(--danger)]/50 bg-[var(--danger)]/15 text-[var(--danger)]'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {t('soundscape.muteBtn')}
              </button>
              <button
                type="button"
                onclick={() => void store.toggleSoloSource(selected.id)}
                class="h-7 rounded-md border px-2.5 text-[11px] font-semibold whitespace-nowrap transition-colors {store.soloSourceId ===
                selected.id
                  ? 'border-[var(--warn)]/60 bg-[var(--warn)]/15 text-[var(--warn)]'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {t('soundscape.soloBtn')}
              </button>
              <button
                type="button"
                onclick={() => void store.removeAudioSource(selected.id)}
                aria-label={t('soundscape.removeEmitterAria')}
                class="flex h-7 w-7 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-muted)] hover:border-[var(--danger)]/50 hover:text-[var(--danger)]"
              >
                <Icons name="trash" size={13} />
              </button>
            </div>
          </div>

          <!-- garjan physical model controls -->
          {#if selected.type === 'procedural_rain'}
            <div class="flex flex-col gap-1.5">
              <span class="text-[11px] text-[var(--text-secondary)]">
                {t('soundscape.rainIntensityLabel')}
              </span>
              <div class="grid grid-cols-4 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
                {#each rainIntensities as lvl}
                  <button
                    type="button"
                    onclick={() =>
                      void store.updateAudioSource({ ...selected, intensity: lvl }, true)}
                    class="rounded px-1.5 py-1 text-[10.5px] font-medium whitespace-nowrap transition-colors {selected.intensity === lvl
                      ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                  >
                    {localizedRainIntensity(lvl)}
                  </button>
                {/each}
              </div>
            </div>
          {:else if selected.type === 'procedural_wind'}
            <div class="grid grid-cols-2 gap-3">
              <div>
                <div class="mb-1 flex items-center justify-between text-[11px]">
                  <span class="text-[var(--text-secondary)]">{t('soundscape.windSpeedLabel')}</span>
                  <span class="font-mono tabular-nums text-[var(--text-primary)]">
                    {Math.round(selected.speed * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  min="0.05"
                  max="1.0"
                  step="0.05"
                  value={selected.speed}
                  onpointerdown={startAudioDrag}
                  onpointerup={endAudioDrag}
                  onpointercancel={endAudioDrag}
                  onblur={endAudioDrag}
                  onchange={(e) =>
                    void store.updateAudioSource(
                      { ...selected, speed: parseFloat(e.currentTarget.value) },
                      true
                    )}
                  class="studio-slider w-full"
                  aria-label={t('soundscape.windSpeedLabel')}
                />
              </div>
              <div>
                <div class="mb-1 flex items-center justify-between text-[11px]">
                  <span class="text-[var(--text-secondary)]">{t('soundscape.windGustinessLabel')}</span>
                  <span class="font-mono tabular-nums text-[var(--text-primary)]">
                    {Math.round(selected.gustiness * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  min="0.0"
                  max="1.0"
                  step="0.05"
                  value={selected.gustiness}
                  onpointerdown={startAudioDrag}
                  onpointerup={endAudioDrag}
                  onpointercancel={endAudioDrag}
                  onblur={endAudioDrag}
                  onchange={(e) =>
                    void store.updateAudioSource(
                      { ...selected, gustiness: parseFloat(e.currentTarget.value) },
                      true
                    )}
                  class="studio-slider w-full"
                  aria-label={t('soundscape.windGustinessLabel')}
                />
              </div>
            </div>
          {:else if selected.type === 'procedural_fire'}
            <div>
              <div class="mb-1 flex items-center justify-between text-[11px]">
                <span class="text-[var(--text-secondary)]">{t('soundscape.fireIntensityLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--text-primary)]">
                  {Math.round(selected.intensity * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="0.1"
                max="1.0"
                step="0.05"
                value={selected.intensity}
                onpointerdown={startAudioDrag}
                onpointerup={endAudioDrag}
                onpointercancel={endAudioDrag}
                onblur={endAudioDrag}
                onchange={(e) =>
                  void store.updateAudioSource(
                    { ...selected, intensity: parseFloat(e.currentTarget.value) },
                    true
                  )}
                class="studio-slider w-full"
                aria-label={t('soundscape.fireIntensityLabel')}
              />
            </div>
          {:else if selected.type === 'procedural_ambience'}
            <div class="flex flex-col gap-1.5">
              <span class="text-[11px] text-[var(--text-secondary)]">
                {t('soundscape.ambienceEnvironmentLabel')}
              </span>
              <div class="grid grid-cols-5 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
                {#each ambienceEnvs as env}
                  <button
                    type="button"
                    onclick={() =>
                      void store.updateAudioSource({ ...selected, environment: env }, true)}
                    class="rounded px-1 py-1 text-[10px] font-medium whitespace-nowrap transition-colors {selected.environment === env
                      ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                  >
                    {localizedAmbienceEnvironment(env)}
                  </button>
                {/each}
              </div>
            </div>
          {/if}

          <div class="grid grid-cols-3 gap-2">
            <div class="studio-well min-w-0 px-2.5 py-1.5">
              <div class="truncate text-[10px] text-[var(--text-muted)]">
                {t('soundscape.coordsLabel')}
              </div>
              <div class="mt-0.5 font-mono text-xs tabular-nums text-[var(--text-primary)]">
                {selected.x.toFixed(2)}, {selected.y.toFixed(2)}
              </div>
            </div>
            <div class="studio-well min-w-0 px-2.5 py-1.5">
              <div class="flex items-center justify-between gap-1 text-[10px] text-[var(--text-muted)]">
                <span class="truncate">{t('soundscape.distanceLabel')}</span>
                {#if selected.distance > 1.35}
                  <span class="shrink-0 rounded bg-sky-400/15 px-1 py-0 text-[8.5px] font-semibold text-sky-300">
                    {t('soundscape.outsideWindowBadge')}
                  </span>
                {/if}
              </div>
              <div class="mt-0.5 font-mono text-xs tabular-nums text-[var(--text-primary)]">
                {selected.distance.toFixed(2)} {t('common.meterUnit')}
              </div>
            </div>
            <div class="studio-well min-w-0 px-2.5 py-1.5">
              <div class="truncate text-[10px] text-[var(--text-muted)]">
                {t('soundscape.airLpfLabel')}
              </div>
              <div class="mt-0.5 font-mono text-xs tabular-nums text-[var(--accent)]">
                {calcLpfCutoff(selected)} {t('common.hzUnit')}
              </div>
            </div>
          </div>
          {#if selected.distance > 1.35}
            <div class="rounded-md border border-sky-400/25 bg-sky-400/10 px-2.5 py-1 text-[10.5px] text-sky-200/90">
              {t('soundscape.outsideWindowHint')}
            </div>
          {/if}

          <div class="grid grid-cols-2 gap-3 pt-0.5">
            <div>
              <div class="mb-1 flex items-center justify-between text-xs">
                <span class="text-[var(--text-secondary)]">{t('soundscape.gainLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--text-primary)]">
                  {Math.round(selected.volume * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="0"
                max="1.8"
                step="0.01"
                value={selected.volume}
                onpointerdown={startAudioDrag}
                onpointerup={endAudioDrag}
                onpointercancel={endAudioDrag}
                onblur={endAudioDrag}
                oninput={(e) =>
                  void store.updateAudioSource({
                    ...selected,
                    volume: parseFloat(e.currentTarget.value),
                  })}
                class="studio-slider w-full"
                aria-label={t('soundscape.gainLabel')}
              />
            </div>

            <div>
              <div class="mb-1 flex items-center justify-between text-xs">
                <span class="text-[var(--text-secondary)]">
                  {t('soundscape.distanceAttenuationLabel')}
                </span>
                <span class="font-mono tabular-nums text-[var(--text-primary)]">
                  {selected.distance.toFixed(2)} {t('common.meterUnit')}
                </span>
              </div>
              <input
                type="range"
                min="0.2"
                max="4.0"
                step="0.05"
                value={selected.distance}
                onpointerdown={startAudioDrag}
                onpointerup={endAudioDrag}
                onpointercancel={endAudioDrag}
                onblur={endAudioDrag}
                oninput={(e) =>
                  void store.updateAudioSource({
                    ...selected,
                    distance: parseFloat(e.currentTarget.value),
                  })}
                class="studio-slider w-full"
                aria-label={t('soundscape.distanceAttenuationLabel')}
              />
            </div>
          </div>
        </div>
      {:else}
        <div class="studio-panel flex flex-1 items-center justify-center p-6 text-center text-xs text-[var(--text-muted)]">
          {t('soundscape.emptyHint')}
        </div>
      {/if}

      <!-- Day/Night & Weather Atmosphere Cycle -->
      <div class="studio-panel flex shrink-0 flex-col gap-2.5 p-3.5">
        <div class="flex items-center justify-between gap-3">
          <div class="min-w-0">
            <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
              <Icons name="sun" size={14} class="text-[var(--accent)]" />
              <span>{t('soundscape.atmosphereCycleTitle')}</span>
            </div>
            <div class="mt-0.5 text-[10.5px] text-[var(--text-muted)]">
              {t('soundscape.atmosphereCycleDesc')}
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={atmosphereCycle.enabled}
            aria-label={t('soundscape.atmosphereCycleEnable')}
            onclick={() => patchAtmosphereCycle({ enabled: !atmosphereCycle.enabled })}
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {atmosphereCycle.enabled
              ? 'border-[var(--accent)] bg-[var(--accent)]'
              : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
          >
            <span
              class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {atmosphereCycle.enabled
                ? 'translate-x-4'
                : 'translate-x-0.5'}"
            ></span>
          </button>
        </div>

        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <div class="flex flex-col gap-1">
            <span class="text-[10.5px] text-[var(--text-secondary)]">
              {t('soundscape.timeOfDayLabel')}
            </span>
            <div class="grid grid-cols-5 gap-0.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-0.5">
              {#each timeOfDayOptions as tod}
                {@const active = atmosphereCycle.time_of_day === tod}
                <button
                  type="button"
                  onclick={() => patchAtmosphereCycle({ time_of_day: tod })}
                  class="rounded px-1 py-1 text-[9.5px] font-medium whitespace-nowrap transition-colors {active
                    ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                    : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                >
                  {localizedTimeOfDay(tod)}
                </button>
              {/each}
            </div>
          </div>

          <div class="flex flex-col gap-1">
            <span class="text-[10.5px] text-[var(--text-secondary)]">
              {t('soundscape.weatherLabel')}
            </span>
            <div class="grid grid-cols-3 gap-0.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-0.5">
              {#each weatherOptions as wx}
                {@const active = atmosphereCycle.weather === wx}
                <button
                  type="button"
                  onclick={() => patchAtmosphereCycle({ weather: wx })}
                  class="rounded px-1.5 py-1 text-[10px] font-medium whitespace-nowrap transition-colors {active
                    ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                    : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
                >
                  {localizedWeather(wx)}
                </button>
              {/each}
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</div>
