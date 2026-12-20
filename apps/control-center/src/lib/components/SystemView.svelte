<script lang="ts">
  import Icons from './Icons.svelte';
  import { getLocale, localizedMonitorMode, t } from '../i18n/index.svelte';
  import type { TranslationKey } from '../i18n/en';
  import { store } from '../store.svelte';
  import type {
    AppLocale,
    PerformanceGuardAction,
    PerformanceGuardConfig,
    RenderMode,
    UiTheme,
  } from '../types';

  let renderMode = $derived<RenderMode>(store.state?.config.render_mode ?? 'desktop_wallpaper');
  let targetFps = $derived(store.state?.config.target_fps ?? 60);
  let activeLocale = $derived(getLocale());
  let perfGuard = $derived<PerformanceGuardConfig>(
    store.state?.config.performance_guard ?? {
      enabled: true,
      action: 'pause_all',
      pause_audio_on_fullscreen: false,
      whitelist_processes: [],
      blacklist_processes: [],
    }
  );
  let perfStatus = $derived(store.performanceGuardStatus);

  let whitelistInput = $state('');
  let blacklistInput = $state('');

  const perfGuardModes: {
    id: PerformanceGuardAction;
    nameKey: TranslationKey;
    descKey: TranslationKey;
  }[] = [
    {
      id: 'pause_all',
      nameKey: 'system.perfGuardPauseAll',
      descKey: 'system.perfGuardPauseAllDesc',
    },
    {
      id: 'pause_covered_monitor',
      nameKey: 'system.perfGuardPauseCovered',
      descKey: 'system.perfGuardPauseCoveredDesc',
    },
    {
      id: 'throttle_fps',
      nameKey: 'system.perfGuardThrottle',
      descKey: 'system.perfGuardThrottleDesc',
    },
  ];

  function perfStatusLabel(): string {
    const procName = perfStatus.active_process || t('system.perfGuardUnknownApp');
    switch (perfStatus.state) {
      case 'disabled':
        return t('system.perfGuardStatusDisabled');
      case 'paused_all':
        return t('system.perfGuardStatusPausedAll', { process: procName });
      case 'paused_monitor':
        return t('system.perfGuardStatusPausedMonitor', {
          process: procName,
          monitor: perfStatus.covered_monitor_index ?? 0,
        });
      case 'throttled':
        return t('system.perfGuardStatusThrottled', { process: procName });
      default:
        return t('system.perfGuardStatusActive');
    }
  }

  function updatePerfGuard(patch: Partial<PerformanceGuardConfig>) {
    void store.setPerformanceGuardConfig({ ...perfGuard, ...patch });
  }

  function addProcessRule(kind: 'whitelist' | 'blacklist') {
    const raw = (kind === 'whitelist' ? whitelistInput : blacklistInput).trim().toLowerCase();
    if (!raw) return;
    if (kind === 'whitelist') {
      whitelistInput = '';
      if (!perfGuard.whitelist_processes.includes(raw)) {
        updatePerfGuard({ whitelist_processes: [...perfGuard.whitelist_processes, raw] });
      }
    } else {
      blacklistInput = '';
      if (!perfGuard.blacklist_processes.includes(raw)) {
        updatePerfGuard({ blacklist_processes: [...perfGuard.blacklist_processes, raw] });
      }
    }
  }

  function removeProcessRule(kind: 'whitelist' | 'blacklist', name: string) {
    if (kind === 'whitelist') {
      updatePerfGuard({
        whitelist_processes: perfGuard.whitelist_processes.filter((p) => p !== name),
      });
    } else {
      updatePerfGuard({
        blacklist_processes: perfGuard.blacklist_processes.filter((p) => p !== name),
      });
    }
  }

  const fpsOptions = [30, 60, 120, 144];

  const renderModes: { id: RenderMode; nameKey: TranslationKey; descKey: TranslationKey }[] = [
    {
      id: 'desktop_wallpaper',
      nameKey: 'system.renderDesktopName',
      descKey: 'system.renderDesktopDesc',
    },
    {
      id: 'windowed_preview',
      nameKey: 'system.renderWindowedName',
      descKey: 'system.renderWindowedDesc',
    },
  ];

  const themes: { id: UiTheme; nameKey: TranslationKey; descKey: TranslationKey }[] = [
    {
      id: 'oled',
      nameKey: 'system.themeOledName',
      descKey: 'system.themeOledDesc',
    },
    {
      id: 'glass',
      nameKey: 'system.themeGlassName',
      descKey: 'system.themeGlassDesc',
    },
    {
      id: 'slate',
      nameKey: 'system.themeSlateName',
      descKey: 'system.themeSlateDesc',
    },
  ];

  const locales: { id: AppLocale; code: string; nameKey: TranslationKey; descKey: TranslationKey }[] = [
    {
      id: 'en',
      code: 'EN',
      nameKey: 'system.languageEnName',
      descKey: 'system.languageEnDesc',
    },
    {
      id: 'ru',
      code: 'RU',
      nameKey: 'system.languageRuName',
      descKey: 'system.languageRuDesc',
    },
  ];
</script>

<div class="flex h-full flex-col gap-5">
  <div>
    <h1 class="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
      {t('system.title')}
    </h1>
    <p class="mt-0.5 text-xs text-[var(--text-secondary)]">
      {t('system.subtitle')}
    </p>
  </div>

  <div class="grid grid-cols-1 gap-4 lg:grid-cols-2">
    <!-- Render Surface & FPS -->
    <div class="studio-panel flex flex-col gap-4 p-4">
      <div>
        <h2 class="text-xs font-semibold text-[var(--text-primary)]">
          {t('system.surfaceModeTitle')}
        </h2>
        <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
          {t('system.surfaceModeDesc')}
        </p>
      </div>

      <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        {#each renderModes as opt}
          {@const active = renderMode === opt.id}
          <button
            type="button"
            disabled={!store.connected}
            onclick={() => void store.setRenderMode(opt.id)}
            class="flex flex-col rounded-lg border p-3 text-left transition-colors disabled:opacity-45 {active
              ? 'border-[var(--accent)] bg-[var(--bg-active)]'
              : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
          >
            <span class="text-xs font-semibold text-[var(--text-primary)]">{t(opt.nameKey)}</span>
            <span class="mt-0.5 text-[11px] text-[var(--text-secondary)]">{t(opt.descKey)}</span>
          </button>
        {/each}
      </div>

      <div class="pt-1">
        <div class="mb-2 flex items-center justify-between">
          <span class="text-xs font-semibold text-[var(--text-primary)]">
            {t('system.fpsCapTitle')}
          </span>
          <span class="font-mono text-xs tabular-nums text-[var(--accent)]">
            {targetFps} {t('common.fpsUnit')}
          </span>
        </div>
        <div class="grid grid-cols-4 gap-2">
          {#each fpsOptions as fps}
            <button
              type="button"
              disabled={!store.connected}
              onclick={() => void store.setTargetFps(fps)}
              class="h-8 rounded-md border font-mono text-xs font-semibold tabular-nums transition-colors disabled:opacity-45 {targetFps ===
              fps
                ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]'}"
            >
              {fps}
            </button>
          {/each}
        </div>
      </div>
    </div>

    <!-- UI Theme Switcher -->
    <div class="studio-panel flex flex-col gap-3 p-4">
      <div>
        <h2 class="text-xs font-semibold text-[var(--text-primary)]">
          {t('system.themeTitle')}
        </h2>
        <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
          {t('system.themeDesc')}
        </p>
      </div>

      <div class="flex flex-col gap-2">
        {#each themes as item}
          {@const active = store.theme === item.id}
          <button
            type="button"
            onclick={() => void store.setTheme(item.id)}
            class="flex items-center justify-between gap-3 rounded-lg border px-3.5 py-2.5 text-left transition-colors {active
              ? 'border-[var(--accent)] bg-[var(--bg-active)]'
              : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
          >
            <div class="min-w-0">
              <div class="text-xs font-semibold text-[var(--text-primary)]">{t(item.nameKey)}</div>
              <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">{t(item.descKey)}</div>
            </div>
            <span
              class="h-2.5 w-2.5 shrink-0 rounded-full border {active
                ? 'border-[var(--accent)] bg-[var(--accent)]'
                : 'border-[var(--border-strong)]'}"
            ></span>
          </button>
        {/each}
      </div>
    </div>
  </div>

  <!-- Performance Guard -->
  <div class="studio-panel flex flex-col gap-3.5 p-4">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="flex items-start gap-2.5">
        <span class="mt-0.5 text-[var(--accent)]">
          <Icons name="shield" size={16} />
        </span>
        <div>
          <h2 class="text-xs font-semibold text-[var(--text-primary)]">
            {t('system.perfGuardTitle')}
          </h2>
          <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
            {t('system.perfGuardDesc')}
          </p>
        </div>
      </div>

      <div class="flex items-center gap-3">
        <span
          class="rounded-full border px-2.5 py-0.5 text-[10.5px] font-semibold {perfStatus.state === 'active'
            ? 'border-[var(--ok)]/40 bg-[var(--ok)]/15 text-[var(--ok)]'
            : perfStatus.state === 'disabled'
              ? 'border-[var(--border-subtle)] bg-[var(--bg-well)] text-[var(--text-muted)]'
              : 'border-[var(--warn)]/40 bg-[var(--warn)]/15 text-[var(--warn)]'}"
        >
          {perfStatusLabel()}
        </span>
        <button
          type="button"
          role="switch"
          aria-checked={perfGuard.enabled}
          aria-label={t('system.perfGuardEnableLabel')}
          onclick={() => updatePerfGuard({ enabled: !perfGuard.enabled })}
          class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors {perfGuard.enabled
            ? 'border-[var(--accent)] bg-[var(--accent)]'
            : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
        >
          <span
            class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {perfGuard.enabled
              ? 'translate-x-4'
              : 'translate-x-0.5'}"
          ></span>
        </button>
      </div>
    </div>

    <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
      {#each perfGuardModes as mode}
        {@const active = perfGuard.action === mode.id}
        <button
          type="button"
          disabled={!store.connected || !perfGuard.enabled}
          onclick={() => updatePerfGuard({ action: mode.id })}
          class="flex flex-col rounded-lg border p-2.5 text-left transition-colors disabled:opacity-45 {active
            ? 'border-[var(--accent)] bg-[var(--bg-active)]'
            : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
        >
          <span class="text-xs font-semibold text-[var(--text-primary)]">{t(mode.nameKey)}</span>
          <span class="mt-0.5 text-[10.5px] text-[var(--text-secondary)]">{t(mode.descKey)}</span>
        </button>
      {/each}
    </div>

    <div class="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-well)] px-3 py-2">
      <div class="min-w-0">
        <div class="text-[11.5px] font-semibold text-[var(--text-primary)]">
          {t('system.perfGuardPauseAudioLabel')}
        </div>
        <div class="text-[10.5px] text-[var(--text-muted)]">
          {t('system.perfGuardPauseAudioDesc')}
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={perfGuard.pause_audio_on_fullscreen}
        aria-label={t('system.perfGuardPauseAudioLabel')}
        disabled={!store.connected || !perfGuard.enabled}
        onclick={() =>
          updatePerfGuard({ pause_audio_on_fullscreen: !perfGuard.pause_audio_on_fullscreen })}
        class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors disabled:opacity-45 {perfGuard.pause_audio_on_fullscreen
          ? 'border-[var(--accent)] bg-[var(--accent)]'
          : 'border-[var(--border-strong)] bg-[var(--bg-panel)]'}"
      >
        <span
          class="inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform {perfGuard.pause_audio_on_fullscreen
            ? 'translate-x-4'
            : 'translate-x-0.5'}"
        ></span>
      </button>
    </div>

    <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
      <!-- Whitelist -->
      <div class="studio-well flex flex-col gap-2 p-3">
        <span class="text-[11px] font-semibold text-[var(--text-primary)]">
          {t('system.perfGuardWhitelistLabel')}
        </span>
        <div class="flex gap-1.5">
          <input
            type="text"
            bind:value={whitelistInput}
            placeholder={t('system.perfGuardProcessPlaceholder')}
            onkeydown={(e) => e.key === 'Enter' && addProcessRule('whitelist')}
            class="h-7 min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 text-[11px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
          />
          <button
            type="button"
            onclick={() => addProcessRule('whitelist')}
            class="h-7 shrink-0 rounded-md border border-[var(--border-strong)] bg-[var(--bg-panel)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:border-[var(--accent)]"
          >
            {t('system.perfGuardAddBtn')}
          </button>
        </div>
        <div class="flex min-h-[24px] flex-wrap gap-1.5">
          {#if perfGuard.whitelist_processes.length === 0}
            <span class="text-[10.5px] text-[var(--text-muted)]">{t('system.perfGuardEmptyList')}</span>
          {:else}
            {#each perfGuard.whitelist_processes as proc}
              <span class="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 py-0.5 font-mono text-[10.5px] text-[var(--text-secondary)]">
                {proc}
                <button
                  type="button"
                  onclick={() => removeProcessRule('whitelist', proc)}
                  aria-label={t('system.perfGuardRemoveRuleAria', { name: proc })}
                  class="text-[var(--text-muted)] hover:text-[var(--danger)]"
                >
                  <Icons name="close" size={10} />
                </button>
              </span>
            {/each}
          {/if}
        </div>
      </div>

      <!-- Blacklist -->
      <div class="studio-well flex flex-col gap-2 p-3">
        <span class="text-[11px] font-semibold text-[var(--text-primary)]">
          {t('system.perfGuardBlacklistLabel')}
        </span>
        <div class="flex gap-1.5">
          <input
            type="text"
            bind:value={blacklistInput}
            placeholder={t('system.perfGuardProcessPlaceholder')}
            onkeydown={(e) => e.key === 'Enter' && addProcessRule('blacklist')}
            class="h-7 min-w-0 flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 text-[11px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
          />
          <button
            type="button"
            onclick={() => addProcessRule('blacklist')}
            class="h-7 shrink-0 rounded-md border border-[var(--border-strong)] bg-[var(--bg-panel)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:border-[var(--accent)]"
          >
            {t('system.perfGuardAddBtn')}
          </button>
        </div>
        <div class="flex min-h-[24px] flex-wrap gap-1.5">
          {#if perfGuard.blacklist_processes.length === 0}
            <span class="text-[10.5px] text-[var(--text-muted)]">{t('system.perfGuardEmptyList')}</span>
          {:else}
            {#each perfGuard.blacklist_processes as proc}
              <span class="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-panel)] px-2 py-0.5 font-mono text-[10.5px] text-[var(--text-secondary)]">
                {proc}
                <button
                  type="button"
                  onclick={() => removeProcessRule('blacklist', proc)}
                  aria-label={t('system.perfGuardRemoveRuleAria', { name: proc })}
                  class="text-[var(--text-muted)] hover:text-[var(--danger)]"
                >
                  <Icons name="close" size={10} />
                </button>
              </span>
            {/each}
          {/if}
        </div>
      </div>
    </div>
  </div>

  <!-- Interface Language Selector -->
  <div class="studio-panel flex flex-col gap-3 p-4">
    <div>
      <h2 class="text-xs font-semibold text-[var(--text-primary)]">
        {t('system.languageTitle')}
      </h2>
      <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
        {t('system.languageDesc')}
      </p>
    </div>

    <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
      {#each locales as loc}
        {@const active = activeLocale === loc.id}
        <button
          type="button"
          onclick={() => void store.setLocale(loc.id)}
          class="flex items-center justify-between gap-3 rounded-lg border px-3.5 py-2.5 text-left transition-colors {active
            ? 'border-[var(--accent)] bg-[var(--bg-active)]'
            : 'border-[var(--border-subtle)] bg-[var(--bg-well)] hover:border-[var(--border-strong)]'}"
        >
          <div class="flex min-w-0 items-center gap-3">
            <span
              class="flex h-7 w-8 shrink-0 items-center justify-center rounded border font-mono text-[11px] font-semibold {active
                ? 'border-[var(--accent)] bg-[var(--accent)] text-[var(--accent-fg)]'
                : 'border-[var(--border-strong)] bg-[var(--bg-panel)] text-[var(--text-secondary)]'}"
            >
              {loc.code}
            </span>
            <div class="min-w-0">
              <div class="text-xs font-semibold text-[var(--text-primary)]">{t(loc.nameKey)}</div>
              <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">{t(loc.descKey)}</div>
            </div>
          </div>
          <span
            class="h-2.5 w-2.5 shrink-0 rounded-full border {active
              ? 'border-[var(--accent)] bg-[var(--accent)]'
              : 'border-[var(--border-strong)]'}"
          ></span>
        </button>
      {/each}
    </div>
  </div>

  <!-- Windows Autostart -->
  <div class="studio-panel flex items-center justify-between gap-4 p-4">
    <div class="min-w-0">
      <h2 class="text-xs font-semibold text-[var(--text-primary)]">
        {t('system.autostartTitle')}
      </h2>
      <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
        {t('system.autostartDesc')}
      </p>
    </div>
    <button
      type="button"
      role="switch"
      aria-checked={store.state?.autostart_enabled ?? false}
      aria-label={t('system.autostartToggleAria')}
      onclick={() => void store.setAutostart(!(store.state?.autostart_enabled ?? false))}
      class="relative h-5 w-9 shrink-0 rounded-full border transition-colors {(store.state?.autostart_enabled ?? false)
        ? 'border-[var(--accent)] bg-[var(--accent)]'
        : 'border-[var(--border-strong)] bg-[var(--bg-well)]'}"
    >
      <span
        class="block h-3.5 w-3.5 rounded-full bg-white shadow transition-transform {(store.state?.autostart_enabled ?? false)
          ? 'translate-x-4'
          : 'translate-x-0.5'}"
      ></span>
    </button>
  </div>

  <!-- Automation Rules ("If -> Then") -->
  <div class="studio-panel flex flex-col gap-3 p-4">
    <div class="flex items-center justify-between gap-2">
      <span class="text-xs font-semibold text-[var(--text-primary)]">
        {t('stage7c.automationTitle')}
      </span>
      <button
        type="button"
        disabled={!store.connected}
        onclick={() => {
          const current = store.state?.config.automation_rules ?? [];
          void store.setAutomationRules([
            ...current,
            {
              id: `rule-${Date.now()}`,
              name: t('stage7c.automationName'),
              enabled: false,
              priority: 10,
              trigger: { type: 'on_battery' },
              action: { type: 'set_target_fps', value: 30 },
            },
          ]);
        }}
        class="h-7 rounded-md border border-[var(--border-strong)] bg-[var(--bg-elevated)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:border-[var(--accent)] hover:text-[var(--accent)] disabled:opacity-40"
      >
        {t('stage7c.automationAddRule')}
      </button>
    </div>

    <div class="flex flex-col gap-2">
      {#each store.state?.config.automation_rules ?? [] as rule, idx (rule.id)}
        <div class="studio-well flex flex-wrap items-center gap-2 p-2.5 text-[11px]">
          <input
            type="checkbox"
            checked={rule.enabled}
            onchange={(e) => {
              const rules = [...(store.state?.config.automation_rules ?? [])];
              rules[idx] = { ...rule, enabled: e.currentTarget.checked };
              void store.setAutomationRules(rules);
            }}
            aria-label={rule.name}
          />
          <input
            type="text"
            class="h-7 w-36 rounded border border-[var(--border-subtle)] bg-[var(--bg-base)] px-2 text-[var(--text-primary)]"
            value={rule.name}
            onchange={(e) => {
              const rules = [...(store.state?.config.automation_rules ?? [])];
              rules[idx] = { ...rule, name: e.currentTarget.value };
              void store.setAutomationRules(rules);
            }}
            aria-label={t('stage7c.automationName')}
          />
          <span class="text-[var(--text-muted)]">{t('stage7c.automationTrigger')}:</span>
          <select
            class="h-7 rounded border border-[var(--border-subtle)] bg-[var(--bg-base)] px-1.5 text-[var(--text-primary)]"
            value={rule.trigger.type}
            onchange={(e) => {
              const rules = [...(store.state?.config.automation_rules ?? [])];
              const kind = e.currentTarget.value;
              const trigger =
                kind === 'process_running'
                  ? { type: 'process_running' as const, value: 'code.exe' }
                  : kind === 'time_range'
                    ? { type: 'time_range' as const, value: { start_hour: 22, end_hour: 7 } }
                    : kind === 'music_playing'
                      ? { type: 'music_playing' as const, value: true }
                      : { type: 'on_battery' as const };
              rules[idx] = { ...rule, trigger };
              void store.setAutomationRules(rules);
            }}
            aria-label={t('stage7c.automationTrigger')}
          >
            <option value="process_running">{t('stage7c.automationTriggerProcess')}</option>
            <option value="time_range">{t('stage7c.automationTriggerTime')}</option>
            <option value="music_playing">{t('stage7c.automationTriggerMusic')}</option>
            <option value="on_battery">{t('stage7c.automationTriggerBattery')}</option>
          </select>
          <span class="text-[var(--text-muted)]">{t('stage7c.automationAction')}:</span>
          <select
            class="h-7 rounded border border-[var(--border-subtle)] bg-[var(--bg-base)] px-1.5 text-[var(--text-primary)]"
            value={rule.action.type}
            onchange={(e) => {
              const rules = [...(store.state?.config.automation_rules ?? [])];
              const kind = e.currentTarget.value;
              const firstPreset = store.state?.config.presets[0]?.id ?? 'night-rain-aurora';
              const action =
                kind === 'switch_preset'
                  ? { type: 'switch_preset' as const, value: firstPreset }
                  : kind === 'set_post_fx_intensity'
                    ? { type: 'set_post_fx_intensity' as const, value: 0.5 }
                    : kind === 'set_hud_visible'
                      ? { type: 'set_hud_visible' as const, value: false }
                      : { type: 'set_target_fps' as const, value: 30 };
              rules[idx] = { ...rule, action };
              void store.setAutomationRules(rules);
            }}
            aria-label={t('stage7c.automationAction')}
          >
            <option value="switch_preset">{t('stage7c.automationActionPreset')}</option>
            <option value="set_target_fps">{t('stage7c.automationActionFps')}</option>
            <option value="set_post_fx_intensity">{t('stage7c.automationActionPostFx')}</option>
            <option value="set_hud_visible">{t('stage7c.automationActionHud')}</option>
          </select>
          <button
            type="button"
            onclick={() => {
              const rules = (store.state?.config.automation_rules ?? []).filter((r) => r.id !== rule.id);
              void store.setAutomationRules(rules);
            }}
            class="ml-auto h-7 rounded px-2 text-[var(--text-muted)] hover:text-[var(--danger)]"
          >
            {t('stage7c.automationDeleteRule')}
          </button>
        </div>
      {/each}
    </div>
  </div>

  <!-- Live Diagnostics -->
  <div class="studio-panel flex flex-col gap-3 p-4">
    <span class="text-xs font-semibold text-[var(--text-primary)]">
      {t('system.diagnosticsTitle')}
    </span>
    <div class="grid grid-cols-2 gap-3 md:grid-cols-4">
      <div class="studio-well p-3">
        <div class="text-[10.5px] text-[var(--text-muted)]">{t('system.diagRenderer')}</div>
        <div class="mt-1 font-mono text-xs font-semibold text-[var(--text-primary)]">
          {store.state?.renderer_name ?? 'renderer-native'}
        </div>
        <div class="mt-0.5 text-[11px] {store.state?.renderer_connected ? 'text-[var(--ok)]' : 'text-[var(--warn)]'}">
          {store.state?.renderer_connected ? t('system.diagDx12Active') : t('system.diagDisconnected')}
        </div>
      </div>

      <div class="studio-well p-3">
        <div class="text-[10.5px] text-[var(--text-muted)]">{t('system.diagMonitors')}</div>
        <div class="mt-1 font-mono text-xs font-semibold tabular-nums text-[var(--text-primary)]">
          {t('system.diagConnectedCount', { count: store.state?.monitors.length ?? 0 })}
        </div>
        <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
          {store.state?.config.monitor_mode
            ? localizedMonitorMode(store.state.config.monitor_mode)
            : t('common.unknownDash')}
        </div>
      </div>

      <div class="studio-well p-3">
        <div class="text-[10.5px] text-[var(--text-muted)]">{t('system.diagAudioEngine')}</div>
        <div class="mt-1 font-mono text-xs font-semibold text-[var(--text-primary)]">
          {store.state?.audio_enabled ? t('system.diagWasapiActive') : t('system.diagDisabled')}
        </div>
        <div class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
          {t('system.diagSpatialVoices', { count: store.state?.audio_sources.length ?? 0 })}
        </div>
      </div>

      <div class="studio-well p-3">
        <div class="text-[10.5px] text-[var(--text-muted)]">{t('system.diagIpcTelemetry')}</div>
        <div class="mt-1 font-mono text-xs font-semibold text-[var(--text-primary)]">
          {store.connected ? t('system.diagNamedPipeOk') : t('common.offline')}
        </div>
        <div class="mt-0.5 font-mono text-[10.5px] tabular-nums text-[var(--text-secondary)]">
          {t('system.diagShmTs', { ts: store.telemetry.timestamp_us })}
        </div>
      </div>
    </div>
  </div>
</div>
