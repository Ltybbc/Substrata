<script lang="ts">
  import Icons from './Icons.svelte';
  import { paletteGradientCss, rgbaToCss } from '../color';
  import {
    localizedAmbienceEnvironment,
    localizedChordName,
    localizedPresetName,
    localizedShaderName,
    t,
  } from '../i18n/index.svelte';
  import { store } from '../store.svelte';
  import { BUILTIN_PRESET_IDS, type AudioSourceConfig } from '../types';
  import { open, save } from '@tauri-apps/plugin-dialog';

  async function handleExportActivePreset() {
    if (!activeId) return;
    const chosen = await save({
      defaultPath: `${activeId}.substrata.json`,
      filters: [{ name: 'Substrata Preset', extensions: ['json'] }],
    });
    if (chosen) {
      const target = chosen.toLowerCase().endsWith('.substrata.json')
        ? chosen
        : `${chosen}.substrata.json`;
      await store.exportPreset(activeId, target);
    }
  }

  async function handleImportPreset() {
    const chosen = await open({
      multiple: false,
      filters: [{ name: 'Substrata Preset', extensions: ['json'] }],
    });
    if (typeof chosen === 'string') {
      await store.importPreset(chosen);
    }
  }

  let showSaveForm = $state(false);
  let newPresetName = $state('');
  let saving = $state(false);
  let confirmDeleteId = $state<string | null>(null);

  let presets = $derived(store.state?.config.presets ?? []);
  let activeId = $derived(store.state?.config.active_preset ?? '');

  function isBuiltin(id: string): boolean {
    return (BUILTIN_PRESET_IDS as readonly string[]).includes(id);
  }

  function sourceLabel(src: AudioSourceConfig): string {
    switch (src.type) {
      case 'procedural_rain':
        return t('atmospheres.sourceRain');
      case 'procedural_wind':
        return t('atmospheres.sourceWind');
      case 'procedural_fire':
        return t('atmospheres.sourceFire');
      case 'procedural_ambience':
        return t('atmospheres.sourceAmbience', {
          env: localizedAmbienceEnvironment(src.environment),
        });
      case 'ambient_pad':
        return t('atmospheres.sourcePad', { chord: localizedChordName(src.chord) });
      case 'audio_file': {
        const parts = src.path.split(/[\\/]/);
        return parts[parts.length - 1] || t('atmospheres.sourceAudioLoop');
      }
    }
  }

  async function handleSavePreset(e: SubmitEvent) {
    e.preventDefault();
    const trimmed = newPresetName.trim();
    if (!trimmed || saving) return;
    saving = true;
    const ok = await store.savePreset(trimmed);
    saving = false;
    if (ok) {
      newPresetName = '';
      showSaveForm = false;
    }
  }
</script>

<div class="flex h-full flex-col gap-5">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div>
      <h1 class="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
        {t('atmospheres.title')}
      </h1>
      <p class="mt-0.5 text-xs text-[var(--text-secondary)]">
        {t('atmospheres.subtitle')}
      </p>
    </div>

    <div class="flex shrink-0 items-center gap-2">
      <button
        type="button"
        onclick={() => void handleImportPreset()}
        disabled={!store.connected}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--accent)] disabled:cursor-not-allowed disabled:opacity-45"
      >
        <span>{t('stage7c.importPreset')}</span>
      </button>
      <button
        type="button"
        onclick={() => void handleExportActivePreset()}
        disabled={!store.connected || !activeId}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-elevated)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--accent)] disabled:cursor-not-allowed disabled:opacity-45"
      >
        <span>{t('stage7c.exportPreset')}</span>
      </button>
      <button
        type="button"
        onclick={() => {
          showSaveForm = !showSaveForm;
          confirmDeleteId = null;
        }}
        disabled={!store.connected}
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-elevated)] px-3 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--accent)] hover:text-[var(--accent)] disabled:cursor-not-allowed disabled:opacity-45"
      >
        <Icons name="plus" size={14} />
        <span>{t('atmospheres.saveCurrentBtn')}</span>
      </button>
    </div>
  </div>

  {#if showSaveForm}
    <form
      onsubmit={handleSavePreset}
      class="studio-panel flex flex-wrap items-center gap-3 p-3.5"
    >
      <input
        type="text"
        bind:value={newPresetName}
        placeholder={t('atmospheres.namePlaceholder')}
        maxlength={48}
        class="h-8 min-w-[240px] flex-1 rounded-md border border-[var(--border-strong)] bg-[var(--bg-well)] px-3 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)]"
      />
      <div class="flex items-center gap-2">
        <button
          type="submit"
          disabled={!newPresetName.trim() || saving}
          class="h-8 rounded-md bg-[var(--accent)] px-3.5 text-xs font-semibold text-[var(--accent-fg)] transition-opacity hover:opacity-90 disabled:opacity-40"
        >
          {saving ? t('atmospheres.saving') : t('atmospheres.saveToConfig')}
        </button>
        <button
          type="button"
          onclick={() => (showSaveForm = false)}
          class="h-8 rounded-md border border-[var(--border-subtle)] px-3 text-xs text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
        >
          {t('common.cancel')}
        </button>
      </div>
    </form>
  {/if}

  <div class="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
    {#each presets as preset (preset.id)}
      {@const isActive = preset.id === activeId}
      {@const custom = !isBuiltin(preset.id)}
      <div
        class="group relative flex flex-col overflow-hidden rounded-xl border transition-all duration-150 {isActive
          ? 'border-[var(--accent)] bg-[var(--bg-elevated)] shadow-[0_8px_28px_rgba(0,0,0,0.35)]'
          : 'border-[var(--border-subtle)] bg-[var(--bg-panel)] hover:border-[var(--border-strong)]'}"
      >
        <button
          type="button"
          onclick={() => void store.applyPreset(preset.id)}
          class="flex flex-1 flex-col text-left"
        >
          <div
            class="relative h-24 w-full overflow-hidden border-b border-[var(--border-subtle)]"
            style="background: {paletteGradientCss(preset.shader_params.palette)}"
          >
            <div
              class="absolute inset-0 bg-[radial-gradient(circle_at_80%_20%,rgba(255,255,255,0.22),transparent_55%)]"
            ></div>
            <div class="absolute inset-x-3 bottom-2.5 flex items-center justify-between">
              <div class="flex items-center gap-1.5">
                {#each preset.shader_params.palette as color}
                  <span
                    class="h-3.5 w-3.5 rounded-full border border-white/35 shadow-sm"
                    style="background: {rgbaToCss(color, 1)}"
                  ></span>
                {/each}
              </div>
              {#if isActive}
                <span
                  class="flex items-center gap-1 rounded-full bg-black/55 px-2 py-0.5 text-[10px] font-semibold tracking-wide text-[var(--accent)] backdrop-blur-md"
                >
                  <Icons name="check" size={11} />
                  {t('common.active')}
                </span>
              {/if}
            </div>
          </div>

          <div class="flex flex-1 flex-col gap-2.5 p-3.5">
            <div class="flex items-start justify-between gap-2">
              <div class="min-w-0">
                <h2 class="text-sm font-semibold text-[var(--text-primary)]">
                  {localizedPresetName(preset.id, preset.name)}
                </h2>
                <p class="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                  {localizedShaderName(preset.shader, store.state?.custom_shaders ?? [])}
                </p>
              </div>
              {#if custom}
                <span
                  class="shrink-0 rounded border border-[var(--border-subtle)] bg-[var(--bg-well)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-muted)]"
                >
                  {t('common.custom')}
                </span>
              {/if}
            </div>

            <div class="mt-auto flex flex-wrap gap-1.5 pt-1">
              {#each preset.audio_sources as src}
                <span
                  class="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-well)] px-2 py-0.5 text-[10.5px] text-[var(--text-secondary)]"
                >
                  {#if src.type === 'procedural_rain'}
                    <Icons name="rain" size={11} />
                  {:else if src.type === 'procedural_wind'}
                    <Icons name="wind" size={11} />
                  {:else if src.type === 'procedural_fire'}
                    <Icons name="fire" size={11} />
                  {:else if src.type === 'procedural_ambience'}
                    <Icons name="nature" size={11} />
                  {:else if src.type === 'ambient_pad'}
                    <Icons name="pad" size={11} />
                  {:else}
                    <Icons name="audio-file" size={11} />
                  {/if}
                  <span>{sourceLabel(src)}</span>
                </span>
              {/each}
            </div>
          </div>
        </button>

        {#if custom}
          <div class="flex items-center justify-end border-t border-[var(--border-subtle)] bg-[var(--bg-well)]/60 px-3 py-1.5">
            {#if confirmDeleteId === preset.id}
              <div class="flex items-center gap-2 text-[11px]">
                <span class="text-[var(--text-secondary)]">{t('atmospheres.deletePrompt')}</span>
                <button
                  type="button"
                  onclick={() => {
                    confirmDeleteId = null;
                    void store.deletePreset(preset.id);
                  }}
                  class="font-semibold text-[var(--danger)] hover:underline"
                >
                  {t('common.confirm')}
                </button>
                <button
                  type="button"
                  onclick={() => (confirmDeleteId = null)}
                  class="text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                >
                  {t('common.cancel')}
                </button>
              </div>
            {:else}
              <button
                type="button"
                onclick={() => (confirmDeleteId = preset.id)}
                class="flex items-center gap-1 text-[11px] text-[var(--text-muted)] transition-colors hover:text-[var(--danger)]"
              >
                <Icons name="trash" size={12} />
                <span>{t('common.delete')}</span>
              </button>
            {/if}
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>
