<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icons from './Icons.svelte';
  import ModulationMatrix from './ModulationMatrix.svelte';
  import MonitorMap from './MonitorMap.svelte';
  import { CURATED_PALETTES, hexToRgba, rgbaToHex } from '../color';
  import {
    formatDisplayCount,
    localizedBlendMode,
    localizedBrushMode,
    localizedOverlaySim,
    localizedPaletteName,
    localizedVideoScaleMode,
    t,
  } from '../i18n/index.svelte';
  import type { TranslationKey } from '../i18n/en';
  import { store } from '../store.svelte';
  import { openFolderInExplorer, pickShaderFile, pickVideoFile } from '../tauri.svelte';
  import { createTrailingThrottle } from '../throttle';
  import type {
    CanvasBrushMode,
    CanvasInteractionConfig,
    CustomParams4x4,
    CustomShaderDiagnostic,
    CustomShaderMeta,
    LayerBlendMode,
    MonitorMode,
    OverlayLayerConfig,
    OverlaySimKind,
    PostFxConfig,
    RgbaColor,
    ShaderId,
    ShaderParams,
    VideoScaleMode,
    VideoSceneConfig,
    VisualSceneKind,
  } from '../types';

  let monitors = $derived(store.state?.monitors ?? []);
  let mode = $derived<MonitorMode>(store.state?.config.monitor_mode ?? 'unified_canvas');
  let linkedPair = $derived(mode === 'linked_pair');
  let perMonitorMode = $derived(mode === 'independent' || mode === 'linked_pair');
  let targetIdx = $derived(perMonitorMode ? store.selectedMonitorIndex : null);
  let musicPaletteSync = $derived(store.state?.config.music_palette_sync ?? false);

  let currentSceneKind = $derived.by<VisualSceneKind>(() => {
    if (!store.state) return 'shader';
    if (perMonitorMode) {
      const ov = store.state.per_monitor_shaders[String(store.selectedMonitorIndex)];
      if (ov) return ov.scene_kind ?? 'shader';
    }
    return store.state.active_scene_kind ?? 'shader';
  });

  let currentVideo = $derived.by<VideoSceneConfig>(() => {
    const fallback: VideoSceneConfig = {
      path: '',
      scale_mode: 'cover',
      playback_rate: 1.0,
      brightness: 1.0,
      saturation: 1.0,
    };
    if (!store.state) return fallback;
    if (perMonitorMode) {
      const ov = store.state.per_monitor_shaders[String(store.selectedMonitorIndex)];
      if (ov?.video) return ov.video;
    }
    return store.state.active_video ?? fallback;
  });

  let currentVideoFileName = $derived.by(() => {
    if (!currentVideo.path) return '';
    const parts = currentVideo.path.split(/[\\/]/);
    return parts[parts.length - 1] ?? currentVideo.path;
  });

  let currentShader = $derived.by<ShaderId>(() => {
    if (!store.state) return 'aurora_flow';
    if (perMonitorMode) {
      const ov = store.state.per_monitor_shaders[String(store.selectedMonitorIndex)];
      if (ov) return ov.shader;
    }
    return store.state.active_shader;
  });

  let customShaders = $derived<CustomShaderMeta[]>(store.state?.custom_shaders ?? []);
  let activeCustomSlug = $derived<string | null>(
    currentShader.startsWith('custom:') ? currentShader.slice('custom:'.length) : null
  );
  let activeCustomShader = $derived<CustomShaderMeta | null>(
    activeCustomSlug ? (customShaders.find((s) => s.slug === activeCustomSlug) ?? null) : null
  );

  let currentParams = $derived.by<ShaderParams>(() => {
    if (!store.state) {
      return {
        palette: CURATED_PALETTES[0].colors,
        speed: 1,
        intensity: 1,
        cursor_reactivity: 1,
        audio_reactivity: 1,
      };
    }
    if (perMonitorMode) {
      const ov = store.state.per_monitor_shaders[String(store.selectedMonitorIndex)];
      if (ov) return ov.params;
    }
    return store.state.active_shader_params;
  });

  let draggingShader = false;
  let draggingVideo = false;
  let draggingCanvas = false;
  let draggingOverlay = false;
  let draggingPostFx = false;

  const shaderThrottle = createTrailingThrottle(
    (idx: number | null, shader: ShaderId, params: ShaderParams) => {
      void store.setShader(idx, shader, params);
    },
    36
  );
  const videoThrottle = createTrailingThrottle((idx: number | null, video: VideoSceneConfig) => {
    void store.setVideoScene(idx, video);
  }, 45);
  const canvasThrottle = createTrailingThrottle((cfg: CanvasInteractionConfig) => {
    void store.setCanvasInteraction(cfg);
  }, 40);
  const overlayThrottle = createTrailingThrottle((cfg: OverlayLayerConfig) => {
    void store.setOverlayLayer(cfg);
  }, 40);
  const postFxThrottle = createTrailingThrottle((cfg: PostFxConfig) => {
    void store.setPostFx(cfg);
  }, 40);

  function startShaderDrag() {
    if (!draggingShader) {
      draggingShader = true;
      store.beginEdit('shader');
    }
  }
  function endShaderDrag() {
    if (draggingShader) {
      draggingShader = false;
      store.endEdit('shader');
    }
  }
  function startVideoDrag() {
    if (!draggingVideo) {
      draggingVideo = true;
      store.beginEdit('video');
    }
  }
  function endVideoDrag() {
    if (draggingVideo) {
      draggingVideo = false;
      store.endEdit('video');
    }
  }
  function startCanvasDrag() {
    if (!draggingCanvas) {
      draggingCanvas = true;
      store.beginEdit('canvas_interaction');
    }
  }
  function endCanvasDrag() {
    if (draggingCanvas) {
      draggingCanvas = false;
      store.endEdit('canvas_interaction');
    }
  }
  function startOverlayDrag() {
    if (!draggingOverlay) {
      draggingOverlay = true;
      store.beginEdit('overlay_layer');
    }
  }
  function endOverlayDrag() {
    if (draggingOverlay) {
      draggingOverlay = false;
      store.endEdit('overlay_layer');
    }
  }
  function startPostFxDrag() {
    if (!draggingPostFx) {
      draggingPostFx = true;
      store.beginEdit('post_fx');
    }
  }
  function endPostFxDrag() {
    if (draggingPostFx) {
      draggingPostFx = false;
      store.endEdit('post_fx');
    }
  }

  onDestroy(() => {
    shaderThrottle.cancel();
    videoThrottle.cancel();
    canvasThrottle.cancel();
    overlayThrottle.cancel();
    postFxThrottle.cancel();
    endShaderDrag();
    endVideoDrag();
    endCanvasDrag();
    endOverlayDrag();
    endPostFxDrag();
  });

  let overlayLayer = $derived<OverlayLayerConfig>(
    store.state?.config.overlay_layer ?? {
      overlay_sim: 'none',
      blend_mode: 'additive',
      opacity: 0.7,
      target_monitor: null,
    }
  );
  let postFx = $derived<PostFxConfig>(
    store.state?.config.post_fx ?? {
      enabled: true,
      bloom_strength: 0,
      bloom_threshold: 0.65,
      chromatic_aberration: 0,
      vignette: 0,
      film_grain: 0,
      hue_shift: 0,
      saturation: 1,
    }
  );

  const overlaySimOptions: OverlaySimKind[] = ['none', 'physarum', 'particle_vortex'];
  const blendModeOptions: LayerBlendMode[] = ['additive', 'screen', 'alpha'];

  function patchOverlayLayer(patch: Partial<OverlayLayerConfig>, flush = true) {
    const next = store.previewOverlayLayer({
      ...overlayLayer,
      ...patch,
    });
    if (flush) {
      overlayThrottle.flush(next);
    } else {
      overlayThrottle.call(next);
    }
  }

  function patchPostFx(patch: Partial<PostFxConfig>, flush = true) {
    const next = store.previewPostFx({
      ...postFx,
      ...patch,
    });
    if (flush) {
      postFxThrottle.flush(next);
    } else {
      postFxThrottle.call(next);
    }
  }

  function resetPostFx() {
    patchPostFx(
      {
        enabled: true,
        bloom_strength: 0,
        bloom_threshold: 0.65,
        chromatic_aberration: 0,
        vignette: 0,
        film_grain: 0,
        hue_shift: 0,
        saturation: 1,
      },
      true
    );
  }

  let canvasInteraction = $derived<CanvasInteractionConfig>(
    store.state?.config.canvas_interaction ?? {
      brush_mode: 'off',
      brush_size: 0.06,
      sim_density: 1.0,
    }
  );

  const brushModes: CanvasBrushMode[] = ['off', 'vortex', 'repel', 'obstacle'];

  let simCountLabel = $derived.by(() => {
    const d = canvasInteraction.sim_density;
    if (currentShader === 'physarum') {
      return `${Math.round(Math.min(500, Math.max(125, 250 * d)))}k`;
    }
    if (currentShader === 'particle_vortex') {
      return `${Math.round(Math.min(300, Math.max(75, 150 * d)))}k`;
    }
    return `${d.toFixed(1)}×`;
  });

  function patchCanvasInteraction(patch: Partial<CanvasInteractionConfig>, flush = true) {
    const next = store.previewCanvasInteraction({
      ...canvasInteraction,
      ...patch,
    });
    if (flush) {
      canvasThrottle.flush(next);
    } else {
      canvasThrottle.call(next);
    }
  }

  function updateShader(nextShader: ShaderId, nextParams: ShaderParams, throttle = false) {
    // Never send shader updates for a monitor currently displaying a Video wallpaper.
    if (currentSceneKind === 'video') {
      return;
    }
    const plainParams = store.previewShader(targetIdx, nextShader, nextParams);
    if (throttle) {
      shaderThrottle.call(targetIdx, nextShader, plainParams);
    } else {
      shaderThrottle.flush(targetIdx, nextShader, plainParams);
    }
  }

  function updateColor(slotIndex: number, hex: string, commit = false) {
    const nextPalette = currentParams.palette.map((c) => [...c]) as ShaderParams['palette'];
    nextPalette[slotIndex] = hexToRgba(hex);
    updateShader(currentShader, { ...currentParams, palette: nextPalette }, !commit);
  }

  function cloneCustomParams4x4(src: CustomParams4x4): CustomParams4x4 {
    return [
      [src[0][0], src[0][1], src[0][2], src[0][3]],
      [src[1][0], src[1][1], src[1][2], src[1][3]],
      [src[2][0], src[2][1], src[2][2], src[2][3]],
      [src[3][0], src[3][1], src[3][2], src[3][3]],
    ];
  }

  function selectCustomShader(meta: CustomShaderMeta) {
    const nextId: ShaderId = `custom:${meta.slug}`;
    const switching = currentShader !== nextId;
    const custom_params =
      switching || !currentParams.custom_params
        ? cloneCustomParams4x4(meta.default_custom_params)
        : cloneCustomParams4x4(currentParams.custom_params);
    updateShader(nextId, { ...currentParams, custom_params }, false);
  }

  function readCustomChannel(slot: number, fallback: number): number {
    const mat = currentParams.custom_params;
    if (!mat || slot < 0 || slot >= 16) return fallback;
    const val = mat[Math.floor(slot / 4)][slot % 4];
    return Number.isFinite(val) ? val : fallback;
  }

  function readCustomColor(slot: number, fallback: RgbaColor): RgbaColor {
    return [
      readCustomChannel(slot, fallback[0]),
      readCustomChannel(slot + 1, fallback[1]),
      readCustomChannel(slot + 2, fallback[2]),
      readCustomChannel(slot + 3, fallback[3]),
    ];
  }

  function floatParamStep(min: number, max: number): number {
    const span = max - min;
    if (span <= 2) return 0.01;
    if (span <= 20) return 0.05;
    return 0.1;
  }

  function resetCustomParams(meta: CustomShaderMeta) {
    updateShader(
      `custom:${meta.slug}`,
      { ...currentParams, custom_params: cloneCustomParams4x4(meta.default_custom_params) },
      false
    );
  }

  async function handleAddCustomShader() {
    const path = await pickShaderFile();
    if (!path) return;
    await store.importCustomShader(path);
  }

  function formatDiagnosticLocation(diag: CustomShaderDiagnostic): string {
    if (diag.line !== null && diag.column !== null) {
      return t('displays.customShaderErrorLocation', {
        file: diag.file_name,
        line: diag.line,
        column: diag.column,
      });
    }
    if (diag.line !== null) {
      return t('displays.customShaderErrorLocationLine', {
        file: diag.file_name,
        line: diag.line,
      });
    }
    return diag.file_name;
  }

  async function handlePickVideo() {
    const path = await pickVideoFile();
    if (!path) return;
    await store.setVideoScene(targetIdx, {
      ...currentVideo,
      path,
    });
  }

  function updateVideo(patch: Partial<VideoSceneConfig>, flush = true) {
    const next = store.previewVideoScene(targetIdx, {
      ...currentVideo,
      ...patch,
    });
    if (flush) {
      videoThrottle.flush(targetIdx, next);
    } else {
      videoThrottle.call(targetIdx, next);
    }
  }

  const paletteLabelKeys: TranslationKey[] = [
    'displays.paletteStop0',
    'displays.paletteStop1',
    'displays.paletteStop2',
    'displays.paletteStop3',
  ];

  const modeOptions: { id: MonitorMode; labelKey: TranslationKey }[] = [
    { id: 'unified_canvas', labelKey: 'displays.modeUnifiedCanvas' },
    { id: 'independent', labelKey: 'displays.modeIndependent' },
    { id: 'mirror', labelKey: 'displays.modeMirror' },
  ];

  const scaleModes: VideoScaleMode[] = ['cover', 'fit', 'stretch'];

  const shaderOptions: { id: ShaderId; nameKey: TranslationKey; descKey: TranslationKey }[] = [
    {
      id: 'aurora_flow',
      nameKey: 'displays.shaderAuroraName',
      descKey: 'displays.shaderAuroraDesc',
    },
    {
      id: 'bioluminescent_field',
      nameKey: 'displays.shaderBioName',
      descKey: 'displays.shaderBioDesc',
    },
    {
      id: 'physarum',
      nameKey: 'displays.shaderPhysarumName',
      descKey: 'displays.shaderPhysarumDesc',
    },
    {
      id: 'particle_vortex',
      nameKey: 'displays.shaderVortexName',
      descKey: 'displays.shaderVortexDesc',
    },
  ];
</script>

<div class="flex min-h-full flex-col gap-4 pb-2">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h1 class="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
        {t('displays.title')}
      </h1>
      <p class="mt-0.5 text-xs text-[var(--text-secondary)]">
        {t('displays.subtitle')}
      </p>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() => void store.takeSnapshot()}
        disabled={!store.connected}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 text-xs font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-45"
      >
        <Icons name="camera" size={14} />
        <span>{t('displays.takeSnapshot')}</span>
      </button>
      <button
        type="button"
        onclick={() => void openFolderInExplorer(store.state?.snapshots_dir_abs ?? 'snapshots')}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-elevated)] px-3 text-xs font-medium text-[var(--text-primary)] hover:border-[var(--accent)]"
      >
        <Icons name="folder" size={14} />
        <span>{t('common.openFolder')}</span>
      </button>
    </div>
  </div>

  <!-- Topology Map + Mode Selector -->
  <div class="studio-panel flex flex-col gap-3 p-3.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <span class="text-xs font-semibold text-[var(--text-primary)]">
        {t('displays.topologyTitle', { displays: formatDisplayCount(monitors.length) })}
      </span>

      <div class="flex flex-wrap items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
        {#each modeOptions as item}
          {@const active = mode === item.id}
          <button
            type="button"
            onclick={() => void store.setMonitorMode(item.id)}
            class="rounded-md px-2.5 py-1 text-[11.5px] font-medium whitespace-nowrap transition-colors {active
              ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
              : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
          >
            {t(item.labelKey)}
          </button>
        {/each}

        <button
          type="button"
          onclick={() => void store.setMonitorMode('linked_pair')}
          title={t('displays.linkedPairTooltip')}
          class="flex items-center gap-1 rounded-md px-2.5 py-1 text-[11.5px] font-medium whitespace-nowrap transition-colors {linkedPair
            ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
            : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
        >
          <Icons name="link" size={11} />
          <span>{t('displays.modeLinkedPair')}</span>
        </button>
      </div>
    </div>

    <MonitorMap
      {monitors}
      {mode}
      {linkedPair}
      selectedMonitorIndex={store.selectedMonitorIndex}
      defaultParams={store.state?.active_shader_params ?? currentParams}
      defaultSceneKind={store.state?.active_scene_kind ?? 'shader'}
      defaultVideo={store.state?.active_video ?? null}
      perMonitorShaders={store.state?.per_monitor_shaders ?? {}}
      {customShaders}
      onSelectMonitor={(idx) => {
        store.selectedMonitorIndex = idx;
      }}
    />
  </div>

  <!-- Scene Type Toggle Bar -->
  <div class="studio-panel flex flex-wrap items-center justify-between gap-3 px-4 py-2.5">
    <div class="flex flex-wrap items-center gap-2">
      <span class="text-xs font-semibold text-[var(--text-primary)]">
        {perMonitorMode
          ? t('displays.monitorShaderTitle', { index: store.selectedMonitorIndex })
          : t('displays.globalShaderTitle')}
      </span>
      {#if linkedPair}
        <span class="rounded bg-[var(--accent-soft)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--accent)]">
          {t('displays.paletteSyncedBadge')}
        </span>
      {/if}
      {#if musicPaletteSync && currentSceneKind === 'shader'}
        <span class="rounded bg-[var(--ok)]/15 px-2 py-0.5 text-[10.5px] font-medium text-[var(--ok)]">
          {t('displays.musicPaletteActiveBadge')}
        </span>
      {/if}
    </div>

    <div class="flex items-center gap-2">
      <span class="text-[11px] text-[var(--text-muted)]">{t('displays.sceneKindLabel')}</span>
      <div class="flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
        <button
          type="button"
          onclick={() => void store.setSceneKind(targetIdx, 'shader')}
          class="flex items-center gap-1.5 rounded-md px-2.5 py-1 text-[11.5px] font-medium whitespace-nowrap transition-colors {currentSceneKind === 'shader'
            ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
            : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
        >
          <Icons name="sparkles" size={12} />
          <span>{t('displays.sceneKindShader')}</span>
        </button>
        <button
          type="button"
          onclick={() => void store.setSceneKind(targetIdx, 'video')}
          class="flex items-center gap-1.5 rounded-md px-2.5 py-1 text-[11.5px] font-medium whitespace-nowrap transition-colors {currentSceneKind === 'video'
            ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
            : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
        >
          <Icons name="video" size={12} />
          <span>{t('displays.sceneKindVideo')}</span>
        </button>
      </div>
    </div>
  </div>

  {#if currentSceneKind === 'video'}
    <!-- Video Wallpaper Studio -->
    <div class="grid grid-cols-1 items-stretch gap-4 lg:grid-cols-2">
      <div class="studio-panel flex min-w-0 flex-col gap-4 p-4">
        <div class="flex items-center justify-between">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('displays.sceneKindVideo')}
          </span>
          <span class="font-mono text-[10.5px] text-[var(--text-muted)]">.mp4 / .webm / .mkv</span>
        </div>

        <div class="studio-well flex flex-col gap-3 p-3.5">
          <div class="flex items-center gap-3">
            <div class="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--accent)]">
              <Icons name="video" size={18} />
            </div>
            <div class="min-w-0 flex-1">
              <div class="truncate text-xs font-semibold text-[var(--text-primary)]">
                {currentVideoFileName || t('displays.videoNoFileSelected')}
              </div>
              {#if currentVideo.path}
                <div class="truncate font-mono text-[10.5px] text-[var(--text-muted)]">
                  {currentVideo.path}
                </div>
              {/if}
            </div>
          </div>

          <button
            type="button"
            disabled={!store.connected}
            onclick={() => void handlePickVideo()}
            class="flex h-8 w-full items-center justify-center gap-1.5 rounded-lg bg-[var(--accent)] px-3 text-xs font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-45"
          >
            <Icons name="folder" size={14} />
            <span>{t('displays.videoChooseFile')}</span>
          </button>
        </div>

        <div class="flex flex-col gap-1.5">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('displays.videoScaleLabel')}
          </span>
          <div class="grid grid-cols-3 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
            {#each scaleModes as sm}
              <button
                type="button"
                onclick={() => updateVideo({ scale_mode: sm })}
                class="rounded-md px-2.5 py-1.5 text-[11.5px] font-medium whitespace-nowrap transition-colors {currentVideo.scale_mode === sm
                  ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {localizedVideoScaleMode(sm)}
              </button>
            {/each}
          </div>
        </div>
      </div>

      <div class="studio-panel flex min-w-0 flex-col justify-between gap-4 p-4">
        <span class="text-xs font-semibold text-[var(--text-primary)]">
          {t('displays.videoControlsTitle')}
        </span>

        <div class="flex flex-1 flex-col justify-center gap-5">
          <div>
            <div class="mb-1.5 flex items-center justify-between text-xs">
              <span class="text-[var(--text-secondary)]">{t('displays.videoSpeedLabel')}</span>
              <span class="font-mono tabular-nums text-[var(--accent)]">
                {currentVideo.playback_rate.toFixed(2)}×
              </span>
            </div>
            <input
              type="range"
              min="0.25"
              max="2.0"
              step="0.05"
              value={currentVideo.playback_rate}
              onpointerdown={startVideoDrag}
              onpointerup={endVideoDrag}
              onpointercancel={endVideoDrag}
              onblur={endVideoDrag}
              oninput={(e) =>
                updateVideo({ playback_rate: parseFloat(e.currentTarget.value) }, false)}
              onchange={(e) => {
                updateVideo({ playback_rate: parseFloat(e.currentTarget.value) }, true);
                endVideoDrag();
              }}
              class="studio-slider w-full"
              aria-label={t('displays.videoSpeedLabel')}
            />
          </div>

          <div>
            <div class="mb-1.5 flex items-center justify-between text-xs">
              <span class="text-[var(--text-secondary)]">{t('displays.videoBrightnessLabel')}</span>
              <span class="font-mono tabular-nums text-[var(--accent)]">
                {Math.round(currentVideo.brightness * 100)}%
              </span>
            </div>
            <input
              type="range"
              min="0.2"
              max="2.0"
              step="0.05"
              value={currentVideo.brightness}
              onpointerdown={startVideoDrag}
              onpointerup={endVideoDrag}
              onpointercancel={endVideoDrag}
              onblur={endVideoDrag}
              oninput={(e) =>
                updateVideo({ brightness: parseFloat(e.currentTarget.value) }, false)}
              onchange={(e) => {
                updateVideo({ brightness: parseFloat(e.currentTarget.value) }, true);
                endVideoDrag();
              }}
              class="studio-slider w-full"
              aria-label={t('displays.videoBrightnessLabel')}
            />
          </div>

          <div>
            <div class="mb-1.5 flex items-center justify-between text-xs">
              <span class="text-[var(--text-secondary)]">{t('displays.videoSaturationLabel')}</span>
              <span class="font-mono tabular-nums text-[var(--accent)]">
                {Math.round(currentVideo.saturation * 100)}%
              </span>
            </div>
            <input
              type="range"
              min="0.0"
              max="2.0"
              step="0.05"
              value={currentVideo.saturation}
              onpointerdown={startVideoDrag}
              onpointerup={endVideoDrag}
              onpointercancel={endVideoDrag}
              onblur={endVideoDrag}
              oninput={(e) =>
                updateVideo({ saturation: parseFloat(e.currentTarget.value) }, false)}
              onchange={(e) => {
                updateVideo({ saturation: parseFloat(e.currentTarget.value) }, true);
                endVideoDrag();
              }}
              class="studio-slider w-full"
              aria-label={t('displays.videoSaturationLabel')}
            />
          </div>
        </div>
      </div>
    </div>
  {:else}
    <!-- Shader & Palette Studio -->
    <div class="grid grid-cols-1 items-stretch gap-4 lg:grid-cols-2">
      <!-- Left: Shader & 4-Color Palette -->
      <div class="studio-panel flex min-w-0 flex-col gap-4 p-4">
        <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          {#each shaderOptions as sh}
            {@const selected = currentShader === sh.id}
            <button
              type="button"
              onclick={() => updateShader(sh.id, currentParams)}
              class="flex flex-col rounded-lg border p-3 text-left transition-colors {selected
                ? 'border-[var(--accent)] bg-[var(--bg-active)]'
                : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
            >
              <span class="text-xs font-semibold text-[var(--text-primary)]">{t(sh.nameKey)}</span>
              <span class="mt-0.5 text-[11px] text-[var(--text-secondary)]">{t(sh.descKey)}</span>
            </button>
          {/each}
        </div>

        <div class="flex flex-col gap-2">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('displays.paletteTitle')}
          </span>
          <div class="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            {#each currentParams.palette as col, idx}
              {@const hex = rgbaToHex(col)}
              <label
                class="studio-well flex cursor-pointer items-center gap-2 p-2 transition-colors hover:border-[var(--border-strong)]"
              >
                <input
                  type="color"
                  value={hex}
                  oninput={(e) => updateColor(idx, e.currentTarget.value, false)}
                  onchange={(e) => updateColor(idx, e.currentTarget.value, true)}
                  class="h-7 w-7 shrink-0 cursor-pointer rounded border-0 bg-transparent p-0"
                />
                <div class="min-w-0">
                  <div class="truncate text-[10.5px] text-[var(--text-secondary)]" title={t(paletteLabelKeys[idx])}>
                    {t(paletteLabelKeys[idx])}
                  </div>
                  <div class="font-mono text-[11px] uppercase text-[var(--text-primary)]">{hex}</div>
                </div>
              </label>
            {/each}
          </div>
        </div>

        <div class="flex flex-col gap-1.5">
          <span class="text-[11px] text-[var(--text-muted)]">{t('displays.quickPalettesTitle')}</span>
          <div class="flex flex-wrap gap-2">
            {#each CURATED_PALETTES as presetPal}
              <button
                type="button"
                onclick={() =>
                  updateShader(currentShader, { ...currentParams, palette: presetPal.colors })}
                class="flex items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2.5 py-1 text-[11px] text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
              >
                <span class="flex -space-x-1">
                  {#each presetPal.colors.slice(1) as swatch}
                    <span
                      class="h-2.5 w-2.5 rounded-full border border-black/40"
                      style="background: {rgbaToHex(swatch)}"
                    ></span>
                  {/each}
                </span>
                <span>{localizedPaletteName(presetPal.id)}</span>
              </button>
            {/each}
          </div>
        </div>
      </div>

      <!-- Right: Uniform Sliders -->
      <div class="studio-panel flex min-w-0 flex-col justify-between gap-4 p-4">
        <span class="text-xs font-semibold text-[var(--text-primary)]">
          {t('displays.shaderDynamicsTitle')}
        </span>

        <div class="flex flex-1 flex-col justify-center gap-4">
          {#each [
            {
              key: 'speed',
              labelKey: 'displays.sliderSpeed' as TranslationKey,
              min: 0.1,
              max: 2.5,
              value: currentParams.speed,
            },
            {
              key: 'intensity',
              labelKey: 'displays.sliderIntensity' as TranslationKey,
              min: 0.2,
              max: 2.0,
              value: currentParams.intensity,
            },
            {
              key: 'cursor_reactivity',
              labelKey: 'displays.sliderCursorReactivity' as TranslationKey,
              min: 0.0,
              max: 2.0,
              value: currentParams.cursor_reactivity,
            },
            {
              key: 'audio_reactivity',
              labelKey: 'displays.sliderAudioReactivity' as TranslationKey,
              min: 0.0,
              max: 2.0,
              value: currentParams.audio_reactivity,
            },
          ] as slider}
            <div>
              <div class="mb-1.5 flex items-center justify-between text-xs">
                <span class="text-[var(--text-secondary)]">{t(slider.labelKey)}</span>
                <span class="font-mono tabular-nums text-[var(--accent)]">
                  {slider.value.toFixed(2)}×
                </span>
              </div>
              <input
                type="range"
                min={slider.min}
                max={slider.max}
                step="0.02"
                value={slider.value}
                onpointerdown={startShaderDrag}
                onpointerup={endShaderDrag}
                onpointercancel={endShaderDrag}
                onblur={endShaderDrag}
                oninput={(e) => {
                  const v = parseFloat(e.currentTarget.value);
                  updateShader(
                    currentShader,
                    { ...currentParams, [slider.key]: v },
                    true
                  );
                }}
                onchange={(e) => {
                  const v = parseFloat(e.currentTarget.value);
                  updateShader(
                    currentShader,
                    { ...currentParams, [slider.key]: v },
                    false
                  );
                  endShaderDrag();
                }}
                class="studio-slider w-full"
                aria-label={t(slider.labelKey)}
              />
            </div>
          {/each}
        </div>
      </div>
    </div>

    <!-- Custom Shaders (WGSL & Shadertoy/ISF GLSL) -->
    <div class="studio-panel flex shrink-0 flex-col gap-3 p-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <Icons name="code" size={14} class="text-[var(--accent)]" />
          <div class="flex flex-col">
            <span class="text-xs font-semibold text-[var(--text-primary)]">
              {t('displays.customShadersTitle')}
            </span>
            <span class="text-[10.5px] text-[var(--text-muted)]">
              {t('displays.customShadersHint')}
            </span>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onclick={() => void handleAddCustomShader()}
            disabled={!store.connected}
            class="flex h-7 items-center gap-1.5 rounded-md bg-[var(--accent)] px-2.5 text-[11px] font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-45"
          >
            <Icons name="plus" size={12} />
            <span>{t('displays.customShaderAddBtn')}</span>
          </button>
          <button
            type="button"
            onclick={() => void store.reloadCustomShaders()}
            disabled={!store.connected}
            aria-label={t('displays.customShaderReloadAria')}
            class="flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-2.5 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-45"
          >
            <Icons name="refresh" size={12} />
            <span>{t('displays.customShaderReloadBtn')}</span>
          </button>
          <button
            type="button"
            onclick={() => void openFolderInExplorer(store.state?.shaders_dir_abs ?? 'shaders')}
            class="flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-2.5 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
          >
            <Icons name="folder" size={12} />
            <span>{t('displays.customShaderOpenFolderBtn')}</span>
          </button>
        </div>
      </div>

      {#if customShaders.length === 0}
        <div class="studio-well px-3 py-4 text-center text-xs text-[var(--text-muted)]">
          {t('displays.customShaderEmpty')}
        </div>
      {:else}
        <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
          {#each customShaders as meta (meta.slug)}
            {@const selected = currentShader === `custom:${meta.slug}`}
            {@const hasError = meta.diagnostic !== null}
            <button
              type="button"
              onclick={() => selectCustomShader(meta)}
              class="flex flex-col gap-1.5 rounded-lg border p-3 text-left transition-colors {selected
                ? 'border-[var(--accent)] bg-[var(--bg-active)]'
                : hasError
                  ? 'border-[var(--danger)]/50 bg-[var(--bg-well)] hover:border-[var(--danger)]'
                  : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
            >
              <div class="flex items-center justify-between gap-2">
                <span class="truncate text-xs font-semibold text-[var(--text-primary)]">
                  {meta.name}
                </span>
                <div class="flex shrink-0 items-center gap-1">
                  <span
                    class="rounded border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-1.5 py-0.5 font-mono text-[9.5px] font-semibold text-[var(--text-secondary)]"
                  >
                    {meta.kind === 'wgsl'
                      ? t('displays.customShaderBadgeWgsl')
                      : t('displays.customShaderBadgeGlsl')}
                  </span>
                  {#if hasError}
                    <span
                      class="flex items-center gap-0.5 rounded bg-[var(--danger)]/20 px-1.5 py-0.5 text-[9.5px] font-semibold text-[var(--danger)]"
                    >
                      <Icons name="alert" size={10} />
                      <span>{t('displays.customShaderErrorBadge')}</span>
                    </span>
                  {/if}
                </div>
              </div>
              <span class="truncate font-mono text-[10.5px] text-[var(--text-muted)]">
                {meta.file_name}
              </span>
            </button>
          {/each}
        </div>
      {/if}

      {#if activeCustomShader?.diagnostic}
        {@const diag = activeCustomShader.diagnostic}
        <div
          role="alert"
          class="flex flex-col gap-1.5 rounded-lg border border-[var(--danger)]/50 bg-[var(--danger)]/10 p-3"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--danger)]">
              <Icons name="alert" size={14} />
              <span>{t('displays.customShaderErrorTitle')}</span>
            </div>
            <span class="rounded bg-black/35 px-1.5 py-0.5 font-mono text-[10.5px] text-[var(--danger)]">
              {formatDiagnosticLocation(diag)}
            </span>
          </div>
          <pre class="overflow-x-auto rounded bg-black/30 p-2 font-mono text-[11px] whitespace-pre-wrap text-[var(--text-primary)]">{diag.message}</pre>
          <span class="text-[10.5px] text-[var(--text-secondary)]">
            {t('displays.customShaderErrorFallback')}
          </span>
        </div>
      {/if}

      {#if activeCustomShader}
        <div class="studio-well flex flex-col gap-3 p-3.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="text-xs font-semibold text-[var(--text-primary)]">
              {t('displays.customShaderParamsTitle')}
            </span>
            {#if activeCustomShader.params.length > 0}
              <button
                type="button"
                onclick={() => resetCustomParams(activeCustomShader)}
                class="flex h-6 items-center gap-1 rounded border border-[var(--border-strong)] bg-[var(--bg-panel)] px-2 text-[10.5px] font-medium text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
              >
                <Icons name="refresh" size={11} />
                <span>{t('displays.customShaderResetParamsBtn')}</span>
              </button>
            {/if}
          </div>

          {#if activeCustomShader.params.length === 0}
            <span class="text-[11px] text-[var(--text-muted)]">
              {t('displays.customShaderNoParams')}
            </span>
          {:else}
            <div class="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-3">
              {#each activeCustomShader.params as param (param.name)}
                {#if param.kind.type === 'float'}
                  {@const val = readCustomChannel(param.slot, param.kind.default)}
                  {@const step = floatParamStep(param.kind.min, param.kind.max)}
                  <div class="flex flex-col justify-center">
                    <div class="mb-1 flex items-center justify-between text-[11px]">
                      <span class="truncate text-[var(--text-secondary)]" title={param.label}>
                        {param.label}
                      </span>
                      <span class="font-mono tabular-nums text-[var(--accent)]">
                        {val.toFixed(2)}
                      </span>
                    </div>
                    <input
                      type="range"
                      min={param.kind.min}
                      max={param.kind.max}
                      {step}
                      value={val}
                      onpointerdown={startShaderDrag}
                      onpointerup={endShaderDrag}
                      onpointercancel={endShaderDrag}
                      onblur={endShaderDrag}
                      oninput={(e) => {
                        const v = parseFloat(e.currentTarget.value);
                        store.setCustomShaderParam(
                          targetIdx,
                          activeCustomShader.slug,
                          param.slot,
                          [v],
                          false
                        );
                      }}
                      onchange={(e) => {
                        const v = parseFloat(e.currentTarget.value);
                        store.setCustomShaderParam(
                          targetIdx,
                          activeCustomShader.slug,
                          param.slot,
                          [v],
                          true
                        );
                        endShaderDrag();
                      }}
                      class="studio-slider w-full"
                      aria-label={param.label}
                    />
                  </div>
                {:else if param.kind.type === 'bool'}
                  {@const checked = readCustomChannel(param.slot, param.kind.default ? 1 : 0) >= 0.5}
                  <div class="flex items-center justify-between gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2.5 py-2">
                    <span class="truncate text-[11px] text-[var(--text-secondary)]" title={param.label}>
                      {param.label}
                    </span>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={checked}
                      aria-label={param.label}
                      onclick={() =>
                        store.setCustomShaderParam(
                          targetIdx,
                          activeCustomShader.slug,
                          param.slot,
                          [checked ? 0 : 1],
                          true
                        )}
                      class="rounded-md border px-2 py-0.5 text-[10.5px] font-semibold transition-colors {checked
                        ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
                        : 'border-[var(--border-strong)] bg-[var(--bg-well)] text-[var(--text-secondary)]'}"
                    >
                      {checked
                        ? t('displays.customShaderToggleOn')
                        : t('displays.customShaderToggleOff')}
                    </button>
                  </div>
                {:else if param.kind.type === 'color'}
                  {@const rgba = readCustomColor(param.slot, param.kind.default)}
                  {@const hex = rgbaToHex(rgba)}
                  <label class="flex cursor-pointer items-center gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-2 transition-colors hover:border-[var(--border-strong)]">
                    <input
                      type="color"
                      value={hex}
                      oninput={(e) => {
                        store.setCustomShaderParam(
                          targetIdx,
                          activeCustomShader.slug,
                          param.slot,
                          hexToRgba(e.currentTarget.value),
                          false
                        );
                      }}
                      onchange={(e) => {
                        store.setCustomShaderParam(
                          targetIdx,
                          activeCustomShader.slug,
                          param.slot,
                          hexToRgba(e.currentTarget.value),
                          true
                        );
                      }}
                      class="h-7 w-7 shrink-0 cursor-pointer rounded border-0 bg-transparent p-0"
                      aria-label={param.label}
                    />
                    <div class="min-w-0">
                      <div class="truncate text-[10.5px] text-[var(--text-secondary)]" title={param.label}>
                        {param.label}
                      </div>
                      <div class="font-mono text-[11px] uppercase text-[var(--text-primary)]">
                        {hex}
                      </div>
                    </div>
                  </label>
                {/if}
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    </div>

    <!-- Interactive Desktop Brush & GPU Simulation Controls -->
    <div class="studio-panel flex shrink-0 flex-col gap-3 p-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-2">
          <Icons name="brush" size={14} class="text-[var(--accent)]" />
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('displays.brushTitle')}
          </span>
          <span class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-muted)]">
            {t('displays.brushHotkeyHint')}
          </span>
        </div>

        <button
          type="button"
          onclick={() => void store.clearCanvas()}
          disabled={!store.connected}
          class="flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-2.5 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--danger)]/60 hover:text-[var(--danger)] disabled:opacity-45"
        >
          <Icons name="trash" size={12} />
          <span>{t('displays.clearCanvasBtn')}</span>
        </button>
      </div>

      <div class="grid grid-cols-1 gap-4 lg:grid-cols-[1.2fr_1fr_1fr]">
        <div class="flex flex-col gap-1.5">
          <div class="grid grid-cols-4 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
            {#each brushModes as bMode}
              {@const active = canvasInteraction.brush_mode === bMode}
              <button
                type="button"
                onclick={() => patchCanvasInteraction({ brush_mode: bMode })}
                class="rounded-md px-2 py-1 text-[11px] font-medium whitespace-nowrap transition-colors {active
                  ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {localizedBrushMode(bMode)}
              </button>
            {/each}
          </div>
          <span class="text-[10.5px] text-[var(--text-muted)]">
            {t('displays.brushHint')}
          </span>
        </div>

        <div class="flex flex-col justify-center">
          <div class="mb-1 flex items-center justify-between text-[11px]">
            <span class="text-[var(--text-secondary)]">{t('displays.brushSizeLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">
              {Math.round(canvasInteraction.brush_size * 100)}%
            </span>
          </div>
          <input
            type="range"
            min="0.02"
            max="0.18"
            step="0.01"
            value={canvasInteraction.brush_size}
            onpointerdown={startCanvasDrag}
            onpointerup={endCanvasDrag}
            onpointercancel={endCanvasDrag}
            onblur={endCanvasDrag}
            oninput={(e) =>
              patchCanvasInteraction({ brush_size: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              patchCanvasInteraction({ brush_size: parseFloat(e.currentTarget.value) }, true);
              endCanvasDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('displays.brushSizeLabel')}
          />
        </div>

        <div class="flex flex-col justify-center">
          <div class="mb-1 flex items-center justify-between text-[11px]">
            <span class="text-[var(--text-secondary)]">{t('displays.simDensityLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">{simCountLabel}</span>
          </div>
          <input
            type="range"
            min="0.5"
            max="2.0"
            step="0.1"
            value={canvasInteraction.sim_density}
            onpointerdown={startCanvasDrag}
            onpointerup={endCanvasDrag}
            onpointercancel={endCanvasDrag}
            onblur={endCanvasDrag}
            oninput={(e) =>
              patchCanvasInteraction({ sim_density: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              patchCanvasInteraction({ sim_density: parseFloat(e.currentTarget.value) }, true);
              endCanvasDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('displays.simDensityLabel')}
          />
        </div>
      </div>
    </div>
  {/if}

  <!-- Layers & Post-FX Composer -->
  <div class="studio-panel flex shrink-0 flex-col gap-3.5 p-4">
    <div class="flex flex-wrap items-start justify-between gap-2.5">
      <div class="min-w-0">
        <div class="flex items-center gap-2">
          <Icons name="layers" size={14} class="text-[var(--accent)]" />
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('displays.layersPostFxTitle')}
          </span>
        </div>
        <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
          {t('displays.layersPostFxSubtitle')}
        </p>
      </div>

      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={resetPostFx}
          disabled={!store.connected}
          class="flex h-7 items-center gap-1 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-2.5 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
        >
          <Icons name="refresh" size={12} />
          <span>{t('displays.postFxResetBtn')}</span>
        </button>
        <button
          type="button"
          role="switch"
          aria-checked={postFx.enabled}
          aria-label={t('displays.postFxEnableAria')}
          onclick={() => patchPostFx({ enabled: !postFx.enabled }, true)}
          class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {postFx.enabled
            ? 'border-[var(--accent)] bg-[var(--accent)]'
            : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
        >
          <span
            class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {postFx.enabled
              ? 'translate-x-4'
              : 'translate-x-0.5'}"
          ></span>
        </button>
      </div>
    </div>

    <!-- Overlay Simulation Layer -->
    <div class="studio-well grid grid-cols-1 gap-3.5 rounded-lg p-3 lg:grid-cols-[1.2fr_1fr_1fr]">
      <div class="flex flex-col gap-1.5">
        <span class="text-[11px] font-medium text-[var(--text-secondary)]">
          {t('displays.overlayLayerLabel')}
        </span>
        <div class="grid grid-cols-3 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-1">
          {#each overlaySimOptions as sim}
            {@const active = overlayLayer.overlay_sim === sim}
            <button
              type="button"
              onclick={() => patchOverlayLayer({ overlay_sim: sim }, true)}
              class="rounded-md px-2 py-1 text-[11px] font-medium whitespace-nowrap transition-colors {active
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {localizedOverlaySim(sim)}
            </button>
          {/each}
        </div>
      </div>

      <div class="flex flex-col gap-1.5 {overlayLayer.overlay_sim === 'none' ? 'opacity-50' : ''}">
        <span class="text-[11px] font-medium text-[var(--text-secondary)]">
          {t('displays.blendModeLabel')}
        </span>
        <div class="grid grid-cols-3 gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-1">
          {#each blendModeOptions as bm}
            {@const active = overlayLayer.blend_mode === bm}
            <button
              type="button"
              disabled={overlayLayer.overlay_sim === 'none'}
              onclick={() => patchOverlayLayer({ blend_mode: bm }, true)}
              class="rounded-md px-2 py-1 text-[11px] font-medium whitespace-nowrap transition-colors disabled:pointer-events-none {active
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {localizedBlendMode(bm)}
            </button>
          {/each}
        </div>
      </div>

      <div class="flex flex-col justify-center {overlayLayer.overlay_sim === 'none' ? 'opacity-50' : ''}">
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.overlayOpacityLabel')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">
            {Math.round(overlayLayer.opacity * 100)}%
          </span>
        </div>
        <input
          type="range"
          min="0"
          max="1"
          step="0.02"
          disabled={overlayLayer.overlay_sim === 'none'}
          value={overlayLayer.opacity}
          onpointerdown={startOverlayDrag}
          onpointerup={endOverlayDrag}
          onpointercancel={endOverlayDrag}
          onblur={endOverlayDrag}
          oninput={(e) =>
            patchOverlayLayer({ opacity: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchOverlayLayer({ opacity: parseFloat(e.currentTarget.value) }, true);
            endOverlayDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.overlayOpacityLabel')}
        />
      </div>

      {#if overlayLayer.overlay_sim !== 'none'}
        <div class="flex flex-wrap items-center gap-2 border-t border-[var(--border-subtle)] pt-2.5 lg:col-span-3">
          <span class="text-[11px] font-medium text-[var(--text-secondary)]">
            {t('displays.overlayTargetLabel')}
          </span>
          <div class="flex flex-wrap gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-panel)] p-1">
            <button
              type="button"
              onclick={() => patchOverlayLayer({ target_monitor: null }, true)}
              class="rounded-md px-2.5 py-1 text-[11px] font-medium whitespace-nowrap transition-colors {(overlayLayer.target_monitor ?? null) === null
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {t('displays.overlayTargetAll')}
            </button>
            {#each store.state?.monitors ?? [] as mon}
              {@const active = overlayLayer.target_monitor === mon.index}
              <button
                type="button"
                onclick={() => patchOverlayLayer({ target_monitor: mon.index }, true)}
                class="rounded-md px-2.5 py-1 font-mono text-[11px] font-medium whitespace-nowrap transition-colors {active
                  ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                  : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
              >
                {t('displays.overlayTargetMonitor', { index: mon.index })}
              </button>
            {/each}
          </div>
        </div>
      {/if}
    </div>

    <!-- Post-FX Sliders -->
    <div class="grid grid-cols-1 gap-x-5 gap-y-3 sm:grid-cols-2 lg:grid-cols-4 {postFx.enabled ? '' : 'opacity-50'}">
      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxBloomStrength')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{Math.round(postFx.bloom_strength * 100)}%</span>
        </div>
        <input
          type="range"
          min="0"
          max="1.5"
          step="0.02"
          disabled={!postFx.enabled}
          value={postFx.bloom_strength}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ bloom_strength: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ bloom_strength: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxBloomStrength')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxBloomThreshold')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{postFx.bloom_threshold.toFixed(2)}</span>
        </div>
        <input
          type="range"
          min="0.1"
          max="1.2"
          step="0.02"
          disabled={!postFx.enabled}
          value={postFx.bloom_threshold}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ bloom_threshold: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ bloom_threshold: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxBloomThreshold')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxChromaticAberration')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{Math.round(postFx.chromatic_aberration * 100)}%</span>
        </div>
        <input
          type="range"
          min="0"
          max="1"
          step="0.02"
          disabled={!postFx.enabled}
          value={postFx.chromatic_aberration}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) =>
            patchPostFx({ chromatic_aberration: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ chromatic_aberration: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxChromaticAberration')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxVignette')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{Math.round(postFx.vignette * 100)}%</span>
        </div>
        <input
          type="range"
          min="0"
          max="1"
          step="0.02"
          disabled={!postFx.enabled}
          value={postFx.vignette}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ vignette: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ vignette: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxVignette')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxFilmGrain')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{Math.round(postFx.film_grain * 100)}%</span>
        </div>
        <input
          type="range"
          min="0"
          max="0.5"
          step="0.01"
          disabled={!postFx.enabled}
          value={postFx.film_grain}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ film_grain: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ film_grain: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxFilmGrain')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxHueShift')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">
            {postFx.hue_shift >= 0 ? '+' : ''}{Math.round(postFx.hue_shift)}°
          </span>
        </div>
        <input
          type="range"
          min="-180"
          max="180"
          step="2"
          disabled={!postFx.enabled}
          value={postFx.hue_shift}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ hue_shift: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ hue_shift: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxHueShift')}
        />
      </div>

      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('displays.fxSaturation')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">{Math.round(postFx.saturation * 100)}%</span>
        </div>
        <input
          type="range"
          min="0"
          max="2"
          step="0.02"
          disabled={!postFx.enabled}
          value={postFx.saturation}
          onpointerdown={startPostFxDrag}
          onpointerup={endPostFxDrag}
          onpointercancel={endPostFxDrag}
          onblur={endPostFxDrag}
          oninput={(e) => patchPostFx({ saturation: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => {
            patchPostFx({ saturation: parseFloat(e.currentTarget.value) }, true);
            endPostFxDrag();
          }}
          class="studio-slider w-full"
          aria-label={t('displays.fxSaturation')}
        />
      </div>
    </div>
  </div>

  <!-- GPU Optimizations (Opt-In) & MP4 Clip Recorder -->
  <div class="studio-panel flex flex-col gap-3 p-4">
    <span class="text-xs font-semibold text-[var(--text-primary)]">
      {t('stage7c.gpuOptimizations')}
    </span>
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
      <div>
        <div class="mb-1 flex items-center justify-between text-[11px]">
          <span class="text-[var(--text-secondary)]">{t('stage7c.renderScale')}</span>
          <span class="font-mono tabular-nums text-[var(--accent)]">
            {Math.round((postFx.render_scale ?? 1.0) * 100)}%
          </span>
        </div>
        <input
          type="range"
          min="0.5"
          max="1.0"
          step="0.05"
          value={postFx.render_scale ?? 1.0}
          oninput={(e) => patchPostFx({ render_scale: parseFloat(e.currentTarget.value) }, false)}
          onchange={(e) => patchPostFx({ render_scale: parseFloat(e.currentTarget.value) }, true)}
          class="studio-slider w-full"
          aria-label={t('stage7c.renderScale')}
        />
      </div>

      <div class="flex flex-col gap-1.5">
        <label class="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
          <input
            type="checkbox"
            checked={postFx.fsr_sharpening ?? false}
            onchange={(e) => patchPostFx({ fsr_sharpening: e.currentTarget.checked }, true)}
          />
          <span>{t('stage7c.fsrSharpening')}</span>
        </label>
        {#if postFx.fsr_sharpening}
          <div class="flex items-center gap-2">
            <input
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={postFx.fsr_sharpness ?? 0.5}
              oninput={(e) => patchPostFx({ fsr_sharpness: parseFloat(e.currentTarget.value) }, false)}
              onchange={(e) => patchPostFx({ fsr_sharpness: parseFloat(e.currentTarget.value) }, true)}
              class="studio-slider w-full"
              aria-label={t('stage7c.fsrSharpness')}
            />
            <span class="font-mono text-[10px] text-[var(--accent)]">
              {Math.round((postFx.fsr_sharpness ?? 0.5) * 100)}%
            </span>
          </div>
        {/if}
      </div>

      <div class="flex flex-col gap-1.5">
        <label class="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
          <input
            type="checkbox"
            checked={postFx.pause_occluded_monitors ?? false}
            onchange={(e) => patchPostFx({ pause_occluded_monitors: e.currentTarget.checked }, true)}
          />
          <span>{t('stage7c.pauseOccludedMonitors')}</span>
        </label>
        <label class="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
          <input
            type="checkbox"
            checked={postFx.half_res_bloom ?? false}
            onchange={(e) => patchPostFx({ half_res_bloom: e.currentTarget.checked }, true)}
          />
          <span>{t('stage7c.halfResBloom')}</span>
        </label>
      </div>

      <div class="flex flex-col gap-1.5">
        <label class="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
          <input
            type="checkbox"
            checked={postFx.eco_idle_enabled ?? false}
            onchange={(e) => patchPostFx({ eco_idle_enabled: e.currentTarget.checked }, true)}
          />
          <span>{t('stage7c.ecoIdleEnabled')}</span>
        </label>
        {#if postFx.eco_idle_enabled}
          <select
            class="h-7 rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 text-[11px] text-[var(--text-primary)]"
            value={postFx.eco_idle_fps ?? 30}
            onchange={(e) => patchPostFx({ eco_idle_fps: parseInt(e.currentTarget.value, 10) }, true)}
            aria-label={t('stage7c.ecoIdleFps')}
          >
            <option value={30}>30 FPS</option>
            <option value={60}>60 FPS</option>
          </select>
        {/if}
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-3 border-t border-[var(--border-subtle)] pt-3">
      <span class="text-[11px] text-[var(--text-secondary)]">{t('stage7c.clipDuration')}</span>
      <select
        id="clip-duration-select"
        class="h-7 rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 text-[11px] text-[var(--text-primary)]"
        value={5}
        aria-label={t('stage7c.clipDuration')}
      >
        <option value={5}>5s</option>
        <option value={10}>10s</option>
        <option value={15}>15s</option>
      </select>
      <button
        type="button"
        disabled={!store.connected || Boolean(store.state?.clip_recording)}
        onclick={() => {
          const el = document.getElementById('clip-duration-select') as HTMLSelectElement | null;
          const dur = el ? parseInt(el.value, 10) : 5;
          void store.recordClip(0, dur);
        }}
        class="h-7 rounded-md bg-[var(--accent)] px-3 text-xs font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-40"
      >
        {store.state?.clip_recording
          ? t('stage7c.recordingClip', {
              pct:
                store.state.clip_recording.total_ms > 0
                  ? Math.min(
                      100,
                      Math.round(
                        (store.state.clip_recording.elapsed_ms /
                          store.state.clip_recording.total_ms) *
                          100
                      )
                    )
                  : 0,
            })
          : t('stage7c.recordClip')}
      </button>
    </div>
  </div>

  <!-- Audio Modulation Matrix -->
  <ModulationMatrix />
</div>
