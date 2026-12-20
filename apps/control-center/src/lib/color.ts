import type { RgbaColor } from './types';

function clamp01(v: number): number {
  return Math.max(0, Math.min(1, v));
}

export function rgbaToHex(c: RgbaColor): string {
  const r = Math.round(clamp01(c[0]) * 255)
    .toString(16)
    .padStart(2, '0');
  const g = Math.round(clamp01(c[1]) * 255)
    .toString(16)
    .padStart(2, '0');
  const b = Math.round(clamp01(c[2]) * 255)
    .toString(16)
    .padStart(2, '0');
  return `#${r}${g}${b}`;
}

export function rgbaToCss(c: RgbaColor, alpha = c[3]): string {
  const r = Math.round(clamp01(c[0]) * 255);
  const g = Math.round(clamp01(c[1]) * 255);
  const b = Math.round(clamp01(c[2]) * 255);
  return `rgba(${r}, ${g}, ${b}, ${clamp01(alpha).toFixed(3)})`;
}

export function hexToRgba(hex: string): RgbaColor {
  const clean = hex.replace('#', '').trim();
  if (clean.length !== 6) {
    return [0.1, 0.7, 0.65, 1.0];
  }
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  return [
    Number.isFinite(r) ? r : 0.1,
    Number.isFinite(g) ? g : 0.7,
    Number.isFinite(b) ? b : 0.65,
    1.0,
  ];
}

export function paletteGradientCss(palette: [RgbaColor, RgbaColor, RgbaColor, RgbaColor]): string {
  return `linear-gradient(135deg, ${rgbaToCss(palette[0], 1)} 0%, ${rgbaToCss(palette[1], 1)} 38%, ${rgbaToCss(palette[2], 1)} 72%, ${rgbaToCss(palette[3], 1)} 100%)`;
}

export type CuratedPaletteId =
  | 'boreal_emerald'
  | 'abyssal_cyan'
  | 'solar_amber'
  | 'nordic_slate';

export interface CuratedPalette {
  id: CuratedPaletteId;
  colors: [RgbaColor, RgbaColor, RgbaColor, RgbaColor];
}

export const CURATED_PALETTES: CuratedPalette[] = [
  {
    id: 'boreal_emerald',
    colors: [
      [0.015, 0.03, 0.075, 1.0],
      [0.06, 0.62, 0.56, 1.0],
      [0.2, 0.92, 0.64, 1.0],
      [0.54, 0.34, 0.94, 1.0],
    ],
  },
  {
    id: 'abyssal_cyan',
    colors: [
      [0.01, 0.018, 0.05, 1.0],
      [0.07, 0.32, 0.78, 1.0],
      [0.14, 0.82, 0.95, 1.0],
      [0.72, 0.26, 0.88, 1.0],
    ],
  },
  {
    id: 'solar_amber',
    colors: [
      [0.05, 0.025, 0.04, 1.0],
      [0.72, 0.3, 0.22, 1.0],
      [0.95, 0.64, 0.28, 1.0],
      [0.58, 0.24, 0.56, 1.0],
    ],
  },
  {
    id: 'nordic_slate',
    colors: [
      [0.03, 0.045, 0.07, 1.0],
      [0.18, 0.34, 0.52, 1.0],
      [0.44, 0.74, 0.88, 1.0],
      [0.82, 0.88, 0.96, 1.0],
    ],
  },
];
