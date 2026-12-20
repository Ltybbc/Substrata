<script lang="ts">
  import { paletteGradientCss } from '../color';
  import { localizedShaderShortName, t } from '../i18n/index.svelte';
  import type {
    CustomShaderMeta,
    MonitorMode,
    MonitorRect,
    MonitorShaderOverride,
    ShaderParams,
    VideoSceneConfig,
    VisualSceneKind,
  } from '../types';

  let {
    monitors,
    mode,
    linkedPair,
    selectedMonitorIndex,
    defaultParams,
    defaultSceneKind,
    defaultVideo,
    perMonitorShaders,
    customShaders = [],
    onSelectMonitor,
  }: {
    monitors: MonitorRect[];
    mode: MonitorMode;
    linkedPair: boolean;
    selectedMonitorIndex: number;
    defaultParams: ShaderParams;
    defaultSceneKind: VisualSceneKind;
    defaultVideo: VideoSceneConfig | null;
    perMonitorShaders: Record<string, MonitorShaderOverride>;
    customShaders?: CustomShaderMeta[];
    onSelectMonitor: (idx: number) => void;
  } = $props();

  let perMonitorMode = $derived(mode === 'independent' || mode === 'linked_pair');

  let bounds = $derived.by(() => {
    if (monitors.length === 0) {
      return { minX: 0, minY: 0, width: 1920, height: 1080 };
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const m of monitors) {
      minX = Math.min(minX, m.x);
      minY = Math.min(minY, m.y);
      maxX = Math.max(maxX, m.x + m.width);
      maxY = Math.max(maxY, m.y + m.height);
    }
    return {
      minX,
      minY,
      width: Math.max(1, maxX - minX),
      height: Math.max(1, maxY - minY),
    };
  });

  const VIEW_W = 640;
  const VIEW_H = 220;
  const PAD = 22;

  let scale = $derived(
    Math.min((VIEW_W - PAD * 2) / bounds.width, (VIEW_H - PAD * 2) / bounds.height)
  );
  let offsetX = $derived((VIEW_W - bounds.width * scale) / 2);
  let offsetY = $derived((VIEW_H - bounds.height * scale) / 2);

  function monitorPalette(idx: number): ShaderParams['palette'] {
    if (perMonitorMode) {
      const ov = perMonitorShaders[String(idx)];
      if (ov) return ov.params.palette;
    }
    return defaultParams.palette;
  }

  function monitorIsVideo(idx: number): boolean {
    if (perMonitorMode) {
      const ov = perMonitorShaders[String(idx)];
      if (ov) return ov.scene_kind === 'video' && Boolean(ov.video?.path);
    }
    return defaultSceneKind === 'video' && Boolean(defaultVideo?.path);
  }

  function monitorSceneLabel(idx: number): string {
    if (perMonitorMode) {
      const ov = perMonitorShaders[String(idx)];
      if (ov) {
        if (ov.scene_kind === 'video' && ov.video?.path) {
          const base = ov.video.path.split(/[\\/]/).pop() ?? ov.video.path;
          return `${t('displays.videoBadge')}: ${base}`;
        }
        return localizedShaderShortName(ov.shader, customShaders);
      }
    }
    if (defaultSceneKind === 'video' && defaultVideo?.path) {
      const base = defaultVideo.path.split(/[\\/]/).pop() ?? defaultVideo.path;
      return `${t('displays.videoBadge')}: ${base}`;
    }
    return t('displays.sharedScene');
  }
</script>

<div class="studio-well relative flex h-56 w-full items-center justify-center overflow-hidden p-3">
  {#if monitors.length === 0}
    <span class="text-xs text-[var(--text-muted)]">{t('displays.noMonitorsDetected')}</span>
  {:else}
    <div class="relative h-full w-full">
      {#each monitors as mon (mon.index)}
        {@const leftPx = offsetX + (mon.x - bounds.minX) * scale}
        {@const topPx = offsetY + (mon.y - bounds.minY) * scale}
        {@const widthPx = Math.max(48, mon.width * scale)}
        {@const heightPx = Math.max(36, mon.height * scale)}
        {@const isSelected = perMonitorMode && mon.index === selectedMonitorIndex}
        {@const palette = monitorPalette(mon.index)}
        {@const isVid = monitorIsVideo(mon.index)}
        <button
          type="button"
          onclick={() => onSelectMonitor(mon.index)}
          style="
            left: {(leftPx / VIEW_W) * 100}%;
            top: {(topPx / VIEW_H) * 100}%;
            width: {(widthPx / VIEW_W) * 100}%;
            height: {(heightPx / VIEW_H) * 100}%;
            background: {isVid ? 'linear-gradient(135deg, #111827, #1f2937 55%, #0f172a)' : paletteGradientCss(palette)};
          "
          class="group absolute flex flex-col justify-between overflow-hidden rounded-lg border-2 p-2 text-left transition-all duration-150 {isSelected
            ? 'z-10 border-[var(--accent)] shadow-[0_0_0_3px_var(--accent-soft)]'
            : 'border-white/20 hover:border-white/45'}"
        >
          <div class="flex items-center justify-between gap-1">
            <span class="rounded bg-black/55 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white backdrop-blur-sm">
              #{mon.index} {mon.is_primary ? t('displays.primaryBadge') : ''}
            </span>
            <div class="flex items-center gap-1">
              {#if isVid}
                <span class="rounded bg-black/65 px-1.5 py-0.5 text-[9.5px] font-semibold text-[var(--warn)] backdrop-blur-sm">
                  {t('displays.videoBadge')}
                </span>
              {/if}
              {#if linkedPair}
                <span class="rounded bg-black/55 px-1.5 py-0.5 text-[9.5px] font-medium text-[var(--accent)] backdrop-blur-sm">
                  {t('displays.linkedBadge')}
                </span>
              {/if}
            </div>
          </div>

          <div class="rounded bg-black/55 px-2 py-1 backdrop-blur-sm">
            <div class="truncate text-[11px] font-semibold text-white">
              {mon.name.replace(/^\\\\\.\\/, '')}
            </div>
            <div class="flex items-center justify-between font-mono text-[9.5px] tabular-nums text-white/80">
              <span>{mon.width}×{mon.height} ({mon.x},{mon.y})</span>
              <span>{Math.round(mon.dpi_scale * 100)}%</span>
            </div>
            {#if perMonitorMode || isVid}
              <div class="mt-0.5 truncate text-[9.5px] text-[var(--accent)]">
                {monitorSceneLabel(mon.index)}
              </div>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  {/if}
</div>
