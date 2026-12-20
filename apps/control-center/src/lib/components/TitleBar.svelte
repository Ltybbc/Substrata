<script lang="ts">
  import Icons from './Icons.svelte';
  import { getLocale, t } from '../i18n/index.svelte';
  import { store } from '../store.svelte';
  import { closeMainWindow, minimizeMainWindow, startDragMainWindow } from '../tauri.svelte';

  let muted = $derived(store.state?.config.master_muted ?? false);
  let locale = $derived(getLocale());

  function handleMouseDown(e: MouseEvent) {
    if ((e.target as HTMLElement).closest('button')) return;
    if (e.buttons === 1) {
      void startDragMainWindow();
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<header
  onmousedown={handleMouseDown}
  class="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-rail)] px-3.5"
>
  <div class="flex min-w-0 items-center gap-3">
    <div
      class="flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-[var(--border-strong)] bg-[radial-gradient(circle_at_35%_35%,var(--accent),#0d3b4c_65%,#070b14)] shadow-inner"
    >
      <span class="h-1.5 w-1.5 rounded-full bg-white/80"></span>
    </div>
    <div class="flex min-w-0 items-baseline gap-2">
      <span class="shrink-0 text-[13px] font-semibold tracking-tight text-[var(--text-primary)]">
        {t('common.brandName')}
      </span>
      <span class="truncate text-[11px] font-medium text-[var(--text-muted)]">
        {t('titlebar.subtitle')}
      </span>
    </div>

    <div
      class="ml-1 flex shrink-0 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2.5 py-1 text-[11px] whitespace-nowrap"
      title={store.connected
        ? t('titlebar.connectedTooltip')
        : (store.connectionError ?? t('titlebar.disconnectedTooltip'))}
    >
      <span
        class="h-1.5 w-1.5 rounded-full transition-colors duration-200 {store.connected
          ? 'bg-[var(--ok)] shadow-[0_0_8px_var(--ok)]'
          : 'bg-[var(--warn)]'}"
      ></span>
      <span class="font-medium {store.connected ? 'text-[var(--text-secondary)]' : 'text-[var(--warn)]'}">
        {store.connected ? t('titlebar.daemonLabel') : t('common.offline')}
      </span>
      {#if store.connected && store.state?.renderer_connected}
        <span class="text-[var(--text-muted)]">·</span>
        <span class="font-mono text-[10px] text-[var(--text-muted)]">{t('titlebar.dx12Badge')}</span>
      {/if}
    </div>
  </div>

  <div class="flex shrink-0 items-center gap-1.5">
    <!-- Quick EN / RU locale toggle -->
    <div
      class="flex h-7 items-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] p-0.5"
      title={t('titlebar.languageSwitchTooltip')}
    >
      <button
        type="button"
        onclick={() => void store.setLocale('en')}
        class="h-full rounded px-1.5 font-mono text-[10.5px] font-semibold transition-colors {locale ===
        'en'
          ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
          : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'}"
      >
        {t('titlebar.languageEn')}
      </button>
      <button
        type="button"
        onclick={() => void store.setLocale('ru')}
        class="h-full rounded px-1.5 font-mono text-[10.5px] font-semibold transition-colors {locale ===
        'ru'
          ? 'bg-[var(--accent)] text-[var(--accent-fg)]'
          : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'}"
      >
        {t('titlebar.languageRu')}
      </button>
    </div>

    <button
      type="button"
      onclick={() => (store.compactMode = !store.compactMode)}
      class="flex h-7 shrink-0 items-center gap-1.5 rounded-md border px-2 text-[11.5px] font-medium whitespace-nowrap transition-colors {store.compactMode
        ? 'border-[var(--accent)]/60 bg-[var(--accent-soft)] text-[var(--accent)]'
        : 'border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]'}"
      title={t('titlebar.compactModeTooltip')}
      aria-pressed={store.compactMode}
    >
      <Icons name="compact" size={13} />
      <span>{store.compactMode ? t('titlebar.compactModeExit') : t('titlebar.compactModeToggle')}</span>
    </button>

    <button
      type="button"
      onclick={() => void store.takeSnapshot()}
      disabled={!store.connected}
      class="flex h-7 shrink-0 items-center gap-1.5 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2.5 text-[11.5px] font-medium whitespace-nowrap text-[var(--text-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-45"
      title={t('titlebar.snapshotTooltip')}
    >
      <Icons name="camera" size={13} />
      <span>{t('titlebar.snapshot')}</span>
    </button>

    <button
      type="button"
      onclick={() => void store.toggleMasterMute()}
      disabled={!store.connected}
      class="flex h-7 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-[11.5px] font-medium whitespace-nowrap transition-colors disabled:cursor-not-allowed disabled:opacity-45 {muted
        ? 'border-[var(--danger)]/45 bg-[var(--danger)]/14 text-[var(--danger)]'
        : 'border-[var(--border-subtle)] bg-[var(--bg-panel)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]'}"
      title={t('titlebar.muteTooltip')}
    >
      <Icons name={muted ? 'volume-off' : 'volume-on'} size={13} />
      <span>{muted ? t('titlebar.muted') : t('titlebar.audioOn')}</span>
    </button>

    <div class="mx-1 h-4 w-px bg-[var(--border-subtle)]"></div>

    {#if store.state?.clip_recording}
      {@const rec = store.state.clip_recording}
      {@const pct = rec.total_ms > 0 ? Math.min(100, Math.round((rec.elapsed_ms / rec.total_ms) * 100)) : 0}
      <div
        class="flex h-7 items-center gap-1.5 rounded-md border border-[var(--danger)]/40 bg-[var(--danger)]/15 px-2.5 text-[11px] font-medium text-[var(--danger)]"
      >
        <span class="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--danger)]"></span>
        <span>{t('stage7c.recordingClip', { pct })}</span>
      </div>
    {/if}

    <button
      type="button"
      onclick={() => void minimizeMainWindow()}
      aria-label={t('titlebar.minimizeAria')}
      class="flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
    >
      <Icons name="minimize" size={14} />
    </button>

    <button
      type="button"
      onclick={() => void closeMainWindow()}
      aria-label={t('titlebar.closeAria')}
      title={t('titlebar.closeTooltip')}
      class="flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--danger)]/20 hover:text-[var(--danger)]"
    >
      <Icons name="close" size={14} />
    </button>
  </div>
</header>
