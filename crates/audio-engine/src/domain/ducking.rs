//! Smart audio ducking envelope follower (zero-allocation, real-time safe).

use shared_protocol::config::DuckingMode;

/// Smooth gain envelope that attenuates internal ambient audio while external music plays.
#[derive(Debug, Clone)]
pub struct DuckingEnvelope {
    mode: DuckingMode,
    depth: f32,
    current_gain: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl DuckingEnvelope {
    /// Creates a new ducking envelope tuned for ~300 ms attack and ~1.5 s release (to 90%).
    pub fn new(mode: DuckingMode, depth: f32, sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        // tau = 0.13s reaches 1 - e^(-0.30/0.13) ~= 90% in ~300 ms.
        let attack_coeff = 1.0 - (-1.0 / (sr * 0.13)).exp();
        // tau = 0.65s reaches 1 - e^(-1.50/0.65) ~= 90% in ~1.5 s.
        let release_coeff = 1.0 - (-1.0 / (sr * 0.65)).exp();
        Self {
            mode,
            depth: depth.clamp(0.0, 0.95),
            current_gain: 1.0,
            attack_coeff,
            release_coeff,
        }
    }

    /// Updates ducking mode and attenuation depth without resetting current envelope gain.
    pub fn set_config(&mut self, mode: DuckingMode, depth: f32) {
        self.mode = mode;
        self.depth = depth.clamp(0.0, 0.95);
    }

    pub fn mode(&self) -> DuckingMode {
        self.mode
    }

    pub fn depth(&self) -> f32 {
        self.depth
    }

    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Advances the envelope by one audio frame and returns the smoothed ducking gain.
    #[inline]
    pub fn step(&mut self, external_active: bool) -> f32 {
        let target = if external_active && self.mode != DuckingMode::Off {
            1.0 - self.depth
        } else {
            1.0
        };
        let coeff = if target < self.current_gain {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.current_gain += (target - self.current_gain) * coeff;
        self.current_gain
    }

    /// Resolves the final linear multiplier for an individual voice.
    #[inline]
    pub fn gain_for_voice(&self, is_pad: bool, envelope_gain: f32) -> f32 {
        match self.mode {
            DuckingMode::Off => 1.0,
            DuckingMode::DuckAll => envelope_gain,
            DuckingMode::DuckPadOnly => {
                if is_pad {
                    envelope_gain
                } else {
                    1.0
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duck_all_attacks_fast_and_releases_smoothly() {
        let sr = 48_000.0;
        let mut env = DuckingEnvelope::new(DuckingMode::DuckAll, 0.70, sr);

        // 300 ms attack should reach ~90% of target attenuation (toward 0.30).
        let mut g = 1.0;
        for _ in 0..(sr as usize * 3 / 10) {
            g = env.step(true);
        }
        assert!(g < 0.42 && g > 0.28, "unexpected attack gain: {g}");
        assert_eq!(env.gain_for_voice(false, g), g);
        assert_eq!(env.gain_for_voice(true, g), g);

        // Release at 300 ms should still be substantially attenuated (slower than attack).
        let mut g_mid = g;
        for _ in 0..(sr as usize * 3 / 10) {
            g_mid = env.step(false);
        }
        assert!(g_mid < 0.65, "release recovered too fast: {g_mid}");

        // After 1.5 s total release, gain should recover close to 1.0.
        let mut g_end = g_mid;
        for _ in 0..(sr as usize * 12 / 10) {
            g_end = env.step(false);
        }
        assert!(g_end > 0.90, "release did not recover enough: {g_end}");
    }

    #[test]
    fn duck_pad_only_leaves_nature_voices_untouched() {
        let sr = 48_000.0;
        let mut env = DuckingEnvelope::new(DuckingMode::DuckPadOnly, 0.80, sr);
        let mut g = 1.0;
        for _ in 0..(sr as usize / 2) {
            g = env.step(true);
        }
        assert!(g < 0.30);
        assert_eq!(env.gain_for_voice(false, g), 1.0);
        assert_eq!(env.gain_for_voice(true, g), g);
    }

    #[test]
    fn duck_off_always_returns_unity() {
        let mut env = DuckingEnvelope::new(DuckingMode::Off, 0.90, 48_000.0);
        for _ in 0..10_000 {
            let g = env.step(true);
            assert!((g - 1.0).abs() < 1e-6);
            assert_eq!(env.gain_for_voice(false, g), 1.0);
            assert_eq!(env.gain_for_voice(true, g), 1.0);
        }
    }
}
