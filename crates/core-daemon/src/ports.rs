//! Ports for supervising the native renderer process.

use shared_protocol::config::RenderMode;

/// Port abstracting child renderer process lifecycle management.
pub trait RendererSupervisorPort: Send + Sync {
    fn spawn(&self, render_mode: RenderMode) -> anyhow::Result<()>;
    fn restart(&self, render_mode: RenderMode) -> anyhow::Result<()>;
    fn set_target_fps(&self, fps: u32);
    fn stop(&self);
}
