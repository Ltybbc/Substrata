//! Zero-allocation real-time audio envelope and 64-band FFT spectrum analyzer.

use shared_protocol::config::{AudioMoodConfig, MoodPaletteMode};
use shared_protocol::mood_catalog::{
    classify_mood, compute_full_spectrum_palette, compute_two_color_mood_palette, mood_by_index,
    mood_feature_distance, AcousticFeatures,
};
use shared_protocol::shm::{SPECTRUM_BANDS, WAVEFORM_SAMPLES};
use std::f32::consts::TAU;

const FFT_SIZE: usize = 1024;
const HOP_SIZE: usize = 256;

// Auto-Gain Control (AGC) constants.
const AGC_NOISE_FLOOR: f32 = 0.0012; // ~ -58 dBFS (keeps silence/floor noise cleanly at 0)
const AGC_TARGET_LEVEL: f32 = 0.30;
const AGC_MAX_GAIN: f32 = 12.0;

// Zero-allocation Music vs Speech/Silence detector (~2.0 s rolling window on normalized spectrum).
const MOOD_WINDOW_SLOTS: usize = 92;
const MOOD_MIN_SLOTS: usize = 36;
const MOOD_CONFIRM_STREAK: u32 = 8;
const MOOD_GAP_SLOTS_FOR_RELATCH: u32 = 65;
// Dynamic Mood Drift tracking (re-latches smoothly when music shifts without silence).
const MOOD_DRIFT_THRESHOLD: f32 = 0.15;
const MOOD_DRIFT_CONFIRM_SLOTS: u32 = 36;
const MOOD_DRIFT_COOLDOWN_SLOTS: u32 = 52;
// Periodic gentle refresh when spectral profile noticeably shifted over ~3.8 s.
const MOOD_SOFT_REFRESH_SLOTS: u32 = 180;
const MOOD_SOFT_REFRESH_THRESHOLD: f32 = 0.085;
// Label hysteresis & cooldown: keep the displayed mood name steady (~8 s minimum hold)
// while palette tints smoothly breathe and evolve with the music.
const MOOD_LABEL_COOLDOWN_SLOTS: u32 = 375;
const MOOD_LABEL_CONFIRM_SLOTS: u32 = 45;
const MOOD_LABEL_HYSTERESIS_FACTOR: f32 = 0.86;

#[derive(Debug, Clone, Copy, Default)]
struct MoodFrameSample {
    norm_energy: f32,
    linear_energy: f32,
    bass_share: f32,
    mid_share: f32,
    high_share: f32,
    tonality: f32,
    centroid: f32,
    flux: f32,
}

/// Real-time zero-allocation Music vs Speech/Silence detector with palette latching.
pub struct MusicMoodDetector {
    samples: [MoodFrameSample; MOOD_WINDOW_SLOTS],
    write_idx: usize,
    filled: usize,
    prev_mags: [f32; SPECTRUM_BANDS],
    hops_per_slot: usize,
    hop_accum: usize,
    accum_norm_energy: f32,
    accum_linear_energy: f32,
    accum_bass: f32,
    accum_mid: f32,
    accum_high: f32,
    accum_tonality: f32,
    accum_centroid: f32,
    accum_flux: f32,

    confidence: f32,
    is_music_active: bool,
    music_confirm_streak: u32,
    non_music_streak: u32,
    mood_drift_streak: u32,
    slots_since_latch: u32,
    soft_relatch_requested: bool,
    latched_palette: Option<[[f32; 4]; 4]>,
    last_latched_features: [f32; 5],

    // Stage 6A: full-spectrum 100-mood classifier + label hysteresis + 2-color presets.
    mood_config: AudioMoodConfig,
    latched_mood_idx: Option<usize>,
    candidate_mood_idx: Option<usize>,
    candidate_mood_streak: u32,
    slots_since_label_change: u32,
    last_features: AcousticFeatures,
    label_changed: bool,
}

impl MusicMoodDetector {
    pub fn new(sample_rate: f32) -> Self {
        let hops_per_sec = sample_rate / HOP_SIZE as f32;
        let hops_per_slot = (hops_per_sec / 46.875).round().max(1.0) as usize;
        Self {
            samples: [MoodFrameSample::default(); MOOD_WINDOW_SLOTS],
            write_idx: 0,
            filled: 0,
            prev_mags: [0.0; SPECTRUM_BANDS],
            hops_per_slot,
            hop_accum: 0,
            accum_norm_energy: 0.0,
            accum_linear_energy: 0.0,
            accum_bass: 0.0,
            accum_mid: 0.0,
            accum_high: 0.0,
            accum_tonality: 0.0,
            accum_centroid: 0.0,
            accum_flux: 0.0,
            confidence: 0.0,
            is_music_active: false,
            music_confirm_streak: 0,
            non_music_streak: MOOD_GAP_SLOTS_FOR_RELATCH,
            mood_drift_streak: 0,
            slots_since_latch: 0,
            soft_relatch_requested: false,
            latched_palette: None,
            last_latched_features: [0.0; 5],
            mood_config: AudioMoodConfig::default(),
            latched_mood_idx: None,
            candidate_mood_idx: None,
            candidate_mood_streak: 0,
            slots_since_label_change: MOOD_LABEL_COOLDOWN_SLOTS,
            last_features: AcousticFeatures::default(),
            label_changed: false,
        }
    }

    pub fn set_mood_config(&mut self, cfg: AudioMoodConfig) {
        self.mood_config = cfg.sanitized();
    }

    /// Recomputes the latched palette immediately when the user switches mood mode or 2-color preset.
    pub fn recompute_palette_for_config(&mut self) -> Option<[[f32; 4]; 4]> {
        if self.latched_palette.is_none() {
            return None;
        }
        let active_idx = self.latched_mood_idx.unwrap_or(0);
        let pal = self.build_palette(self.last_features, active_idx);
        self.latched_palette = Some(pal);
        Some(pal)
    }

    fn build_palette(&self, features: AcousticFeatures, mood_idx: usize) -> [[f32; 4]; 4] {
        match self.mood_config.mode {
            MoodPaletteMode::FullSpectrumAuto => compute_full_spectrum_palette(features, mood_idx),
            MoodPaletteMode::TwoColorPreset => {
                let (color_a, color_b) = self.mood_config.active_two_color_pair();
                compute_two_color_mood_palette(color_a, color_b, features)
            }
        }
    }

    pub fn reset_latch(&mut self) {
        self.latched_palette = None;
        self.is_music_active = false;
        self.music_confirm_streak = 0;
        self.non_music_streak = MOOD_GAP_SLOTS_FOR_RELATCH;
        self.mood_drift_streak = 0;
        self.slots_since_latch = 0;
        self.soft_relatch_requested = false;
        self.confidence = 0.0;
        self.latched_mood_idx = None;
        self.candidate_mood_idx = None;
        self.candidate_mood_streak = 0;
        self.slots_since_label_change = MOOD_LABEL_COOLDOWN_SLOTS;
        self.label_changed = false;
    }

    /// Requests a smooth re-latch once the new track's audio fills the rolling window
    /// (e.g. when SMTC reports a track change in a continuous browser playlist).
    pub fn request_soft_relatch(&mut self) {
        self.soft_relatch_requested = true;
        self.slots_since_latch = MOOD_DRIFT_COOLDOWN_SLOTS;
        self.mood_drift_streak = 0;
    }

    pub fn confidence(&self) -> f32 {
        self.confidence
    }

    pub fn is_music_active(&self) -> bool {
        self.is_music_active
    }

    pub fn latched_palette(&self) -> Option<[[f32; 4]; 4]> {
        self.latched_palette
    }

    pub fn latched_mood_index(&self) -> Option<usize> {
        self.latched_mood_idx
    }

    pub fn latched_mood_id(&self) -> Option<&'static str> {
        self.latched_mood_idx.map(|i| mood_by_index(i).id)
    }

    pub fn take_label_changed(&mut self) -> bool {
        let changed = self.label_changed;
        self.label_changed = false;
        changed
    }

    /// Feeds one FFT frame feature summary (AGC-normalized loudness gate + linear scale-invariant
    /// spectral/continuity features); returns `Some(palette)` when a new palette is latched.
    #[allow(clippy::too_many_arguments)]
    fn push_fft_frame(
        &mut self,
        band_mags: &[f32; SPECTRUM_BANDS],
        norm_energy: f32,
        linear_energy: f32,
        bass_share: f32,
        mid_share: f32,
        high_share: f32,
        tonality: f32,
        centroid: f32,
    ) -> Option<[[f32; 4]; 4]> {
        let mut flux = 0.0f32;
        for (i, &m) in band_mags.iter().enumerate() {
            let diff = m - self.prev_mags[i];
            if diff > 0.0 {
                flux += diff;
            }
            self.prev_mags[i] = m;
        }
        let norm_flux = (flux / (SPECTRUM_BANDS as f32 * 0.25)).clamp(0.0, 1.0);

        self.accum_norm_energy += norm_energy;
        self.accum_linear_energy += linear_energy;
        self.accum_bass += bass_share;
        self.accum_mid += mid_share;
        self.accum_high += high_share;
        self.accum_tonality += tonality;
        self.accum_centroid += centroid;
        self.accum_flux += norm_flux;
        self.hop_accum += 1;

        if self.hop_accum < self.hops_per_slot {
            return None;
        }

        let inv = 1.0 / self.hop_accum as f32;
        let sample = MoodFrameSample {
            norm_energy: self.accum_norm_energy * inv,
            linear_energy: self.accum_linear_energy * inv,
            bass_share: self.accum_bass * inv,
            mid_share: self.accum_mid * inv,
            high_share: self.accum_high * inv,
            tonality: self.accum_tonality * inv,
            centroid: self.accum_centroid * inv,
            flux: self.accum_flux * inv,
        };
        self.hop_accum = 0;
        self.accum_norm_energy = 0.0;
        self.accum_linear_energy = 0.0;
        self.accum_bass = 0.0;
        self.accum_mid = 0.0;
        self.accum_high = 0.0;
        self.accum_tonality = 0.0;
        self.accum_centroid = 0.0;
        self.accum_flux = 0.0;

        self.samples[self.write_idx] = sample;
        self.write_idx = (self.write_idx + 1) % MOOD_WINDOW_SLOTS;
        if self.filled < MOOD_WINDOW_SLOTS {
            self.filled += 1;
        }

        self.slots_since_latch = self.slots_since_latch.saturating_add(1);
        self.slots_since_label_change = self.slots_since_label_change.saturating_add(1);

        let n = self.filled;
        if n == 0 {
            self.confidence = 0.0;
            return None;
        }

        let mut mean_norm_e = 0.0f32;
        let mut mean_lin_e = 0.0f32;
        let mut max_lin_e = 0.0f32;
        let mut mean_bass = 0.0f32;
        let mut mean_mid = 0.0f32;
        let mut mean_high = 0.0f32;
        let mut mean_tonality = 0.0f32;
        let mut mean_centroid = 0.0f32;
        let mut mean_flux = 0.0f32;

        for s in &self.samples[..n] {
            mean_norm_e += s.norm_energy;
            mean_lin_e += s.linear_energy;
            if s.linear_energy > max_lin_e {
                max_lin_e = s.linear_energy;
            }
            mean_bass += s.bass_share;
            mean_mid += s.mid_share;
            mean_high += s.high_share;
            mean_tonality += s.tonality;
            mean_centroid += s.centroid;
            mean_flux += s.flux;
        }
        let inv_n = 1.0 / n as f32;
        mean_norm_e *= inv_n;
        mean_lin_e *= inv_n;
        mean_bass *= inv_n;
        mean_mid *= inv_n;
        mean_high *= inv_n;
        mean_tonality *= inv_n;
        mean_centroid *= inv_n;
        mean_flux *= inv_n;

        // AGC-normalized silence gate so quiet YouTube/series music is never dropped as silence.
        if mean_norm_e <= 0.03 || max_lin_e <= 1e-6 {
            self.confidence = 0.0;
            self.is_music_active = false;
            self.music_confirm_streak = 0;
            self.mood_drift_streak = 0;
            self.non_music_streak = self.non_music_streak.saturating_add(1);
            return None;
        }

        // Scale-invariant continuity computed on linear FFT RMS relative to window peak
        // (immune to dB compression and spectrum release-smearing across speech pauses).
        let active_thresh = max_lin_e * 0.22;
        let mut active_count = 0usize;
        let mut var_e = 0.0f32;
        for s in &self.samples[..n] {
            if s.linear_energy > active_thresh {
                active_count += 1;
            }
            let d = s.linear_energy - mean_lin_e;
            var_e += d * d;
        }
        let active_ratio = active_count as f32 * inv_n;
        let std_e = (var_e * inv_n).sqrt();
        let cv = std_e / mean_lin_e.max(1e-6);

        // Continuity favors sustained energy without choppy speech pauses.
        let active_score = ((active_ratio - 0.30) / 0.35).clamp(0.0, 1.0);
        let steady_score = (1.0 - (cv - 0.25) / 0.85).clamp(0.0, 1.0);
        let continuity = (active_score * 0.65 + steady_score * 0.35).clamp(0.0, 1.0);

        // Spectral richness favors music (bass + upper harmonics) over mid-only dialogue.
        let outer_energy = (mean_bass + mean_high).clamp(0.0, 1.0);
        let outer_score = (outer_energy / 0.28).clamp(0.0, 1.0);
        let mid_penalty = if mean_mid > 0.86 {
            ((0.98 - mean_mid) / 0.12).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let richness = (outer_score * mid_penalty).clamp(0.0, 1.0);

        // Tonality distinguishes pitched music from broadband noise (rain, wind, hiss).
        let tonality_score = ((mean_tonality - 0.12) / 0.38).clamp(0.0, 1.0);

        let raw_conf = (continuity * 0.42 + richness * 0.30 + tonality_score * 0.28).clamp(0.0, 1.0);
        self.confidence = self.confidence * 0.65 + raw_conf * 0.35;

        if n < MOOD_MIN_SLOTS {
            return None;
        }

        if self.confidence >= 0.48 {
            self.music_confirm_streak = self.music_confirm_streak.saturating_add(1);
            if self.music_confirm_streak >= MOOD_CONFIRM_STREAK {
                self.is_music_active = true;
                let dynamics = (mean_flux * 2.5 + cv * 0.35).clamp(0.0, 1.0);
                let energy = mean_norm_e.clamp(0.0, 1.0);
                let warmth =
                    (mean_tonality * 0.65 + (1.0 - mean_centroid).clamp(0.0, 1.0) * 0.35)
                        .clamp(0.0, 1.0);
                let features = AcousticFeatures::new(
                    energy,
                    mean_bass,
                    mean_mid,
                    mean_high,
                    mean_centroid,
                    dynamics,
                    warmth,
                );
                self.last_features = features;

                // Classify current acoustic mood with cooldown + hysteresis so the displayed
                // mood label stays calm and readable (~8 s minimum hold) without flickering.
                let (best_idx, _) = classify_mood(features);
                let active_mood_idx = match self.latched_mood_idx {
                    None => {
                        self.latched_mood_idx = Some(best_idx);
                        self.candidate_mood_idx = None;
                        self.candidate_mood_streak = 0;
                        self.slots_since_label_change = 0;
                        self.label_changed = true;
                        best_idx
                    }
                    Some(cur_idx) => {
                        if best_idx != cur_idx
                            && self.slots_since_label_change >= MOOD_LABEL_COOLDOWN_SLOTS
                        {
                            let d_best =
                                mood_feature_distance(features, mood_by_index(best_idx).target);
                            let d_cur =
                                mood_feature_distance(features, mood_by_index(cur_idx).target);
                            if d_best < d_cur * MOOD_LABEL_HYSTERESIS_FACTOR {
                                if self.candidate_mood_idx == Some(best_idx) {
                                    self.candidate_mood_streak =
                                        self.candidate_mood_streak.saturating_add(1);
                                } else {
                                    self.candidate_mood_idx = Some(best_idx);
                                    self.candidate_mood_streak = 1;
                                }
                                if self.candidate_mood_streak >= MOOD_LABEL_CONFIRM_SLOTS {
                                    self.latched_mood_idx = Some(best_idx);
                                    self.candidate_mood_idx = None;
                                    self.candidate_mood_streak = 0;
                                    self.slots_since_label_change = 0;
                                    self.label_changed = true;
                                    best_idx
                                } else {
                                    cur_idx
                                }
                            } else {
                                self.candidate_mood_idx = None;
                                self.candidate_mood_streak = 0;
                                cur_idx
                            }
                        } else {
                            self.candidate_mood_idx = None;
                            self.candidate_mood_streak = 0;
                            cur_idx
                        }
                    }
                };

                let [c0, b0, m0, h0, e0] = self.last_latched_features;
                let dc = mean_centroid - c0;
                let db = mean_bass - b0;
                let dm = mean_mid - m0;
                let dh = mean_high - h0;
                let de = energy - e0;
                let drift_dist = (dc * dc + db * db + dm * dm + dh * dh + de * de).sqrt();
                let live_frame = sample.norm_energy >= 0.08
                    && sample.linear_energy >= max_lin_e * 0.25
                    && sample.tonality >= 0.15;

                if self.latched_palette.is_some() && live_frame {
                    if drift_dist > MOOD_DRIFT_THRESHOLD {
                        self.mood_drift_streak = self.mood_drift_streak.saturating_add(1);
                    } else {
                        self.mood_drift_streak = self.mood_drift_streak.saturating_sub(1);
                    }
                } else if !live_frame {
                    self.mood_drift_streak = 0;
                }

                let drift_triggered = live_frame
                    && self.latched_palette.is_some()
                    && self.mood_drift_streak >= MOOD_DRIFT_CONFIRM_SLOTS
                    && self.slots_since_latch >= MOOD_DRIFT_COOLDOWN_SLOTS;

                let soft_refresh_triggered = live_frame
                    && self.latched_palette.is_some()
                    && self.slots_since_latch >= MOOD_SOFT_REFRESH_SLOTS
                    && drift_dist > MOOD_SOFT_REFRESH_THRESHOLD;

                let track_relatch_ready = live_frame
                    && self.soft_relatch_requested
                    && self.slots_since_latch >= MOOD_DRIFT_COOLDOWN_SLOTS + 44;

                let should_latch = self.latched_palette.is_none()
                    || self.non_music_streak >= MOOD_GAP_SLOTS_FOR_RELATCH
                    || drift_triggered
                    || soft_refresh_triggered
                    || track_relatch_ready;

                self.non_music_streak = 0;

                if should_latch {
                    let mut pal = self.build_palette(features, active_mood_idx);
                    // On drift/track-change re-latch in Full Spectrum mode, ensure the hue visibly
                    // evolves if the new track sits near the previous palette.
                    if self.mood_config.mode == MoodPaletteMode::FullSpectrumAuto {
                        if let Some(prev_pal) = self.latched_palette {
                            if drift_triggered || soft_refresh_triggered || track_relatch_ready {
                                let diff: f32 = prev_pal
                                    .iter()
                                    .zip(pal.iter())
                                    .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs()))
                                    .sum();
                                if diff < 0.18 {
                                    let nudge = if dc + dh - db >= 0.0 { 28.0 } else { -28.0 };
                                    pal = shift_palette_hue(pal, nudge);
                                }
                            }
                        }
                    }
                    self.latched_palette = Some(pal);
                    self.last_latched_features =
                        [mean_centroid, mean_bass, mean_mid, mean_high, energy];
                    self.slots_since_latch = 0;
                    self.mood_drift_streak = 0;
                    self.soft_relatch_requested = false;
                    return Some(pal);
                }
            }
        } else if self.confidence < 0.30 {
            self.music_confirm_streak = 0;
            self.mood_drift_streak = 0;
            self.is_music_active = false;
            self.non_music_streak = self.non_music_streak.saturating_add(1);
            // Latch/Hold: intentionally do NOT clear `self.latched_palette`.
        }

        None
    }
}

/// Computes a deterministic 4-color harmonic RGBA palette from acoustic mood features
/// using the full-spectrum 100-mood catalog.
#[cfg(test)]
pub fn compute_mood_palette(
    centroid: f32,
    bass: f32,
    mid: f32,
    high: f32,
    dynamics: f32,
) -> [[f32; 4]; 4] {
    let warmth = (0.65 * 0.7 + (1.0 - centroid.clamp(0.0, 1.0)) * 0.35).clamp(0.0, 1.0);
    let features = AcousticFeatures::new(dynamics.max(0.35), bass, mid, high, centroid, dynamics, warmth);
    let (idx, _) = classify_mood(features);
    compute_full_spectrum_palette(features, idx)
}

fn shift_palette_hue(palette: [[f32; 4]; 4], deg: f32) -> [[f32; 4]; 4] {
    let mut out = palette;
    for color in &mut out {
        let (h, s, l) = rgb_to_hsl(color[0], color[1], color[2]);
        let (r, g, b) = hsl_to_rgb((h + deg).rem_euclid(360.0), s, l);
        color[0] = r;
        color[1] = g;
        color[2] = b;
        color[3] = 1.0;
    }
    out
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s < 1e-5 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = (h.rem_euclid(360.0)) / 360.0;
    (
        hue_to_rgb(p, q, hk + 1.0 / 3.0),
        hue_to_rgb(p, q, hk),
        hue_to_rgb(p, q, hk - 1.0 / 3.0),
    )
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

/// Real-time analyzer producing `(bass, mid, high, overall)` + 64 spectrum bands.
pub struct AudioAnalyzer {
    sample_rate: f32,
    ring: [f32; FFT_SIZE],
    write_pos: usize,
    frames_since_emit: usize,

    // Precomputed FFT buffers & Hann window (zero heap alloc during playback).
    hann: [f32; FFT_SIZE],
    real: [f32; FFT_SIZE],
    imag: [f32; FFT_SIZE],
    twiddle_cos: [f32; FFT_SIZE / 2],
    twiddle_sin: [f32; FFT_SIZE / 2],

    // 3-band crossover filters (1-pole at 200 Hz, 2-pole cascade at 2500 Hz for clean high rejection).
    lp_200_state: f32,
    lp_2500_state: f32,
    lp_2500_state2: f32,
    lp_200_coeff: f32,
    lp_2500_coeff: f32,

    // Linear rectified envelopes (smoothed before dB conversion).
    bass_env: f32,
    mid_env: f32,
    high_env: f32,
    overall_env: f32,

    // Sensitivity & Auto-Gain Control (AGC).
    sensitivity: f32,
    auto_gain: bool,
    agc_peak: f32,
    agc_gain: f32,
    agc_attack_coeff: f32,
    agc_release_coeff: f32,
    agc_gain_smooth_coeff: f32,

    // Zero-allocation Music vs Speech/Silence mood detector.
    mood_detector: MusicMoodDetector,
    last_latched_palette_update: Option<[[f32; 4]; 4]>,
    prev_flux_spectrum: [f32; SPECTRUM_BANDS],

    // Smoothed telemetry outputs (normalized dB scale for visualization).
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub overall: f32,
    pub spectral_flux: f32,
    pub spectrum: [f32; SPECTRUM_BANDS],
    pub waveform: [u8; WAVEFORM_SAMPLES],
}

impl AudioAnalyzer {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let mut hann = [0.0f32; FFT_SIZE];
        for (i, w) in hann.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (TAU * i as f32 / (FFT_SIZE - 1) as f32).cos());
        }

        let mut twiddle_cos = [0.0f32; FFT_SIZE / 2];
        let mut twiddle_sin = [0.0f32; FFT_SIZE / 2];
        for k in 0..(FFT_SIZE / 2) {
            let angle = -TAU * k as f32 / FFT_SIZE as f32;
            twiddle_cos[k] = angle.cos();
            twiddle_sin[k] = angle.sin();
        }

        Self {
            sample_rate: sr,
            ring: [0.0; FFT_SIZE],
            write_pos: 0,
            frames_since_emit: 0,
            hann,
            real: [0.0; FFT_SIZE],
            imag: [0.0; FFT_SIZE],
            twiddle_cos,
            twiddle_sin,
            lp_200_state: 0.0,
            lp_2500_state: 0.0,
            lp_2500_state2: 0.0,
            lp_200_coeff: one_pole_coeff(200.0, sr),
            lp_2500_coeff: one_pole_coeff(2500.0, sr),
            bass_env: 0.0,
            mid_env: 0.0,
            high_env: 0.0,
            overall_env: 0.0,
            sensitivity: 1.5,
            auto_gain: true,
            agc_peak: 0.0,
            agc_gain: 1.0,
            agc_attack_coeff: 1.0 - (-1.0 / (sr * 0.05)).exp(),
            agc_release_coeff: 1.0 - (-1.0 / (sr * 4.0)).exp(),
            agc_gain_smooth_coeff: 1.0 - (-1.0 / (sr * 0.12)).exp(),
            mood_detector: MusicMoodDetector::new(sr),
            last_latched_palette_update: None,
            prev_flux_spectrum: [0.0; SPECTRUM_BANDS],
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            overall: 0.0,
            spectral_flux: 0.0,
            spectrum: [0.0; SPECTRUM_BANDS],
            waveform: [128u8; WAVEFORM_SAMPLES],
        }
    }

    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.sensitivity = sensitivity.clamp(0.5, 4.0);
    }

    pub fn sensitivity(&self) -> f32 {
        self.sensitivity
    }

    pub fn set_auto_gain(&mut self, enabled: bool) {
        self.auto_gain = enabled;
        if !enabled {
            self.agc_gain = 1.0;
        }
    }

    pub fn auto_gain(&self) -> bool {
        self.auto_gain
    }

    pub fn current_agc_gain(&self) -> f32 {
        self.agc_gain
    }

    pub fn music_confidence(&self) -> f32 {
        self.mood_detector.confidence()
    }

    pub fn is_music_detected(&self) -> bool {
        self.mood_detector.is_music_active()
    }

    pub fn latched_mood_palette(&self) -> Option<[[f32; 4]; 4]> {
        self.mood_detector.latched_palette()
    }

    pub fn take_mood_palette_update(&mut self) -> Option<[[f32; 4]; 4]> {
        self.last_latched_palette_update.take()
    }

    pub fn reset_mood_latch(&mut self) {
        self.mood_detector.reset_latch();
        self.last_latched_palette_update = None;
    }

    /// Clears analyzer envelopes and spectrum bins to exact silence.
    pub fn reset_silence(&mut self) {
        self.ring.fill(0.0);
        self.write_pos = 0;
        self.frames_since_emit = 0;
        self.bass_env = 0.0;
        self.mid_env = 0.0;
        self.high_env = 0.0;
        self.overall_env = 0.0;
        self.bass = 0.0;
        self.mid = 0.0;
        self.high = 0.0;
        self.overall = 0.0;
        self.spectral_flux = 0.0;
        self.spectrum.fill(0.0);
        self.waveform.fill(128);
        self.prev_flux_spectrum.fill(0.0);
    }

    pub fn request_mood_soft_relatch(&mut self) {
        self.mood_detector.request_soft_relatch();
    }

    pub fn set_mood_config(&mut self, cfg: AudioMoodConfig) -> Option<[[f32; 4]; 4]> {
        self.mood_detector.set_mood_config(cfg);
        let updated = self.mood_detector.recompute_palette_for_config();
        if let Some(pal) = updated {
            self.last_latched_palette_update = Some(pal);
        }
        updated
    }

    pub fn latched_mood_index(&self) -> Option<usize> {
        self.mood_detector.latched_mood_index()
    }

    pub fn latched_mood_id(&self) -> Option<&'static str> {
        self.mood_detector.latched_mood_id()
    }

    pub fn take_mood_label_changed(&mut self) -> bool {
        self.mood_detector.take_label_changed()
    }

    #[inline]
    fn effective_gain(&self) -> f32 {
        if self.auto_gain {
            self.sensitivity * self.agc_gain
        } else {
            self.sensitivity
        }
    }

    /// Feeds one mixed stereo sample pair; returns `true` every 256 samples when a fresh frame is ready.
    #[inline]
    pub fn push_stereo(&mut self, left: f32, right: f32) -> bool {
        let mono = 0.5 * (left + right);
        self.ring[self.write_pos] = mono;
        self.write_pos = (self.write_pos + 1) % FFT_SIZE;

        // 3-band split (true 2-stage 1-pole highpass cascade for clean >2500 Hz rejection)
        self.lp_200_state += self.lp_200_coeff * (mono - self.lp_200_state);
        self.lp_2500_state += self.lp_2500_coeff * (mono - self.lp_2500_state);
        let hp1 = mono - self.lp_2500_state;
        self.lp_2500_state2 += self.lp_2500_coeff * (hp1 - self.lp_2500_state2);
        let b = self.lp_200_state.abs();
        let m = (self.lp_2500_state - self.lp_200_state).abs();
        let h = (hp1 - self.lp_2500_state2).abs();
        let ov = mono.abs();

        // Fast attack / smooth release linear envelope follower.
        self.bass_env = smooth_env(self.bass_env, b);
        self.mid_env = smooth_env(self.mid_env, m);
        self.high_env = smooth_env(self.high_env, h);
        self.overall_env = smooth_env(self.overall_env, ov);

        // Soft Auto-Gain Control (fast ~50ms attack, slow ~4s decay, noise floor guard).
        if ov > self.agc_peak {
            self.agc_peak += (ov - self.agc_peak) * self.agc_attack_coeff;
        } else {
            self.agc_peak += (ov - self.agc_peak) * self.agc_release_coeff;
        }
        let target_agc = if !self.auto_gain || self.agc_peak <= AGC_NOISE_FLOOR {
            1.0
        } else {
            let floor_ramp = ((self.agc_peak - AGC_NOISE_FLOOR) / (AGC_NOISE_FLOOR * 4.0)).clamp(0.0, 1.0);
            let raw_gain = (AGC_TARGET_LEVEL / self.agc_peak).clamp(0.5, AGC_MAX_GAIN);
            1.0 + (raw_gain - 1.0) * floor_ramp
        };
        self.agc_gain += (target_agc - self.agc_gain) * self.agc_gain_smooth_coeff;

        let eff_gain = self.effective_gain();
        let bass_lin = soft_limit_linear(self.bass_env * eff_gain);
        let mid_lin = soft_limit_linear(self.mid_env * eff_gain);
        let high_lin = soft_limit_linear(self.high_env * eff_gain);
        let overall_lin = soft_limit_linear(self.overall_env * eff_gain);

        // Keep true silence / sub-floor noise cleanly at 0.
        self.bass = if self.bass_env <= AGC_NOISE_FLOOR * 0.5 {
            0.0
        } else {
            db_normalize(bass_lin, -50.0, -4.0, 1.1)
        };
        self.mid = if self.mid_env <= AGC_NOISE_FLOOR * 0.5 {
            0.0
        } else {
            db_normalize(mid_lin, -50.0, -4.0, 1.1)
        };
        self.high = if self.high_env <= AGC_NOISE_FLOOR * 0.5 {
            0.0
        } else {
            db_normalize(high_lin, -50.0, -4.0, 1.1)
        };
        self.overall = if self.overall_env <= AGC_NOISE_FLOOR * 0.5 {
            0.0
        } else {
            db_normalize(overall_lin, -50.0, -4.0, 1.1)
        };

        self.frames_since_emit += 1;
        if self.frames_since_emit >= HOP_SIZE {
            self.frames_since_emit = 0;
            self.compute_spectrum();
            true
        } else {
            false
        }
    }

    fn compute_spectrum(&mut self) {
        // Snapshot the latest 512 mono samples as unsigned 8-bit PCM for Shadertoy `iChannel0` row 1.
        if self.overall_env <= AGC_NOISE_FLOOR * 0.5 {
            self.waveform.fill(128);
        } else {
            let start = (self.write_pos + FFT_SIZE - WAVEFORM_SAMPLES) % FFT_SIZE;
            let wave_gain = self.effective_gain().clamp(1.0, 4.0);
            for (i, dst) in self.waveform.iter_mut().enumerate() {
                let sample = self.ring[(start + i) % FFT_SIZE];
                let shaped = (sample * wave_gain).tanh();
                *dst = ((shaped * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }

        // Copy circular buffer in chronological order with Hann window.
        for i in 0..FFT_SIZE {
            let src_idx = (self.write_pos + i) % FFT_SIZE;
            self.real[i] = self.ring[src_idx] * self.hann[i];
            self.imag[i] = 0.0;
        }

        // Bit-reversal permutation.
        let mut j = 0usize;
        for i in 1..FFT_SIZE {
            let mut bit = FFT_SIZE >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                self.real.swap(i, j);
                self.imag.swap(i, j);
            }
        }

        // Iterative Cooley-Tukey radix-2 FFT.
        let mut len = 2usize;
        while len <= FFT_SIZE {
            let half = len >> 1;
            let step = FFT_SIZE / len;
            for start in (0..FFT_SIZE).step_by(len) {
                for k in 0..half {
                    let tw_idx = k * step;
                    let wr = self.twiddle_cos[tw_idx];
                    let wi = self.twiddle_sin[tw_idx];

                    let even = start + k;
                    let odd = even + half;
                    let tr = wr * self.real[odd] - wi * self.imag[odd];
                    let ti = wr * self.imag[odd] + wi * self.real[odd];

                    self.real[odd] = self.real[even] - tr;
                    self.imag[odd] = self.imag[even] - ti;
                    self.real[even] += tr;
                    self.imag[even] += ti;
                }
            }
            len <<= 1;
        }

        // Map 128 positive bins into 64 logarithmically spaced bands.
        let nyquist = self.sample_rate * 0.5;
        let min_hz = 40.0f32;
        let max_hz = nyquist.min(16_000.0);
        let ratio = max_hz / min_hz;
        let bin_hz = self.sample_rate / FFT_SIZE as f32;
        let eff_gain = self.effective_gain();

        // Compute raw FFT features for the Music vs Speech/Silence detector (zero allocation).
        let mut energy_sq_sum = 0.0f32;
        let mut mag_sum = 0.0f32;
        let mut log_sum = 0.0f32;
        let mut weighted_freq_sum = 0.0f32;
        let mut bass_e = 0.0f32;
        let mut mid_e = 0.0f32;
        let mut high_e = 0.0f32;
        let mut max_bin_mag = 0.0f32;
        let norm_scale = 1.0 / (FFT_SIZE as f32 * 0.25);
        let active_bins = (FFT_SIZE / 2 - 1) as f32;

        for bin in 1..(FFT_SIZE / 2) {
            let re = self.real[bin];
            let im = self.imag[bin];
            let mag = (re * re + im * im).sqrt() * norm_scale;
            let hz = bin as f32 * bin_hz;
            let e = mag * mag;

            energy_sq_sum += e;
            mag_sum += mag;
            log_sum += (mag + 1e-6).ln();
            weighted_freq_sum += mag * hz;
            if mag > max_bin_mag {
                max_bin_mag = mag;
            }
            if hz < 250.0 {
                bass_e += e;
            } else if hz <= 3200.0 {
                mid_e += e;
            } else {
                high_e += e;
            }
        }

        let frame_energy = (energy_sq_sum / active_bins).sqrt();
        let total_e = (bass_e + mid_e + high_e).max(1e-12);
        let bass_share = bass_e / total_e;
        let mid_share = mid_e / total_e;
        let high_share = high_e / total_e;
        let arith_mean = (mag_sum / active_bins).max(1e-6);
        let geom_mean = (log_sum / active_bins).exp();
        let flatness = (geom_mean / arith_mean).clamp(0.0, 1.0);
        let crest = (max_bin_mag / arith_mean).min(12.0) / 12.0;
        let tonality = ((1.0 - flatness) * 0.65 + crest * 0.35).clamp(0.0, 1.0);
        let centroid_hz = if mag_sum > 1e-6 {
            weighted_freq_sum / mag_sum
        } else {
            0.0
        };
        let centroid = if centroid_hz > 1.0 {
            ((centroid_hz.max(80.0) / 80.0).ln() / (8000.0f32 / 80.0).ln()).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut band_mags = [0.0f32; SPECTRUM_BANDS];
        for (band, band_mag_out) in band_mags.iter_mut().enumerate() {
            let f0 = min_hz * ratio.powf(band as f32 / SPECTRUM_BANDS as f32);
            let f1 = min_hz * ratio.powf((band + 1) as f32 / SPECTRUM_BANDS as f32);
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, FFT_SIZE / 2 - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, FFT_SIZE / 2);

            let mut peak = 0.0f32;
            for bin in b0..b1 {
                let mag = (self.real[bin] * self.real[bin] + self.imag[bin] * self.imag[bin]).sqrt()
                    * norm_scale;
                if mag > peak {
                    peak = mag;
                }
            }
            *band_mag_out = peak;
            let scaled = soft_limit_linear(peak * eff_gain);
            let normalized = if peak <= AGC_NOISE_FLOOR * 0.35 {
                0.0
            } else {
                db_normalize(scaled, -58.0, -4.0, 1.15)
            };
            let prev = self.spectrum[band];
            self.spectrum[band] = if normalized > prev {
                prev * 0.45 + normalized * 0.55
            } else {
                prev * 0.78 + normalized * 0.22
            };
        }

        let mut flux_sum = 0.0f32;
        for i in 0..SPECTRUM_BANDS {
            let cur = self.spectrum[i];
            let diff = cur - self.prev_flux_spectrum[i];
            if diff > 0.0 {
                let weight = if i < 16 { 1.6 } else { 0.8 };
                flux_sum += diff * weight;
            }
            self.prev_flux_spectrum[i] = cur;
        }
        let inst_flux = (flux_sum / 6.5).clamp(0.0, 1.0);
        self.spectral_flux = if inst_flux > self.spectral_flux {
            self.spectral_flux * 0.20 + inst_flux * 0.80
        } else {
            self.spectral_flux * 0.72 + inst_flux * 0.28
        };

        // Hybrid input: AGC-normalized spectrum energy for the silence gate so quiet
        // YouTube/series audio is never dropped, paired with linear scale-invariant FFT
        // continuity & band ratios so speech pauses and mid-band dominance stay accurate.
        let mut norm_energy_sum = 0.0f32;
        for &val in &self.spectrum {
            norm_energy_sum += val;
        }
        let norm_frame_energy = norm_energy_sum / SPECTRUM_BANDS as f32;
        let _ = &band_mags;

        if let Some(new_palette) = self.mood_detector.push_fft_frame(
            &self.spectrum,
            norm_frame_energy,
            frame_energy,
            bass_share,
            mid_share,
            high_share,
            tonality,
            centroid,
        ) {
            self.last_latched_palette_update = Some(new_palette);
        }
    }
}

#[inline]
fn one_pole_coeff(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let dt = 1.0 / sample_rate;
    let rc = 1.0 / (TAU * cutoff_hz);
    (dt / (rc + dt)).clamp(0.001, 0.999)
}

#[inline]
fn soft_limit_linear(x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else {
        x.tanh()
    }
}

#[inline]
fn db_normalize(amplitude: f32, floor_db: f32, ceil_db: f32, curve: f32) -> f32 {
    if amplitude <= 1e-6 {
        return 0.0;
    }
    let db = 20.0 * amplitude.log10();
    let norm = ((db - floor_db) / (ceil_db - floor_db)).clamp(0.0, 1.0);
    norm.powf(curve)
}

#[inline]
fn smooth_env(prev: f32, input: f32) -> f32 {
    if input > prev {
        prev * 0.975 + input * 0.025
    } else {
        prev * 0.9994 + input * 0.0006
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzer_separates_low_sine_into_bass() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        let freq = 80.0f32;

        for i in 0..4800 {
            let s = (TAU * freq * i as f32 / sr).sin() * 0.5;
            analyzer.push_stereo(s, s);
        }

        assert!(analyzer.bass > analyzer.high * 3.0);
        assert!(analyzer.overall > 0.05);
    }

    #[test]
    fn analyzer_db_scale_responds_to_moderate_volume_music() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);

        // Silence stays cleanly at zero.
        for _ in 0..4096 {
            analyzer.push_stereo(0.0, 0.0);
        }
        assert_eq!(analyzer.bass, 0.0);
        assert_eq!(analyzer.mid, 0.0);
        assert_eq!(analyzer.overall, 0.0);

        // Moderate-volume (~0.05 amplitude) low + mid signal yields lively dB-scaled output.
        for i in 0..4800 {
            let t = i as f32 / sr;
            let s = (TAU * 90.0 * t).sin() * 0.05 + (TAU * 900.0 * t).sin() * 0.05;
            analyzer.push_stereo(s, s);
        }
        let max_band = analyzer.spectrum.iter().copied().fold(0.0f32, f32::max);
        assert!(analyzer.bass > 0.25, "bass was {}", analyzer.bass);
        assert!(analyzer.mid > 0.25, "mid was {}", analyzer.mid);
        assert!(analyzer.overall > 0.25, "overall was {}", analyzer.overall);
        assert!(max_band > 0.25, "max spectrum band was {}", max_band);
    }

    #[test]
    fn agc_amplifies_quiet_minus_30db_signal_while_silence_stays_zero() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        analyzer.set_sensitivity(1.5);
        analyzer.set_auto_gain(true);

        // Silence stays cleanly at zero.
        for _ in 0..8192 {
            analyzer.push_stereo(0.0, 0.0);
        }
        assert_eq!(analyzer.bass, 0.0);
        assert_eq!(analyzer.overall, 0.0);
        assert_eq!(analyzer.spectrum.iter().copied().fold(0.0f32, f32::max), 0.0);

        // Sub-floor noise (~ -80 dBFS) must NOT be amplified into garbage.
        for i in 0..8192 {
            let s = if i % 2 == 0 { 1e-4 } else { -1e-4 };
            analyzer.push_stereo(s, s);
        }
        assert_eq!(analyzer.overall, 0.0);
        assert_eq!(analyzer.spectrum.iter().copied().fold(0.0f32, f32::max), 0.0);

        // Quiet -30 dB signal (~0.0316 amplitude) yields strong lively response with AGC on.
        let amp = 0.0316f32;
        for i in 0..24_000 {
            let t = i as f32 / sr;
            let s = ((TAU * 100.0 * t).sin() + (TAU * 900.0 * t).sin()) * (amp * 0.5);
            analyzer.push_stereo(s, s);
        }
        let max_band = analyzer.spectrum.iter().copied().fold(0.0f32, f32::max);
        assert!(
            analyzer.current_agc_gain() > 3.0,
            "AGC gain should boost quiet signal, got {}",
            analyzer.current_agc_gain()
        );
        assert!(
            analyzer.overall > 0.35,
            "expected lively overall on -30 dB signal, got {}",
            analyzer.overall
        );
        assert!(
            max_band > 0.35,
            "expected lively spectrum band on -30 dB signal, got {max_band}"
        );
    }

    #[test]
    fn sensitivity_scales_and_soft_limits_within_unit_range() {
        let sr = 48_000.0;
        let run = |sens: f32| {
            let mut a = AudioAnalyzer::new(sr);
            a.set_auto_gain(false);
            a.set_sensitivity(sens);
            for i in 0..6400 {
                let t = i as f32 / sr;
                let s = (TAU * 120.0 * t).sin() * 0.04;
                a.push_stereo(s, s);
            }
            (a.overall, a.spectrum.iter().copied().fold(0.0f32, f32::max))
        };
        let (low_ov, _) = run(0.5);
        let (high_ov, high_band) = run(3.5);
        assert!(high_ov > low_ov, "expected high sensitivity {high_ov} > low {low_ov}");
        assert!(high_ov <= 1.0 && high_band <= 1.0);
    }

    #[test]
    fn music_detector_distinguishes_music_from_silence_and_speech_and_latches() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);

        // 2.5 s of silence -> no music detected.
        for _ in 0..(sr as usize * 5 / 2) {
            analyzer.push_stereo(0.0, 0.0);
        }
        assert!(analyzer.latched_mood_palette().is_none());
        assert!(!analyzer.is_music_detected());

        // 2.5 s of choppy mid-band speech-like bursts with frequent pauses -> no latch.
        for i in 0..(sr as usize * 5 / 2) {
            let t = i as f32 / sr;
            let in_syllable = (t * 2.5).fract() < 0.35;
            let s = if in_syllable {
                (TAU * 650.0 * t).sin() * 0.14 + (TAU * 1150.0 * t).sin() * 0.08
            } else {
                0.0
            };
            analyzer.push_stereo(s, s);
        }
        assert!(
            analyzer.latched_mood_palette().is_none(),
            "speech-like bursts should not latch mood palette (conf={})",
            analyzer.music_confidence()
        );

        // 2.5 s of sustained music-like bass + chord + upper harmonic shimmer -> latches palette.
        for i in 0..(sr as usize * 5 / 2) {
            let t = i as f32 / sr;
            let bass = (TAU * 82.41 * t).sin() * 0.16;
            let chord = (TAU * 220.0 * t).sin() * 0.10
                + (TAU * 277.18 * t).sin() * 0.08
                + (TAU * 329.63 * t).sin() * 0.08;
            let air = (TAU * 4186.0 * t).sin() * 0.05 + (TAU * 6271.0 * t).sin() * 0.04;
            let s = bass + chord + air;
            analyzer.push_stereo(s, s);
        }
        let latched = analyzer
            .latched_mood_palette()
            .expect("music should latch a 4-color mood palette");
        assert!(analyzer.is_music_detected());
        for color in &latched {
            for &ch in color {
                assert!(ch.is_finite() && (0.0..=1.0).contains(&ch));
            }
            assert_eq!(color[3], 1.0);
        }

        // 3.0 s of silence afterwards -> latched palette MUST remain held (Latch / Hold).
        for _ in 0..(sr as usize * 3) {
            analyzer.push_stereo(0.0, 0.0);
        }
        assert!(!analyzer.is_music_detected());
        assert_eq!(analyzer.latched_mood_palette(), Some(latched));
    }

    #[test]
    fn music_detector_latches_quiet_youtube_level_music_quickly() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        analyzer.set_sensitivity(1.5);
        analyzer.set_auto_gain(true);

        // ~1.5 s of quiet -28 dB (amplitude ~0.04) YouTube-like music with bass + chords + highs.
        let total = (sr * 1.5) as usize;
        for i in 0..total {
            let t = i as f32 / sr;
            let bass = (TAU * 75.0 * t).sin() * 0.022;
            let chord = (TAU * 261.63 * t).sin() * 0.012 + (TAU * 392.0 * t).sin() * 0.010;
            let air = (TAU * 5200.0 * t).sin() * 0.008;
            let s = bass + chord + air;
            analyzer.push_stereo(s, s);
        }
        assert!(
            analyzer.latched_mood_palette().is_some(),
            "quiet YouTube-level music should latch within 1.5s (conf={})",
            analyzer.music_confidence()
        );
        assert!(analyzer.is_music_detected());
    }

    #[test]
    fn music_detector_updates_palette_on_mood_drift_without_silence() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        analyzer.set_sensitivity(1.5);
        analyzer.set_auto_gain(true);

        // Track A (~2.2 s): warm bass-heavy groove (low centroid, strong bass).
        let track_a_len = (sr * 2.2) as usize;
        for i in 0..track_a_len {
            let t = i as f32 / sr;
            let bass = (TAU * 75.0 * t).sin() * 0.22 + (TAU * 150.0 * t).sin() * 0.14;
            let chord = (TAU * 220.0 * t).sin() * 0.08 + (TAU * 277.18 * t).sin() * 0.06;
            let air = (TAU * 4200.0 * t).sin() * 0.02;
            let s = bass + chord + air;
            analyzer.push_stereo(s, s);
        }
        let pal_a = analyzer
            .latched_mood_palette()
            .expect("Track A should latch an initial mood palette");
        assert!(analyzer.is_music_detected());

        // Immediately switch (ZERO silence) to Track B (~3.5 s): bright high-frequency shimmer.
        let track_b_len = (sr * 3.5) as usize;
        for i in 0..track_b_len {
            let t = (track_a_len + i) as f32 / sr;
            let bass = (TAU * 110.0 * t).sin() * 0.02;
            let bright = (TAU * 900.0 * t).sin() * 0.08
                + (TAU * 2400.0 * t).sin() * 0.11
                + (TAU * 5200.0 * t).sin() * 0.13
                + (TAU * 7800.0 * t).sin() * 0.12;
            let s = bass + bright;
            analyzer.push_stereo(s, s);
        }
        assert!(analyzer.is_music_detected());
        let pal_b = analyzer
            .latched_mood_palette()
            .expect("Track B should have a latched mood palette");
        let color_diff: f32 = pal_a
            .iter()
            .zip(pal_b.iter())
            .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs()))
            .sum();
        assert!(
            color_diff > 0.15,
            "expected mood drift to update palette without silence (diff={color_diff}, a={pal_a:?}, b={pal_b:?})"
        );

        // Silence afterwards MUST still hold Track B's latched palette.
        for _ in 0..(sr as usize * 5 / 2) {
            analyzer.push_stereo(0.0, 0.0);
        }
        assert!(!analyzer.is_music_detected());
        assert_eq!(analyzer.latched_mood_palette(), Some(pal_b));
    }

    #[test]
    fn music_detector_handles_track_change_soft_relatch_and_subtle_drift() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        analyzer.set_sensitivity(1.5);
        analyzer.set_auto_gain(true);

        // Track 1 (~2.0 s): typical pop/electronic track.
        let t1 = (sr * 2.0) as usize;
        for i in 0..t1 {
            let t = i as f32 / sr;
            let s = (TAU * 90.0 * t).sin() * 0.14
                + (TAU * 280.0 * t).sin() * 0.10
                + (TAU * 1200.0 * t).sin() * 0.06
                + (TAU * 4200.0 * t).sin() * 0.04;
            analyzer.push_stereo(s, s);
        }
        let pal_1 = analyzer
            .latched_mood_palette()
            .expect("Track 1 should latch initial palette");
        let _ = analyzer.take_mood_palette_update();

        // Simulate SMTC reporting a new track in a continuous YouTube playlist
        // with only a subtle spectral change.
        analyzer.request_mood_soft_relatch();
        let t2 = (sr * 2.5) as usize;
        for i in 0..t2 {
            let t = (t1 + i) as f32 / sr;
            let s = (TAU * 95.0 * t).sin() * 0.13
                + (TAU * 310.0 * t).sin() * 0.10
                + (TAU * 1450.0 * t).sin() * 0.065
                + (TAU * 4800.0 * t).sin() * 0.045;
            analyzer.push_stereo(s, s);
        }
        let pal_2 = analyzer
            .latched_mood_palette()
            .expect("Track 2 should remain latched");
        let diff: f32 = pal_1
            .iter()
            .zip(pal_2.iter())
            .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs()))
            .sum();
        assert!(
            diff > 0.12,
            "expected track change soft relatch to visibly evolve palette (diff={diff})"
        );
    }

    #[test]
    fn mood_label_stays_stable_during_cooldown_window() {
        let sr = 48_000.0;
        let mut analyzer = AudioAnalyzer::new(sr);
        analyzer.set_sensitivity(1.5);
        analyzer.set_auto_gain(true);

        // Warm bass-heavy groove (~2.0 s) establishes an initial mood label.
        let t1 = (sr * 2.0) as usize;
        for i in 0..t1 {
            let t = i as f32 / sr;
            let s = (TAU * 75.0 * t).sin() * 0.20
                + (TAU * 220.0 * t).sin() * 0.10
                + (TAU * 4200.0 * t).sin() * 0.03;
            analyzer.push_stereo(s, s);
        }
        let initial_mood = analyzer
            .latched_mood_index()
            .expect("should latch an initial mood index");
        assert!(analyzer.latched_mood_id().is_some());

        // Brief bright spike (1.5 s < 8 s cooldown) MUST NOT flicker the mood label.
        let t2 = (sr * 1.5) as usize;
        for i in 0..t2 {
            let t = (t1 + i) as f32 / sr;
            let s = (TAU * 110.0 * t).sin() * 0.03
                + (TAU * 2400.0 * t).sin() * 0.12
                + (TAU * 6200.0 * t).sin() * 0.14;
            analyzer.push_stereo(s, s);
        }
        assert_eq!(
            analyzer.latched_mood_index(),
            Some(initial_mood),
            "mood label must remain held during the 8s cooldown"
        );
    }
}
