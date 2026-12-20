//! Debounced, atomic configuration persistence for `substrata.toml`.
//!
//! Coalesces high-frequency slider updates into a single atomic write (`substrata.toml.tmp`
//! -> `sync_all` -> `rename`) after ~400 ms of inactivity, never holding the `DaemonState`
//! mutex during disk I/O.

use crate::domain::state::DaemonState;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::warn;

const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(400);

enum SaveSignal {
    Schedule,
    Flush(oneshot::Sender<()>),
}

/// Thread-safe handle to the background debounced configuration writer.
#[derive(Clone)]
pub struct ConfigSaver {
    tx: mpsc::UnboundedSender<SaveSignal>,
    state: Arc<Mutex<DaemonState>>,
    path: PathBuf,
}

impl ConfigSaver {
    /// Spawns the debounced save task on the provided Tokio runtime handle.
    pub fn spawn(
        rt: &tokio::runtime::Handle,
        state: Arc<Mutex<DaemonState>>,
        path: PathBuf,
    ) -> Self {
        Self::spawn_with_debounce(rt, state, path, DEFAULT_DEBOUNCE)
    }

    pub fn spawn_with_debounce(
        rt: &tokio::runtime::Handle,
        state: Arc<Mutex<DaemonState>>,
        path: PathBuf,
        debounce: Duration,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel::<SaveSignal>();
        let worker_state = Arc::clone(&state);
        let worker_path = path.clone();
        rt.spawn(run_save_loop(rx, worker_state, worker_path, debounce));
        Self { tx, state, path }
    }

    /// Schedules an atomic config save after the debounce interval (non-blocking).
    pub fn schedule(&self) {
        let _ = self.tx.send(SaveSignal::Schedule);
    }

    /// Flushes any pending save immediately and waits for the atomic write to finish.
    pub async fn flush(&self) {
        let (done_tx, done_rx) = oneshot::channel();
        if self.tx.send(SaveSignal::Flush(done_tx)).is_ok() {
            let _ = done_rx.await;
        } else {
            self.flush_blocking();
        }
    }

    /// Synchronously snapshots and saves the current config (used during daemon shutdown).
    pub fn flush_blocking(&self) {
        let snapshot = {
            let guard = self.state.lock().expect("state lock");
            guard.config.clone()
        };
        if let Err(err) = snapshot.save(&self.path) {
            warn!(path = %self.path.display(), "Failed to persist config atomically: {err:#}");
        }
    }
}

async fn save_snapshot_blocking(state: &Arc<Mutex<DaemonState>>, path: &PathBuf) {
    let snapshot = {
        let guard = state.lock().expect("state lock");
        guard.config.clone()
    };
    let target = path.clone();
    if let Err(err) = tokio::task::spawn_blocking(move || snapshot.save(&target)).await {
        warn!("Config save blocking task panicked: {err}");
    }
}

async fn run_save_loop(
    mut rx: mpsc::UnboundedReceiver<SaveSignal>,
    state: Arc<Mutex<DaemonState>>,
    path: PathBuf,
    debounce: Duration,
) {
    let mut deadline: Option<tokio::time::Instant> = None;

    loop {
        if let Some(target_time) = deadline {
            tokio::select! {
                maybe_sig = rx.recv() => {
                    match maybe_sig {
                        Some(SaveSignal::Schedule) => {
                            deadline = Some(tokio::time::Instant::now() + debounce);
                        }
                        Some(SaveSignal::Flush(done)) => {
                            deadline = None;
                            save_snapshot_blocking(&state, &path).await;
                            let _ = done.send(());
                        }
                        None => {
                            save_snapshot_blocking(&state, &path).await;
                            break;
                        }
                    }
                }
                _ = tokio::time::sleep_until(target_time) => {
                    deadline = None;
                    save_snapshot_blocking(&state, &path).await;
                }
            }
        } else {
            match rx.recv().await {
                Some(SaveSignal::Schedule) => {
                    deadline = Some(tokio::time::Instant::now() + debounce);
                }
                Some(SaveSignal::Flush(done)) => {
                    save_snapshot_blocking(&state, &path).await;
                    let _ = done.send(());
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_protocol::config::SubstrataConfig;

    #[tokio::test]
    async fn debounced_saver_coalesces_writes_and_flushes_immediately() {
        let dir = std::env::temp_dir().join(format!(
            "substrata_saver_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let path = dir.join("substrata.toml");
        let state = Arc::new(Mutex::new(DaemonState::new(
            SubstrataConfig::default_with_presets(),
        )));

        let saver = ConfigSaver::spawn_with_debounce(
            &tokio::runtime::Handle::current(),
            Arc::clone(&state),
            path.clone(),
            Duration::from_millis(120),
        );

        // Rapid burst of updates should not write synchronously before debounce elapses.
        for fps in [30u32, 45, 60, 90, 120] {
            state.lock().unwrap().config.target_fps = fps;
            saver.schedule();
        }
        assert!(!path.exists(), "write should be debounced");

        tokio::time::sleep(Duration::from_millis(220)).await;
        assert!(path.exists(), "debounced write should have landed");
        let reloaded = SubstrataConfig::load_or_create(&path).expect("reload");
        assert_eq!(reloaded.target_fps, 120);
        assert!(!dir.join("substrata.toml.tmp").exists());

        // Flush writes immediately without waiting for debounce.
        state.lock().unwrap().config.target_fps = 144;
        saver.flush().await;
        let reloaded2 = SubstrataConfig::load_or_create(&path).expect("reload after flush");
        assert_eq!(reloaded2.target_fps, 144);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
