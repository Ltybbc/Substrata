//! Managed child process supervisor for `renderer-native.exe`.
//!
//! Features:
//! - Graceful shutdown (`IpcCommand::Shutdown` -> up to 1s wait for `Drop` / `InvalidateRect` -> `kill()` fallback).
//! - Background watchdog auto-restarting `renderer-native` with exponential backoff (500ms..15s) on unexpected exit.

use crate::adapters::ipc_server::RendererRequest;
use crate::adapters::win32_job::WindowsJobObject;
use crate::ports::RendererSupervisorPort;
use anyhow::Context;
use shared_protocol::config::RenderMode;
use shared_protocol::ipc::IpcCommand;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tracing::{info, warn};

const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_millis(1000);
const GRACEFUL_POLL_INTERVAL: Duration = Duration::from_millis(25);
const WATCHDOG_POLL_INTERVAL: Duration = Duration::from_millis(500);
const BACKOFF_INITIAL_MS: u64 = 500;
const BACKOFF_MAX_MS: u64 = 15_000;
const HEALTHY_UPTIME_RESET: Duration = Duration::from_secs(30);

struct SupervisorInner {
    job: WindowsJobObject,
    child: Mutex<Option<Child>>,
    desired_mode: Mutex<Option<RenderMode>>,
    last_spawn_at: Mutex<Option<Instant>>,
    shutdown_flag: AtomicBool,
    config_path: PathBuf,
    shaders_dir: PathBuf,
    pipe_name: String,
    shm_name: String,
    target_fps: AtomicU32,
    preview_monitors: usize,
    ipc_tx: mpsc::Sender<RendererRequest>,
}

impl SupervisorInner {
    fn resolve_renderer_exe() -> anyhow::Result<PathBuf> {
        let current = std::env::current_exe().context("failed to determine current_exe")?;
        let dir = current
            .parent()
            .ok_or_else(|| anyhow::anyhow!("current_exe has no parent directory"))?;
        let candidate = dir.join("renderer-native.exe");
        if candidate.exists() {
            Ok(candidate)
        } else {
            // Fallback to PATH lookup if launched via `cargo run` with custom target dir.
            Ok(PathBuf::from("renderer-native.exe"))
        }
    }

    fn spawn_child(&self, render_mode: RenderMode) -> anyhow::Result<()> {
        let exe = Self::resolve_renderer_exe()?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--pipe")
            .arg(&self.pipe_name)
            .arg("--shm")
            .arg(&self.shm_name)
            .arg("--fps")
            .arg(self.target_fps.load(Ordering::Relaxed).to_string())
            .arg("--config")
            .arg(&self.config_path)
            .arg("--shaders-dir")
            .arg(&self.shaders_dir);

        if render_mode == RenderMode::WindowedPreview {
            cmd.arg("--windowed");
            if self.preview_monitors > 0 {
                cmd.arg("--preview-monitors")
                    .arg(self.preview_monitors.to_string());
            }
        }

        info!(
            exe = %exe.display(),
            ?render_mode,
            "Spawning managed renderer-native child process"
        );

        let child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn {}", exe.display()))?;
        let pid = child.id();
        if let Err(err) = self.job.assign_pid(pid) {
            warn!(pid, "Failed to assign renderer process to Windows Job Object: {err:#}");
        }

        {
            let mut guard = self.child.lock().expect("child mutex poisoned");
            *guard = Some(child);
        }
        if let Ok(mut spawned_at) = self.last_spawn_at.lock() {
            *spawned_at = Some(Instant::now());
        }
        Ok(())
    }

    fn stop_child_gracefully(&self) {
        let maybe_child = {
            if let Ok(mut guard) = self.child.lock() {
                guard.take()
            } else {
                None
            }
        };
        let Some(mut child) = maybe_child else {
            return;
        };

        if let Ok(Some(_)) = child.try_wait() {
            return;
        }

        // Ask renderer to exit cleanly so `Drop` and `InvalidateRect` run on `WorkerW`.
        let _ = self
            .ipc_tx
            .try_send(RendererRequest::fire_and_forget(IpcCommand::Shutdown));

        let deadline = Instant::now() + GRACEFUL_STOP_TIMEOUT;
        while Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(status)) => {
                    info!(?status, "renderer-native exited gracefully");
                    return;
                }
                Ok(None) => std::thread::sleep(GRACEFUL_POLL_INTERVAL),
                Err(_) => break,
            }
        }

        warn!("renderer-native did not exit within 1s after Shutdown; forcing kill()");
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub struct RendererProcessManager {
    inner: Arc<SupervisorInner>,
    watchdog: Option<JoinHandle<()>>,
}

impl RendererProcessManager {
    pub fn new(
        config_path: PathBuf,
        shaders_dir: PathBuf,
        pipe_name: String,
        shm_name: String,
        target_fps: u32,
        preview_monitors: usize,
        ipc_tx: mpsc::Sender<RendererRequest>,
    ) -> anyhow::Result<Self> {
        let job = WindowsJobObject::new()?;
        let inner = Arc::new(SupervisorInner {
            job,
            child: Mutex::new(None),
            desired_mode: Mutex::new(None),
            last_spawn_at: Mutex::new(None),
            shutdown_flag: AtomicBool::new(false),
            config_path,
            shaders_dir,
            pipe_name,
            shm_name,
            target_fps: AtomicU32::new(target_fps),
            preview_monitors,
            ipc_tx,
        });

        let wd_inner = Arc::clone(&inner);
        let watchdog = std::thread::Builder::new()
            .name("substrata-renderer-watchdog".to_string())
            .spawn(move || run_watchdog_loop(wd_inner))
            .context("failed to spawn renderer watchdog thread")?;

        Ok(Self {
            inner,
            watchdog: Some(watchdog),
        })
    }
}

fn sleep_interruptible(inner: &SupervisorInner, total: Duration) -> bool {
    let slice = Duration::from_millis(100);
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        if inner.shutdown_flag.load(Ordering::Acquire) {
            return false;
        }
        let step = (total - elapsed).min(slice);
        std::thread::sleep(step);
        elapsed += step;
    }
    !inner.shutdown_flag.load(Ordering::Acquire)
}

fn run_watchdog_loop(inner: Arc<SupervisorInner>) {
    let mut backoff_ms = BACKOFF_INITIAL_MS;

    while !inner.shutdown_flag.load(Ordering::Acquire) {
        if !sleep_interruptible(&inner, WATCHDOG_POLL_INTERVAL) {
            break;
        }

        let desired = inner.desired_mode.lock().ok().and_then(|g| *g);
        let Some(mode) = desired else {
            backoff_ms = BACKOFF_INITIAL_MS;
            continue;
        };

        let exit_event = {
            if let Ok(mut guard) = inner.child.lock() {
                match guard.as_mut() {
                    Some(child) => match child.try_wait() {
                        Ok(Some(status)) => {
                            *guard = None;
                            Some(Some(status))
                        }
                        Ok(None) => None,
                        Err(err) => {
                            warn!("watchdog try_wait error: {err}");
                            *guard = None;
                            Some(None)
                        }
                    },
                    None => Some(None),
                }
            } else {
                None
            }
        };

        let Some(maybe_status) = exit_event else {
            // Child is running; reset backoff after healthy uptime.
            if let Ok(spawned_at) = inner.last_spawn_at.lock() {
                if let Some(t) = *spawned_at {
                    if t.elapsed() >= HEALTHY_UPTIME_RESET {
                        backoff_ms = BACKOFF_INITIAL_MS;
                    }
                }
            }
            continue;
        };

        // Respect intentional close of the WindowedPreview window by the user.
        if mode == RenderMode::WindowedPreview
            && maybe_status.map(|s| s.success()).unwrap_or(false)
        {
            info!("WindowedPreview renderer closed cleanly by user; not respawning");
            if let Ok(mut g) = inner.desired_mode.lock() {
                if *g == Some(mode) {
                    *g = None;
                }
            }
            backoff_ms = BACKOFF_INITIAL_MS;
            continue;
        }

        warn!(
            ?maybe_status,
            ?mode,
            backoff_ms,
            "renderer-native exited unexpectedly; scheduling watchdog restart"
        );

        let wait = Duration::from_millis(backoff_ms);
        if !sleep_interruptible(&inner, wait) {
            break;
        }

        // Re-check `desired_mode` in case stop()/restart() ran during backoff.
        let still_desired = inner.desired_mode.lock().ok().and_then(|g| *g);
        let Some(target_mode) = still_desired else {
            backoff_ms = BACKOFF_INITIAL_MS;
            continue;
        };
        let has_child = inner.child.lock().map(|g| g.is_some()).unwrap_or(false);
        if has_child {
            continue;
        }

        match inner.spawn_child(target_mode) {
            Ok(()) => {
                backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
            }
            Err(err) => {
                warn!(backoff_ms, "Watchdog failed to respawn renderer-native: {err:#}");
                backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
            }
        }
    }
}

impl RendererSupervisorPort for RendererProcessManager {
    fn spawn(&self, render_mode: RenderMode) -> anyhow::Result<()> {
        if let Ok(mut g) = self.inner.desired_mode.lock() {
            *g = Some(render_mode);
        }
        self.inner.spawn_child(render_mode)
    }

    fn restart(&self, render_mode: RenderMode) -> anyhow::Result<()> {
        if let Ok(mut g) = self.inner.desired_mode.lock() {
            *g = None;
        }
        self.inner.stop_child_gracefully();
        std::thread::sleep(Duration::from_millis(80));
        if let Ok(mut g) = self.inner.desired_mode.lock() {
            *g = Some(render_mode);
        }
        self.inner.spawn_child(render_mode)
    }

    fn set_target_fps(&self, fps: u32) {
        self.inner
            .target_fps
            .store(fps.clamp(15, 240), Ordering::Relaxed);
    }

    fn stop(&self) {
        if let Ok(mut g) = self.inner.desired_mode.lock() {
            *g = None;
        }
        self.inner.stop_child_gracefully();
    }
}

impl Drop for RendererProcessManager {
    fn drop(&mut self) {
        self.inner.shutdown_flag.store(true, Ordering::Release);
        if let Ok(mut g) = self.inner.desired_mode.lock() {
            *g = None;
        }
        self.inner.stop_child_gracefully();
        if let Some(wd) = self.watchdog.take() {
            let _ = wd.join();
        }
    }
}
