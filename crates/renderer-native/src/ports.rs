//! Ports for display topology, cursor tracking, video decoding, and desktop window hosting.

use shared_protocol::topology::MonitorRect;

/// Queries active monitor rectangles in virtual desktop coordinates.
pub trait DisplayTopologyProvider {
    fn enumerate_monitors(&self) -> anyhow::Result<Vec<MonitorRect>>;
}

/// Polls global cursor coordinates in virtual desktop space without global hooks.
pub trait CursorProvider {
    fn cursor_pos(&self) -> Option<(i32, i32)>;
}

/// Pixel layout emitted by the video decoder adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPixelFormat {
    /// Interleaved 32-bit BGRA (`Bgra8Unorm`), tightly packed `width * height * 4` bytes.
    Bgra8,
    /// Planar 4:2:0 NV12: Y plane (`width * height` bytes) followed by interleaved UV plane (`width * (height / 2)` bytes).
    Nv12,
}

/// Single decoded video frame handed from the background decoder thread to the GPU upload path.
#[derive(Debug, Clone)]
pub struct DecodedVideoFrame {
    pub width: u32,
    pub height: u32,
    pub format: VideoPixelFormat,
    pub data: Vec<u8>,
    pub sequence: u64,
}
