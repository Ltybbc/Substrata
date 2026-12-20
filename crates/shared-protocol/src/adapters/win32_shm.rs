//! Windows Shared Memory adapter using `CreateFileMappingW` / `MapViewOfFile`.

use crate::ports::SharedMemoryRegion;
use crate::shm::SharedTelemetryBlock;
use anyhow::{bail, Context};
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

/// RAII wrapper around a named Windows file mapping backed by the system page file.
pub struct WindowsSharedMemory {
    mapping_handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: The mapped view points to a process-lifetime shared memory region whose fields
// are exclusively atomic primitives (`SharedTelemetryBlock`), safe to share across threads.
unsafe impl Send for WindowsSharedMemory {}
unsafe impl Sync for WindowsSharedMemory {}

impl WindowsSharedMemory {
    /// Creates or opens a named shared memory block (`CreateFileMappingW` + `MapViewOfFile`).
    pub fn create_or_open(name: &str) -> anyhow::Result<Self> {
        let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let size = size_of::<SharedTelemetryBlock>() as u32;

        // SAFETY: `INVALID_HANDLE_VALUE` creates pagefile-backed shared memory with valid `wide_name`.
        let mapping_handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size,
                PCWSTR(wide_name.as_ptr()),
            )
        }
        .context("CreateFileMappingW failed")?;

        if mapping_handle.is_invalid() {
            bail!("CreateFileMappingW returned invalid handle");
        }

        // SAFETY: Check right after `CreateFileMappingW` whether the named mapping already existed.
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

        // SAFETY: `mapping_handle` is valid and `size` matches `SharedTelemetryBlock`.
        let view = unsafe { MapViewOfFile(mapping_handle, FILE_MAP_ALL_ACCESS, 0, 0, size as usize) };
        if view.Value.is_null() {
            unsafe {
                let _ = CloseHandle(mapping_handle);
            }
            bail!("MapViewOfFile returned null");
        }

        let shm = Self {
            mapping_handle,
            view,
        };

        if !already_exists || !shm.block().is_initialized() {
            shm.block().init();
        }

        Ok(shm)
    }

    fn as_ptr(&self) -> *const SharedTelemetryBlock {
        self.view.Value as *const c_void as *const SharedTelemetryBlock
    }
}

impl SharedMemoryRegion for WindowsSharedMemory {
    fn block(&self) -> &SharedTelemetryBlock {
        // SAFETY: `view.Value` was mapped with size >= `size_of::<SharedTelemetryBlock>()`
        // and page-aligned (64 KiB boundary > 64-byte alignment) for the lifetime of `self`.
        unsafe { &*self.as_ptr() }
    }
}

impl Drop for WindowsSharedMemory {
    fn drop(&mut self) {
        // SAFETY: `view` and `mapping_handle` were created successfully in `create_or_open`.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping_handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shm::SPECTRUM_BANDS;

    #[test]
    fn win32_shared_memory_cross_handle_roundtrip() {
        let name = format!("Local\\SubstrataTestShm_{}", std::process::id());
        let writer = WindowsSharedMemory::create_or_open(&name).expect("create writer");
        let reader = WindowsSharedMemory::create_or_open(&name).expect("open reader");

        let mut spectrum = [0.0f32; SPECTRUM_BANDS];
        spectrum[0] = 0.77;
        spectrum[63] = 0.33;

        writer
            .block()
            .write_audio(0.8, 0.4, 0.2, 0.6, false, 12345, &spectrum);
        writer.block().write_cursor(100.0, -50.0, 0.1, 0.9);

        let snap = reader.block().read_snapshot();
        assert_eq!(snap.bass, 0.8);
        assert_eq!(snap.mid, 0.4);
        assert_eq!(snap.high, 0.2);
        assert_eq!(snap.overall, 0.6);
        assert_eq!(snap.timestamp_us, 12345);
        assert_eq!(snap.spectrum[0], 0.77);
        assert_eq!(snap.spectrum[63], 0.33);
        assert_eq!(snap.cursor_x, 100.0);
        assert_eq!(snap.cursor_y, -50.0);
    }
}
