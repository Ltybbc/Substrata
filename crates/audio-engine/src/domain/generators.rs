//! Physically modeled nature sound synthesizers backed by `garjan` v1.1+,
//! warm ambient harmonic pad, and looping `.wav`/`.ogg` playback.
//!
//! All DSP state and streaming block buffers are pre-allocated on the control thread
//! before entering the real-time audio callback (zero heap allocations on the hot path).

use crate::ports::DecodedAudio;
use garjan::fire::Fire;
use garjan::texture::{AmbientTexture, TextureType};
use garjan::weather::{Rain, RainIntensity as GarjanRainIntensity, Wind};
use shared_protocol::config::{AmbienceEnvironment, AudioSourceKind, PadChord, RainIntensity};
use std::f32::consts::TAU;

/// Fixed-size zero-allocation Haas/allpass stereo decorrelation delay buffer.
const DECORRELATE_LEN: usize = 512;

fn garjan_block_len(sample_rate: f32) -> usize {
    // Match garjan's internal 10 ms Poisson sub-block size to avoid partial-block density skew.
    ((sample_rate * 0.01).round() as usize).clamp(64, 2048)
}

#[inline]
fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Zero-allocation mono-to-stereo Haas decorrelator using a subtle ~6 ms delayed + phase-shifted R tap.
struct StereoDecorrelator {
    delay_buf: [f32; DECORRELATE_LEN],
    write_idx: usize,
    delay_samples: usize,
    ap_prev_in: f32,
    ap_prev_out: f32,
}

impl StereoDecorrelator {
    fn new(sample_rate: f32, delay_ms: f32) -> Self {
        let delay_samples = ((sample_rate * delay_ms * 0.001).round() as usize)
            .clamp(8, DECORRELATE_LEN - 2);
        Self {
            delay_buf: [0.0; DECORRELATE_LEN],
            write_idx: 0,
            delay_samples,
            ap_prev_in: 0.0,
            ap_prev_out: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, mono: f32) -> (f32, f32) {
        self.delay_buf[self.write_idx] = mono;
        let read_idx = (self.write_idx + DECORRELATE_LEN - self.delay_samples) % DECORRELATE_LEN;
        let delayed = self.delay_buf[read_idx];
        self.write_idx = (self.write_idx + 1) % DECORRELATE_LEN;

        // First-order all-pass softens comb coloration and deepens stereo width.
        let coeff = 0.55f32;
        let ap = -coeff * delayed + self.ap_prev_in + coeff * self.ap_prev_out;
        self.ap_prev_in = delayed;
        self.ap_prev_out = ap;

        (mono, sanitize(ap))
    }
}

/// Physically modeled rain generator backed by `garjan::weather::Rain`.
pub struct GarjanRainGen {
    inner: Rain,
    block: Vec<f32>,
    pos: usize,
    gain: f32,
    stereo: StereoDecorrelator,
}

impl GarjanRainGen {
    pub fn new(sample_rate: f32, intensity: RainIntensity) -> Self {
        let sr = sample_rate.max(8_000.0);
        let mapped = match intensity {
            RainIntensity::Light => GarjanRainIntensity::Light,
            RainIntensity::Moderate => GarjanRainIntensity::Moderate,
            RainIntensity::Heavy => GarjanRainIntensity::Heavy,
            RainIntensity::Storm => GarjanRainIntensity::Torrential,
        };
        let inner = Rain::new(mapped, sr)
            .or_else(|_| Rain::new(mapped, 48_000.0))
            .expect("garjan Rain initialization");
        let len = garjan_block_len(sr);
        let gain = match intensity {
            RainIntensity::Light => 1.75,
            RainIntensity::Moderate => 1.45,
            RainIntensity::Heavy => 1.20,
            RainIntensity::Storm => 0.95,
        };
        Self {
            inner,
            block: vec![0.0; len],
            pos: len,
            gain,
            stereo: StereoDecorrelator::new(sr, 6.2),
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.pos >= self.block.len() {
            self.inner.process_block(&mut self.block);
            self.pos = 0;
        }
        let s = sanitize(self.block[self.pos] * self.gain);
        self.pos += 1;
        s
    }

    #[inline]
    pub fn next_stereo(&mut self) -> (f32, f32) {
        let s = self.next_sample();
        self.stereo.process(s)
    }
}

/// Physically modeled wind generator backed by `garjan::weather::Wind`.
pub struct GarjanWindGen {
    inner: Wind,
    block: Vec<f32>,
    pos: usize,
    gain: f32,
}

impl GarjanWindGen {
    pub fn new(sample_rate: f32, speed: f32, gustiness: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        // Map normalized UI speed [0..1] to physical wind velocity [3..26] m/s.
        let speed_ms = 3.0 + speed.clamp(0.0, 1.0) * 23.0;
        let gust = gustiness.clamp(0.0, 1.0);
        let inner = Wind::new(speed_ms, gust, sr)
            .or_else(|_| Wind::new(speed_ms, gust, 48_000.0))
            .expect("garjan Wind initialization");
        let len = garjan_block_len(sr);
        Self {
            inner,
            block: vec![0.0; len],
            pos: len,
            gain: 1.15,
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.pos >= self.block.len() {
            self.inner.process_block(&mut self.block);
            self.pos = 0;
        }
        let s = sanitize(self.block[self.pos] * self.gain);
        self.pos += 1;
        s
    }
}

/// Physically modeled fire/campfire generator backed by `garjan::fire::Fire`.
pub struct GarjanFireGen {
    inner: Fire,
    block: Vec<f32>,
    pos: usize,
    gain: f32,
}

impl GarjanFireGen {
    pub fn new(sample_rate: f32, intensity: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let clamped = intensity.clamp(0.0, 1.0);
        let inner = Fire::new(clamped, sr)
            .or_else(|_| Fire::new(clamped, 48_000.0))
            .expect("garjan Fire initialization");
        let len = garjan_block_len(sr);
        Self {
            inner,
            block: vec![0.0; len],
            pos: len,
            gain: 1.35,
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.pos >= self.block.len() {
            self.inner.process_block(&mut self.block);
            self.pos = 0;
        }
        let s = sanitize(self.block[self.pos] * self.gain);
        self.pos += 1;
        s
    }
}

/// Physically modeled environmental ambience generator backed by `garjan::texture::AmbientTexture`.
pub struct GarjanAmbienceGen {
    inner: AmbientTexture,
    block: Vec<f32>,
    pos: usize,
    gain: f32,
    stereo: StereoDecorrelator,
}

impl GarjanAmbienceGen {
    pub fn new(sample_rate: f32, environment: AmbienceEnvironment) -> Self {
        let sr = sample_rate.max(8_000.0);
        let tex_type = match environment {
            AmbienceEnvironment::Forest => TextureType::Forest,
            AmbienceEnvironment::Ocean => TextureType::Ocean,
            AmbienceEnvironment::Night => TextureType::Night,
            AmbienceEnvironment::City => TextureType::City,
            AmbienceEnvironment::Cave => TextureType::Cave,
        };
        let inner = AmbientTexture::new(tex_type, 0.85, sr)
            .or_else(|_| AmbientTexture::new(tex_type, 0.85, 48_000.0))
            .expect("garjan AmbientTexture initialization");
        let len = garjan_block_len(sr);
        Self {
            inner,
            block: vec![0.0; len],
            pos: len,
            gain: 1.45,
            stereo: StereoDecorrelator::new(sr, 7.8),
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.pos >= self.block.len() {
            self.inner.process_block(&mut self.block);
            self.pos = 0;
        }
        let s = sanitize(self.block[self.pos] * self.gain);
        self.pos += 1;
        s
    }

    #[inline]
    pub fn next_stereo(&mut self) -> (f32, f32) {
        let s = self.next_sample();
        self.stereo.process(s)
    }
}

/// Subtle warm mid-register ambient pad without sub-bass drone or heavy LFO wobble.
pub struct AmbientPadGen {
    sample_rate: f32,
    phases: [f32; 8], // 4 voices x 2 softly detuned sine-warm oscillators
    incs: [f32; 8],
    lfo_phase: f32,
    hp_prev_in: f32,
    hp_prev_out: f32,
    hp_coeff: f32,
    lpf1: f32,
    lpf2: f32,
}

impl AmbientPadGen {
    pub fn new(sample_rate: f32, root_midi: u8, chord: PadChord) -> Self {
        let sr = sample_rate.max(8_000.0);
        let intervals: [i32; 4] = match chord {
            PadChord::Minor9 => [0, 3, 7, 14],
            PadChord::Major9 => [0, 4, 7, 14],
            PadChord::Sus2 => [0, 2, 7, 12],
            PadChord::FifthDrone => [0, 7, 12, 19],
        };

        // Keep the root in a warm mid-register (>= A3 = MIDI 57) so it never drones in sub-bass.
        let mut base_midi = root_midi as i32;
        while base_midi < 57 {
            base_midi += 12;
        }
        while base_midi > 72 {
            base_midi -= 12;
        }

        let mut incs = [0.0f32; 8];
        for (i, &semi) in intervals.iter().enumerate() {
            let midi = (base_midi + semi).clamp(48, 96) as f32;
            let hz = 440.0 * 2.0f32.powf((midi - 69.0) / 12.0);
            incs[i * 2] = TAU * (hz * 0.9982) / sr;
            incs[i * 2 + 1] = TAU * (hz * 1.0018) / sr;
        }

        let dt = 1.0 / sr;
        let hp_rc = 1.0 / (TAU * 180.0);
        let hp_coeff = (hp_rc / (hp_rc + dt)).clamp(0.5, 0.999);

        Self {
            sample_rate: sr,
            phases: [0.0, 0.4, 1.1, 1.9, 2.7, 3.2, 4.1, 5.0],
            incs,
            lfo_phase: 0.0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            hp_coeff,
            lpf1: 0.0,
            lpf2: 0.0,
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let mut sum = 0.0f32;
        for i in 0..8 {
            let p = self.phases[i];
            let osc = p.sin() * 0.88 + (2.0 * p).sin() * 0.12;
            sum += osc;
            let next_p = p + self.incs[i];
            self.phases[i] = if next_p >= TAU { next_p - TAU } else { next_p };
        }
        sum *= 0.055;

        // Gentle 180 Hz HPF keeps low frequencies clear for rain/fire/space.
        let hp = self.hp_coeff * (self.hp_prev_out + sum - self.hp_prev_in);
        self.hp_prev_in = sum;
        self.hp_prev_out = hp;

        // Very slow, barely perceptible warmth drift.
        self.lfo_phase += TAU * 0.03 / self.sample_rate;
        if self.lfo_phase >= TAU {
            self.lfo_phase -= TAU;
        }
        let breath = 0.5 + 0.5 * self.lfo_phase.sin();
        let cutoff = 720.0 + breath * 360.0;
        let dt = 1.0 / self.sample_rate;
        let rc = 1.0 / (TAU * cutoff);
        let a = (dt / (rc + dt)).clamp(0.002, 0.85);

        self.lpf1 += a * (hp - self.lpf1);
        self.lpf2 += a * (self.lpf1 - self.lpf2);
        self.lpf2.clamp(-1.0, 1.0)
    }
}

/// Looping decoded WAV/OGG mono file playback with linear interpolation resampling.
pub struct AudioLoopGen {
    audio: DecodedAudio,
    pos: f64,
    step: f64,
}

impl AudioLoopGen {
    pub fn new(audio: DecodedAudio, target_sample_rate: f32) -> Self {
        let step = audio.sample_rate as f64 / target_sample_rate.max(8_000.0) as f64;
        Self {
            audio,
            pos: 0.0,
            step,
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let len = self.audio.samples.len();
        if len == 0 {
            return 0.0;
        }
        let idx0 = self.pos as usize % len;
        let idx1 = (idx0 + 1) % len;
        let frac = (self.pos - self.pos.floor()) as f32;
        let s = self.audio.samples[idx0] * (1.0 - frac) + self.audio.samples[idx1] * frac;
        self.pos += self.step;
        if self.pos >= len as f64 {
            self.pos -= len as f64;
        }
        s
    }
}

/// Unified generator enum used inside [`crate::ports::PreparedVoice`].
pub enum SoundGenerator {
    Rain(GarjanRainGen),
    Wind(GarjanWindGen),
    Fire(GarjanFireGen),
    Ambience(GarjanAmbienceGen),
    Pad(AmbientPadGen),
    FileLoop(AudioLoopGen),
    Silent,
}

impl SoundGenerator {
    pub fn from_kind(
        kind: &AudioSourceKind,
        sample_rate: f32,
        _seed: u64,
        decoded: Option<DecodedAudio>,
    ) -> Self {
        match kind {
            AudioSourceKind::ProceduralRain { intensity } => {
                Self::Rain(GarjanRainGen::new(sample_rate, *intensity))
            }
            AudioSourceKind::ProceduralWind { speed, gustiness } => {
                Self::Wind(GarjanWindGen::new(sample_rate, *speed, *gustiness))
            }
            AudioSourceKind::ProceduralFire { intensity } => {
                Self::Fire(GarjanFireGen::new(sample_rate, *intensity))
            }
            AudioSourceKind::ProceduralAmbience { environment } => {
                Self::Ambience(GarjanAmbienceGen::new(sample_rate, *environment))
            }
            AudioSourceKind::AmbientPad { root_midi, chord } => {
                Self::Pad(AmbientPadGen::new(sample_rate, *root_midi, *chord))
            }
            AudioSourceKind::AudioFile { .. } => match decoded {
                Some(audio) => Self::FileLoop(AudioLoopGen::new(audio, sample_rate)),
                None => Self::Silent,
            },
        }
    }

    #[inline]
    pub fn next_stereo(&mut self) -> (f32, f32) {
        match self {
            Self::Rain(g) => g.next_stereo(),
            Self::Wind(g) => {
                let s = g.next_sample();
                (s, s)
            }
            Self::Fire(g) => {
                let s = g.next_sample();
                (s, s)
            }
            Self::Ambience(g) => g.next_stereo(),
            Self::Pad(g) => {
                let s = g.next_sample();
                (s, s)
            }
            Self::FileLoop(g) => {
                let s = g.next_sample();
                (s, s)
            }
            Self::Silent => (0.0, 0.0),
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        match self {
            Self::Rain(g) => g.next_sample(),
            Self::Wind(g) => g.next_sample(),
            Self::Fire(g) => g.next_sample(),
            Self::Ambience(g) => g.next_sample(),
            Self::Pad(g) => g.next_sample(),
            Self::FileLoop(g) => g.next_sample(),
            Self::Silent => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_generators_produce_finite_audible_signal() {
        let sr = 48_000.0;
        let mut gens = [
            ("rain_light", SoundGenerator::Rain(GarjanRainGen::new(sr, RainIntensity::Light))),
            ("rain_moderate", SoundGenerator::Rain(GarjanRainGen::new(sr, RainIntensity::Moderate))),
            ("rain_heavy", SoundGenerator::Rain(GarjanRainGen::new(sr, RainIntensity::Heavy))),
            ("rain_storm", SoundGenerator::Rain(GarjanRainGen::new(sr, RainIntensity::Storm))),
            ("wind", SoundGenerator::Wind(GarjanWindGen::new(sr, 0.5, 0.4))),
            ("fire", SoundGenerator::Fire(GarjanFireGen::new(sr, 0.65))),
            ("amb_forest", SoundGenerator::Ambience(GarjanAmbienceGen::new(sr, AmbienceEnvironment::Forest))),
            ("amb_ocean", SoundGenerator::Ambience(GarjanAmbienceGen::new(sr, AmbienceEnvironment::Ocean))),
            ("amb_night", SoundGenerator::Ambience(GarjanAmbienceGen::new(sr, AmbienceEnvironment::Night))),
            ("amb_city", SoundGenerator::Ambience(GarjanAmbienceGen::new(sr, AmbienceEnvironment::City))),
            ("amb_cave", SoundGenerator::Ambience(GarjanAmbienceGen::new(sr, AmbienceEnvironment::Cave))),
            ("pad", SoundGenerator::Pad(AmbientPadGen::new(sr, 57, PadChord::Minor9))),
        ];

        for (label, gen) in &mut gens {
            let mut sum_sq = 0.0f32;
            let count = 24_000usize; // 0.5 s at 48 kHz guarantees sparse Poisson events occur
            for _ in 0..count {
                let (l, r) = gen.next_stereo();
                assert!(l.is_finite() && r.is_finite(), "{label} samples must be finite");
                assert!(l.abs() <= 1.0 && r.abs() <= 1.0, "{label} samples must be bounded");
                let s = 0.5 * (l + r);
                sum_sq += s * s;
            }
            let rms = (sum_sq / count as f32).sqrt();
            assert!(rms > 0.0005, "{label} generator RMS too quiet: {rms}");
        }
    }

    #[test]
    fn rain_stereo_channels_are_decorrelated() {
        let mut rain = GarjanRainGen::new(48_000.0, RainIntensity::Heavy);
        let mut diff_sq = 0.0f32;
        for _ in 0..24_000 {
            let (l, r) = rain.next_stereo();
            diff_sq += (l - r) * (l - r);
        }
        assert!(diff_sq > 0.1, "stereo rain should have decorrelated L/R channels: {diff_sq}");
    }
}
