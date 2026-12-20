import type { CuratedPaletteId } from '../color';
import type {
  AmbienceEnvironment,
  AppLocale,
  CanvasBrushMode,
  CustomShaderMeta,
  LayerBlendMode,
  ModSource,
  ModTarget,
  MonitorMode,
  OverlaySimKind,
  PadChord,
  RainIntensity,
  ShaderId,
  TimeOfDayMode,
  VideoScaleMode,
  WeatherCondition,
} from '../types';
import { en, type TranslationKey, type TranslationSchema } from './en';
import { ru } from './ru';

const LOCALE_STORAGE_KEY = 'substrata.controlCenter.locale';

const DICTIONARIES: Record<AppLocale, TranslationSchema> = {
  en,
  ru,
};

function detectInitialLocale(): AppLocale {
  try {
    const saved = localStorage.getItem(LOCALE_STORAGE_KEY);
    if (saved === 'en' || saved === 'ru') {
      return saved;
    }
  } catch {
    // ignore storage errors
  }
  if (typeof navigator !== 'undefined' && navigator.language.toLowerCase().startsWith('ru')) {
    return 'ru';
  }
  return 'en';
}

const initialLocale = detectInitialLocale();
let currentLocale = $state<AppLocale>(initialLocale);

function applyDocumentLocale(locale: AppLocale): void {
  if (typeof document !== 'undefined') {
    document.documentElement.lang = locale;
    document.title = DICTIONARIES[locale].common.windowTitle;
  }
}

applyDocumentLocale(initialLocale);

export function getLocale(): AppLocale {
  return currentLocale;
}

export function setLocaleState(next: AppLocale): void {
  currentLocale = next;
  try {
    localStorage.setItem(LOCALE_STORAGE_KEY, next);
  } catch {
    // ignore storage errors
  }
  applyDocumentLocale(next);
}

function lookup(dict: TranslationSchema, key: TranslationKey): string {
  const parts = key.split('.');
  let node: unknown = dict;
  for (const part of parts) {
    if (node && typeof node === 'object' && part in node) {
      node = (node as Record<string, unknown>)[part];
    } else {
      return key;
    }
  }
  return typeof node === 'string' ? node : key;
}

export function t(key: TranslationKey, params?: Record<string, string | number>): string {
  let template = lookup(DICTIONARIES[currentLocale], key);
  if (!params) return template;
  for (const [paramKey, paramValue] of Object.entries(params)) {
    template = template.replaceAll(`{${paramKey}}`, String(paramValue));
  }
  return template;
}

function selectPluralForm(
  count: number,
  oneKey: TranslationKey,
  fewKey: TranslationKey,
  manyKey: TranslationKey
): string {
  const abs = Math.abs(count);
  if (currentLocale === 'en') {
    return t(abs === 1 ? oneKey : manyKey, { count });
  }
  const mod10 = abs % 10;
  const mod100 = abs % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return t(oneKey, { count });
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return t(fewKey, { count });
  }
  return t(manyKey, { count });
}

export function formatSnapshotSaved(count: number): string {
  return selectPluralForm(
    count,
    'toasts.snapshotSavedOne',
    'toasts.snapshotSavedFew',
    'toasts.snapshotSavedMany'
  );
}

export function formatDisplayCount(count: number): string {
  return selectPluralForm(
    count,
    'displays.displayCountOne',
    'displays.displayCountFew',
    'displays.displayCountMany'
  );
}

export function localizedPresetName(id: string, fallbackName: string): string {
  switch (id) {
    case 'night-rain-aurora':
      return t('atmospheres.presetNightRainAurora');
    case 'deep-space-wind':
      return t('atmospheres.presetDeepSpaceWind');
    case 'warm-drift':
      return t('atmospheres.presetWarmDrift');
    default:
      return fallbackName;
  }
}

function prettifyShaderSlug(slug: string): string {
  return slug
    .split(/[_-]+/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ');
}

export function localizedShaderName(
  shader: ShaderId,
  customShaders: CustomShaderMeta[] = []
): string {
  switch (shader) {
    case 'aurora_flow':
      return t('atmospheres.shaderAuroraFlow');
    case 'bioluminescent_field':
      return t('atmospheres.shaderBioluminescentField');
    case 'physarum':
      return t('atmospheres.shaderPhysarum');
    case 'particle_vortex':
      return t('atmospheres.shaderParticleVortex');
    default: {
      const slug = shader.startsWith('custom:') ? shader.slice('custom:'.length) : shader;
      const meta = customShaders.find((s) => s.slug === slug);
      return meta?.name ?? prettifyShaderSlug(slug);
    }
  }
}

export function localizedShaderShortName(
  shader: ShaderId,
  customShaders: CustomShaderMeta[] = []
): string {
  switch (shader) {
    case 'aurora_flow':
      return t('displays.shaderAuroraShort');
    case 'bioluminescent_field':
      return t('displays.shaderBioShort');
    case 'physarum':
      return t('displays.shaderPhysarumShort');
    case 'particle_vortex':
      return t('displays.shaderVortexShort');
    default: {
      const slug = shader.startsWith('custom:') ? shader.slice('custom:'.length) : shader;
      const meta = customShaders.find((s) => s.slug === slug);
      return meta?.name ?? prettifyShaderSlug(slug);
    }
  }
}

export function localizedBrushMode(mode: CanvasBrushMode): string {
  switch (mode) {
    case 'off':
      return t('displays.brushOff');
    case 'vortex':
      return t('displays.brushVortex');
    case 'repel':
      return t('displays.brushRepel');
    case 'obstacle':
      return t('displays.brushObstacle');
  }
}

export function localizedTimeOfDay(mode: TimeOfDayMode): string {
  switch (mode) {
    case 'auto':
      return t('soundscape.todAuto');
    case 'morning':
      return t('soundscape.todMorning');
    case 'day':
      return t('soundscape.todDay');
    case 'sunset':
      return t('soundscape.todSunset');
    case 'night':
      return t('soundscape.todNight');
  }
}

export function localizedWeather(weather: WeatherCondition): string {
  switch (weather) {
    case 'clear':
      return t('soundscape.weatherClear');
    case 'rain':
      return t('soundscape.weatherRain');
    case 'storm':
      return t('soundscape.weatherStorm');
  }
}

export function localizedMonitorMode(mode: MonitorMode): string {
  switch (mode) {
    case 'unified_canvas':
      return t('displays.modeUnifiedCanvas');
    case 'independent':
      return t('displays.modeIndependent');
    case 'mirror':
      return t('displays.modeMirror');
    case 'linked_pair':
      return t('displays.modeLinkedPair');
  }
}

export function localizedRainIntensity(intensity: RainIntensity): string {
  switch (intensity) {
    case 'light':
      return t('soundscape.rainLight');
    case 'moderate':
      return t('soundscape.rainModerate');
    case 'heavy':
      return t('soundscape.rainHeavy');
    case 'storm':
      return t('soundscape.rainStorm');
  }
}

export function localizedAmbienceEnvironment(env: AmbienceEnvironment): string {
  switch (env) {
    case 'forest':
      return t('soundscape.envForest');
    case 'ocean':
      return t('soundscape.envOcean');
    case 'night':
      return t('soundscape.envNight');
    case 'city':
      return t('soundscape.envCity');
    case 'cave':
      return t('soundscape.envCave');
  }
}

export function localizedVideoScaleMode(mode: VideoScaleMode): string {
  switch (mode) {
    case 'cover':
      return t('displays.videoScaleCover');
    case 'fit':
      return t('displays.videoScaleFit');
    case 'stretch':
      return t('displays.videoScaleStretch');
  }
}

export function localizedChordName(chord: PadChord): string {
  switch (chord) {
    case 'minor9':
      return t('atmospheres.chordMinor9');
    case 'major9':
      return t('atmospheres.chordMajor9');
    case 'sus2':
      return t('atmospheres.chordSus2');
    case 'fifth_drone':
      return t('atmospheres.chordFifthDrone');
  }
}

export function localizedPaletteName(id: CuratedPaletteId): string {
  switch (id) {
    case 'boreal_emerald':
      return t('displays.paletteBorealEmerald');
    case 'abyssal_cyan':
      return t('displays.paletteAbyssalCyan');
    case 'solar_amber':
      return t('displays.paletteSolarAmber');
    case 'nordic_slate':
      return t('displays.paletteNordicSlate');
  }
}

export function localizedMoodName(moodId: string | null | undefined): string {
  if (!moodId) return '';
  const dict = DICTIONARIES[currentLocale];
  if (moodId in dict.moods) {
    return dict.moods[moodId as keyof typeof dict.moods];
  }
  return moodId;
}

export function localizedMoodPresetName(id: string, fallbackName: string): string {
  switch (id) {
    case 'crimson-obsidian':
      return t('soundscape.moodPresetCrimsonObsidian');
    case 'gold-turquoise':
      return t('soundscape.moodPresetGoldTurquoise');
    case 'ivory-indigo':
      return t('soundscape.moodPresetIvoryIndigo');
    case 'emerald-noir':
      return t('soundscape.moodPresetEmeraldNoir');
    case 'amber-violet':
      return t('soundscape.moodPresetAmberViolet');
    default:
      return fallbackName;
  }
}

export function localizedOverlaySim(sim: OverlaySimKind): string {
  switch (sim) {
    case 'none':
      return t('displays.overlaySimNone');
    case 'physarum':
      return t('displays.overlaySimPhysarum');
    case 'particle_vortex':
      return t('displays.overlaySimVortex');
  }
}

export function localizedBlendMode(mode: LayerBlendMode): string {
  switch (mode) {
    case 'additive':
      return t('displays.blendModeAdditive');
    case 'screen':
      return t('displays.blendModeScreen');
    case 'alpha':
      return t('displays.blendModeAlpha');
  }
}

export function localizedModSource(source: ModSource): string {
  switch (source) {
    case 'sub_bass':
      return t('modulation.sourceSubBass');
    case 'bass':
      return t('modulation.sourceBass');
    case 'mid':
      return t('modulation.sourceMid');
    case 'high':
      return t('modulation.sourceHigh');
    case 'spectral_flux':
      return t('modulation.sourceSpectralFlux');
    case 'overall_rms':
      return t('modulation.sourceOverallRms');
    case 'cursor_speed':
      return t('modulation.sourceCursorSpeed');
  }
}

export function localizedModTarget(target: ModTarget): string {
  switch (target) {
    case 'shader_speed':
      return t('modulation.targetShaderSpeed');
    case 'shader_intensity':
      return t('modulation.targetShaderIntensity');
    case 'bloom_strength':
      return t('modulation.targetBloomStrength');
    case 'chromatic_aberration':
      return t('modulation.targetChromaticAberration');
    case 'hue_shift':
      return t('modulation.targetHueShift');
    case 'overlay_opacity':
      return t('modulation.targetOverlayOpacity');
    case 'vortex_force':
      return t('modulation.targetVortexForce');
  }
}
