//! Lock-free, zero-allocation real-time audio mixer executing inside the CPAL callback.

use crate::domain::analyzer::AudioAnalyzer;
use crate::domain::ducking::DuckingEnvelope;
use crate::domain::spatial::OnePoleSmoother;
use crate::ports::{AnalyzedTelemetryFrame, AudioCommand, PreparedVoice, VoiceCategory};
use fundsp::prelude32::*;
use shared_protocol::config::{
    AtmosphereCycleConfig, DuckingMode, TimeOfDayMode, WeatherCondition,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Smooth per-generator gain targets derived from the active Day/Night & Weather cycle.
struct AtmosphereCycleGainTargets {
    rain: OnePoleSmoother,
    wind: OnePoleSmoother,
    fire: OnePoleSmoother,
    ambience: OnePoleSmoother,
    pad: OnePoleSmoother,
}

impl AtmosphereCycleGainTargets {
    fn new(sample_rate: f32, initial: &AtmosphereCycleConfig, current_hour: u32) -> Self {
        let mut s = Self {
            rain: OnePoleSmoother::new(1.0, sample_rate, 0.25),
            wind: OnePoleSmoother::new(1.0, sample_rate, 0.25),
            fire: OnePoleSmoother::new(1.0, sample_rate, 0.25),
            ambience: OnePoleSmoother::new(1.0, sample_rate, 0.25),
            pad: OnePoleSmoother::new(1.0, sample_rate, 0.25),
        };
        s.apply(initial, current_hour);
        s
    }

    fn apply(&mut self, cfg: &AtmosphereCycleConfig, hour_0_23: u32) {
        if !cfg.enabled {
            self.rain.set_target(1.0);
            self.wind.set_target(1.0);
            self.fire.set_target(1.0);
            self.ambience.set_target(1.0);
            self.pad.set_target(1.0);
            return;
        }
        let tod = cfg.time_of_day.resolve_for_hour(hour_0_23);
        let (rain_m, wind_m, amb_m) = match cfg.weather {
            WeatherCondition::Clear => (0.45, 0.70, 1.10),
            WeatherCondition::Rain => (1.15, 1.05, 0.85),
            WeatherCondition::Storm => (1.55, 1.45, 0.65),
        };
        let (fire_m, pad_m) = match tod {
            TimeOfDayMode::Morning | TimeOfDayMode::Day => (0.75, 0.90),
            TimeOfDayMode::Sunset => (1.10, 1.05),
            TimeOfDayMode::Night | TimeOfDayMode::Auto => (1.25, 1.15),
        };
        self.rain.set_target(rain_m);
        self.wind.set_target(wind_m);
        self.fire.set_target(fire_m);
        self.ambience.set_target(amb_m);
        self.pad.set_target(pad_m);
    }

    #[inline]
    fn step_frame(&mut self) -> (f32, f32, f32, f32, f32) {
        (
            self.rain.next(),
            self.wind.next(),
            self.fire.next(),
            self.ambience.next(),
            self.pad.next(),
        )
    }

    #[inline]
    fn pick(gains: (f32, f32, f32, f32, f32), category: VoiceCategory) -> f32 {
        match category {
            VoiceCategory::ProceduralRain => gains.0,
            VoiceCategory::ProceduralWind => gains.1,
            VoiceCategory::ProceduralFire => gains.2,
            VoiceCategory::ProceduralAmbience => gains.3,
            VoiceCategory::AmbientPad => gains.4,
            VoiceCategory::AudioFile => 1.0,
        }
    }
}

/// Real-time audio callback state: never locks a mutex and never allocates/frees memory.
pub struct AudioMixer {
    voices: Vec<PreparedVoice>,
    reverb: Box<dyn AudioUnit>,
    master_volume: OnePoleSmoother,
    master_mute_gain: OnePoleSmoother,
    guard_pause_gain: OnePoleSmoother,
    master_muted: bool,
    ducking: DuckingEnvelope,
    cycle_gains: AtmosphereCycleGainTargets,
    external_audio_active: Arc<AtomicBool>,
    sensitivity_bits: Arc<AtomicU32>,
    auto_gain: Arc<AtomicBool>,
    cmd_rx: rtrb::Consumer<AudioCommand>,
    retire_tx: rtrb::Producer<Vec<PreparedVoice>>,
    retire_single_tx: rtrb::Producer<PreparedVoice>,
    telemetry_tx: Option<rtrb::Producer<AnalyzedTelemetryFrame>>,
    telemetry_return: Arc<Mutex<Option<rtrb::Producer<AnalyzedTelemetryFrame>>>>,
    analyzer: AudioAnalyzer,
    rms_accum: f32,
    rms_count: u32,
}

impl Drop for AudioMixer {
    fn drop(&mut self) {
        // Return the SPSC telemetry producer off the RT callback so a reconnected output
        // stream can seamlessly continue feeding the loopback coordinator.
        if let Some(tx) = self.telemetry_tx.take() {
            if let Ok(mut guard) = self.telemetry_return.lock() {
                *guard = Some(tx);
            }
        }
    }
}

impl AudioMixer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sample_rate: f32,
        initial_voices: Vec<PreparedVoice>,
        initial_volume: f32,
        initial_muted: bool,
        initial_perf_guard_paused: bool,
        ducking_mode: DuckingMode,
        ducking_depth: f32,
        initial_atmosphere_cycle: &AtmosphereCycleConfig,
        initial_hour: u32,
        external_audio_active: Arc<AtomicBool>,
        sensitivity_bits: Arc<AtomicU32>,
        auto_gain: Arc<AtomicBool>,
        cmd_rx: rtrb::Consumer<AudioCommand>,
        retire_tx: rtrb::Producer<Vec<PreparedVoice>>,
        retire_single_tx: rtrb::Producer<PreparedVoice>,
        telemetry_tx: Option<rtrb::Producer<AnalyzedTelemetryFrame>>,
        telemetry_return: Arc<Mutex<Option<rtrb::Producer<AnalyzedTelemetryFrame>>>>,
    ) -> Self {
        let mut reverb = Box::new(reverb_stereo(12.0, 2.8, 0.45));
        reverb.set_sample_rate(sample_rate as f64);
        reverb.allocate();

        let mut analyzer = AudioAnalyzer::new(sample_rate);
        analyzer.set_sensitivity(f32::from_bits(sensitivity_bits.load(Ordering::Relaxed)));
        analyzer.set_auto_gain(auto_gain.load(Ordering::Relaxed));

        let mut voices = Vec::with_capacity(std::cmp::Ord::max(initial_voices.len(), 16));
        voices.extend(initial_voices);

        Self {
            voices,
            reverb,
            master_volume: OnePoleSmoother::new(initial_volume.clamp(0.0, 2.0), sample_rate, 0.02),
            master_mute_gain: OnePoleSmoother::new(
                if initial_muted { 0.0 } else { 1.0 },
                sample_rate,
                0.02,
            ),
            guard_pause_gain: OnePoleSmoother::new(
                if initial_perf_guard_paused { 0.0 } else { 1.0 },
                sample_rate,
                0.15,
            ),
            master_muted: initial_muted,
            ducking: DuckingEnvelope::new(ducking_mode, ducking_depth, sample_rate),
            cycle_gains: AtmosphereCycleGainTargets::new(
                sample_rate,
                initial_atmosphere_cycle,
                initial_hour,
            ),
            external_audio_active,
            sensitivity_bits,
            auto_gain,
            cmd_rx,
            retire_tx,
            retire_single_tx,
            telemetry_tx,
            telemetry_return,
            analyzer,
            rms_accum: 0.0,
            rms_count: 0,
        }
    }

    /// Processes one audio callback buffer of interleaved `channels`-channel `f32` samples.
    pub fn process_buffer(&mut self, output: &mut [f32], channels: usize) {
        self.drain_commands();

        let sens = f32::from_bits(self.sensitivity_bits.load(Ordering::Relaxed));
        self.analyzer.set_sensitivity(sens);
        self.analyzer
            .set_auto_gain(self.auto_gain.load(Ordering::Relaxed));

        let ext_active = self.external_audio_active.load(Ordering::Relaxed);
        let ch = std::cmp::Ord::max(channels, 1);

        // Zero-CPU idle bypass when master gain (volume, mute, or Performance Guard pause) is silent.
        let target_gain = self.master_volume.target()
            * self.master_mute_gain.target()
            * self.guard_pause_gain.target();
        let current_gain = self.master_volume.current()
            * self.master_mute_gain.current()
            * self.guard_pause_gain.current();
        if target_gain < 1e-5 && current_gain < 1e-5 {
            output.fill(0.0);
            if self.analyzer.overall > 1e-4 {
                self.analyzer.reset_silence();
                self.rms_accum = 0.0;
                self.rms_count = 0;
                if let Some(ref mut tx) = self.telemetry_tx {
                    let _ = tx.push(AnalyzedTelemetryFrame {
                        bass: 0.0,
                        mid: 0.0,
                        high: 0.0,
                        overall: 0.0,
                        spectral_flux: 0.0,
                        rms: 0.0,
                        master_muted: self.master_muted,
                        spectrum: [0.0; shared_protocol::shm::SPECTRUM_BANDS],
                        waveform: [128u8; shared_protocol::shm::WAVEFORM_SAMPLES],
                    });
                }
            }
            return;
        }

        for frame in output.chunks_mut(ch) {
            let duck_env = self.ducking.step(ext_active);
            let cycle_frame = self.cycle_gains.step_frame();
            let mut dry_l = 0.0f32;
            let mut dry_r = 0.0f32;
            let mut wet_l = 0.0f32;
            let mut wet_r = 0.0f32;

            for voice in &mut self.voices {
                let is_pad = voice.category == VoiceCategory::AmbientPad;
                let v_duck = self.ducking.gain_for_voice(is_pad, duck_env);
                let v_cycle = AtmosphereCycleGainTargets::pick(cycle_frame, voice.category);
                let v_gain = v_duck * v_cycle;
                let (in_l, in_r) = voice.generator.next_stereo();
                let (dl, dr, wl, wr) = voice.spatial.process_stereo(in_l * v_gain, in_r * v_gain);
                dry_l += dl;
                dry_r += dr;
                wet_l += wl;
                wet_r += wr;
            }

            let (rev_l, rev_r) = self.reverb.filter_stereo(wet_l, wet_r);
            let gain = self.master_volume.next()
                * self.master_mute_gain.next()
                * self.guard_pause_gain.next();

            let out_l = ((dry_l + rev_l * 0.55) * gain).tanh();
            let out_r = ((dry_r + rev_r * 0.55) * gain).tanh();

            if ch == 1 {
                frame[0] = 0.5 * (out_l + out_r);
            } else {
                frame[0] = out_l;
                frame[1] = out_r;
                for extra in frame.iter_mut().skip(2) {
                    *extra = 0.0;
                }
            }

            let mono = 0.5 * (out_l + out_r);
            self.rms_accum += mono * mono;
            self.rms_count += 1;

            if self.analyzer.push_stereo(out_l, out_r) {
                let rms = if self.rms_count > 0 {
                    (self.rms_accum / self.rms_count as f32).sqrt()
                } else {
                    0.0
                };
                self.rms_accum = 0.0;
                self.rms_count = 0;

                if let Some(ref mut tx) = self.telemetry_tx {
                    let _ = tx.push(AnalyzedTelemetryFrame {
                        bass: self.analyzer.bass,
                        mid: self.analyzer.mid,
                        high: self.analyzer.high,
                        overall: self.analyzer.overall,
                        spectral_flux: self.analyzer.spectral_flux,
                        rms,
                        master_muted: self.master_muted,
                        spectrum: self.analyzer.spectrum,
                        waveform: self.analyzer.waveform,
                    });
                }
            }
        }
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            match cmd {
                AudioCommand::ReplaceVoices(new_voices) => {
                    // Swap and send old voices off-thread for deallocation so the audio
                    // callback never invokes `free()`.
                    let old = std::mem::replace(&mut self.voices, new_voices);
                    let _ = self.retire_tx.push(old);
                }
                AudioCommand::ReplaceSingleVoice(new_voice) => {
                    if let Some(idx) = self
                        .voices
                        .iter()
                        .position(|v| v.id_hash == new_voice.id_hash)
                    {
                        let old = std::mem::replace(&mut self.voices[idx], new_voice);
                        let _ = self.retire_single_tx.push(old);
                    } else if self.voices.len() < self.voices.capacity() {
                        self.voices.push(new_voice);
                    } else {
                        let _ = self.retire_single_tx.push(new_voice);
                    }
                }
                AudioCommand::UpdateSource(update) => {
                    let matched = update
                        .slot_hint
                        .and_then(|idx| self.voices.get_mut(idx))
                        .filter(|v| v.id_hash == update.id_hash);
                    if let Some(voice) = matched {
                        voice.spatial.update_params(&update.spatial);
                    } else if let Some(voice) =
                        self.voices.iter_mut().find(|v| v.id_hash == update.id_hash)
                    {
                        voice.spatial.update_params(&update.spatial);
                    }
                }
                AudioCommand::SetMasterVolume(vol) => {
                    self.master_volume.set_target(vol.clamp(0.0, 2.0));
                }
                AudioCommand::SetMasterMute(muted) => {
                    self.master_muted = muted;
                    self.master_mute_gain
                        .set_target(if muted { 0.0 } else { 1.0 });
                }
                AudioCommand::SetDuckingConfig { mode, depth } => {
                    self.ducking.set_config(mode, depth);
                }
                AudioCommand::SetAtmosphereCycle {
                    config,
                    current_hour,
                } => {
                    self.cycle_gains.apply(&config, current_hour);
                }
                AudioCommand::SetPerformanceGuardPause(paused) => {
                    self.guard_pause_gain
                        .set_target(if paused { 0.0 } else { 1.0 });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::generators::SoundGenerator;
    use crate::domain::spatial::{SpatialParams, SpatialVoiceProcessor};
    use crate::ports::{hash_source_id, SourceSpatialUpdate};
    use shared_protocol::config::{AudioSourceKind, RainIntensity};

    fn assert_copy<T: Copy>() {}

    #[test]
    fn source_spatial_update_is_copy() {
        assert_copy::<SourceSpatialUpdate>();
        assert_copy::<VoiceCategory>();
    }

    #[test]
    fn mixer_updates_source_by_slot_hint_and_hash_without_strings() {
        let (mut cmd_tx, cmd_rx) = rtrb::RingBuffer::new(16);
        let (retire_tx, _retire_rx) = rtrb::RingBuffer::new(8);
        let (retire_single_tx, _retire_single_rx) = rtrb::RingBuffer::new(8);
        let (telemetry_tx, _telemetry_rx) = rtrb::RingBuffer::new(8);
        let telemetry_return = Arc::new(Mutex::new(None));

        let id_hash = hash_source_id("window-rain");
        let kind = AudioSourceKind::ProceduralRain {
            intensity: RainIntensity::Moderate,
        };
        let initial_spatial = SpatialParams {
            x: -0.5,
            y: 0.4,
            distance: 1.0,
            volume: 0.8,
            muted: false,
        };
        let voice = PreparedVoice {
            id_hash,
            category: VoiceCategory::from_kind(&kind),
            generator: SoundGenerator::from_kind(&kind, 48_000.0, 42, None),
            spatial: SpatialVoiceProcessor::new(&initial_spatial, 48_000.0),
        };

        let mut mixer = AudioMixer::new(
            48_000.0,
            vec![voice],
            1.0,
            false,
            false,
            DuckingMode::Off,
            0.5,
            &AtmosphereCycleConfig::default(),
            12,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU32::new(1.0f32.to_bits())),
            Arc::new(AtomicBool::new(false)),
            cmd_rx,
            retire_tx,
            retire_single_tx,
            Some(telemetry_tx),
            Arc::clone(&telemetry_return),
        );

        let update = SourceSpatialUpdate {
            id_hash,
            slot_hint: Some(0),
            spatial: SpatialParams {
                x: 0.8,
                y: 0.2,
                distance: 1.2,
                volume: 0.5,
                muted: true,
            },
        };
        cmd_tx.push(AudioCommand::UpdateSource(update)).unwrap();
        let mut buf = [0.0f32; 128];
        mixer.process_buffer(&mut buf, 2);

        // Verify telemetry producer is returned on Drop.
        drop(mixer);
        assert!(telemetry_return.lock().unwrap().is_some());
    }

    #[test]
    fn atmosphere_cycle_gains_use_supplied_hour() {
        let cfg = AtmosphereCycleConfig {
            enabled: true,
            time_of_day: TimeOfDayMode::Auto,
            weather: WeatherCondition::Storm,
        };
        let mut gains = AtmosphereCycleGainTargets::new(48_000.0, &cfg, 12);
        // Step 1s (4x the 0.25s smoother time constant) so day vs night targets settle.
        for _ in 0..48_000 {
            gains.step_frame();
        }
        let day_fire = gains.fire.current();
        assert!(day_fire < 0.8, "expected day fire target ~0.75, got {day_fire}");

        gains.apply(&cfg, 23);
        for _ in 0..48_000 {
            gains.step_frame();
        }
        let night_fire = gains.fire.current();
        assert!(night_fire > 1.2, "expected night fire target ~1.25, got {night_fire}");
    }
}
