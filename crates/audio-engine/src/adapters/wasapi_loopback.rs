//! Dedicated WASAPI Loopback capture & single-writer Shared Memory telemetry coordinator.
//!
//! Captures system audio from the default Windows render endpoint via `AUDCLNT_STREAMFLAGS_LOOPBACK`,
//! detects external music playback without self-feedback from Substrata's own ambient output,
//! automatically reconnects when the default audio device changes, and publishes the selected
//! 64-band FFT spectrum into [`SharedTelemetryBlock`].

use crate::domain::analyzer::AudioAnalyzer;
use crate::ports::AnalyzedTelemetryFrame;
use shared_protocol::config::{AudioMoodConfig, AudioReactivitySource};
use shared_protocol::ipc::{AudioMoodInfo, AudioMoodState};
use shared_protocol::ports::SharedMemoryRegion;
use shared_protocol::shm::SPECTRUM_BANDS;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Callback invoked when the Music Mood detector updates its state or latched palette.
pub type MoodUpdateCallback = Arc<dyn Fn(AudioMoodInfo) + Send + Sync>;

/// Pure testable decision helper: determines whether `Auto` reactivity mode should
/// switch to WASAPI System Loopback purely from audio signal presence (no SMTC required).
pub fn should_use_loopback_auto(loopback_rms: f32, internal_rms: f32, internal_muted: bool) -> bool {
    if internal_muted || internal_rms < 0.001 {
        loopback_rms > 0.0018
    } else {
        let threshold = (internal_rms * 1.25 + 0.004).max(0.004);
        loopback_rms > threshold
    }
}

/// Spawns the background telemetry & WASAPI Loopback thread.
#[allow(clippy::too_many_arguments)]
pub fn spawn_telemetry_coordinator(
    shm: Arc<dyn SharedMemoryRegion>,
    internal_rx: rtrb::Consumer<AnalyzedTelemetryFrame>,
    reactivity_source: Arc<AtomicU8>,
    sensitivity_bits: Arc<AtomicU32>,
    auto_gain: Arc<AtomicBool>,
    mood_palette_enabled: Arc<AtomicBool>,
    mood_config: Arc<Mutex<AudioMoodConfig>>,
    mood_config_gen: Arc<AtomicU64>,
    track_change_gen: Arc<AtomicU64>,
    mood_state_out: Arc<Mutex<AudioMoodInfo>>,
    on_mood_update: MoodUpdateCallback,
    smtc_playing: Arc<AtomicBool>,
    external_audio_active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("substrata-loopback".to_string())
        .spawn(move || {
            #[cfg(windows)]
            run_windows_loopback_thread(
                shm,
                internal_rx,
                reactivity_source,
                sensitivity_bits,
                auto_gain,
                mood_palette_enabled,
                mood_config,
                mood_config_gen,
                track_change_gen,
                mood_state_out,
                on_mood_update,
                smtc_playing,
                external_audio_active,
                stop_flag,
            );
            #[cfg(not(windows))]
            {
                let _ = (
                    reactivity_source,
                    sensitivity_bits,
                    auto_gain,
                    mood_palette_enabled,
                    mood_config,
                    mood_config_gen,
                    track_change_gen,
                    mood_state_out,
                    on_mood_update,
                );
                run_fallback_telemetry_thread(
                    shm,
                    internal_rx,
                    smtc_playing,
                    external_audio_active,
                    stop_flag,
                );
            }
        })
        .expect("spawn telemetry loopback thread")
}

#[cfg(not(windows))]
fn run_fallback_telemetry_thread(
    shm: Arc<dyn SharedMemoryRegion>,
    mut internal_rx: rtrb::Consumer<AnalyzedTelemetryFrame>,
    smtc_playing: Arc<AtomicBool>,
    external_audio_active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    let start = Instant::now();
    let mut last_internal = AnalyzedTelemetryFrame::default();
    while !stop_flag.load(Ordering::Acquire) {
        while let Ok(frame) = internal_rx.pop() {
            last_internal = frame;
        }
        external_audio_active.store(smtc_playing.load(Ordering::Acquire), Ordering::Release);
        shm.block().write_audio_with_flags(
            last_internal.bass,
            last_internal.mid,
            last_internal.high,
            last_internal.overall,
            last_internal.spectral_flux,
            last_internal.master_muted,
            false,
            start.elapsed().as_micros() as u64,
            &last_internal.spectrum,
            &last_internal.waveform,
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn run_windows_loopback_thread(
    shm: Arc<dyn SharedMemoryRegion>,
    mut internal_rx: rtrb::Consumer<AnalyzedTelemetryFrame>,
    reactivity_source: Arc<AtomicU8>,
    sensitivity_bits: Arc<AtomicU32>,
    auto_gain: Arc<AtomicBool>,
    mood_palette_enabled: Arc<AtomicBool>,
    mood_config: Arc<Mutex<AudioMoodConfig>>,
    mood_config_gen: Arc<AtomicU64>,
    track_change_gen: Arc<AtomicU64>,
    mood_state_out: Arc<Mutex<AudioMoodInfo>>,
    on_mood_update: MoodUpdateCallback,
    smtc_playing: Arc<AtomicBool>,
    external_audio_active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let com_initialized = com_hr.is_ok();

    let start = Instant::now();
    let mut last_internal = AnalyzedTelemetryFrame::default();
    let mut last_internal_at = Instant::now() - Duration::from_secs(10);

    let mut session = WasapiLoopbackSession::open_default();
    let mut last_device_gen =
        crate::adapters::device_monitor::default_render_device_generation();
    let mut last_device_check = Instant::now();
    let mut last_packet_at = Instant::now();
    let mut loopback_analyzer = AudioAnalyzer::new(
        session.as_ref().map(|s| s.format.sample_rate).unwrap_or(48_000.0),
    );
    let mut loopback_rms = 0.0f32;
    let mut last_loopback_signal_at: Option<Instant> = None;
    let mut last_external_at: Option<Instant> = None;
    let mut prev_mood_enabled = mood_palette_enabled.load(Ordering::Acquire);
    let mut last_mood_config_gen = mood_config_gen.load(Ordering::Acquire);
    let initial_mood_cfg = mood_config.lock().map(|g| g.clone()).unwrap_or_default();
    loopback_analyzer.set_mood_config(initial_mood_cfg);
    let mut last_track_change_gen = track_change_gen.load(Ordering::Acquire);
    let mut last_emitted_mood_state = if prev_mood_enabled {
        AudioMoodState::WaitingForMusic
    } else {
        AudioMoodState::Disabled
    };
    let mut last_emitted_palette: Option<[[f32; 4]; 4]> = None;

    while !stop_flag.load(Ordering::Acquire) {
        // Sync sensitivity & AGC atomically on every tick.
        let sens = f32::from_bits(sensitivity_bits.load(Ordering::Acquire));
        let agc_on = auto_gain.load(Ordering::Acquire);
        loopback_analyzer.set_sensitivity(sens);
        loopback_analyzer.set_auto_gain(agc_on);

        // Event-driven device-change check via IMMNotificationClient (zero COM calls in steady state).
        // Falls back to a slow 3s poll if COM callback registration wasn't active.
        let cur_device_gen = crate::adapters::device_monitor::default_render_device_generation();
        let devmon_active = crate::adapters::device_monitor::is_device_monitor_active();
        let should_check_device = cur_device_gen != last_device_gen
            || (session.is_none() && last_device_check.elapsed() >= Duration::from_millis(1000))
            || (!devmon_active && last_device_check.elapsed() >= Duration::from_millis(3000));
        if should_check_device {
            last_device_gen = cur_device_gen;
            last_device_check = Instant::now();
            let current_default = query_default_render_device_id();
            let needs_reopen = match (&session, &current_default) {
                (None, Some(_)) => true,
                (Some(sess), Some(def_id)) => &sess.device_id != def_id,
                (Some(_), None) => true,
                (None, None) => false,
            };
            if needs_reopen {
                drop(session.take());
                if current_default.is_some() {
                    session = WasapiLoopbackSession::open_default();
                    if let Some(ref s) = session {
                        loopback_analyzer = AudioAnalyzer::new(s.format.sample_rate);
                        loopback_analyzer.set_sensitivity(sens);
                        loopback_analyzer.set_auto_gain(agc_on);
                        let cfg_clone = mood_config.lock().map(|g| g.clone()).unwrap_or_default();
                        loopback_analyzer.set_mood_config(cfg_clone);
                        loopback_rms = 0.0;
                        last_packet_at = Instant::now();
                    }
                }
            }
        }

        // Drain available loopback packets.
        let mut received_audio = false;
        let mut window_sq = 0.0f32;
        let mut window_frames = 0usize;
        let mut device_error = false;

        if let Some(ref sess) = session {
            match sess.drain_packets(&mut loopback_analyzer, &mut window_sq, &mut window_frames) {
                Ok(had_packet) => {
                    if had_packet {
                        received_audio = true;
                        last_packet_at = Instant::now();
                    }
                }
                Err(err) => {
                    warn!("WASAPI Loopback read error; scheduling reconnect: {err}");
                    device_error = true;
                }
            }
        }
        if device_error {
            drop(session.take());
            last_device_check = Instant::now() - Duration::from_secs(1);
        }

        if received_audio && window_frames > 0 {
            let inst_rms = (window_sq / window_frames as f32).sqrt();
            loopback_rms = loopback_rms * 0.45 + inst_rms * 0.55;
        } else if last_packet_at.elapsed() >= Duration::from_millis(80)
            && (loopback_rms > 0.0 || loopback_analyzer.overall >= 1e-4)
        {
            // Windows stops issuing loopback packets when playback goes silent; push zeros to decay FFT
            // only until the analyzer settles to silence.
            let decay_frames = 256usize;
            for _ in 0..decay_frames {
                loopback_analyzer.push_stereo(0.0, 0.0);
            }
            loopback_rms *= 0.72;
            if loopback_rms < 1e-5 {
                loopback_rms = 0.0;
            }
        }

        // Drain latest internal 3D ambient frame.
        while let Ok(frame) = internal_rx.pop() {
            last_internal = frame;
            last_internal_at = Instant::now();
        }
        if last_internal_at.elapsed() > Duration::from_millis(250) {
            last_internal.bass *= 0.85;
            last_internal.mid *= 0.85;
            last_internal.high *= 0.85;
            last_internal.overall *= 0.85;
            last_internal.spectral_flux *= 0.75;
            last_internal.rms = 0.0;
            for b in &mut last_internal.spectrum {
                *b *= 0.85;
            }
            last_internal.waveform.fill(128);
        }

        // Universal Auto Loopback detection: depends EXCLUSIVELY on system audio signal presence
        // (does NOT require an active SMTC session), so browser video, series, games, and players all react.
        let smtc_on = smtc_playing.load(Ordering::Acquire);
        let loopback_has_external =
            should_use_loopback_auto(loopback_rms, last_internal.rms, last_internal.master_muted);

        if loopback_has_external {
            last_loopback_signal_at = Some(Instant::now());
        }
        let loopback_signal_active = match last_loopback_signal_at {
            Some(t) => t.elapsed() <= Duration::from_millis(1500),
            None => false,
        };

        if smtc_on || loopback_has_external {
            last_external_at = Some(Instant::now());
        }
        let external_detected = match last_external_at {
            Some(t) => t.elapsed() <= Duration::from_millis(1200),
            None => false,
        };
        external_audio_active.store(external_detected, Ordering::Release);

        // Music Mood Palette detector & Latch/Hold update notification.
        let mood_enabled = mood_palette_enabled.load(Ordering::Acquire);
        let cur_cfg_gen = mood_config_gen.load(Ordering::Acquire);
        let mut config_forced_update = false;
        if cur_cfg_gen != last_mood_config_gen {
            last_mood_config_gen = cur_cfg_gen;
            let cfg_clone = mood_config.lock().map(|g| g.clone()).unwrap_or_default();
            if loopback_analyzer.set_mood_config(cfg_clone).is_some() && mood_enabled {
                config_forced_update = true;
            }
        }
        let current_track_gen = track_change_gen.load(Ordering::Acquire);
        if current_track_gen != last_track_change_gen {
            last_track_change_gen = current_track_gen;
            if mood_enabled {
                loopback_analyzer.request_mood_soft_relatch();
            }
        }
        if !mood_enabled {
            if prev_mood_enabled {
                loopback_analyzer.reset_mood_latch();
                let info = AudioMoodInfo {
                    state: AudioMoodState::Disabled,
                    confidence: 0.0,
                    latched_palette: None,
                    mood_id: None,
                    mood_index: None,
                };
                if let Ok(mut g) = mood_state_out.lock() {
                    *g = info.clone();
                }
                last_emitted_mood_state = AudioMoodState::Disabled;
                last_emitted_palette = None;
                on_mood_update(info);
            }
        } else {
            let palette_update = loopback_analyzer.take_mood_palette_update();
            let label_changed = loopback_analyzer.take_mood_label_changed();
            let latched = loopback_analyzer.latched_mood_palette();
            let mood_idx = loopback_analyzer.latched_mood_index();
            let mood_id = loopback_analyzer.latched_mood_id().map(|s| s.to_string());
            let next_state = if latched.is_some() {
                AudioMoodState::MusicDetectedLatched
            } else {
                AudioMoodState::WaitingForMusic
            };
            let confidence = loopback_analyzer.music_confidence();
            if let Some(pal) = palette_update {
                let p = pal[1];
                let a = pal[3];
                info!(
                    confidence = format!("{confidence:.2}"),
                    mood = mood_id.as_deref().unwrap_or("unknown"),
                    primary = format!(
                        "#{:02X}{:02X}{:02X}",
                        (p[0].clamp(0.0, 1.0) * 255.0) as u8,
                        (p[1].clamp(0.0, 1.0) * 255.0) as u8,
                        (p[2].clamp(0.0, 1.0) * 255.0) as u8
                    ),
                    accent = format!(
                        "#{:02X}{:02X}{:02X}",
                        (a[0].clamp(0.0, 1.0) * 255.0) as u8,
                        (a[1].clamp(0.0, 1.0) * 255.0) as u8,
                        (a[2].clamp(0.0, 1.0) * 255.0) as u8
                    ),
                    "Mood drift detected -> new palette"
                );
            }
            let changed = !prev_mood_enabled
                || config_forced_update
                || palette_update.is_some()
                || label_changed
                || next_state != last_emitted_mood_state
                || latched != last_emitted_palette;

            let info = AudioMoodInfo {
                state: next_state,
                confidence,
                latched_palette: latched,
                mood_id,
                mood_index: mood_idx.map(|i| i as u16),
            };
            if let Ok(mut g) = mood_state_out.lock() {
                *g = info.clone();
            }
            if changed {
                last_emitted_mood_state = next_state;
                last_emitted_palette = latched;
                on_mood_update(info);
            }
        }
        prev_mood_enabled = mood_enabled;

        // Select telemetry source for SharedTelemetryBlock.
        let mode = AudioReactivitySource::from_u8(reactivity_source.load(Ordering::Acquire));
        let use_loopback = match mode {
            AudioReactivitySource::SystemLoopback => true,
            AudioReactivitySource::InternalAmbient => false,
            AudioReactivitySource::Auto => loopback_signal_active,
        };

        let ts_us = start.elapsed().as_micros() as u64;
        if use_loopback {
            let mut spec = [0.0f32; SPECTRUM_BANDS];
            spec.copy_from_slice(&loopback_analyzer.spectrum);
            shm.block().write_audio_with_flags(
                loopback_analyzer.bass,
                loopback_analyzer.mid,
                loopback_analyzer.high,
                loopback_analyzer.overall,
                loopback_analyzer.spectral_flux,
                false,
                true,
                ts_us,
                &spec,
                &loopback_analyzer.waveform,
            );
        } else {
            shm.block().write_audio_with_flags(
                last_internal.bass,
                last_internal.mid,
                last_internal.high,
                last_internal.overall,
                last_internal.spectral_flux,
                last_internal.master_muted,
                false,
                ts_us,
                &last_internal.spectrum,
                &last_internal.waveform,
            );
        }

        std::thread::sleep(Duration::from_millis(10));
    }

    drop(session);
    if com_initialized {
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleKind {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct MixFormatInfo {
    format_tag: u16,
    sample_rate: f32,
    channels: usize,
    bits_per_sample: u16,
    block_align: usize,
    sample_kind: SampleKind,
}

#[cfg(windows)]
struct WasapiLoopbackSession {
    device_id: String,
    audio_client: windows::Win32::Media::Audio::IAudioClient,
    capture_client: windows::Win32::Media::Audio::IAudioCaptureClient,
    format: MixFormatInfo,
}

#[cfg(windows)]
impl Drop for WasapiLoopbackSession {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio_client.Stop();
        }
    }
}

#[cfg(windows)]
impl WasapiLoopbackSession {
    fn open_default() -> Option<Self> {
        use windows::Win32::Media::Audio::{
            IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

        unsafe {
            let enumerator: IMMDeviceEnumerator =
                match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                    Ok(e) => e,
                    Err(err) => {
                        warn!("CoCreateInstance(MMDeviceEnumerator) failed: {err}");
                        return None;
                    }
                };
            let device = match get_default_render_endpoint(&enumerator) {
                Ok(d) => d,
                Err(err) => {
                    warn!("GetDefaultAudioEndpoint(eRender) failed: {err}");
                    return None;
                }
            };
            let device_id = read_device_id(&device).unwrap_or_default();

            let audio_client: IAudioClient = match device.Activate(CLSCTX_ALL, None) {
                Ok(c) => c,
                Err(err) => {
                    warn!("IMMDevice::Activate(IAudioClient) failed: {err}");
                    return None;
                }
            };
            let mix_ptr = match audio_client.GetMixFormat() {
                Ok(p) => p,
                Err(err) => {
                    warn!("IAudioClient::GetMixFormat failed: {err}");
                    return None;
                }
            };
            let format = parse_mix_format(mix_ptr);
            let Some(format) = format else {
                let raw = std::ptr::read_unaligned(mix_ptr);
                let tag = raw.wFormatTag;
                let sr = raw.nSamplesPerSec;
                let ch = raw.nChannels;
                let bps = raw.wBitsPerSample;
                let align = raw.nBlockAlign;
                let cb = raw.cbSize;
                CoTaskMemFree(Some(mix_ptr.cast()));
                warn!(
                    w_format_tag = format!("0x{tag:04X}"),
                    sample_rate = sr,
                    channels = ch,
                    bits_per_sample = bps,
                    block_align = align,
                    cb_size = cb,
                    "Unsupported WASAPI loopback mix format"
                );
                return None;
            };

            let mut init_res = audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000, // 100 ms buffer in 100 ns units
                0,
                mix_ptr,
                None,
            );
            if let Err(err) = init_res {
                warn!("IAudioClient::Initialize loopback (100ms) failed, retrying default period: {err}");
                init_res = audio_client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    0,
                    0,
                    mix_ptr,
                    None,
                );
            }
            CoTaskMemFree(Some(mix_ptr.cast()));
            if let Err(err) = init_res {
                warn!("IAudioClient::Initialize loopback failed: {err}");
                return None;
            }

            let capture_client: IAudioCaptureClient = match audio_client.GetService() {
                Ok(c) => c,
                Err(err) => {
                    warn!("IAudioClient::GetService(IAudioCaptureClient) failed: {err}");
                    return None;
                }
            };
            if let Err(err) = audio_client.Start() {
                warn!("IAudioClient::Start loopback failed: {err}");
                return None;
            }

            let tag_hex = format!("0x{:04X}", format.format_tag);
            debug!(
                device_id = %device_id,
                w_format_tag = %tag_hex,
                sample_rate = format.sample_rate,
                channels = format.channels,
                bits_per_sample = format.bits_per_sample,
                block_align = format.block_align,
                kind = ?format.sample_kind,
                "WASAPI Loopback stream started"
            );
            info!(
                device_id = %device_id,
                w_format_tag = %tag_hex,
                sample_rate = format.sample_rate,
                channels = format.channels,
                bits_per_sample = format.bits_per_sample,
                block_align = format.block_align,
                kind = ?format.sample_kind,
                "WASAPI Loopback stream connected"
            );

            Some(Self {
                device_id,
                audio_client,
                capture_client,
                format,
            })
        }
    }

    fn drain_packets(
        &self,
        analyzer: &mut AudioAnalyzer,
        window_sq: &mut f32,
        window_frames: &mut usize,
    ) -> windows::core::Result<bool> {
        use windows::Win32::Media::Audio::AUDCLNT_BUFFERFLAGS_SILENT;

        let mut had_packet = false;
        let fmt = self.format;
        let ch = fmt.channels.max(1);
        let bytes_per_sample = fmt.block_align / ch;
        if bytes_per_sample == 0 {
            return Ok(false);
        }

        unsafe {
            loop {
                let packet_frames = self.capture_client.GetNextPacketSize()?;
                if packet_frames == 0 {
                    break;
                }
                let mut data_ptr = std::ptr::null_mut::<u8>();
                let mut frames_read = 0u32;
                let mut flags = 0u32;
                self.capture_client
                    .GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)?;

                had_packet = true;
                let is_silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;

                if frames_read > 0 {
                    if is_silent || data_ptr.is_null() {
                        for _ in 0..frames_read {
                            analyzer.push_stereo(0.0, 0.0);
                        }
                        *window_frames += frames_read as usize;
                    } else {
                        let byte_len = frames_read as usize * fmt.block_align;
                        let slice = std::slice::from_raw_parts(data_ptr, byte_len);
                        for frame_bytes in slice.chunks_exact(fmt.block_align) {
                            let (l, r) = decode_stereo_frame(
                                frame_bytes,
                                ch,
                                bytes_per_sample,
                                fmt.sample_kind,
                            );
                            let mono = 0.5 * (l + r);
                            *window_sq += mono * mono;
                            *window_frames += 1;
                            analyzer.push_stereo(l, r);
                        }
                    }
                }

                self.capture_client.ReleaseBuffer(frames_read)?;
            }
        }
        Ok(had_packet)
    }
}

#[cfg(windows)]
fn decode_stereo_frame(
    frame: &[u8],
    channels: usize,
    bps: usize,
    kind: SampleKind,
) -> (f32, f32) {
    let read_ch = |c: usize| -> f32 {
        let start = c * bps;
        if start + bps > frame.len() {
            return 0.0;
        }
        let s = &frame[start..start + bps];
        match kind {
            SampleKind::Float32 if bps >= 4 => {
                let v = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                if v.is_finite() { v.clamp(-1.5, 1.5) } else { 0.0 }
            }
            SampleKind::Pcm16 if bps >= 2 => {
                i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0
            }
            SampleKind::Pcm24 if bps >= 3 => {
                let raw = ((s[2] as i32) << 24) | ((s[1] as i32) << 16) | ((s[0] as i32) << 8);
                raw as f32 / 2_147_483_648.0
            }
            SampleKind::Pcm32 if bps >= 4 => {
                i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0
            }
            _ => 0.0,
        }
    };

    if channels == 1 {
        let m = read_ch(0);
        (m, m)
    } else if channels == 2 {
        (read_ch(0), read_ch(1))
    } else {
        // Simple stereo downmix for 5.1 / 7.1 endpoints.
        let mut l = read_ch(0);
        let mut r = read_ch(1);
        for c in 2..channels {
            let val = read_ch(c) * 0.5;
            l += val;
            r += val;
        }
        let norm = 1.0 / (1.0 + 0.25 * (channels.saturating_sub(2)) as f32);
        (l * norm, r * norm)
    }
}

#[cfg(windows)]
unsafe fn get_default_render_endpoint(
    enumerator: &windows::Win32::Media::Audio::IMMDeviceEnumerator,
) -> windows::core::Result<windows::Win32::Media::Audio::IMMDevice> {
    use windows::Win32::Media::Audio::{eConsole, eMultimedia, eRender};

    unsafe {
        enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eConsole))
    }
}

#[cfg(windows)]
pub(crate) fn query_default_render_device_id() -> Option<String> {
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = get_default_render_endpoint(&enumerator).ok()?;
        read_device_id(&device)
    }
}

#[cfg(not(windows))]
pub(crate) fn query_default_render_device_id() -> Option<String> {
    None
}

#[cfg(windows)]
unsafe fn read_device_id(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;

    let pwstr = unsafe { device.GetId().ok()? };
    let s = unsafe { pwstr.to_string().ok() };
    unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
    s
}

#[cfg(windows)]
unsafe fn parse_mix_format(
    ptr: *const windows::Win32::Media::Audio::WAVEFORMATEX,
) -> Option<MixFormatInfo> {
    use windows::Win32::Media::Audio::{WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM};

    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    const SUBTYPE_PCM: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const SUBTYPE_IEEE_FLOAT: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    if ptr.is_null() {
        return None;
    }
    let wf = unsafe { std::ptr::read_unaligned(ptr) };
    let format_tag = wf.wFormatTag;
    let channels = wf.nChannels as usize;
    let bits_per_sample = wf.wBitsPerSample;
    let block_align = wf.nBlockAlign as usize;
    let sample_rate = wf.nSamplesPerSec as f32;
    if channels == 0 || block_align == 0 || block_align < channels || sample_rate < 8_000.0 {
        return None;
    }

    let sample_kind = if format_tag == WAVE_FORMAT_IEEE_FLOAT {
        if bits_per_sample == 32 {
            SampleKind::Float32
        } else {
            return None;
        }
    } else if format_tag == WAVE_FORMAT_PCM as u16 {
        match bits_per_sample {
            16 => SampleKind::Pcm16,
            24 => SampleKind::Pcm24,
            32 => SampleKind::Pcm32,
            _ => return None,
        }
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE && wf.cbSize >= 22 {
        let ext = unsafe { std::ptr::read_unaligned(ptr.cast::<WAVEFORMATEXTENSIBLE>()) };
        let sub = ext.SubFormat;
        if sub == SUBTYPE_IEEE_FLOAT && bits_per_sample == 32 {
            SampleKind::Float32
        } else if sub == SUBTYPE_PCM {
            match bits_per_sample {
                16 => SampleKind::Pcm16,
                24 => SampleKind::Pcm24,
                32 => SampleKind::Pcm32,
                _ => return None,
            }
        } else {
            return None;
        }
    } else {
        return None;
    };

    Some(MixFormatInfo {
        format_tag,
        sample_rate,
        channels,
        bits_per_sample,
        block_align,
        sample_kind,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0};

    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
    const SUBTYPE_PCM: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const SUBTYPE_IEEE_FLOAT: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    #[test]
    fn parse_waveformat_extensible_ieee_float() {
        let ext = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE_TAG,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: 0x3,
            SubFormat: SUBTYPE_IEEE_FLOAT,
        };

        let parsed = unsafe { parse_mix_format((&ext as *const WAVEFORMATEXTENSIBLE).cast()) }
            .expect("should parse WAVEFORMATEXTENSIBLE IEEE Float");

        assert_eq!(parsed.format_tag, WAVE_FORMAT_EXTENSIBLE_TAG);
        assert_eq!(parsed.sample_rate, 48_000.0);
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.bits_per_sample, 32);
        assert_eq!(parsed.block_align, 8);
        assert_eq!(parsed.sample_kind, SampleKind::Float32);

        let mut frame = [0u8; 8];
        frame[0..4].copy_from_slice(&0.5f32.to_le_bytes());
        frame[4..8].copy_from_slice(&(-0.25f32).to_le_bytes());
        let (l, r) = decode_stereo_frame(&frame, parsed.channels, 4, parsed.sample_kind);
        assert!((l - 0.5).abs() < 1e-6);
        assert!((r + 0.25).abs() < 1e-6);
    }

    #[test]
    fn parse_waveformat_extensible_pcm16() {
        let ext = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE_TAG,
                nChannels: 2,
                nSamplesPerSec: 44_100,
                nAvgBytesPerSec: 44_100 * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 16,
            },
            dwChannelMask: 0x3,
            SubFormat: SUBTYPE_PCM,
        };

        let parsed = unsafe { parse_mix_format((&ext as *const WAVEFORMATEXTENSIBLE).cast()) }
            .expect("should parse WAVEFORMATEXTENSIBLE PCM16");

        assert_eq!(parsed.format_tag, WAVE_FORMAT_EXTENSIBLE_TAG);
        assert_eq!(parsed.sample_rate, 44_100.0);
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.bits_per_sample, 16);
        assert_eq!(parsed.block_align, 4);
        assert_eq!(parsed.sample_kind, SampleKind::Pcm16);

        let mut frame = [0u8; 4];
        frame[0..2].copy_from_slice(&16_384i16.to_le_bytes());
        frame[2..4].copy_from_slice(&(-8_192i16).to_le_bytes());
        let (l, r) = decode_stereo_frame(&frame, parsed.channels, 2, parsed.sample_kind);
        assert!((l - 0.5).abs() < 1e-4);
        assert!((r + 0.25).abs() < 1e-4);
    }

    #[test]
    fn auto_loopback_detects_any_system_audio_without_smtc() {
        // When internal ambient is muted or silent, even quiet browser/video audio (~0.004 RMS) triggers loopback.
        assert!(should_use_loopback_auto(0.004, 0.0, false));
        assert!(should_use_loopback_auto(0.004, 0.15, true));
        assert!(!should_use_loopback_auto(0.0005, 0.0, false));

        // When internal ambient is playing, loopback must exceed self-output margin to avoid feedback loop.
        assert!(!should_use_loopback_auto(0.05, 0.05, false));
        assert!(should_use_loopback_auto(0.08, 0.05, false));
    }
}
