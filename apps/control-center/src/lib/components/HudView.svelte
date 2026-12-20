<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icons, { type IconName } from './Icons.svelte';
  import {
    computeWidgetRectUv,
    hudNeedsTogglePill,
    hudWidgetVisibleOnMonitor,
    pixelPosToPercent,
    resolveHudOverlaps,
    widgetBaseSize,
    type HudWidgetKey,
  } from '../hudLayout';
  import { t } from '../i18n/index.svelte';
  import type { TranslationKey } from '../i18n/en';
  import { store } from '../store.svelte';
  import { createTrailingThrottle } from '../throttle';
  import type { ClockFormat, HudConfig, HudWidgetConfig, MonitorRect } from '../types';

  type WidgetKey = HudWidgetKey;

  const defaultHud: HudConfig = {
    clock: { enabled: false, monitor_index: null, x_percent: 5, y_percent: 6, scale: 1, opacity: 0.9 },
    clock_format: 'h24',
    now_playing: { enabled: false, monitor_index: null, x_percent: 5, y_percent: 88, scale: 1, opacity: 0.9 },
    now_playing_expanded: false,
    mini_spectrum: { enabled: false, monitor_index: null, x_percent: 50, y_percent: 92, scale: 1, opacity: 0.88 },
    system_monitor: { enabled: false, monitor_index: null, x_percent: 95, y_percent: 6, scale: 1, opacity: 0.88 },
    scene_badge: { enabled: false, monitor_index: null, x_percent: 95, y_percent: 90, scale: 1, opacity: 0.88 },
    brush_controls: { enabled: false, monitor_index: null, x_percent: 50, y_percent: 6, scale: 1, opacity: 0.9 },
    interactive_toggle: { enabled: false, monitor_index: null, x_percent: 96, y_percent: 50, scale: 1, opacity: 0.92 },
    mood_wave: { enabled: false, monitor_index: null, x_percent: 50, y_percent: 78, scale: 1, opacity: 0.9 },
    widgets_interactive: true,
    prevent_overlap: true,
    lock_positions: true,
  };

  let hud = $derived<HudConfig>(store.state?.config.hud ?? defaultHud);
  let monitors = $derived<MonitorRect[]>(store.state?.monitors ?? []);
  let fallbackMonitor: MonitorRect = {
    index: 0,
    name: 'PRIMARY',
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
    dpi_scale: 1,
    is_primary: true,
  };
  let previewMonitorIndex = $state(0);
  let previewMonitor = $derived<MonitorRect>(
    monitors.find((m) => m.index === previewMonitorIndex) ??
      monitors.find((m) => m.is_primary) ??
      monitors[0] ??
      fallbackMonitor
  );
  let previewContainerEl: HTMLDivElement | null = $state(null);
  let activeDragKey = $state<WidgetKey | null>(null);
  let dragGrabOffsetUv = { x: 0, y: 0 };

  let selectedKey = $state<WidgetKey>('clock');
  let selectedWidget = $derived<HudWidgetConfig>(hud[selectedKey]);

  const widgetDefs: {
    key: WidgetKey;
    nameKey: TranslationKey;
    descKey: TranslationKey;
    icon: IconName;
  }[] = [
    {
      key: 'clock',
      nameKey: 'hud.widgetClockName',
      descKey: 'hud.widgetClockDesc',
      icon: 'clock',
    },
    {
      key: 'now_playing',
      nameKey: 'hud.widgetNowPlayingName',
      descKey: 'hud.widgetNowPlayingDesc',
      icon: 'music',
    },
    {
      key: 'mini_spectrum',
      nameKey: 'hud.widgetSpectrumName',
      descKey: 'hud.widgetSpectrumDesc',
      icon: 'radar',
    },
    {
      key: 'mood_wave',
      nameKey: 'hud.widgetMoodWaveName',
      descKey: 'hud.widgetMoodWaveDesc',
      icon: 'wave',
    },
    {
      key: 'system_monitor',
      nameKey: 'hud.widgetSystemName',
      descKey: 'hud.widgetSystemDesc',
      icon: 'cpu',
    },
    {
      key: 'scene_badge',
      nameKey: 'hud.widgetSceneName',
      descKey: 'hud.widgetSceneDesc',
      icon: 'sun',
    },
    {
      key: 'brush_controls',
      nameKey: 'hud.widgetBrushName',
      descKey: 'hud.widgetBrushDesc',
      icon: 'brush',
    },
    {
      key: 'interactive_toggle',
      nameKey: 'hud.widgetInteractiveToggleName',
      descKey: 'hud.widgetInteractiveToggleDesc',
      icon: 'lock',
    },
  ];

  const posPresets: { labelKey: TranslationKey; x: number; y: number }[] = [
    { labelKey: 'hud.presetTopLeft', x: 4, y: 6 },
    { labelKey: 'hud.presetTopCenter', x: 50, y: 6 },
    { labelKey: 'hud.presetTopRight', x: 96, y: 6 },
    { labelKey: 'hud.presetCenter', x: 50, y: 50 },
    { labelKey: 'hud.presetBottomLeft', x: 4, y: 92 },
    { labelKey: 'hud.presetBottomCenter', x: 50, y: 92 },
    { labelKey: 'hud.presetBottomRight', x: 96, y: 92 },
  ];

  let togglePillRequired = $derived(hudNeedsTogglePill(hud));

  let draggingHud = false;
  const hudThrottle = createTrailingThrottle((next: HudConfig) => {
    void store.setHudConfig(next);
  }, 40);

  function startHudDrag() {
    if (!draggingHud) {
      draggingHud = true;
      store.beginEdit('hud');
    }
  }

  function endHudDrag() {
    if (draggingHud) {
      draggingHud = false;
      store.endEdit('hud');
    }
  }

  onDestroy(() => {
    hudThrottle.cancel();
    endHudDrag();
  });

  function buildPatchedHud(
    key: WidgetKey,
    patch: Partial<HudWidgetConfig>,
    anchor: WidgetKey | null = key
  ): HudConfig {
    let next: HudConfig = {
      ...hud,
      [key]: { ...hud[key], ...patch },
    };
    if (hudNeedsTogglePill(next)) {
      next.interactive_toggle = { ...next.interactive_toggle, enabled: true };
    }
    if (next.prevent_overlap) {
      next = resolveHudOverlaps(next, monitors, anchor);
    }
    return next;
  }

  function patchWidget(key: WidgetKey, patch: Partial<HudWidgetConfig>) {
    hudThrottle.flush(buildPatchedHud(key, patch));
  }

  function previewWidget(key: WidgetKey, patch: Partial<HudWidgetConfig>, flush = false) {
    const next = store.previewHudConfig(buildPatchedHud(key, patch));
    if (flush) {
      hudThrottle.flush(next);
    } else {
      hudThrottle.call(next);
    }
  }

  function setClockFormat(fmt: ClockFormat) {
    void store.setHudConfig({ ...hud, clock_format: fmt });
  }

  function setNowPlayingExpanded(expanded: boolean) {
    let next: HudConfig = {
      ...hud,
      now_playing_expanded: expanded,
    };
    if (hudNeedsTogglePill(next)) {
      next.interactive_toggle = { ...next.interactive_toggle, enabled: true };
    }
    if (expanded && next.prevent_overlap) {
      next = resolveHudOverlaps(next, monitors, 'now_playing');
    }
    void store.setHudConfig(next);
  }

  function setWidgetsInteractive(interactive: boolean) {
    void store.setHudConfig({ ...hud, widgets_interactive: interactive });
  }

  function setPreventOverlap(prevent: boolean) {
    let next: HudConfig = { ...hud, prevent_overlap: prevent };
    if (prevent) {
      next = resolveHudOverlaps(next, monitors, selectedKey);
    }
    void store.setHudConfig(next);
  }

  function setLockPositions(locked: boolean) {
    const next: HudConfig = { ...hud, lock_positions: locked };
    if (hudNeedsTogglePill(next)) {
      next.interactive_toggle = { ...next.interactive_toggle, enabled: true };
    }
    void store.setHudConfig(next);
  }

  function handlePreviewPointerDown(e: PointerEvent, key: WidgetKey) {
    if (!previewContainerEl) return;
    e.preventDefault();
    selectedKey = key;
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const containerRect = previewContainerEl.getBoundingClientRect();
    const [bw, bh] = widgetBaseSize(key, hud);
    const uv = computeWidgetRectUv(previewMonitor.width, previewMonitor.height, bw, bh, hud[key]);
    const px = (e.clientX - containerRect.left) / Math.max(1, containerRect.width);
    const py = (e.clientY - containerRect.top) / Math.max(1, containerRect.height);
    dragGrabOffsetUv = { x: px - uv[0], y: py - uv[1] };
    activeDragKey = key;
    startHudDrag();
  }

  function handlePreviewPointerMove(e: PointerEvent, key: WidgetKey) {
    if (activeDragKey !== key || !previewContainerEl) return;
    const containerRect = previewContainerEl.getBoundingClientRect();
    const normX = (e.clientX - containerRect.left) / Math.max(1, containerRect.width) - dragGrabOffsetUv.x;
    const normY = (e.clientY - containerRect.top) / Math.max(1, containerRect.height) - dragGrabOffsetUv.y;
    const [bw, bh] = widgetBaseSize(key, hud);
    const scale = Math.max(0.5, Math.min(2.0, hud[key].scale));
    const sw = Math.max(1, previewMonitor.width);
    const sh = Math.max(1, previewMonitor.height);
    const [xp, yp] = pixelPosToPercent(sw, sh, bw * scale, bh * scale, normX * sw, normY * sh);
    previewWidget(key, { x_percent: xp, y_percent: yp }, false);
  }

  function handlePreviewPointerUp(e: PointerEvent, key: WidgetKey) {
    if (activeDragKey !== key) return;
    const target = e.currentTarget as HTMLElement;
    try {
      target.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    activeDragKey = null;
    hudThrottle.flush(store.previewHudConfig(hud));
    endHudDrag();
  }

  function widgetShortName(key: WidgetKey): string {
    const def = widgetDefs.find((d) => d.key === key);
    return def ? t(def.nameKey) : key;
  }

  let anyVisibleOnPreview = $derived(
    widgetDefs.some((d) =>
      hudWidgetVisibleOnMonitor(hud, d.key, previewMonitor.index, previewMonitor.is_primary)
    )
  );
</script>

<div class="flex h-full flex-col gap-4">
  <div>
    <h1 class="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
      {t('hud.title')}
    </h1>
    <p class="mt-0.5 text-xs text-[var(--text-secondary)]">
      {t('hud.subtitle')}
    </p>
  </div>

  <!-- Global HUD Builder Toggles: Prevent Overlap & Desktop Drag Lock -->
  <div class="grid grid-cols-1 gap-2.5 md:grid-cols-2">
    <div class="studio-panel flex items-center justify-between gap-3 px-3.5 py-2.5">
      <div class="min-w-0">
        <div class="text-xs font-semibold text-[var(--text-primary)]">
          {t('hud.preventOverlapLabel')}
        </div>
        <div class="mt-0.5 text-[10.5px] text-[var(--text-muted)]">
          {t('hud.preventOverlapDesc')}
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={hud.prevent_overlap}
        aria-label={t('hud.preventOverlapLabel')}
        onclick={() => setPreventOverlap(!hud.prevent_overlap)}
        class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {hud.prevent_overlap
          ? 'border-[var(--accent)] bg-[var(--accent)]'
          : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
      >
        <span
          class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {hud.prevent_overlap
            ? 'translate-x-4'
            : 'translate-x-0.5'}"
        ></span>
      </button>
    </div>

    <div class="studio-panel flex items-center justify-between gap-3 px-3.5 py-2.5">
      <div class="min-w-0">
        <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
          <Icons name={hud.lock_positions ? 'lock' : 'unlock'} size={13} class="text-[var(--accent)]" />
          <span>{t('hud.lockPositionsLabel')}</span>
        </div>
        <div class="mt-0.5 text-[10.5px] text-[var(--text-muted)]">
          {t('hud.lockPositionsDesc')}
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={hud.lock_positions}
        aria-label={t('hud.lockPositionsLabel')}
        onclick={() => setLockPositions(!hud.lock_positions)}
        class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {hud.lock_positions
          ? 'border-[var(--accent)] bg-[var(--accent)]'
          : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
      >
        <span
          class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {hud.lock_positions
            ? 'translate-x-4'
            : 'translate-x-0.5'}"
        ></span>
      </button>
    </div>
  </div>

  <div class="grid grid-cols-1 gap-4 lg:grid-cols-[0.95fr_1.05fr]">
    <!-- Left column: 4 widget toggles -->
    <div class="flex flex-col gap-2.5">
      {#each widgetDefs as def}
        {@const cfg = hud[def.key]}
        {@const active = selectedKey === def.key}
        <div
          class="studio-panel flex items-center justify-between gap-3 p-3.5 transition-colors {active
            ? 'border-[var(--accent)] bg-[var(--bg-active)]'
            : 'hover:border-[var(--border-strong)]'}"
        >
          <button
            type="button"
            onclick={() => (selectedKey = def.key)}
            class="flex min-w-0 flex-1 items-start gap-3 text-left"
          >
            <span
              class="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border {cfg.enabled
                ? 'border-[var(--accent)]/40 bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-muted)]'}"
            >
              <Icons name={def.icon} size={16} />
            </span>
            <div class="min-w-0">
              <div class="flex flex-wrap items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                <span>{t(def.nameKey)}</span>
                {#if def.key === 'interactive_toggle' && togglePillRequired}
                  <span
                    class="rounded bg-[var(--accent-soft)] px-1.5 py-0.5 text-[9px] font-semibold tracking-wider text-[var(--accent)]"
                    title={t('hud.mandatoryTooltip')}
                  >
                    {t('hud.mandatoryBadge')}
                  </span>
                {/if}
              </div>
              <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">{t(def.descKey)}</div>
            </div>
          </button>

          <button
            type="button"
            role="switch"
            aria-checked={cfg.enabled || (def.key === 'interactive_toggle' && togglePillRequired)}
            aria-label={t('hud.toggleAria', { name: t(def.nameKey) })}
            disabled={def.key === 'interactive_toggle' && togglePillRequired}
            title={def.key === 'interactive_toggle' && togglePillRequired
              ? t('hud.mandatoryTooltip')
              : undefined}
            onclick={() => {
              selectedKey = def.key;
              if (def.key === 'interactive_toggle' && togglePillRequired) return;
              patchWidget(def.key, { enabled: !cfg.enabled });
            }}
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-65 {cfg.enabled ||
            (def.key === 'interactive_toggle' && togglePillRequired)
              ? 'border-[var(--accent)] bg-[var(--accent)]'
              : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
          >
            <span
              class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {cfg.enabled ||
              (def.key === 'interactive_toggle' && togglePillRequired)
                ? 'translate-x-4'
                : 'translate-x-0.5'}"
            ></span>
          </button>
        </div>
      {/each}

      <!-- Interactive Proportional Miniature Layout Preview -->
      <div class="studio-panel flex flex-col gap-2 p-3.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <span class="text-xs font-semibold text-[var(--text-primary)]">
              {t('hud.previewTitle')}
            </span>
            <p class="text-[10px] text-[var(--text-muted)]">{t('hud.previewDragHint')}</p>
          </div>
          {#if monitors.length > 1}
            <div class="flex items-center gap-1">
              {#each monitors as mon}
                <button
                  type="button"
                  onclick={() => (previewMonitorIndex = mon.index)}
                  class="rounded border px-1.5 py-0.5 text-[10px] font-medium transition-colors {previewMonitor.index ===
                  mon.index
                    ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
                    : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)]'}"
                >
                  #{mon.index}
                </button>
              {/each}
            </div>
          {/if}
        </div>
        <div
          bind:this={previewContainerEl}
          class="studio-well relative w-full touch-none overflow-hidden select-none"
          style="aspect-ratio: {previewMonitor.width} / {previewMonitor.height};"
        >
          {#if !anyVisibleOnPreview}
            <div class="flex h-full w-full items-center justify-center p-4 text-center text-[11px] text-[var(--text-muted)]">
              {t('hud.previewEmpty')}
            </div>
          {:else}
            {#each widgetDefs as def (def.key)}
              {#if hudWidgetVisibleOnMonitor(hud, def.key, previewMonitor.index, previewMonitor.is_primary)}
                {@const cfg = hud[def.key]}
                {@const [bw, bh] = widgetBaseSize(def.key, hud)}
                {@const uv = computeWidgetRectUv(previewMonitor.width, previewMonitor.height, bw, bh, cfg)}
                {@const isDragging = activeDragKey === def.key}
                <button
                  type="button"
                  onpointerdown={(e) => handlePreviewPointerDown(e, def.key)}
                  onpointermove={(e) => handlePreviewPointerMove(e, def.key)}
                  onpointerup={(e) => handlePreviewPointerUp(e, def.key)}
                  onpointercancel={(e) => handlePreviewPointerUp(e, def.key)}
                  class="absolute flex items-center justify-center overflow-hidden rounded border px-1 text-center text-[9px] leading-tight font-semibold backdrop-blur-sm {isDragging
                    ? 'z-20 cursor-grabbing border-[var(--accent)] bg-[var(--accent)]/35 text-[var(--text-primary)] shadow-lg'
                    : selectedKey === def.key
                      ? 'z-10 cursor-grab border-[var(--accent)] bg-[var(--accent)]/25 text-[var(--text-primary)] transition-[left,top,width,height] duration-150 ease-out'
                      : 'cursor-grab border-white/25 bg-black/55 text-[var(--text-secondary)] transition-[left,top,width,height] duration-150 ease-out hover:border-white/45'}"
                  style="left: {uv[0] * 100}%; top: {uv[1] * 100}%; width: {uv[2] * 100}%; height: {uv[3] * 100}%; opacity: {cfg.opacity};"
                >
                  <span class="truncate">{t(def.nameKey)}</span>
                </button>
              {/if}
            {/each}
          {/if}
        </div>
      </div>
    </div>

    <!-- Right column: Selected Widget Inspector -->
    <div class="studio-panel flex flex-col gap-4 p-4">
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-semibold text-[var(--text-primary)]">
          {widgetShortName(selectedKey)}
        </h2>
        <span
          class="rounded-full border px-2 py-0.5 text-[10px] font-semibold {selectedWidget.enabled
            ? 'border-[var(--ok)]/40 bg-[var(--ok)]/15 text-[var(--ok)]'
            : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-muted)]'}"
        >
          {selectedWidget.enabled ? t('common.active') : t('common.offline')}
        </span>
      </div>

      <!-- Monitor Selector -->
      <div class="flex flex-col gap-1.5">
        <span class="text-[11px] font-medium text-[var(--text-secondary)]">
          {t('hud.monitorLabel')}
        </span>
        <div class="flex flex-wrap gap-1.5">
          <button
            type="button"
            onclick={() => patchWidget(selectedKey, { monitor_index: null })}
            class="rounded-md border px-2.5 py-1 text-[11px] font-medium transition-colors {selectedWidget.monitor_index ===
            null
              ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
              : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]'}"
          >
            {t('hud.monitorPrimary')}
          </button>
          {#each monitors as mon}
            <button
              type="button"
              onclick={() => patchWidget(selectedKey, { monitor_index: mon.index })}
              class="rounded-md border px-2.5 py-1 text-[11px] font-medium transition-colors {selectedWidget.monitor_index ===
              mon.index
                ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]'}"
            >
              {t('hud.monitorIndex', { index: mon.index })}
            </button>
          {/each}
        </div>
      </div>

      <!-- Expanded Now Playing toggle (only for Now Playing widget) -->
      {#if selectedKey === 'now_playing'}
        <div class="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-[var(--text-primary)]">
              {t('hud.nowPlayingExpandedLabel')}
            </div>
            <div class="mt-0.5 text-[10.5px] text-[var(--text-muted)]">
              {t('hud.nowPlayingExpandedDesc')}
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={hud.now_playing_expanded}
            aria-label={t('hud.nowPlayingExpandedLabel')}
            onclick={() => setNowPlayingExpanded(!hud.now_playing_expanded)}
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {hud.now_playing_expanded
              ? 'border-[var(--accent)] bg-[var(--accent)]'
              : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
          >
            <span
              class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {hud.now_playing_expanded
                ? 'translate-x-4'
                : 'translate-x-0.5'}"
            ></span>
          </button>
        </div>
      {/if}

      <!-- Master Interactive Toggle switch -->
      {#if selectedKey === 'interactive_toggle'}
        <div class="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2.5">
          <div class="min-w-0">
            <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
              <Icons name={hud.widgets_interactive ? 'unlock' : 'lock'} size={13} class="text-[var(--accent)]" />
              <span>{t('hud.widgetsInteractiveLabel')}</span>
            </div>
            <div class="mt-0.5 text-[10.5px] text-[var(--text-muted)]">
              {t('hud.widgetsInteractiveDesc')}
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={hud.widgets_interactive}
            aria-label={t('hud.widgetsInteractiveLabel')}
            onclick={() => setWidgetsInteractive(!hud.widgets_interactive)}
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {hud.widgets_interactive
              ? 'border-[var(--accent)] bg-[var(--accent)]'
              : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
          >
            <span
              class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {hud.widgets_interactive
                ? 'translate-x-4'
                : 'translate-x-0.5'}"
            ></span>
          </button>
        </div>
      {/if}

      <!-- Clock format toggle (only for Clock widget) -->
      {#if selectedKey === 'clock'}
        <div class="flex flex-col gap-1.5">
          <span class="text-[11px] font-medium text-[var(--text-secondary)]">
            {t('hud.clockFormatLabel')}
          </span>
          <div class="grid grid-cols-2 gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
            <button
              type="button"
              onclick={() => setClockFormat('h24')}
              class="rounded-md py-1.5 text-[11px] font-medium transition-colors {hud.clock_format === 'h24'
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {t('hud.clockFormat24h')}
            </button>
            <button
              type="button"
              onclick={() => setClockFormat('h12')}
              class="rounded-md py-1.5 text-[11px] font-medium transition-colors {hud.clock_format === 'h12'
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {t('hud.clockFormat12h')}
            </button>
          </div>
        </div>
      {/if}

      <!-- Position Presets -->
      <div class="flex flex-col gap-1.5">
        <span class="text-[11px] font-medium text-[var(--text-secondary)]">
          {t('hud.presetsLabel')}
        </span>
        <div class="grid grid-cols-2 gap-1.5 sm:grid-cols-4">
          {#each posPresets as p}
            <button
              type="button"
              onclick={() => patchWidget(selectedKey, { x_percent: p.x, y_percent: p.y })}
              class="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-1.5 text-[10.5px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              {t(p.labelKey)}
            </button>
          {/each}
        </div>
      </div>

      <!-- Fine Sliders -->
      <div class="flex flex-col gap-3 pt-1">
        <div>
          <div class="mb-1 flex items-center justify-between text-xs">
            <span class="text-[var(--text-secondary)]">{t('hud.offsetXLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">
              {Math.round(selectedWidget.x_percent)}%
            </span>
          </div>
          <input
            type="range"
            min="0"
            max="100"
            step="1"
            value={selectedWidget.x_percent}
            onpointerdown={startHudDrag}
            onpointerup={endHudDrag}
            onpointercancel={endHudDrag}
            onblur={endHudDrag}
            oninput={(e) =>
              previewWidget(selectedKey, { x_percent: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              previewWidget(selectedKey, { x_percent: parseFloat(e.currentTarget.value) }, true);
              endHudDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('hud.offsetXLabel')}
          />
        </div>

        <div>
          <div class="mb-1 flex items-center justify-between text-xs">
            <span class="text-[var(--text-secondary)]">{t('hud.offsetYLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">
              {Math.round(selectedWidget.y_percent)}%
            </span>
          </div>
          <input
            type="range"
            min="0"
            max="100"
            step="1"
            value={selectedWidget.y_percent}
            onpointerdown={startHudDrag}
            onpointerup={endHudDrag}
            onpointercancel={endHudDrag}
            onblur={endHudDrag}
            oninput={(e) =>
              previewWidget(selectedKey, { y_percent: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              previewWidget(selectedKey, { y_percent: parseFloat(e.currentTarget.value) }, true);
              endHudDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('hud.offsetYLabel')}
          />
        </div>

        <div>
          <div class="mb-1 flex items-center justify-between text-xs">
            <span class="text-[var(--text-secondary)]">{t('hud.scaleLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">
              {selectedWidget.scale.toFixed(2)}×
            </span>
          </div>
          <input
            type="range"
            min="0.5"
            max="2.0"
            step="0.05"
            value={selectedWidget.scale}
            onpointerdown={startHudDrag}
            onpointerup={endHudDrag}
            onpointercancel={endHudDrag}
            onblur={endHudDrag}
            oninput={(e) =>
              previewWidget(selectedKey, { scale: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              previewWidget(selectedKey, { scale: parseFloat(e.currentTarget.value) }, true);
              endHudDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('hud.scaleLabel')}
          />
        </div>

        <div>
          <div class="mb-1 flex items-center justify-between text-xs">
            <span class="text-[var(--text-secondary)]">{t('hud.opacityLabel')}</span>
            <span class="font-mono tabular-nums text-[var(--accent)]">
              {Math.round(selectedWidget.opacity * 100)}%
            </span>
          </div>
          <input
            type="range"
            min="0.15"
            max="1.0"
            step="0.05"
            value={selectedWidget.opacity}
            onpointerdown={startHudDrag}
            onpointerup={endHudDrag}
            onpointercancel={endHudDrag}
            onblur={endHudDrag}
            oninput={(e) =>
              previewWidget(selectedKey, { opacity: parseFloat(e.currentTarget.value) }, false)}
            onchange={(e) => {
              previewWidget(selectedKey, { opacity: parseFloat(e.currentTarget.value) }, true);
              endHudDrag();
            }}
            class="studio-slider w-full"
            aria-label={t('hud.opacityLabel')}
          />
        </div>
      </div>
    </div>
  </div>
</div>
