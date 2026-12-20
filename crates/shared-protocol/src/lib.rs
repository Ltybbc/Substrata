//! Shared domain models, multi-monitor topology math, IPC framing, and lock-free
//! real-time telemetry shared memory for Substrata.
//!
//! Domain modules are strictly platform-agnostic; Windows Shared Memory (`CreateFileMappingW`)
//! lives behind the [`ports::SharedMemoryRegion`] port in [`adapters::win32_shm`].

pub mod adapters;
pub mod automation;
pub mod config;
pub mod custom_shader;
pub mod hud_layout;
pub mod i18n;
pub mod ipc;
pub mod mood_catalog;
pub mod ports;
pub mod preset_io;
pub mod shm;
pub mod topology;
