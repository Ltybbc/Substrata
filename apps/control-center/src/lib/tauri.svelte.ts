import { Channel, invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { t } from './i18n/index.svelte';
import type {
  AppLocale,
  FullStateSnapshot,
  IpcCommand,
  IpcResponse,
  TelemetryFrame,
  UiTheme,
} from './types';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export async function fetchFullState(): Promise<FullStateSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error(t('errors.tauriUnavailable'));
  }
  return invoke<FullStateSnapshot>('get_full_state');
}

export async function syncNativeLocale(locale: AppLocale): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke('set_ui_locale', { locale });
  } catch {
    // ignore if invoked before window ready
  }
}

export async function sendDaemonCommand(cmd: IpcCommand): Promise<IpcResponse> {
  if (!isTauriRuntime()) {
    return { status: 'ack' };
  }
  const plainCmd = $state.snapshot(cmd) as IpcCommand;
  return invoke<IpcResponse>('send_daemon_command', { cmd: plainCmd });
}

export async function openFolderInExplorer(path: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke('open_folder', { path });
}

export async function startTelemetryChannel(
  onFrame: (frame: TelemetryFrame) => void
): Promise<void> {
  if (!isTauriRuntime()) return;
  const channel = new Channel<TelemetryFrame>();
  channel.onmessage = onFrame;
  await invoke('start_telemetry_stream', { onFrame: channel });
}

export async function setTelemetryPausedNative(paused: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke('set_telemetry_paused', { paused });
  } catch {
    // ignore transient invoke error
  }
}

export async function setAutostartNative(enabled: boolean): Promise<IpcResponse> {
  if (!isTauriRuntime()) {
    return { status: 'ack' };
  }
  return invoke<IpcResponse>('set_autostart', { enabled });
}

export async function pickAudioFile(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({
    title: t('soundscape.pickerTitle'),
    multiple: false,
    filters: [
      {
        name: t('soundscape.pickerFilterName'),
        extensions: ['wav', 'ogg'],
      },
    ],
  });
  if (typeof selected === 'string') {
    return selected;
  }
  return null;
}

export async function pickVideoFile(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({
    title: t('displays.videoPickerTitle'),
    multiple: false,
    filters: [
      {
        name: t('displays.videoPickerFilterName'),
        extensions: ['mp4', 'webm', 'mkv'],
      },
    ],
  });
  if (typeof selected === 'string') {
    return selected;
  }
  return null;
}

export async function pickShaderFile(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({
    title: t('displays.shaderPickerTitle'),
    multiple: false,
    filters: [
      {
        name: t('displays.shaderPickerFilterName'),
        extensions: ['wgsl', 'glsl', 'frag', 'fs'],
      },
    ],
  });
  if (typeof selected === 'string') {
    return selected;
  }
  return null;
}

export async function minimizeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().minimize();
}

export async function toggleMaximizeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().toggleMaximize();
}

export async function closeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().close();
}

export async function startDragMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().startDragging();
}

export async function applyNativeWindowTheme(theme: UiTheme): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke('set_window_glass_effect', { enabled: theme === 'glass' });
  } catch (err) {
    console.error('[Substrata] applyNativeWindowTheme:', err);
  }
}
