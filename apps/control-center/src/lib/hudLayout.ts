import type { HudConfig, HudWidgetConfig, MonitorRect } from './types';

export type HudWidgetKey =
  | 'clock'
  | 'now_playing'
  | 'mini_spectrum'
  | 'system_monitor'
  | 'scene_badge'
  | 'brush_controls'
  | 'interactive_toggle'
  | 'mood_wave';

export const HUD_WIDGET_KEYS: HudWidgetKey[] = [
  'clock',
  'now_playing',
  'mini_spectrum',
  'system_monitor',
  'scene_badge',
  'brush_controls',
  'interactive_toggle',
  'mood_wave',
];

export const HUD_WIDGET_GAP_PX = 12;

export interface PixelRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function widgetBaseSize(key: HudWidgetKey, hud: HudConfig): [number, number] {
  switch (key) {
    case 'clock':
      return [460, 150];
    case 'now_playing':
      return hud.now_playing_expanded ? [440, 166] : [440, 104];
    case 'mini_spectrum':
      return [460, 96];
    case 'system_monitor':
      return [320, 104];
    case 'scene_badge':
      return [380, 104];
    case 'brush_controls':
      return [432, 92];
    case 'interactive_toggle':
      return [286, 52];
    case 'mood_wave':
      return [440, 124];
  }
}

export function hudHasInteractiveWidgets(hud: HudConfig): boolean {
  return hud.brush_controls.enabled || (hud.now_playing.enabled && hud.now_playing_expanded);
}

export function hudNeedsTogglePill(hud: HudConfig): boolean {
  return hudHasInteractiveWidgets(hud) || !hud.lock_positions;
}

export function hudWidgetVisibleOnMonitor(
  hud: HudConfig,
  key: HudWidgetKey,
  monitorIndex: number,
  isPrimary: boolean
): boolean {
  const cfg = hud[key];
  const visible = key === 'interactive_toggle' ? cfg.enabled || hudNeedsTogglePill(hud) : cfg.enabled;
  if (!visible) return false;
  return cfg.monitor_index !== null ? cfg.monitor_index === monitorIndex : isPrimary || monitorIndex === 0;
}

function screenMargin(sw: number, sh: number): number {
  return Math.min(18, sw * 0.05, sh * 0.05);
}

export function computeWidgetRectPx(
  screenW: number,
  screenH: number,
  baseW: number,
  baseH: number,
  cfg: HudWidgetConfig
): PixelRect {
  const sw = Math.max(1, screenW);
  const sh = Math.max(1, screenH);
  const scale = Math.max(0.5, Math.min(2.0, cfg.scale));
  const margin = screenMargin(sw, sh);

  const maxW = Math.max(16, sw - margin * 2);
  const maxH = Math.max(16, sh - margin * 2);
  const w = Math.min(baseW * scale, maxW);
  const h = Math.min(baseH * scale, maxH);

  const availX = Math.max(0, sw - w - margin * 2);
  const availY = Math.max(0, sh - h - margin * 2);
  const x = margin + availX * (Math.max(0, Math.min(100, cfg.x_percent)) / 100);
  const y = margin + availY * (Math.max(0, Math.min(100, cfg.y_percent)) / 100);

  return { x, y, w, h };
}

export function computeWidgetRectUv(
  screenW: number,
  screenH: number,
  baseW: number,
  baseH: number,
  cfg: HudWidgetConfig
): [number, number, number, number] {
  const sw = Math.max(1, screenW);
  const sh = Math.max(1, screenH);
  const r = computeWidgetRectPx(screenW, screenH, baseW, baseH, cfg);
  return [r.x / sw, r.y / sh, r.w / sw, r.h / sh];
}

export function pixelPosToPercent(
  screenW: number,
  screenH: number,
  w: number,
  h: number,
  x: number,
  y: number
): [number, number] {
  const sw = Math.max(1, screenW);
  const sh = Math.max(1, screenH);
  const margin = screenMargin(sw, sh);
  const availX = Math.max(0, sw - w - margin * 2);
  const availY = Math.max(0, sh - h - margin * 2);

  const xp = availX > 1e-4 ? Math.max(0, Math.min(100, ((x - margin) / availX) * 100)) : 0;
  const yp = availY > 1e-4 ? Math.max(0, Math.min(100, ((y - margin) / availY) * 100)) : 0;
  return [Math.round(xp * 10) / 10, Math.round(yp * 10) / 10];
}

function overlapsWithGap(a: PixelRect, b: PixelRect, gap: number): boolean {
  return a.x < b.x + b.w + gap && a.x + a.w + gap > b.x && a.y < b.y + b.h + gap && a.y + a.h + gap > b.y;
}

function clampRect(r: PixelRect, minX: number, minY: number, maxX: number, maxY: number): PixelRect {
  return {
    x: Math.max(minX, Math.min(Math.max(minX, maxX - r.w), r.x)),
    y: Math.max(minY, Math.min(Math.max(minY, maxY - r.h), r.y)),
    w: r.w,
    h: r.h,
  };
}

interface PlacedItem {
  key: HudWidgetKey;
  rect: PixelRect;
}

function findNearestFree(
  items: PlacedItem[],
  moverIdx: number,
  obstacle: PixelRect,
  minX: number,
  minY: number,
  maxX: number,
  maxY: number,
  gap: number
): PixelRect {
  const cur = items[moverIdx].rect;
  const candidates: [number, number][] = [
    [cur.x, obstacle.y - gap - cur.h],
    [cur.x, obstacle.y + obstacle.h + gap],
    [obstacle.x - gap - cur.w, cur.y],
    [obstacle.x + obstacle.w + gap, cur.y],
  ];

  let best: { conflicts: number; dist: number; rect: PixelRect } | null = null;
  for (const [cx, cy] of candidates) {
    const cand = clampRect({ x: cx, y: cy, w: cur.w, h: cur.h }, minX, minY, maxX, maxY);
    let conflicts = 0;
    for (let i = 0; i < items.length; i++) {
      if (i !== moverIdx && overlapsWithGap(cand, items[i].rect, gap)) conflicts++;
    }
    const dist = Math.hypot(cand.x - cur.x, cand.y - cur.y);
    if (!best || conflicts < best.conflicts || (conflicts === best.conflicts && dist < best.dist)) {
      best = { conflicts, dist, rect: cand };
    }
  }
  if (best && best.conflicts === 0) return best.rect;

  // Deterministic spiral search fallback.
  const stepX = 36;
  const stepY = 32;
  let bestFreeRect: PixelRect | null = null;
  let bestFreeDist = Number.POSITIVE_INFINITY;
  for (let ring = 1; ring <= 24; ring++) {
    for (let dy = -ring; dy <= ring; dy++) {
      for (let dx = -ring; dx <= ring; dx++) {
        if (Math.abs(dx) !== ring && Math.abs(dy) !== ring) continue;
        const cand = clampRect(
          { x: cur.x + dx * stepX, y: cur.y + dy * stepY, w: cur.w, h: cur.h },
          minX,
          minY,
          maxX,
          maxY
        );
        let hits = false;
        for (let i = 0; i < items.length; i++) {
          if (i !== moverIdx && overlapsWithGap(cand, items[i].rect, gap)) {
            hits = true;
            break;
          }
        }
        if (!hits) {
          const dist = Math.hypot(cand.x - cur.x, cand.y - cur.y);
          if (dist < bestFreeDist) {
            bestFreeDist = dist;
            bestFreeRect = cand;
          }
        }
      }
    }
    if (bestFreeRect !== null) return bestFreeRect;
  }

  return best ? best.rect : cur;
}

/**
 * Pure mirror of Rust `shared_protocol::hud_layout::resolve_hud_overlaps`.
 * Returns a new `HudConfig` with overlapping widgets separated cleanly inside monitor bounds.
 */
export function resolveHudOverlaps(
  hud: HudConfig,
  monitors: MonitorRect[],
  anchor: HudWidgetKey | null = null
): HudConfig {
  const next: HudConfig = {
    ...hud,
    clock: { ...hud.clock },
    now_playing: { ...hud.now_playing },
    mini_spectrum: { ...hud.mini_spectrum },
    system_monitor: { ...hud.system_monitor },
    scene_badge: { ...hud.scene_badge },
    brush_controls: { ...hud.brush_controls },
    interactive_toggle: { ...hud.interactive_toggle },
    mood_wave: { ...hud.mood_wave },
  };
  if (!next.prevent_overlap) return next;

  const monList: MonitorRect[] =
    monitors.length > 0
      ? monitors
      : [{ index: 0, name: 'DEFAULT', x: 0, y: 0, width: 1920, height: 1080, dpi_scale: 1, is_primary: true }];

  for (const mon of monList) {
    const sw = Math.max(1, mon.width);
    const sh = Math.max(1, mon.height);
    const margin = screenMargin(sw, sh);
    const minX = margin;
    const minY = margin;
    const maxX = sw - margin;
    const maxY = sh - margin;

    const placed: PlacedItem[] = [];
    for (const key of HUD_WIDGET_KEYS) {
      if (!hudWidgetVisibleOnMonitor(next, key, mon.index, mon.is_primary)) continue;
      const [bw, bh] = widgetBaseSize(key, next);
      placed.push({ key, rect: computeWidgetRectPx(sw, sh, bw, bh, next[key]) });
    }
    if (placed.length < 2) continue;

    const orig = placed.map((p) => ({ ...p.rect }));
    for (let pass = 0; pass < 32; pass++) {
      let moved = false;
      for (let i = 0; i < placed.length; i++) {
        for (let j = i + 1; j < placed.length; j++) {
          if (!overlapsWithGap(placed[i].rect, placed[j].rect, HUD_WIDGET_GAP_PX)) continue;
          const moverIdx = anchor === placed[j].key ? i : j;
          const obstacleIdx = moverIdx === i ? j : i;
          const cand = findNearestFree(
            placed,
            moverIdx,
            placed[obstacleIdx].rect,
            minX,
            minY,
            maxX,
            maxY,
            HUD_WIDGET_GAP_PX
          );
          if (Math.abs(cand.x - placed[moverIdx].rect.x) > 0.25 || Math.abs(cand.y - placed[moverIdx].rect.y) > 0.25) {
            placed[moverIdx].rect = cand;
            moved = true;
          }
        }
      }
      if (!moved) break;
    }

    for (let idx = 0; idx < placed.length; idx++) {
      const item = placed[idx];
      if (Math.abs(item.rect.x - orig[idx].x) > 0.25 || Math.abs(item.rect.y - orig[idx].y) > 0.25) {
        const [xp, yp] = pixelPosToPercent(sw, sh, item.rect.w, item.rect.h, item.rect.x, item.rect.y);
        next[item.key] = { ...next[item.key], x_percent: xp, y_percent: yp };
      }
    }
  }

  return next;
}
