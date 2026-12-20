//! `cpal` 0.18 WASAPI output stream adapter hosting [`AudioMixer`] plus
//! the background [`wasapi_loopback`] telemetry & Smart Ducking coordinator
//! and an automatic default-output-device reconnect supervisor.

use crate::adapters::file_loader::SymphoniaFileLoader;
use crate::adapters::wasapi_loopback::{
    query_default_render_device_id, spawn_telemetry_coordinator, MoodUpdateCallback,
};
use crate::domain::generators::SoundGenerator;
use crate::domain::mixer::AudioMixer;
use crate::domain::spatial::{SpatialParams, SpatialVoiceProcessor};
use crate::ports::{
    hash_source_id, AnalyzedTelemetryFrame, AudioCommand, AudioFileLoader, PreparedVoice,
    SourceSpatialUpdate, VoiceCategory,
};
use anyhow::Context;
use chrono::Timelike;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use shared_protocol::config::{
    AtmosphereCycleConfig, AtmospherePreset, AudioMoodConfig, AudioReactivitySource,
    AudioSourceConfig, AudioSourceKind, DuckingMode, TimeOfDayMode,
};
use shared_protocol::ipc::{AudioMoodInfo, AudioMoodState};
use shared_protocol::ports::SharedMemoryRegion;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Pre-allocated scratch frame count for `I16` / `U16` CPAL callbacks (zero RT allocations).
const RT_SCRATCH_FRAMES: usize = 8192;

/// Control-thread mirror of all audio state so reconnecting to a new output device
/// rebuilds `AudioMixer` and voices cleanly with zero drift.
struct OutputControlState {
    sample_rate: f32,
    sources: Vec<AudioSourceConfig>,
    master_volume: f32,
    master_muted: bool,
    ducking_mode: DuckingMode,
    ducking_depth: f32,
    atmosphere_cycle: AtmosphereCycleConfig,
    atmosphere_hour: u32,
    perf_guard_paused: bool,
}

struct StreamChannels {
    cmd_tx: rtrb::Producer<AudioCommand>,
    retire_rx: rtrb::Consumer<Vec<PreparedVoice>>,
    retire_single_rx: rtrb::Consumer<PreparedVoice>,
}

struct SharedOutputHandles {
    // Lock order invariant: ALWAYS lock `control_state` before `channels` (never reverse).
    control_state: Mutex<OutputControlState>,
    channels: Mutex<StreamChannels>,
    file_loader: Arc<dyn AudioFileLoader>,
    external_audio_active: Arc<AtomicBool>,
    sensitivity_bits: Arc<AtomicU32>,
    auto_gain: Arc<AtomicBool>,
    telemetry_return: Arc<Mutex<Option<rtrb::Producer<AnalyzedTelemetryFrame>>>>,
    stream_error_flag: Arc<AtomicBool>,
}

fn prepare_voice(
    loader: &Arc<dyn AudioFileLoader>,
    sample_rate: f32,
    cfg: &AudioSourceConfig,
    seed: u64,
) -> PreparedVoice {
    let decoded = match &cfg.kind {
        AudioSourceKind::AudioFile { path } => match loader.load_mono(Path::new(path)) {
            Ok(audio) => Some(audio),
            Err(err) => {
                warn!(source_id = %cfg.id, %path, "Failed to load audio loop: {err:#}");
                None
            }
        },
        _ => None,
    };

    let generator = SoundGenerator::from_kind(&cfg.kind, sample_rate, seed, decoded);
    let spatial = SpatialVoiceProcessor::new(
        &SpatialParams {
            x: cfg.x,
            y: cfg.y,
            distance: cfg.distance,
            volume: cfg.volume,
            muted: cfg.muted,
        },
        sample_rate,
    );

    PreparedVoice {
        id_hash: hash_source_id(&cfg.id),
        category: VoiceCategory::from_kind(&cfg.kind),
        generator,
        spatial,
    }
}

fn prepare_all_voices(
    loader: &Arc<dyn AudioFileLoader>,
    sample_rate: f32,
    sources: &[AudioSourceConfig],
) -> Vec<PreparedVoice> {
    let mut voices = Vec::with_capacity(sources.len());
    for (idx, src) in sources.iter().enumerate() {
        voices.push(prepare_voice(loader, sample_rate, src, (idx as u64 + 1) * 1337));
    }
    voices
}

fn drain_retired_channels(channels: &Mutex<StreamChannels>) {
    if let Ok(mut ch) = channels.lock() {
        while let Ok(retired) = ch.retire_rx.pop() {
            drop(retired);
        }
        while let Ok(retired) = ch.retire_single_rx.pop() {
            drop(retired);
        }
    }
}

fn open_output_stream(handles: &Arc<SharedOutputHandles>) -> anyhow::Result<(Stream, f32)> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("No default audio output device found")?;
    let supported = device
        .default_output_config()
        .context("failed to query default output config")?;
    let sample_rate = supported.sample_rate() as f32;
    let channels = supported.channels() as usize;
    let sample_format = supported.sample_format();
    let config = supported.config();

    info!(
        sample_rate,
        channels,
        ?sample_format,
        "Starting cpal audio output stream (garjan physical synthesis)"
    );

    // Snapshot control state and release the mutex before decoding files or creating the stream.
    let (
        sources,
        master_volume,
        master_muted,
        perf_guard_paused,
        ducking_mode,
        ducking_depth,
        atmosphere_cycle,
        atmosphere_hour,
    ) = {
        let mut st = handles.control_state.lock().expect("control_state lock");
        st.sample_rate = sample_rate;
        (
            st.sources.clone(),
            st.master_volume,
            st.master_muted,
            st.perf_guard_paused,
            st.ducking_mode,
            st.ducking_depth,
            st.atmosphere_cycle.clone(),
            st.atmosphere_hour,
        )
    };

    let initial_voices = prepare_all_voices(&handles.file_loader, sample_rate, &sources);
    let telemetry_tx = handles
        .telemetry_return
        .lock()
        .ok()
        .and_then(|mut g| g.take());

    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(64);
    let (retire_tx, retire_rx) = rtrb::RingBuffer::new(32);
    let (retire_single_tx, retire_single_rx) = rtrb::RingBuffer::new(32);

    let mut mixer = AudioMixer::new(
        sample_rate,
        initial_voices,
        master_volume,
        master_muted,
        perf_guard_paused,
        ducking_mode,
        ducking_depth,
        &atmosphere_cycle,
        atmosphere_hour,
        Arc::clone(&handles.external_audio_active),
        Arc::clone(&handles.sensitivity_bits),
        Arc::clone(&handles.auto_gain),
        cmd_rx,
        retire_tx,
        retire_single_tx,
        telemetry_tx,
        Arc::clone(&handles.telemetry_return),
    );

    let err_flag = Arc::clone(&handles.stream_error_flag);
    let make_err_cb = move || {
        let flag = Arc::clone(&err_flag);
        move |err| {
            warn!("Audio stream error (scheduling reconnect): {err}");
            flag.store(true, Ordering::Release);
        }
    };

    let ch_count = channels.max(1);
    let scratch_len = RT_SCRATCH_FRAMES * ch_count;

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _| {
                mixer.process_buffer(data, ch_count);
            },
            make_err_cb(),
            None,
        )?,
        SampleFormat::I16 => {
            let mut scratch = vec![0.0f32; scratch_len];
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    let chunk_len = (scratch.len() / ch_count) * ch_count;
                    for out_chunk in data.chunks_mut(chunk_len.max(ch_count)) {
                        let n = out_chunk.len();
                        mixer.process_buffer(&mut scratch[..n], ch_count);
                        for (dst, &src) in out_chunk.iter_mut().zip(scratch[..n].iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    }
                },
                make_err_cb(),
                None,
            )?
        }
        SampleFormat::U16 => {
            let mut scratch = vec![0.0f32; scratch_len];
            device.build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    let chunk_len = (scratch.len() / ch_count) * ch_count;
                    for out_chunk in data.chunks_mut(chunk_len.max(ch_count)) {
                        let n = out_chunk.len();
                        mixer.process_buffer(&mut scratch[..n], ch_count);
                        for (dst, &src) in out_chunk.iter_mut().zip(scratch[..n].iter()) {
                            *dst = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                        }
                    }
                },
                make_err_cb(),
                None,
            )?
        }
        other => {
            anyhow::bail!("Unsupported sample format: {other:?}");
        }
    };

    stream
        .play()
        .context("failed to start cpal output stream")?;

    // Publish the new ring buffers so control methods immediately target the active stream.
    {
        let mut ch = handles.channels.lock().expect("channels lock");
        *ch = StreamChannels {
            cmd_tx,
            retire_rx,
            retire_single_rx,
        };
    }

    Ok((stream, sample_rate))
}

fn spawn_output_supervisor(
    handles: Arc<SharedOutputHandles>,
    stop_flag: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("substrata-audio-supervisor".to_string())
        .spawn(move || {
            #[cfg(windows)]
            let com_initialized = unsafe {
                windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_MULTITHREADED,
                )
            }
            .is_ok();

            let mut active_device_id = query_default_render_device_id();
            let mut current_stream: Option<Stream> = match active_device_id {
                Some(_) => match open_output_stream(&handles) {
                    Ok((s, _)) => Some(s),
                    Err(err) => {
                        warn!("Initial audio output stream failed: {err:#}");
                        None
                    }
                },
                None => {
                    warn!("No default audio output device found; awaiting device connection");
                    None
                }
            };

            let mut last_device_gen =
                crate::adapters::device_monitor::default_render_device_generation();
            let mut last_device_check = Instant::now();
            let mut last_hour_check = Instant::now();

            while !stop_flag.load(Ordering::Acquire) {
                let err_flagged = handles.stream_error_flag.swap(false, Ordering::AcqRel);
                let cur_device_gen =
                    crate::adapters::device_monitor::default_render_device_generation();
                let devmon_active = crate::adapters::device_monitor::is_device_monitor_active();
                let check_due = err_flagged
                    || cur_device_gen != last_device_gen
                    || (current_stream.is_none()
                        && last_device_check.elapsed() >= Duration::from_millis(1000))
                    || (!devmon_active && last_device_check.elapsed() >= Duration::from_millis(3000));

                if check_due {
                    last_device_gen = cur_device_gen;
                    last_device_check = Instant::now();
                    drain_retired_channels(&handles.channels);

                    let current_default = query_default_render_device_id();
                    let needs_reconnect =
                        err_flagged || current_stream.is_none() || current_default != active_device_id;

                    if needs_reconnect {
                        if current_stream.is_some() {
                            info!(
                                prev = ?active_device_id,
                                next = ?current_default,
                                err_flagged,
                                "Audio output device changed or invalidated; reconnecting stream"
                            );
                        }
                        // Drop old stream first so AudioMixer returns `telemetry_tx`.
                        drop(current_stream.take());
                        active_device_id = current_default.clone();

                        if current_default.is_none() {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                        if err_flagged {
                            // Brief settle pause after AUDCLNT_E_DEVICE_INVALIDATED.
                            for _ in 0..3 {
                                if stop_flag.load(Ordering::Acquire) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                        match open_output_stream(&handles) {
                            Ok((stream, sr)) => {
                                current_stream = Some(stream);
                                active_device_id = query_default_render_device_id();
                                info!(sample_rate = sr, device = ?active_device_id, "Reconnected cpal audio output stream");
                            }
                            Err(err) => {
                                warn!("Failed to reconnect cpal output stream: {err:#}");
                            }
                        }
                    }
                }

                // Periodically refresh local hour off the audio thread for TimeOfDayMode::Auto.
                if last_hour_check.elapsed() >= Duration::from_secs(30) {
                    last_hour_check = Instant::now();
                    let hour = chrono::Local::now().hour();
                    let maybe_update = {
                        let mut st = handles.control_state.lock().expect("control_state lock");
                        if st.atmosphere_cycle.enabled
                            && st.atmosphere_cycle.time_of_day == TimeOfDayMode::Auto
                            && st.atmosphere_hour != hour
                        {
                            st.atmosphere_hour = hour;
                            Some((st.atmosphere_cycle.clone(), hour))
                        } else {
                            None
                        }
                    };
                    if let Some((config, current_hour)) = maybe_update {
                        if let Ok(mut ch) = handles.channels.lock() {
                            let _ = ch.cmd_tx.push(AudioCommand::SetAtmosphereCycle {
                                config,
                                current_hour,
                            });
                        }
                    }
                }

                std::thread::sleep(Duration::from_millis(50));
            }

            // Drop the active CPAL stream strictly before `CoUninitialize`.
            drop(current_stream);
            drain_retired_channels(&handles.channels);

            #[cfg(windows)]
            if com_initialized {
                unsafe { windows::Win32::System::Com::CoUninitialize() };
            }
        })
        .expect("spawn audio output supervisor thread")
}

/// Real-time 3D audio engine backed by `cpal` WASAPI output and `garjan` physical modeling.
pub struct AudioEngine {
    handles: Arc<SharedOutputHandles>,
    reactivity_source: Arc<AtomicU8>,
    mood_palette_enabled: Arc<AtomicBool>,
    mood_config: Arc<Mutex<AudioMoodConfig>>,
    mood_config_gen: Arc<AtomicU64>,
    track_change_gen: Arc<AtomicU64>,
    mood_state: Arc<Mutex<AudioMoodInfo>>,
    smtc_playing: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    supervisor_thread: Option<JoinHandle<()>>,
    loopback_thread: Option<JoinHandle<()>>,
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.supervisor_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.loopback_thread.take() {
            let _ = handle.join();
        }
    }
}

impl AudioEngine {
    /// Initializes WASAPI output and starts playback + loopback FFT coordinator immediately.
    ///
    /// If `enabled` is `false` (`--no-audio`) or no audio output device exists,
    /// returns a silent ambient handle while still running WASAPI Loopback telemetry.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        enabled: bool,
        initial_preset: &AtmospherePreset,
        initial_volume: f32,
        initial_muted: bool,
        initial_reactivity_source: AudioReactivitySource,
        initial_ducking_mode: DuckingMode,
        initial_ducking_depth: f32,
        initial_sensitivity: f32,
        initial_auto_gain: bool,
        initial_mood_palette: bool,
        initial_mood_config: AudioMoodConfig,
        initial_atmosphere_cycle: AtmosphereCycleConfig,
        on_mood_update: MoodUpdateCallback,
        shm: Arc<dyn SharedMemoryRegion>,
    ) -> anyhow::Result<Self> {
        let (cmd_tx, _cmd_rx) = rtrb::RingBuffer::new(64);
        let (_retire_tx, retire_rx) = rtrb::RingBuffer::new(32);
        let (_retire_single_tx, retire_single_rx) = rtrb::RingBuffer::new(32);
        let (telemetry_tx, telemetry_rx) = rtrb::RingBuffer::<AnalyzedTelemetryFrame>::new(32);
        let file_loader: Arc<dyn AudioFileLoader> = Arc::new(SymphoniaFileLoader);

        let clamped_sens = initial_sensitivity.clamp(0.5, 4.0);
        let reactivity_source = Arc::new(AtomicU8::new(initial_reactivity_source.as_u8()));
        let sensitivity_bits = Arc::new(AtomicU32::new(clamped_sens.to_bits()));
        let auto_gain = Arc::new(AtomicBool::new(initial_auto_gain));
        let mood_palette_enabled = Arc::new(AtomicBool::new(initial_mood_palette));
        let mood_config = Arc::new(Mutex::new(initial_mood_config.sanitized()));
        let mood_config_gen = Arc::new(AtomicU64::new(0));
        let track_change_gen = Arc::new(AtomicU64::new(0));
        let mood_state = Arc::new(Mutex::new(AudioMoodInfo {
            state: if initial_mood_palette {
                AudioMoodState::WaitingForMusic
            } else {
                AudioMoodState::Disabled
            },
            confidence: 0.0,
            latched_palette: None,
            mood_id: None,
            mood_index: None,
        }));
        let smtc_playing = Arc::new(AtomicBool::new(false));
        let external_audio_active = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let loopback_thread = Some(spawn_telemetry_coordinator(
            shm,
            telemetry_rx,
            Arc::clone(&reactivity_source),
            Arc::clone(&sensitivity_bits),
            Arc::clone(&auto_gain),
            Arc::clone(&mood_palette_enabled),
            Arc::clone(&mood_config),
            Arc::clone(&mood_config_gen),
            Arc::clone(&track_change_gen),
            Arc::clone(&mood_state),
            on_mood_update,
            Arc::clone(&smtc_playing),
            Arc::clone(&external_audio_active),
            Arc::clone(&stop_flag),
        ));

        let initial_hour = chrono::Local::now().hour();
        let handles = Arc::new(SharedOutputHandles {
            control_state: Mutex::new(OutputControlState {
                sample_rate: 48_000.0,
                sources: initial_preset.audio_sources.clone(),
                master_volume: initial_volume.clamp(0.0, 2.0),
                master_muted: initial_muted,
                ducking_mode: initial_ducking_mode,
                ducking_depth: initial_ducking_depth.clamp(0.0, 0.95),
                atmosphere_cycle: initial_atmosphere_cycle,
                atmosphere_hour: initial_hour,
                perf_guard_paused: false,
            }),
            channels: Mutex::new(StreamChannels {
                cmd_tx,
                retire_rx,
                retire_single_rx,
            }),
            file_loader,
            external_audio_active,
            sensitivity_bits,
            auto_gain,
            telemetry_return: Arc::new(Mutex::new(Some(telemetry_tx))),
            stream_error_flag: Arc::new(AtomicBool::new(false)),
        });

        let supervisor_thread = if enabled {
            Some(spawn_output_supervisor(
                Arc::clone(&handles),
                Arc::clone(&stop_flag),
            ))
        } else {
            info!("Audio engine ambient output disabled (--no-audio); loopback FFT remains active");
            None
        };

        Ok(Self {
            handles,
            reactivity_source,
            mood_palette_enabled,
            mood_config,
            mood_config_gen,
            track_change_gen,
            mood_state,
            smtc_playing,
            stop_flag,
            supervisor_thread,
            loopback_thread,
        })
    }

    /// Builds voices off-thread and atomically replaces the active preset sources.
    pub fn apply_preset(&self, preset: &AtmospherePreset) {
        self.apply_sources(&preset.audio_sources);
    }

    /// Builds voices off-thread and atomically replaces the active audio sources.
    pub fn apply_sources(&self, sources: &[AudioSourceConfig]) {
        let sample_rate = {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.sources = sources.to_vec();
            st.sample_rate
        };
        drain_retired_channels(&self.handles.channels);
        let voices = prepare_all_voices(&self.handles.file_loader, sample_rate, sources);
        self.send_command(AudioCommand::ReplaceVoices(voices));
    }

    /// Rebuilds and atomically swaps a single voice without interrupting sibling layers.
    pub fn replace_single_source(&self, source: &AudioSourceConfig) {
        let sample_rate = {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            if let Some(existing) = st.sources.iter_mut().find(|s| s.id == source.id) {
                *existing = source.clone();
            } else {
                st.sources.push(source.clone());
            }
            st.sample_rate
        };
        drain_retired_channels(&self.handles.channels);
        let seed = hash_source_id(&source.id);
        let voice = prepare_voice(&self.handles.file_loader, sample_rate, source, seed);
        self.send_command(AudioCommand::ReplaceSingleVoice(voice));
    }

    /// Updates spatial position, distance, volume, or mute state of an active source
    /// using a zero-allocation `Copy` command.
    pub fn update_source(&self, source: AudioSourceConfig) {
        let slot_hint = {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            if let Some(idx) = st.sources.iter().position(|s| s.id == source.id) {
                st.sources[idx] = source.clone();
                Some(idx)
            } else {
                None
            }
        };
        drain_retired_channels(&self.handles.channels);
        let update = SourceSpatialUpdate {
            id_hash: hash_source_id(&source.id),
            slot_hint,
            spatial: SpatialParams {
                x: source.x,
                y: source.y,
                distance: source.distance,
                volume: source.volume,
                muted: source.muted,
            },
        };
        self.send_command(AudioCommand::UpdateSource(update));
    }

    pub fn set_master_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 2.0);
        {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.master_volume = clamped;
        }
        self.send_command(AudioCommand::SetMasterVolume(clamped));
    }

    pub fn set_master_mute(&self, muted: bool) {
        {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.master_muted = muted;
        }
        self.send_command(AudioCommand::SetMasterMute(muted));
    }

    pub fn set_reactivity_source(&self, source: AudioReactivitySource) {
        self.reactivity_source
            .store(source.as_u8(), Ordering::Release);
    }

    pub fn set_ducking_config(&self, mode: DuckingMode, depth: f32) {
        let clamped = depth.clamp(0.0, 0.95);
        {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.ducking_mode = mode;
            st.ducking_depth = clamped;
        }
        self.send_command(AudioCommand::SetDuckingConfig {
            mode,
            depth: clamped,
        });
    }

    pub fn set_atmosphere_cycle(&self, config: AtmosphereCycleConfig) {
        let current_hour = chrono::Local::now().hour();
        {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.atmosphere_cycle = config.clone();
            st.atmosphere_hour = current_hour;
        }
        self.send_command(AudioCommand::SetAtmosphereCycle {
            config,
            current_hour,
        });
    }

    pub fn set_smtc_playing(&self, playing: bool) {
        self.smtc_playing.store(playing, Ordering::Release);
    }

    pub fn set_audio_sensitivity(&self, sensitivity: f32, auto_gain: bool) {
        let clamped = sensitivity.clamp(0.5, 4.0);
        self.handles
            .sensitivity_bits
            .store(clamped.to_bits(), Ordering::Release);
        self.handles.auto_gain.store(auto_gain, Ordering::Release);
    }

    pub fn set_audio_mood_palette(&self, enabled: bool) {
        self.mood_palette_enabled.store(enabled, Ordering::Release);
        if !enabled {
            if let Ok(mut g) = self.mood_state.lock() {
                *g = AudioMoodInfo {
                    state: AudioMoodState::Disabled,
                    confidence: 0.0,
                    latched_palette: None,
                    mood_id: None,
                    mood_index: None,
                };
            }
        }
    }

    pub fn set_audio_mood_config(&self, config: AudioMoodConfig) {
        if let Ok(mut g) = self.mood_config.lock() {
            *g = config.sanitized();
        }
        self.mood_config_gen.fetch_add(1, Ordering::AcqRel);
    }

    /// Signals that the active external media track changed so the mood detector
    /// can smoothly refresh its latched palette on continuous playlists.
    pub fn notify_track_changed(&self) {
        self.track_change_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn set_performance_guard_pause(&self, paused: bool) {
        {
            let mut st = self.handles.control_state.lock().expect("control_state lock");
            st.perf_guard_paused = paused;
        }
        self.send_command(AudioCommand::SetPerformanceGuardPause(paused));
    }

    pub fn audio_mood_snapshot(&self) -> AudioMoodInfo {
        self.mood_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn send_command(&self, cmd: AudioCommand) {
        if let Ok(mut ch) = self.handles.channels.lock() {
            if ch.cmd_tx.push(cmd).is_err() {
                warn!("Audio command ring buffer full; dropping command");
            }
        }
    }
}
