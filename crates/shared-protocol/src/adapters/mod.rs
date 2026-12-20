//! Platform and test adapters implementing [`crate::ports`].

pub mod memory_shm;
#[cfg(windows)]
pub mod win32_shm;
