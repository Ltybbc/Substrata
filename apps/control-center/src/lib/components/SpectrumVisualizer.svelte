<script lang="ts">
  import { t } from '../i18n/index.svelte';
  import { store } from '../store.svelte';
  import type { TelemetryFrame } from '../types';

  let { telemetry }: { telemetry: TelemetryFrame } = $props();
  let canvas: HTMLCanvasElement | null = $state(null);

  // Non-reactive snapshot reference updated from props so the rAF loop never triggers layout reads
  // or style recalculations on every telemetry packet.
  let latestTelemetry: TelemetryFrame | null = null;
  let lastPaintedTs = -1;
  let needsRedraw = true;
  let gradientDirty = true;
  let cachedAccent = '#2dd4bf';
  let cachedWarn = '#f59e0b';
  let cachedGradient: CanvasGradient | null = null;
  let cssWidth = 0;
  let cssHeight = 0;
  let currentDpr = 1;

  $effect(() => {
    latestTelemetry = telemetry;
    needsRedraw = true;
  });

  // Refresh cached CSS theme colors only when the user changes theme.
  $effect(() => {
    const _theme = store.theme;
    if (typeof document !== 'undefined') {
      const styles = getComputedStyle(document.documentElement);
      cachedAccent = styles.getPropertyValue('--accent').trim() || '#2dd4bf';
      cachedWarn = styles.getPropertyValue('--warn').trim() || '#f59e0b';
      gradientDirty = true;
      needsRedraw = true;
    }
  });

  $effect(() => {
    const el = canvas;
    if (!el) return;
    const ctx = el.getContext('2d');
    if (!ctx) return;

    const updateSize = (width: number, height: number) => {
      if (width <= 0 || height <= 0) return;
      const dpr = window.devicePixelRatio || 1;
      cssWidth = width;
      cssHeight = height;
      currentDpr = dpr;
      const backingW = Math.round(width * dpr);
      const backingH = Math.round(height * dpr);
      if (el.width !== backingW || el.height !== backingH) {
        el.width = backingW;
        el.height = backingH;
      }
      gradientDirty = true;
      needsRedraw = true;
    };

    const rect = el.getBoundingClientRect();
    updateSize(rect.width, rect.height);

    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const cr = entry.contentRect;
        updateSize(cr.width, cr.height);
      }
    });
    observer.observe(el);

    let rafId = 0;
    const render = () => {
      rafId = requestAnimationFrame(render);
      if (document.hidden || cssWidth <= 0 || cssHeight <= 0 || !latestTelemetry) {
        return;
      }
      if (!needsRedraw && latestTelemetry.timestamp_us === lastPaintedTs) {
        return;
      }
      needsRedraw = false;
      lastPaintedTs = latestTelemetry.timestamp_us;

      if (gradientDirty || cachedGradient === null) {
        const grad = ctx.createLinearGradient(0, cssHeight, 0, 0);
        grad.addColorStop(0, cachedAccent);
        grad.addColorStop(0.75, cachedAccent);
        grad.addColorStop(1, cachedWarn);
        cachedGradient = grad;
        gradientDirty = false;
      }

      ctx.setTransform(currentDpr, 0, 0, currentDpr, 0, 0);
      ctx.clearRect(0, 0, cssWidth, cssHeight);

      const bands = latestTelemetry.spectrum;
      const count = bands.length || 64;
      const gap = 2;
      const barW = Math.max(2, (cssWidth - gap * (count - 1)) / count);
      const muted = latestTelemetry.master_muted;

      ctx.fillStyle = cachedGradient;

      for (let i = 0; i < count; i++) {
        const raw = muted ? 0 : (bands[i] ?? 0);
        const norm = Math.max(0.03, Math.min(1, raw));
        const barH = Math.max(2, norm * (cssHeight - 4));
        const x = i * (barW + gap);
        const y = cssHeight - barH;
        ctx.globalAlpha = muted ? 0.2 : 0.35 + norm * 0.65;
        ctx.beginPath();
        ctx.roundRect(x, y, barW, barH, 1.5);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    };

    rafId = requestAnimationFrame(render);

    return () => {
      cancelAnimationFrame(rafId);
      observer.disconnect();
    };
  });
</script>

<div class="studio-panel flex flex-col gap-2.5 p-3.5">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="flex items-center gap-2">
      <span class="text-xs font-semibold text-[var(--text-primary)]">
        {t('soundscape.spectrumTitle')}
      </span>
      <span
        class="rounded-full border px-2 py-0.5 text-[10px] font-semibold tracking-wide {telemetry.active_source_loopback
          ? 'border-[var(--accent)]/40 bg-[var(--accent-soft)] text-[var(--accent)]'
          : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-muted)]'}"
      >
        {telemetry.active_source_loopback
          ? t('soundscape.sourceBadgeSystem')
          : t('soundscape.sourceBadgeAmbient')}
      </span>
    </div>
    <div class="flex items-center gap-3 font-mono text-[10.5px] tabular-nums text-[var(--text-secondary)]">
      <span>{t('soundscape.bandBass')} {Math.round(telemetry.bass * 100)}%</span>
      <span>{t('soundscape.bandMid')} {Math.round(telemetry.mid * 100)}%</span>
      <span>{t('soundscape.bandHigh')} {Math.round(telemetry.high * 100)}%</span>
    </div>
  </div>

  <div class="studio-well relative h-20 w-full overflow-hidden px-2.5 py-2">
    <canvas bind:this={canvas} class="h-full w-full"></canvas>
  </div>
</div>
