//! Hexagonal ports for shared-memory access.

use crate::shm::SharedTelemetryBlock;

/// Port exposing a mapped [`SharedTelemetryBlock`] across processes or in-memory tests.
pub trait SharedMemoryRegion: Send + Sync {
    /// Returns a reference to the mapped lock-free telemetry block.
    fn block(&self) -> &SharedTelemetryBlock;
}
