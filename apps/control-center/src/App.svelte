<script lang="ts">
  import { onMount } from 'svelte';
  import AtmospheresView from './lib/components/AtmospheresView.svelte';
  import DisplaysView from './lib/components/DisplaysView.svelte';
  import HudView from './lib/components/HudView.svelte';
  import Icons, { type IconName } from './lib/components/Icons.svelte';
  import SoundscapeView from './lib/components/SoundscapeView.svelte';
  import SystemView from './lib/components/SystemView.svelte';
  import TitleBar from './lib/components/TitleBar.svelte';
  import { localizedPresetName, localizedWeather, t } from './lib/i18n/index.svelte';
  import type { TranslationKey } from './lib/i18n/en';
  import { store } from './lib/store.svelte';
  import { openFolderInExplorer } from './lib/tauri.svelte';
  import type { NavTab, WeatherCondition } from './lib/types';

  const weatherQuickOptions: WeatherCondition[] = ['clear', 'rain', 'storm'];

  const navItems: { id: NavTab; labelKey: TranslationKey; icon: IconName }[] = [
    { id: 'atmospheres', labelKey: 'nav.atmospheres', icon: 'sparkles' },
    { id: 'soundscape', labelKey: 'nav.soundscape', icon: 'radar' },
    { id: 'displays', labelKey: 'nav.displays', icon: 'monitor' },
    { id: 'hud', labelKey: 'nav.hud', icon: 'layout' },
    { id: 'system', labelKey: 'nav.system', icon: 'sliders' },
  ];

  onMount(() => {
    void store.init();
    return () => store.destroy();
  });
</script>

<div class="studio-shell flex h-screen w-screen flex-col overflow-hidden text-[var(--text-primary)]">
  <TitleBar />

  {#if store.compactMode}
    <main class="flex min-h-0 flex-1 items-center justify-center p-5">
      <div class="studio-panel flex w-full max-w-lg flex-col gap-4 p-5">
        <div class="flex items-center justify-between gap-2">
          <div class="text-xs font-semibold tracking-wider text-[var(--text-muted)]">
            {t('nav.quickSwitchTitle')}
          </div>
          <span class="font-mono text-[11px] tabular-nums text-[var(--accent)]">
            {store.state?.config.target_fps ?? 60} {t('common.fpsUnit')}
          </span>
        </div>

        {#if store.activePreset}
          <div class="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-3">
            <button
              type="button"
              onclick={() => void store.cyclePreset(-1)}
              aria-label={t('nav.quickSwitchPrev')}
              class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              <Icons name="chevron-left" size={16} />
            </button>
            <div class="min-w-0 flex-1 text-center">
              <div class="truncate text-sm font-semibold text-[var(--text-primary)]">
                {localizedPresetName(store.activePreset.id, store.activePreset.name)}
              </div>
              <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                {t('nav.voicesCount', { count: store.state?.audio_sources.length ?? 0 })}
              </div>
            </div>
            <button
              type="button"
              onclick={() => void store.cyclePreset(1)}
              aria-label={t('nav.quickSwitchNext')}
              class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-secondary)] hover:border-[var(--accent)] hover:text-[var(--text-primary)]"
            >
              <Icons name="chevron-right" size={16} />
            </button>
          </div>
        {/if}

        <div class="grid grid-cols-3 gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] p-1">
          {#each weatherQuickOptions as wx}
            {@const curWx = store.state?.config.atmosphere_cycle?.weather ?? 'clear'}
            {@const cycOn = store.state?.config.atmosphere_cycle?.enabled ?? false}
            <button
              type="button"
              onclick={() =>
                void store.setAtmosphereCycle({
                  enabled: true,
                  time_of_day: store.state?.config.atmosphere_cycle?.time_of_day ?? 'auto',
                  weather: wx,
                })}
              class="rounded-md py-1.5 text-xs font-medium transition-colors {cycOn && curWx === wx
                ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'}"
            >
              {localizedWeather(wx)}
            </button>
          {/each}
        </div>
      </div>
    </main>
  {:else}
  <div class="flex min-h-0 flex-1">
    <!-- Navigation Rail -->
    <aside class="flex w-52 shrink-0 flex-col justify-between border-r border-[var(--border-subtle)] bg-[var(--bg-rail)] p-2.5">
      <nav class="flex flex-col gap-1" aria-label={t('nav.ariaSections')}>
        {#each navItems as item}
          {@const active = store.activeTab === item.id}
          <button
            type="button"
            onclick={() => store.setActiveTab(item.id)}
            class="flex h-9 items-center gap-2.5 rounded-lg border px-3 text-left text-[12.5px] font-medium transition-colors {active
              ? 'border-[var(--accent)]/40 bg-[var(--bg-active)] text-[var(--text-primary)]'
              : 'border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'}"
          >
            <span class={active ? 'text-[var(--accent)]' : 'text-[var(--text-muted)]'}>
              <Icons name={item.icon} size={16} />
            </span>
            <span class="truncate">{t(item.labelKey)}</span>
          </button>
        {/each}
      </nav>

      <!-- Active Preset & Thin UI Info -->
      <div class="flex flex-col gap-2 border-t border-[var(--border-subtle)] pt-3">
        {#if store.activePreset}
          <div class="studio-well p-2.5">
            <div class="flex items-center justify-between gap-1">
              <span class="text-[10px] font-semibold tracking-wider text-[var(--text-muted)]">
                {t('nav.activePresetLabel')}
              </span>
              <div class="flex items-center gap-0.5">
                <button
                  type="button"
                  onclick={() => void store.cyclePreset(-1)}
                  aria-label={t('nav.quickSwitchPrev')}
                  class="flex h-5 w-5 items-center justify-center rounded text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                >
                  <Icons name="chevron-left" size={12} />
                </button>
                <button
                  type="button"
                  onclick={() => void store.cyclePreset(1)}
                  aria-label={t('nav.quickSwitchNext')}
                  class="flex h-5 w-5 items-center justify-center rounded text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                >
                  <Icons name="chevron-right" size={12} />
                </button>
              </div>
            </div>
            <div class="mt-0.5 truncate text-xs font-semibold text-[var(--text-primary)]">
              {localizedPresetName(store.activePreset.id, store.activePreset.name)}
            </div>
            <div class="mt-1 flex items-center justify-between font-mono text-[10px] tabular-nums text-[var(--text-secondary)]">
              <span>{store.state?.config.target_fps ?? 60} {t('common.fpsUnit')}</span>
              <span>{t('nav.voicesCount', { count: store.state?.audio_sources.length ?? 0 })}</span>
            </div>
          </div>
        {/if}

        <div class="px-1 text-[10.5px] leading-relaxed text-[var(--text-muted)]">
          {t('nav.thinUiNoticePrefix')} <span class="font-mono">control-center</span> {t('nav.thinUiNoticeMiddle')}
          <span class="font-mono">core-daemon</span> {t('nav.thinUiNoticeSuffix')}
        </div>
      </div>
    </aside>

    <!-- Main Workspace -->
    <main class="studio-scroll relative min-w-0 flex-1 overflow-y-auto p-5">
      {#if !store.connected && !store.loading}
        <div class="mb-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-[var(--warn)]/40 bg-[var(--warn)]/10 px-3.5 py-2.5 text-xs">
          <div>
            <span class="font-semibold text-[var(--warn)]">{t('nav.daemonOfflineTitle')}</span>
            <span class="ml-1.5 text-[var(--text-secondary)]">
              {t('nav.daemonOfflineDescPrefix')} <span class="font-mono">core-daemon</span> {t('nav.daemonOfflineDescSuffix')}
            </span>
          </div>
          <button
            type="button"
            onclick={() => void store.refreshState()}
            class="flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-[var(--border-strong)] bg-[var(--bg-panel)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:border-[var(--accent)]"
          >
            <Icons name="refresh" size={12} />
            <span>{t('common.retry')}</span>
          </button>
        </div>
      {/if}

      {#if store.activeTab === 'atmospheres'}
        <AtmospheresView />
      {:else if store.activeTab === 'soundscape'}
        <SoundscapeView />
      {:else if store.activeTab === 'displays'}
        <DisplaysView />
      {:else if store.activeTab === 'hud'}
        <HudView />
      {:else if store.activeTab === 'system'}
        <SystemView />
      {/if}
    </main>
  </div>
  {/if}

  <!-- Toast notifications -->
  {#if store.toasts.length > 0}
    <div class="pointer-events-none fixed right-4 bottom-4 z-50 flex flex-col gap-2">
      {#each store.toasts as toast (toast.id)}
        <div
          class="pointer-events-auto flex items-center gap-3 rounded-lg border px-3.5 py-2.5 text-xs shadow-xl backdrop-blur-md {toast.tone ===
          'error'
            ? 'border-[var(--danger)]/50 bg-[var(--bg-elevated)] text-[var(--danger)]'
            : toast.tone === 'success'
              ? 'border-[var(--accent)]/45 bg-[var(--bg-elevated)] text-[var(--text-primary)]'
              : 'border-[var(--border-strong)] bg-[var(--bg-elevated)] text-[var(--text-primary)]'}"
        >
          <span>{toast.message}</span>
          {#if toast.actionLabel && toast.actionPath}
            <button
              type="button"
              onclick={() => void openFolderInExplorer(toast.actionPath!)}
              class="shrink-0 rounded bg-[var(--accent)] px-2 py-0.5 text-[11px] font-semibold text-[var(--accent-fg)]"
            >
              {toast.actionLabel}
            </button>
          {/if}
          <button
            type="button"
            onclick={() => store.dismissToast(toast.id)}
            aria-label={t('common.dismissNotification')}
            class="text-[var(--text-muted)] hover:text-[var(--text-primary)]"
          >
            <Icons name="close" size={12} />
          </button>
        </div>
      {/each}
    </div>
  {/if}
</div>
