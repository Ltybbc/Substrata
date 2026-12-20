//! Heap-backed [`SharedTelemetryBlock`] adapter for unit tests and single-process runs.

use crate::ports::SharedMemoryRegion;
use crate::shm::SharedTelemetryBlock;

pub struct InMemoryTelemetry {
    inner: Box<SharedTelemetryBlock>,
}

impl InMemoryTelemetry {
    /// Allocates and initializes an in-memory telemetry block.
    pub fn new() -> Self {
        let layout = std::alloc::Layout::new::<SharedTelemetryBlock>();
        // SAFETY: `SharedTelemetryBlock` is `#[repr(C, align(64))]` and consists solely of atomics
        // where all-zero bits are valid, followed immediately by `init()`.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) as *mut SharedTelemetryBlock };
        assert!(!ptr.is_null(), "failed to allocate SharedTelemetryBlock");
        let boxed = unsafe { Box::from_raw(ptr) };
        boxed.init();
        Self { inner: boxed }
    }
}

impl Default for InMemoryTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedMemoryRegion for InMemoryTelemetry {
    fn block(&self) -> &SharedTelemetryBlock {
        &self.inner
    }
}
