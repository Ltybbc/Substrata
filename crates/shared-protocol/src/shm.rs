//! `#[repr(C)]` lock-free shared-memory telemetry block using dual seqlocks.
//!
//! Having separate sequence counters for audio (`seq_audio`, written by `audio-engine`)
//! and cursor (`seq_cursor`, written by `renderer-native`) ensures single-writer
//! semantics per seqlock so audio and visual writers never contend or tear each other.

use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};

/// Default Windows file mapping object name.
pub const DEFAULT_SHM_NAME: &str = "Local\\SubstrataRealtimeTelemetryV3";

/// Magic marker `"SUBS"` in ASCII (`0x5355_4253`).
pub const SHM_MAGIC: u32 = 0x5355_4253;

/// Binary layout version.
pub const SHM_VERSION: u32 = 3;

/// Number of spectrum bands transferred in real time.
pub const SPECTRUM_BANDS: usize = 64;

/// Number of 8-bit unsigned PCM waveform samples (`128` = silence / `0.0`) transferred for `iChannel0`.
pub const WAVEFORM_SAMPLES: usize = 512;

/// Number of packed `u32` words holding [`WAVEFORM_SAMPLES`] bytes (4 bytes per atomic word).
const WAVEFORM_WORDS: usize = WAVEFORM_SAMPLES / 4;

const NEUTRAL_WAVEFORM_WORD: u32 = u32::from_le_bytes([128, 128, 128, 128]);

/// Plain-value snapshot read consistently from shared memory.
#[derive(Debug, Clone, PartialEq)]
pub struct TelemetrySnapshot {
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub cursor_norm_x: f32,
    pub cursor_norm_y: f32,
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub overall: f32,
    pub spectral_flux: f32,
    pub master_muted: bool,
    pub active_source_loopback: bool,
    pub timestamp_us: u64,
    pub spectrum: [f32; SPECTRUM_BANDS],
    pub waveform: [u8; WAVEFORM_SAMPLES],
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            cursor_x: 0.0,
            cursor_y: 0.0,
            cursor_norm_x: 0.5,
            cursor_norm_y: 0.5,
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            overall: 0.0,
            spectral_flux: 0.0,
            master_muted: false,
            active_source_loopback: false,
            timestamp_us: 0,
            spectrum: [0.0; SPECTRUM_BANDS],
            waveform: [128u8; WAVEFORM_SAMPLES],
        }
    }
}

/// Lock-free `#[repr(C)]` shared memory layout mapped across `core-daemon` and `renderer-native`.
///
/// All mutable fields are stored as atomics (`AtomicU32` / `AtomicU64`) so concurrent
/// cross-process reads and writes remain free of undefined behavior under Rust's memory model.
#[repr(C, align(64))]
pub struct SharedTelemetryBlock {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    /// Seqlock counter for cursor telemetry (`odd` = write in progress, `even` = stable).
    pub seq_cursor: AtomicU64,
    pub cursor_x_bits: AtomicU32,
    pub cursor_y_bits: AtomicU32,
    pub cursor_norm_x_bits: AtomicU32,
    pub cursor_norm_y_bits: AtomicU32,

    /// Seqlock counter for audio telemetry (`odd` = write in progress, `even` = stable).
    pub seq_audio: AtomicU64,
    pub bass_bits: AtomicU32,
    pub mid_bits: AtomicU32,
    pub high_bits: AtomicU32,
    pub overall_bits: AtomicU32,
    pub spectral_flux_bits: AtomicU32,
    pub master_muted: AtomicU32,
    /// Bit 0 = `1` when active telemetry originates from WASAPI System Loopback (`0` = internal ambient).
    pub audio_flags: AtomicU32,
    pub timestamp_us: AtomicU64,
    pub spectrum_bits: [AtomicU32; SPECTRUM_BANDS],
    /// 512 packed `u8` waveform samples (4 bytes per `AtomicU32`, `128` = silence).
    pub waveform_packed: [AtomicU32; WAVEFORM_WORDS],
}

const AUDIO_FLAG_LOOPBACK: u32 = 1 << 0;

impl SharedTelemetryBlock {
    /// Initializes header and neutral defaults in-place.
    pub fn init(&self) {
        self.magic.store(SHM_MAGIC, Ordering::Relaxed);
        self.version.store(SHM_VERSION, Ordering::Relaxed);
        self.seq_cursor.store(0, Ordering::Relaxed);
        self.cursor_x_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.cursor_y_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.cursor_norm_x_bits
            .store(0.5f32.to_bits(), Ordering::Relaxed);
        self.cursor_norm_y_bits
            .store(0.5f32.to_bits(), Ordering::Relaxed);

        self.seq_audio.store(0, Ordering::Relaxed);
        self.bass_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.mid_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.high_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.overall_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.spectral_flux_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        self.master_muted.store(0, Ordering::Relaxed);
        self.audio_flags.store(0, Ordering::Relaxed);
        self.timestamp_us.store(0, Ordering::Relaxed);
        for band in &self.spectrum_bits {
            band.store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        for word in &self.waveform_packed {
            word.store(NEUTRAL_WAVEFORM_WORD, Ordering::Relaxed);
        }
        fence(Ordering::Release);
    }

    /// Returns `true` if the block header matches [`SHM_MAGIC`] and [`SHM_VERSION`].
    pub fn is_initialized(&self) -> bool {
        self.magic.load(Ordering::Acquire) == SHM_MAGIC
            && self.version.load(Ordering::Acquire) == SHM_VERSION
    }

    /// Publishes cursor coordinates using the cursor seqlock (single-writer).
    pub fn write_cursor(&self, cursor_x: f32, cursor_y: f32, norm_x: f32, norm_y: f32) {
        let s = self.seq_cursor.load(Ordering::Relaxed);
        // Ensure we start from an even sequence number even after a crashed writer.
        let odd = if s & 1 == 0 { s + 1 } else { s + 2 };
        self.seq_cursor.store(odd, Ordering::Release);
        fence(Ordering::AcqRel);

        self.cursor_x_bits
            .store(cursor_x.to_bits(), Ordering::Relaxed);
        self.cursor_y_bits
            .store(cursor_y.to_bits(), Ordering::Relaxed);
        self.cursor_norm_x_bits
            .store(norm_x.to_bits(), Ordering::Relaxed);
        self.cursor_norm_y_bits
            .store(norm_y.to_bits(), Ordering::Relaxed);

        self.seq_cursor.store(odd + 1, Ordering::Release);
    }

    /// Publishes real-time audio energy and 64-band spectrum using the audio seqlock.
    #[allow(clippy::too_many_arguments)]
    pub fn write_audio(
        &self,
        bass: f32,
        mid: f32,
        high: f32,
        overall: f32,
        master_muted: bool,
        timestamp_us: u64,
        spectrum: &[f32; SPECTRUM_BANDS],
    ) {
        let neutral = [128u8; WAVEFORM_SAMPLES];
        self.write_audio_with_flags(
            bass,
            mid,
            high,
            overall,
            0.0,
            master_muted,
            false,
            timestamp_us,
            spectrum,
            &neutral,
        );
    }

    /// Publishes real-time audio energy, spectral flux transient, 64-band spectrum, 512-byte waveform, and active reactivity source flag.
    #[allow(clippy::too_many_arguments)]
    pub fn write_audio_with_flags(
        &self,
        bass: f32,
        mid: f32,
        high: f32,
        overall: f32,
        spectral_flux: f32,
        master_muted: bool,
        active_source_loopback: bool,
        timestamp_us: u64,
        spectrum: &[f32; SPECTRUM_BANDS],
        waveform: &[u8; WAVEFORM_SAMPLES],
    ) {
        let s = self.seq_audio.load(Ordering::Relaxed);
        let odd = if s & 1 == 0 { s + 1 } else { s + 2 };
        self.seq_audio.store(odd, Ordering::Release);
        fence(Ordering::AcqRel);

        self.bass_bits.store(bass.to_bits(), Ordering::Relaxed);
        self.mid_bits.store(mid.to_bits(), Ordering::Relaxed);
        self.high_bits.store(high.to_bits(), Ordering::Relaxed);
        self.overall_bits
            .store(overall.to_bits(), Ordering::Relaxed);
        self.spectral_flux_bits
            .store(spectral_flux.to_bits(), Ordering::Relaxed);
        self.master_muted
            .store(u32::from(master_muted), Ordering::Relaxed);
        let flags = if active_source_loopback {
            AUDIO_FLAG_LOOPBACK
        } else {
            0
        };
        self.audio_flags.store(flags, Ordering::Relaxed);
        self.timestamp_us.store(timestamp_us, Ordering::Relaxed);
        for (dst, &val) in self.spectrum_bits.iter().zip(spectrum.iter()) {
            dst.store(val.to_bits(), Ordering::Relaxed);
        }
        for (dst, chunk) in self.waveform_packed.iter().zip(waveform.chunks_exact(4)) {
            let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            dst.store(word, Ordering::Relaxed);
        }

        self.seq_audio.store(odd + 1, Ordering::Release);
    }

    /// Reads a consistent snapshot of both cursor and audio telemetry without blocking.
    pub fn read_snapshot(&self) -> TelemetrySnapshot {
        let (cursor_x, cursor_y, cursor_norm_x, cursor_norm_y) = self.read_cursor_consistent();
        let (
            bass,
            mid,
            high,
            overall,
            spectral_flux,
            master_muted,
            active_source_loopback,
            timestamp_us,
            spectrum,
            waveform,
        ) = self.read_audio_consistent();

        TelemetrySnapshot {
            cursor_x,
            cursor_y,
            cursor_norm_x,
            cursor_norm_y,
            bass,
            mid,
            high,
            overall,
            spectral_flux,
            master_muted,
            active_source_loopback,
            timestamp_us,
            spectrum,
            waveform,
        }
    }

    fn read_cursor_consistent(&self) -> (f32, f32, f32, f32) {
        for _ in 0..64 {
            let s1 = self.seq_cursor.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let cx = f32::from_bits(self.cursor_x_bits.load(Ordering::Relaxed));
            let cy = f32::from_bits(self.cursor_y_bits.load(Ordering::Relaxed));
            let nx = f32::from_bits(self.cursor_norm_x_bits.load(Ordering::Relaxed));
            let ny = f32::from_bits(self.cursor_norm_y_bits.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            let s2 = self.seq_cursor.load(Ordering::Acquire);
            if s1 == s2 {
                return (cx, cy, nx, ny);
            }
        }
        (0.0, 0.0, 0.5, 0.5)
    }

    #[allow(clippy::type_complexity)]
    fn read_audio_consistent(
        &self,
    ) -> (
        f32,
        f32,
        f32,
        f32,
        f32,
        bool,
        bool,
        u64,
        [f32; SPECTRUM_BANDS],
        [u8; WAVEFORM_SAMPLES],
    ) {
        for _ in 0..64 {
            let s1 = self.seq_audio.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let bass = f32::from_bits(self.bass_bits.load(Ordering::Relaxed));
            let mid = f32::from_bits(self.mid_bits.load(Ordering::Relaxed));
            let high = f32::from_bits(self.high_bits.load(Ordering::Relaxed));
            let overall = f32::from_bits(self.overall_bits.load(Ordering::Relaxed));
            let spectral_flux = f32::from_bits(self.spectral_flux_bits.load(Ordering::Relaxed));
            let muted = self.master_muted.load(Ordering::Relaxed) != 0;
            let loopback = (self.audio_flags.load(Ordering::Relaxed) & AUDIO_FLAG_LOOPBACK) != 0;
            let ts = self.timestamp_us.load(Ordering::Relaxed);
            let mut spectrum = [0.0f32; SPECTRUM_BANDS];
            for (dst, src) in spectrum.iter_mut().zip(self.spectrum_bits.iter()) {
                *dst = f32::from_bits(src.load(Ordering::Relaxed));
            }
            let mut waveform = [128u8; WAVEFORM_SAMPLES];
            for (chunk, src) in waveform.chunks_exact_mut(4).zip(self.waveform_packed.iter()) {
                let bytes = src.load(Ordering::Relaxed).to_le_bytes();
                chunk.copy_from_slice(&bytes);
            }
            fence(Ordering::Acquire);
            let s2 = self.seq_audio.load(Ordering::Acquire);
            if s1 == s2 {
                return (
                    bass,
                    mid,
                    high,
                    overall,
                    spectral_flux,
                    muted,
                    loopback,
                    ts,
                    spectrum,
                    waveform,
                );
            }
        }
        (
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            false,
            false,
            0,
            [0.0; SPECTRUM_BANDS],
            [128u8; WAVEFORM_SAMPLES],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::memory_shm::InMemoryTelemetry;
    use crate::ports::SharedMemoryRegion;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn seqlock_concurrent_consistency() {
        let shm = Arc::new(InMemoryTelemetry::new());
        let shm_audio = Arc::clone(&shm);
        let shm_cursor = Arc::clone(&shm);

        let audio_writer = thread::spawn(move || {
            for i in 1..=2000u32 {
                let v = i as f32;
                let spectrum = [v; SPECTRUM_BANDS];
                let wave_byte = (i % 256) as u8;
                let waveform = [wave_byte; WAVEFORM_SAMPLES];
                shm_audio.block().write_audio_with_flags(
                    v,
                    v * 2.0,
                    v * 3.0,
                    v * 4.0,
                    v * 5.0,
                    i % 2 == 0,
                    false,
                    i as u64,
                    &spectrum,
                    &waveform,
                );
            }
        });

        let cursor_writer = thread::spawn(move || {
            for i in 1..=2000u32 {
                let v = i as f32;
                shm_cursor.block().write_cursor(v, v + 10.0, 0.25, 0.75);
            }
        });

        for _ in 0..2000 {
            let snap = shm.block().read_snapshot();
            // Every band and waveform sample must match `timestamp_us` when read consistently without tearing.
            if snap.timestamp_us > 0 {
                let expected = snap.timestamp_us as f32;
                let expected_wave = (snap.timestamp_us % 256) as u8;
                assert_eq!(snap.bass, expected);
                assert_eq!(snap.mid, expected * 2.0);
                assert_eq!(snap.high, expected * 3.0);
                assert_eq!(snap.overall, expected * 4.0);
                assert_eq!(snap.spectral_flux, expected * 5.0);
                assert_eq!(snap.spectrum[0], expected);
                assert_eq!(snap.spectrum[SPECTRUM_BANDS - 1], expected);
                assert_eq!(snap.waveform[0], expected_wave);
                assert_eq!(snap.waveform[WAVEFORM_SAMPLES - 1], expected_wave);
            }
            if snap.cursor_x > 0.0 {
                assert_eq!(snap.cursor_y, snap.cursor_x + 10.0);
            }
        }

        audio_writer.join().expect("audio writer");
        cursor_writer.join().expect("cursor writer");
    }
}
