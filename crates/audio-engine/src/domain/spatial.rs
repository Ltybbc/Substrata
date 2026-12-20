//! 3D spatializer: equal-power ILD panning, ITD interaural delay, distance attenuation,
//! distance-coupled Low-Pass Filter, and click-free parameter ramping.

use std::f32::consts::FRAC_PI_2;

/// Maximum fractional delay buffer length in samples (covers up to ~192 kHz * 0.65 ms).
const DELAY_BUF_LEN: usize = 192;

/// Maximum interaural time delay in seconds (~0.65 ms for human head width).
const MAX_ITD_SECONDS: f32 = 0.00065;

/// Perceived distance threshold beyond which sounds sit "Outside Window" (behind glass).
pub const OUTSIDE_WINDOW_DISTANCE: f32 = 1.35;

/// Input spatial coordinates around listener at `(0.0, 0.0)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialParams {
    pub x: f32,
    pub y: f32,
    pub distance: f32,
    pub volume: f32,
    pub muted: bool,
}

/// Derived DSP targets computed from [`SpatialParams`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialComputed {
    pub gain_l: f32,
    pub gain_r: f32,
    pub delay_samples_l: f32,
    pub delay_samples_r: f32,
    pub lpf_cutoff_hz: f32,
    pub reverb_send: f32,
}

/// Computes ILD gains, ITD delays, distance attenuation, LPF cutoff, and reverb send.
pub fn compute_spatial(params: &SpatialParams, sample_rate: f32) -> SpatialComputed {
    let x = params.x.clamp(-1.0, 1.0);
    let y = params.y.clamp(-1.0, 1.0);
    let base_dist = params.distance.clamp(0.1, 4.0);
    let radial = (x * x + y * y).sqrt();
    let effective_dist = (base_dist + 0.35 * radial).max(0.1);

    // Smooth inverse-distance rolloff; near 1.0 at `effective_dist == 0.5..1.0`.
    let dist_atten = 1.0 / (0.65 + 0.75 * effective_dist * effective_dist);
    let glass_t = ((base_dist - OUTSIDE_WINDOW_DISTANCE) / 0.45).clamp(0.0, 1.0);
    let glass_gain = 1.0 - 0.28 * glass_t;
    let master_gain = if params.muted {
        0.0
    } else {
        params.volume.clamp(0.0, 2.0) * dist_atten * glass_gain
    };

    // Equal-power stereo panning from `x in [-1.0, 1.0]` -> `angle in [0, pi/2]`.
    let angle = (x + 1.0) * 0.5 * FRAC_PI_2;
    let pan_l = angle.cos();
    let pan_r = angle.sin();

    // Gentle pinna/rear darkening when `y < 0` (behind listener) + strong distance muffling
    // + pronounced "behind glass" low-pass filter when `distance > OUTSIDE_WINDOW_DISTANCE`.
    let rear_factor = if y < 0.0 { 1.0 + 0.35 * y } else { 1.0 };
    let glass_lpf_mul = 1.0 - 0.62 * glass_t;
    let dist_norm = ((effective_dist - 0.1) / 3.9).clamp(0.0, 1.0);
    let cutoff_near = 18_000.0f32;
    let cutoff_far = 650.0f32;
    let lpf_cutoff_hz = (cutoff_near * (cutoff_far / cutoff_near).powf(dist_norm.powf(0.85))
        * rear_factor
        * glass_lpf_mul)
        .clamp(240.0, 19_000.0);

    // Interaural Time Delay: sound on the right (`x > 0`) arrives earlier at right ear,
    // so left ear is delayed by `x * MAX_ITD_SECONDS`.
    let itd_samples = x * MAX_ITD_SECONDS * sample_rate.max(8_000.0);
    let (delay_samples_l, delay_samples_r) = if itd_samples >= 0.0 {
        (itd_samples.min((DELAY_BUF_LEN - 4) as f32), 0.0)
    } else {
        (0.0, (-itd_samples).min((DELAY_BUF_LEN - 4) as f32))
    };

    // Farther sources excite relatively more room ambience.
    let reverb_send = (0.12 + 0.42 * dist_norm).clamp(0.0, 0.65);

    SpatialComputed {
        gain_l: master_gain * pan_l,
        gain_r: master_gain * pan_r,
        delay_samples_l,
        delay_samples_r,
        lpf_cutoff_hz,
        reverb_send,
    }
}

/// Click-free exponential parameter smoother.
#[derive(Debug, Clone, Copy)]
pub struct OnePoleSmoother {
    current: f32,
    target: f32,
    coeff: f32,
}

impl OnePoleSmoother {
    pub fn new(initial: f32, sample_rate: f32, time_constant_sec: f32) -> Self {
        let sr = sample_rate.max(1.0);
        let tc = time_constant_sec.max(0.001);
        let coeff = 1.0 - (-1.0 / (sr * tc)).exp();
        Self {
            current: initial,
            target: initial,
            coeff,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        self.current += (self.target - self.current) * self.coeff;
        self.current
    }

    pub fn current(&self) -> f32 {
        self.current
    }

    pub fn target(&self) -> f32 {
        self.target
    }
}

/// Per-voice real-time spatial DSP processor (zero heap allocations).
pub struct SpatialVoiceProcessor {
    sample_rate: f32,
    gain_l: OnePoleSmoother,
    gain_r: OnePoleSmoother,
    delay_l: OnePoleSmoother,
    delay_r: OnePoleSmoother,
    lpf_coeff: OnePoleSmoother,
    reverb_send: OnePoleSmoother,
    lpf_l_z1: f32,
    lpf_l_z2: f32,
    lpf_r_z1: f32,
    lpf_r_z2: f32,
    ring_l: [f32; DELAY_BUF_LEN],
    ring_r: [f32; DELAY_BUF_LEN],
    write_idx: usize,
}

impl SpatialVoiceProcessor {
    pub fn new(params: &SpatialParams, sample_rate: f32) -> Self {
        let c = compute_spatial(params, sample_rate);
        let tc = 0.025; // 25 ms smooth ramping
        let coeff = cutoff_to_one_pole_coeff(c.lpf_cutoff_hz, sample_rate);
        Self {
            sample_rate,
            gain_l: OnePoleSmoother::new(c.gain_l, sample_rate, tc),
            gain_r: OnePoleSmoother::new(c.gain_r, sample_rate, tc),
            delay_l: OnePoleSmoother::new(c.delay_samples_l, sample_rate, tc),
            delay_r: OnePoleSmoother::new(c.delay_samples_r, sample_rate, tc),
            lpf_coeff: OnePoleSmoother::new(coeff, sample_rate, tc),
            reverb_send: OnePoleSmoother::new(c.reverb_send, sample_rate, tc),
            lpf_l_z1: 0.0,
            lpf_l_z2: 0.0,
            lpf_r_z1: 0.0,
            lpf_r_z2: 0.0,
            ring_l: [0.0; DELAY_BUF_LEN],
            ring_r: [0.0; DELAY_BUF_LEN],
            write_idx: 0,
        }
    }

    pub fn update_params(&mut self, params: &SpatialParams) {
        let c = compute_spatial(params, self.sample_rate);
        self.gain_l.set_target(c.gain_l);
        self.gain_r.set_target(c.gain_r);
        self.delay_l.set_target(c.delay_samples_l);
        self.delay_r.set_target(c.delay_samples_r);
        self.lpf_coeff
            .set_target(cutoff_to_one_pole_coeff(c.lpf_cutoff_hz, self.sample_rate));
        self.reverb_send.set_target(c.reverb_send);
    }

    /// Processes one stereo input pair into `(dry_l, dry_r, wet_l, wet_r)`.
    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32, f32, f32) {
        // Cascaded 2-stage 1-pole LPF per channel (12 dB/oct gentle air-absorption rolloff).
        let a = self.lpf_coeff.next();
        self.lpf_l_z1 += a * (in_l - self.lpf_l_z1);
        self.lpf_l_z2 += a * (self.lpf_l_z1 - self.lpf_l_z2);
        let fl = self.lpf_l_z2;

        self.lpf_r_z1 += a * (in_r - self.lpf_r_z1);
        self.lpf_r_z2 += a * (self.lpf_r_z1 - self.lpf_r_z2);
        let fr = self.lpf_r_z2;

        let mono = 0.5 * (fl + fr);
        let side = 0.5 * (fl - fr);
        let width = 0.72f32;

        let gl = self.gain_l.next();
        let gr = self.gain_r.next();
        let dl = self.delay_l.next();
        let dr = self.delay_r.next();
        let rev = self.reverb_send.next();

        self.ring_l[self.write_idx] = (mono + side * width) * gl;
        self.ring_r[self.write_idx] = (mono - side * width) * gr;

        let out_l = read_fractional(&self.ring_l, self.write_idx, dl);
        let out_r = read_fractional(&self.ring_r, self.write_idx, dr);

        self.write_idx = (self.write_idx + 1) % DELAY_BUF_LEN;

        let dry_mix = 1.0 - 0.35 * rev;
        (
            out_l * dry_mix,
            out_r * dry_mix,
            out_l * rev,
            out_r * rev,
        )
    }

    /// Processes one mono input sample into `(dry_l, dry_r, wet_l, wet_r)`.
    #[inline]
    pub fn process_sample(&mut self, mono: f32) -> (f32, f32, f32, f32) {
        self.process_stereo(mono, mono)
    }
}

#[inline]
fn cutoff_to_one_pole_coeff(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let dt = 1.0 / sample_rate.max(8_000.0);
    let rc = 1.0 / (std::f32::consts::TAU * cutoff_hz.clamp(60.0, 20_000.0));
    (dt / (rc + dt)).clamp(0.001, 0.999)
}

#[inline]
fn read_fractional(ring: &[f32; DELAY_BUF_LEN], write_idx: usize, delay_samples: f32) -> f32 {
    let d = delay_samples.clamp(0.0, (DELAY_BUF_LEN - 3) as f32);
    let i0 = d.floor() as usize;
    let frac = d - i0 as f32;
    let idx0 = (write_idx + DELAY_BUF_LEN - i0) % DELAY_BUF_LEN;
    let idx1 = (write_idx + DELAY_BUF_LEN - (i0 + 1)) % DELAY_BUF_LEN;
    ring[idx0] * (1.0 - frac) + ring[idx1] * frac
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panning_right_increases_right_gain_and_delays_left() {
        let right = compute_spatial(
            &SpatialParams {
                x: 1.0,
                y: 0.0,
                distance: 1.0,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        assert!(right.gain_r > right.gain_l * 10.0);
        assert!(right.delay_samples_l > 20.0);
        assert_eq!(right.delay_samples_r, 0.0);

        let left = compute_spatial(
            &SpatialParams {
                x: -1.0,
                y: 0.0,
                distance: 1.0,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        assert!(left.gain_l > left.gain_r * 10.0);
        assert!(left.delay_samples_r > 20.0);
        assert_eq!(left.delay_samples_l, 0.0);
    }

    #[test]
    fn distance_attenuates_gain_and_lowers_lpf_cutoff() {
        let near = compute_spatial(
            &SpatialParams {
                x: 0.0,
                y: 0.5,
                distance: 0.3,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        let far = compute_spatial(
            &SpatialParams {
                x: 0.0,
                y: 0.5,
                distance: 3.5,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        assert!(near.gain_l > far.gain_l);
        assert!(near.gain_r > far.gain_r);
        assert!(near.lpf_cutoff_hz > far.lpf_cutoff_hz);
        assert!(far.reverb_send > near.reverb_send);
    }

    #[test]
    fn muted_source_produces_zero_gain() {
        let muted = compute_spatial(
            &SpatialParams {
                x: 0.0,
                y: 0.0,
                distance: 1.0,
                volume: 1.0,
                muted: true,
            },
            48_000.0,
        );
        assert_eq!(muted.gain_l, 0.0);
        assert_eq!(muted.gain_r, 0.0);
    }

    #[test]
    fn outside_window_zone_applies_glass_lpf_and_muffling() {
        let inside = compute_spatial(
            &SpatialParams {
                x: 0.0,
                y: 0.4,
                distance: 1.2,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        let outside = compute_spatial(
            &SpatialParams {
                x: 0.0,
                y: 0.4,
                distance: 1.85,
                volume: 1.0,
                muted: false,
            },
            48_000.0,
        );
        assert!(
            outside.lpf_cutoff_hz < inside.lpf_cutoff_hz * 0.45,
            "expected pronounced behind-glass LPF drop (inside={}, outside={})",
            inside.lpf_cutoff_hz,
            outside.lpf_cutoff_hz
        );
        assert!(outside.gain_l < inside.gain_l);
    }
}
