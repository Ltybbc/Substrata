<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icons from './Icons.svelte';
  import { localizedModSource, localizedModTarget, t } from '../i18n/index.svelte';
  import { store } from '../store.svelte';
  import { createTrailingThrottle } from '../throttle';
  import {
    MAX_MODULATION_ROUTES,
    type ModSource,
    type ModTarget,
    type ModulationRoute,
  } from '../types';

  const modSources: ModSource[] = [
    'sub_bass',
    'bass',
    'mid',
    'high',
    'spectral_flux',
    'overall_rms',
    'cursor_speed',
  ];

  const modTargets: ModTarget[] = [
    'shader_speed',
    'shader_intensity',
    'bloom_strength',
    'chromatic_aberration',
    'hue_shift',
    'overlay_opacity',
    'vortex_force',
  ];

  let routes = $derived<ModulationRoute[]>(store.state?.config.modulation_routes ?? []);
  let dragging = false;

  const modThrottle = createTrailingThrottle((next: ModulationRoute[]) => {
    void store.setModulationRoutes(next);
  }, 40);

  function startDrag() {
    if (!dragging) {
      dragging = true;
      store.beginEdit('modulation');
    }
  }

  function endDrag() {
    if (dragging) {
      dragging = false;
      store.endEdit('modulation');
    }
  }

  onDestroy(() => {
    modThrottle.cancel();
    endDrag();
  });

  function commitRoutes(next: ModulationRoute[], flush = true) {
    const plain = store.previewModulationRoutes(next);
    if (flush) {
      modThrottle.flush(plain);
    } else {
      modThrottle.call(plain);
    }
  }

  function makeId(prefix = 'route'): string {
    return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
  }

  function addRoute() {
    if (routes.length >= MAX_MODULATION_ROUTES) return;
    const next: ModulationRoute[] = [
      ...routes,
      {
        id: makeId(),
        enabled: true,
        source: 'bass',
        target: 'bloom_strength',
        amount: 0.4,
        threshold: 0.1,
        smoothing: 0.35,
      },
    ];
    commitRoutes(next, true);
  }

  function removeRoute(id: string) {
    commitRoutes(
      routes.filter((r) => r.id !== id),
      true
    );
  }

  function patchRoute(id: string, patch: Partial<ModulationRoute>, flush = true) {
    commitRoutes(
      routes.map((r) => (r.id === id ? { ...r, ...patch } : r)),
      flush
    );
  }

  function applyPreset(kind: 'ambient' | 'pulse' | 'drift') {
    if (kind === 'ambient') {
      commitRoutes(
        [
          {
            id: makeId('amb'),
            enabled: true,
            source: 'overall_rms',
            target: 'shader_intensity',
            amount: 0.35,
            threshold: 0.08,
            smoothing: 0.72,
          },
          {
            id: makeId('amb'),
            enabled: true,
            source: 'sub_bass',
            target: 'bloom_strength',
            amount: 0.42,
            threshold: 0.12,
            smoothing: 0.78,
          },
          {
            id: makeId('amb'),
            enabled: true,
            source: 'cursor_speed',
            target: 'vortex_force',
            amount: 0.5,
            threshold: 0.05,
            smoothing: 0.55,
          },
        ],
        true
      );
    } else if (kind === 'pulse') {
      commitRoutes(
        [
          {
            id: makeId('kick'),
            enabled: true,
            source: 'spectral_flux',
            target: 'chromatic_aberration',
            amount: 0.65,
            threshold: 0.22,
            smoothing: 0.2,
          },
          {
            id: makeId('kick'),
            enabled: true,
            source: 'spectral_flux',
            target: 'bloom_strength',
            amount: 0.55,
            threshold: 0.2,
            smoothing: 0.25,
          },
          {
            id: makeId('kick'),
            enabled: true,
            source: 'bass',
            target: 'shader_speed',
            amount: 0.45,
            threshold: 0.15,
            smoothing: 0.32,
          },
          {
            id: makeId('kick'),
            enabled: true,
            source: 'high',
            target: 'overlay_opacity',
            amount: 0.35,
            threshold: 0.1,
            smoothing: 0.28,
          },
        ],
        true
      );
    } else {
      commitRoutes(
        [
          {
            id: makeId('drift'),
            enabled: true,
            source: 'mid',
            target: 'hue_shift',
            amount: 0.25,
            threshold: 0.15,
            smoothing: 0.85,
          },
          {
            id: makeId('drift'),
            enabled: true,
            source: 'bass',
            target: 'chromatic_aberration',
            amount: 0.35,
            threshold: 0.18,
            smoothing: 0.5,
          },
          {
            id: makeId('drift'),
            enabled: true,
            source: 'overall_rms',
            target: 'shader_speed',
            amount: -0.25,
            threshold: 0.1,
            smoothing: 0.68,
          },
        ],
        true
      );
    }
  }
</script>

<div class="studio-panel flex shrink-0 flex-col gap-3 p-4">
  <div class="flex flex-wrap items-start justify-between gap-2.5">
    <div class="min-w-0">
      <div class="flex items-center gap-2">
        <Icons name="wave" size={14} class="text-[var(--accent)]" />
        <span class="text-xs font-semibold text-[var(--text-primary)]">
          {t('modulation.title')}
        </span>
        <span class="rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-1.5 py-0.5 font-mono text-[10px] tabular-nums text-[var(--text-muted)]">
          {t('modulation.routeCount', { count: routes.length, max: MAX_MODULATION_ROUTES })}
        </span>
      </div>
      <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
        {t('modulation.subtitle')}
      </p>
    </div>

    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        onclick={() => commitRoutes([], true)}
        disabled={!store.connected || routes.length === 0}
        class="flex h-7 items-center gap-1 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-2.5 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--danger)]/60 hover:text-[var(--danger)] disabled:opacity-40"
      >
        <Icons name="trash" size={12} />
        <span>{t('modulation.clearRoutesBtn')}</span>
      </button>
      <button
        type="button"
        onclick={addRoute}
        disabled={!store.connected || routes.length >= MAX_MODULATION_ROUTES}
        class="flex h-7 items-center gap-1 rounded-md bg-[var(--accent)] px-2.5 text-[11px] font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-40"
      >
        <Icons name="plus" size={12} />
        <span>{t('modulation.addRouteBtn')}</span>
      </button>
    </div>
  </div>

  <!-- Matrix Presets -->
  <div class="flex flex-wrap items-center gap-1.5">
    <span class="text-[10.5px] font-medium text-[var(--text-muted)]">
      {t('modulation.presetsLabel')}:
    </span>
    <button
      type="button"
      onclick={() => applyPreset('ambient')}
      disabled={!store.connected}
      class="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2.5 py-1 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
    >
      {t('modulation.presetAmbientBreathing')}
    </button>
    <button
      type="button"
      onclick={() => applyPreset('pulse')}
      disabled={!store.connected}
      class="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2.5 py-1 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
    >
      {t('modulation.presetPunchyPulse')}
    </button>
    <button
      type="button"
      onclick={() => applyPreset('drift')}
      disabled={!store.connected}
      class="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2.5 py-1 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text-primary)] disabled:opacity-40"
    >
      {t('modulation.presetChromaticDrift')}
    </button>
  </div>

  {#if routes.length === 0}
    <div class="studio-well rounded-lg px-3 py-4 text-center text-[11.5px] text-[var(--text-muted)]">
      {t('modulation.emptyHint')}
    </div>
  {:else}
    <div class="flex flex-col gap-2">
      {#each routes as route (route.id)}
        <div
          class="studio-well flex flex-col gap-2.5 rounded-lg p-3 transition-opacity {route.enabled
            ? 'opacity-100'
            : 'opacity-60'}"
        >
          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              role="switch"
              aria-checked={route.enabled}
              aria-label={t('modulation.enableRouteAria')}
              onclick={() => patchRoute(route.id, { enabled: !route.enabled }, true)}
              class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {route.enabled
                ? 'border-[var(--accent)] bg-[var(--accent)]'
                : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
            >
              <span
                class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {route.enabled
                  ? 'translate-x-4'
                  : 'translate-x-0.5'}"
              ></span>
            </button>

            <label class="flex min-w-[140px] flex-1 items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
              <span class="sr-only">{t('modulation.sourceLabel')}</span>
              <select
                value={route.source}
                onchange={(e) =>
                  patchRoute(route.id, { source: e.currentTarget.value as ModSource }, true)}
                aria-label={t('modulation.sourceLabel')}
                class="h-7 w-full rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 text-[11.5px] font-medium text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
              >
                {#each modSources as src}
                  <option value={src}>{localizedModSource(src)}</option>
                {/each}
              </select>
            </label>

            <Icons name="chevron-right" size={14} class="shrink-0 text-[var(--text-muted)]" />

            <label class="flex min-w-[150px] flex-1 items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
              <span class="sr-only">{t('modulation.targetLabel')}</span>
              <select
                value={route.target}
                onchange={(e) =>
                  patchRoute(route.id, { target: e.currentTarget.value as ModTarget }, true)}
                aria-label={t('modulation.targetLabel')}
                class="h-7 w-full rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 text-[11.5px] font-medium text-[var(--text-primary)] focus:border-[var(--accent)] focus:outline-none"
              >
                {#each modTargets as tgt}
                  <option value={tgt}>{localizedModTarget(tgt)}</option>
                {/each}
              </select>
            </label>

            <button
              type="button"
              onclick={() => removeRoute(route.id)}
              aria-label={t('modulation.removeRouteAria')}
              class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-muted)] transition-colors hover:border-[var(--danger)]/60 hover:text-[var(--danger)]"
            >
              <Icons name="close" size={12} />
            </button>
          </div>

          <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div>
              <div class="mb-1 flex items-center justify-between text-[10.5px]">
                <span class="text-[var(--text-secondary)]">{t('modulation.amountLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--accent)]">
                  {route.amount >= 0 ? '+' : ''}{Math.round(route.amount * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="-1"
                max="1"
                step="0.05"
                value={route.amount}
                onpointerdown={startDrag}
                onpointerup={endDrag}
                onpointercancel={endDrag}
                onblur={endDrag}
                oninput={(e) =>
                  patchRoute(route.id, { amount: parseFloat(e.currentTarget.value) }, false)}
                onchange={(e) => {
                  patchRoute(route.id, { amount: parseFloat(e.currentTarget.value) }, true);
                  endDrag();
                }}
                class="studio-slider w-full"
                aria-label={t('modulation.amountLabel')}
              />
            </div>

            <div>
              <div class="mb-1 flex items-center justify-between text-[10.5px]">
                <span class="text-[var(--text-secondary)]">{t('modulation.thresholdLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--accent)]">
                  {Math.round(route.threshold * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="0"
                max="0.8"
                step="0.02"
                value={route.threshold}
                onpointerdown={startDrag}
                onpointerup={endDrag}
                onpointercancel={endDrag}
                onblur={endDrag}
                oninput={(e) =>
                  patchRoute(route.id, { threshold: parseFloat(e.currentTarget.value) }, false)}
                onchange={(e) => {
                  patchRoute(route.id, { threshold: parseFloat(e.currentTarget.value) }, true);
                  endDrag();
                }}
                class="studio-slider w-full"
                aria-label={t('modulation.thresholdLabel')}
              />
            </div>

            <div>
              <div class="mb-1 flex items-center justify-between text-[10.5px]">
                <span class="text-[var(--text-secondary)]">{t('modulation.smoothingLabel')}</span>
                <span class="font-mono tabular-nums text-[var(--accent)]">
                  {Math.round(route.smoothing * 100)}%
                </span>
              </div>
              <input
                type="range"
                min="0"
                max="0.95"
                step="0.05"
                value={route.smoothing}
                onpointerdown={startDrag}
                onpointerup={endDrag}
                onpointercancel={endDrag}
                onblur={endDrag}
                oninput={(e) =>
                  patchRoute(route.id, { smoothing: parseFloat(e.currentTarget.value) }, false)}
                onchange={(e) => {
                  patchRoute(route.id, { smoothing: parseFloat(e.currentTarget.value) }, true);
                  endDrag();
                }}
                class="studio-slider w-full"
                aria-label={t('modulation.smoothingLabel')}
              />
            </div>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>
