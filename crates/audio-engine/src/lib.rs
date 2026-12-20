//! Lock-free, zero-allocation real-time 3D spatial audio engine for Substrata.
//!
//! Architecture follows Hexagonal Ports & Adapters:
//! - [`domain`]: Pure DSP spatializer, procedural ambient synthesizers, and FFT spectrum analyzer.
//! - [`ports`]: Audio file loading trait and lock-free command messages.
//! - [`adapters`]: `cpal` WASAPI output stream and `symphonia` WAV/OGG decoder.

pub mod adapters;
pub mod domain;
pub mod ports;

pub use adapters::cpal_output::AudioEngine;
