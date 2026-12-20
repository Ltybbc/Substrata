//! Lightweight debounced filesystem watcher for live custom shader hot-reload (~120 ms debounce).

use shared_protocol::custom_shader::is_supported_shader_ext;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

const POLL_INTERVAL: Duration = Duration::from_millis(60);
const DEBOUNCE_DURATION: Duration = Duration::from_millis(120);

/// Hot-reload notification emitted after a shader file finishes changing or is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShaderWatchEvent {
    Changed(PathBuf),
    Removed(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// Background polling watcher that avoids external dependencies and handles atomic editor renames.
pub struct ShaderWatcher {
    rx: mpsc::Receiver<ShaderWatchEvent>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ShaderWatcher {
    pub fn start(shaders_dir: &Path) -> Self {
        let dir = shaders_dir.to_path_buf();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let thread = std::thread::Builder::new()
            .name("substrata-shader-watcher".to_string())
            .spawn(move || {
                let mut known: HashMap<PathBuf, FileStamp> = snapshot_dir(&dir);
                let mut pending: HashMap<PathBuf, Instant> = HashMap::new();

                while !stop_flag.load(Ordering::Acquire) {
                    std::thread::sleep(POLL_INTERVAL);
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }

                    let current = snapshot_dir(&dir);
                    let now = Instant::now();

                    // Detect added or modified shader files.
                    for (path, stamp) in &current {
                        if known.get(path) != Some(stamp) {
                            known.insert(path.clone(), *stamp);
                            pending.insert(path.clone(), now);
                        }
                    }

                    // Detect removed shader files.
                    let known_paths: HashSet<PathBuf> = known.keys().cloned().collect();
                    for path in known_paths {
                        if !current.contains_key(&path) {
                            known.remove(&path);
                            pending.remove(&path);
                            if tx.send(ShaderWatchEvent::Removed(path)).is_err() {
                                return;
                            }
                        }
                    }

                    // Flush files that stayed stable for at least DEBOUNCE_DURATION.
                    let ready: Vec<PathBuf> = pending
                        .iter()
                        .filter(|(_, changed_at)| changed_at.elapsed() >= DEBOUNCE_DURATION)
                        .map(|(p, _)| p.clone())
                        .collect();
                    for path in ready {
                        pending.remove(&path);
                        if tx.send(ShaderWatchEvent::Changed(path)).is_err() {
                            return;
                        }
                    }
                }
            })
            .ok();

        Self { rx, stop, thread }
    }

    pub fn try_recv(&self) -> Option<ShaderWatchEvent> {
        self.rx.try_recv().ok()
    }
}

impl Drop for ShaderWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn snapshot_dir(dir: &Path) -> HashMap<PathBuf, FileStamp> {
    let mut out = HashMap::new();
    let Ok(read_dir) = fs::read_dir(dir) else {
        return out;
    };
    for entry in read_dir.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let supported = path
            .extension()
            .and_then(|e| e.to_str())
            .map(is_supported_shader_ext)
            .unwrap_or(false);
        if !supported {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            out.insert(
                path,
                FileStamp {
                    len: meta.len(),
                    modified: meta.modified().ok(),
                },
            );
        }
    }
    out
}
