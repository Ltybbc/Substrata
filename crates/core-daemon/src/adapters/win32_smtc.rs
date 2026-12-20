//! Windows SMTC (`GlobalSystemMediaTransportControlsSessionManager`) observer and controller.
//!
//! Monitors the active Windows media session (Spotify, Yandex Music, browsers, players),
//! decodes album-art thumbnails via WIC in-memory, extracts a 4-color harmonic shader palette,
//! and dispatches media transport commands (`Play/Pause`, `Next`, `Previous`).

use crate::domain::palette::extract_palette_from_rgba;
use base64::Engine;
use shared_protocol::ipc::{MediaPlaybackStatus, NowPlayingInfo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Fast thumbnail retry delays (ms) after track or session change (for Yandex Music / browsers
/// that publish `MediaPropertiesChanged` before the `Thumbnail` stream finishes loading).
pub const THUMB_RETRY_DELAYS_MS: [u64; 3] = [250, 700, 1500];

/// Lightweight background thumbnail polling interval (ms) while a session is active without cover art.
pub const BG_THUMB_POLL_INTERVAL_MS: u64 = 2000;

/// Simple FNV-1a 64-bit hash to detect unchanged/stale thumbnail payloads across track switches.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3u64);
    }
    hash
}

/// Pure, testable retry scheduler for asynchronous SMTC album-art streams.
#[derive(Debug, Clone)]
pub struct ThumbnailRetryTracker {
    track_changed_at: Instant,
    retry_stage: usize,
    last_bg_poll: Instant,
    prev_track_thumb_hash: Option<u64>,
    current_thumb_hash: Option<u64>,
    thumb_confirmed_fresh: bool,
}

impl Default for ThumbnailRetryTracker {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            track_changed_at: now,
            retry_stage: 0,
            last_bg_poll: now,
            prev_track_thumb_hash: None,
            current_thumb_hash: None,
            thumb_confirmed_fresh: false,
        }
    }
}

impl ThumbnailRetryTracker {
    /// Resets retry state when the active track or media session changes.
    pub fn on_track_changed(&mut self, now: Instant) {
        self.prev_track_thumb_hash = self.current_thumb_hash.or(self.prev_track_thumb_hash);
        self.current_thumb_hash = None;
        self.thumb_confirmed_fresh = false;
        self.track_changed_at = now;
        self.retry_stage = 0;
        self.last_bg_poll = now;
    }

    /// Clears all state when no SMTC session is active.
    pub fn clear(&mut self, now: Instant) {
        self.prev_track_thumb_hash = None;
        self.current_thumb_hash = None;
        self.thumb_confirmed_fresh = false;
        self.track_changed_at = now;
        self.retry_stage = 0;
        self.last_bg_poll = now;
    }

    /// Returns `true` when the loop should attempt to read & decode `props.Thumbnail()`.
    pub fn should_attempt_fetch(&mut self, now: Instant, has_active_track: bool) -> bool {
        if !has_active_track || self.thumb_confirmed_fresh {
            return false;
        }
        let elapsed_ms = now.saturating_duration_since(self.track_changed_at).as_millis() as u64;
        if self.retry_stage < THUMB_RETRY_DELAYS_MS.len() {
            if elapsed_ms >= THUMB_RETRY_DELAYS_MS[self.retry_stage] {
                self.retry_stage += 1;
                self.last_bg_poll = now;
                return true;
            }
            return false;
        }
        if self.current_thumb_hash.is_none()
            && now.saturating_duration_since(self.last_bg_poll).as_millis() as u64
                >= BG_THUMB_POLL_INTERVAL_MS
        {
            self.last_bg_poll = now;
            return true;
        }
        false
    }

    /// Returns `true` when fast thumbnail retries are still pending.
    pub fn has_pending_retry(&self, has_active_track: bool) -> bool {
        has_active_track
            && !self.thumb_confirmed_fresh
            && self.retry_stage < THUMB_RETRY_DELAYS_MS.len()
    }

    /// Records the result of a thumbnail fetch; returns `true` if a new/fresh image arrived.
    pub fn record_fetch_result(&mut self, thumb_hash: Option<u64>) -> bool {
        match thumb_hash {
            Some(hash) => {
                let matches_prev = self.prev_track_thumb_hash == Some(hash);
                let is_new_for_current = self.current_thumb_hash != Some(hash);
                self.current_thumb_hash = Some(hash);
                if !matches_prev {
                    self.thumb_confirmed_fresh = true;
                }
                is_new_for_current
            }
            None => false,
        }
    }
}

#[cfg(windows)]
struct DecodedThumb {
    hash: u64,
    data_url: String,
    rgba_b64: Option<String>,
    palette: Option<[[f32; 4]; 4]>,
}

/// Maximum pixel dimension for SMTC `thumbnail_data_url` PNGs sent to Control Center.
pub const DATA_URL_THUMBNAIL_MAX_DIM: u32 = 128;

#[cfg(windows)]
fn fetch_and_decode_thumbnail(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<DecodedThumb> {
    let thumb_ref = props.Thumbnail().ok()?;
    let (raw_bytes, mime) = read_thumbnail_bytes(&thumb_ref)?;
    let hash = fnv1a_64(&raw_bytes);
    let (data_url, palette, rgba_b64) =
        if let Some((rgba, w, h, small_rgba, sw, sh)) = decode_image_bytes_wic_scaled(&raw_bytes) {
            let pal = extract_palette_from_rgba(&rgba, w, h);
            let hud_rgba = resize_rgba_square(&rgba, w, h, HUD_THUMBNAIL_DIM);
            let b64 = base64::engine::general_purpose::STANDARD.encode(&hud_rgba);
            let url = encode_png_data_url(&small_rgba, sw, sh).unwrap_or_else(|| {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&raw_bytes);
                format!("data:{mime};base64,{encoded}")
            });
            (url, Some(pal), Some(b64))
        } else {
            let encoded = base64::engine::general_purpose::STANDARD.encode(&raw_bytes);
            (format!("data:{mime};base64,{encoded}"), None, None)
        };
    Some(DecodedThumb {
        hash,
        data_url,
        rgba_b64,
        palette,
    })
}

#[cfg(windows)]
fn encode_png_data_url(rgba: &[u8], width: u32, height: u32) -> Option<String> {
    let mut buf = Vec::with_capacity((width * height * 2) as usize);
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&buf);
    Some(format!("data:image/png;base64,{encoded}"))
}

/// Downsampled thumbnail pixel dimension sent to `renderer-native` for the expanded HUD widget.
pub const HUD_THUMBNAIL_DIM: u32 = 64;

/// Extended SMTC + system master volume snapshot pushed to the Desktop HUD.
#[derive(Debug, Clone, PartialEq)]
pub struct HudSmtcSnapshot {
    pub info: NowPlayingInfo,
    pub thumbnail_rgba_b64: Option<String>,
    pub system_volume: f32,
}

impl Default for HudSmtcSnapshot {
    fn default() -> Self {
        Self {
            info: NowPlayingInfo::default(),
            thumbnail_rgba_b64: None,
            system_volume: 1.0,
        }
    }
}

/// Transport command dispatched to the active Windows media session.
#[derive(Debug, Clone, Copy)]
pub enum SmtcAction {
    PlayPause,
    Next,
    Previous,
    SetVolume(f32),
    Stop,
}

/// Background Windows SMTC observer handle.
pub struct SmtcService {
    latest: Arc<Mutex<HudSmtcSnapshot>>,
    action_tx: mpsc::Sender<SmtcAction>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SmtcService {
    pub fn start<F>(on_update: F) -> Self
    where
        F: Fn(HudSmtcSnapshot) + Send + 'static,
    {
        let latest = Arc::new(Mutex::new(HudSmtcSnapshot::default()));
        let (action_tx, action_rx) = mpsc::channel::<SmtcAction>();
        let stop_flag = Arc::new(AtomicBool::new(false));

        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop_flag);
        let worker = std::thread::Builder::new()
            .name("substrata-smtc".to_string())
            .spawn(move || {
                #[cfg(windows)]
                run_smtc_loop(action_rx, thread_latest, thread_stop, on_update);
                #[cfg(not(windows))]
                {
                    let _ = (action_rx, thread_latest, thread_stop, on_update);
                }
            })
            .ok();

        Self {
            latest,
            action_tx,
            stop_flag,
            worker,
        }
    }

    pub fn snapshot(&self) -> NowPlayingInfo {
        self.latest
            .lock()
            .map(|g| g.info.clone())
            .unwrap_or_default()
    }

    pub fn hud_snapshot(&self) -> HudSmtcSnapshot {
        self.latest
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_system_volume(&self, volume: f32) -> bool {
        let clamped = volume.clamp(0.0, 1.0);
        if let Ok(mut g) = self.latest.lock() {
            g.system_volume = clamped;
        }
        self.action_tx.send(SmtcAction::SetVolume(clamped)).is_ok()
    }

    pub fn send_action(&self, action: SmtcAction) -> bool {
        if matches!(action, SmtcAction::SetVolume(_)) {
            return self.action_tx.send(action).is_ok();
        }
        let info = self.snapshot();
        if !info.available {
            return false;
        }
        self.action_tx.send(action).is_ok()
    }
}

impl Drop for SmtcService {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        let _ = self.action_tx.send(SmtcAction::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Resizes an RGBA8 buffer to a square `dst_size × dst_size` RGBA8 thumbnail via bilinear sampling.
pub fn resize_rgba_square(rgba: &[u8], src_w: u32, src_h: u32, dst_size: u32) -> Vec<u8> {
    let dst = dst_size.max(1);
    let mut out = vec![0u8; (dst * dst * 4) as usize];
    if src_w == 0 || src_h == 0 || rgba.len() < (src_w as usize * src_h as usize * 4) {
        return out;
    }

    // Center-crop to square so album artwork never distorts.
    let side = src_w.min(src_h) as f32;
    let ox = (src_w as f32 - side) * 0.5;
    let oy = (src_h as f32 - side) * 0.5;

    for dy in 0..dst {
        let sy_f = (oy + (dy as f32 + 0.5) / dst as f32 * side - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = sy_f.floor() as u32;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy_f - y0 as f32;

        for dx in 0..dst {
            let sx_f =
                (ox + (dx as f32 + 0.5) / dst as f32 * side - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = sx_f.floor() as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx_f - x0 as f32;

            let i00 = ((y0 * src_w + x0) * 4) as usize;
            let i10 = ((y0 * src_w + x1) * 4) as usize;
            let i01 = ((y1 * src_w + x0) * 4) as usize;
            let i11 = ((y1 * src_w + x1) * 4) as usize;
            let o = ((dy * dst + dx) * 4) as usize;

            for c in 0..4 {
                let top = rgba[i00 + c] as f32 * (1.0 - fx) + rgba[i10 + c] as f32 * fx;
                let bot = rgba[i01 + c] as f32 * (1.0 - fx) + rgba[i11 + c] as f32 * fx;
                let val = top * (1.0 - fy) + bot * fy;
                out[o + c] = val.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(windows)]
fn run_smtc_loop<F>(
    action_rx: mpsc::Receiver<SmtcAction>,
    latest: Arc<Mutex<HudSmtcSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    on_update: F,
) where
    F: Fn(HudSmtcSnapshot) + Send + 'static,
{
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.get())
    {
        Ok(m) => {
            info!("Windows SMTC session observer initialized");
            m
        }
        Err(err) => {
            warn!("Failed to initialize Windows SMTC session manager: {err}");
            if com_ok {
                unsafe { CoUninitialize() };
            }
            return;
        }
    };

    let mut cached_endpoint = CachedEndpointVolume::default();
    let mut last_track_key = String::new();
    let mut cached_thumb_url: Option<String> = None;
    let mut cached_thumb_rgba_b64: Option<String> = None;
    let mut cached_palette: Option<[[f32; 4]; 4]> = None;
    let mut retry_tracker = ThumbnailRetryTracker::default();
    let mut last_emitted = HudSmtcSnapshot {
        info: NowPlayingInfo::default(),
        thumbnail_rgba_b64: None,
        system_volume: cached_endpoint.read_volume().unwrap_or(1.0),
    };
    if let Ok(mut guard) = latest.lock() {
        guard.system_volume = last_emitted.system_volume;
    }

    while !stop_flag.load(Ordering::Acquire) {
        // Drain any already-queued actions immediately before polling.
        while let Ok(action) = action_rx.try_recv() {
            if !handle_smtc_action(&manager, &mut cached_endpoint, action) {
                if com_ok {
                    unsafe { CoUninitialize() };
                }
                return;
            }
        }

        let has_active_track_last;
        let current_info = match manager.GetCurrentSession() {
            Ok(session) => {
                let status = session
                    .GetPlaybackInfo()
                    .and_then(|p| p.PlaybackStatus())
                    .map(|s| match s {
                        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => {
                            MediaPlaybackStatus::Playing
                        }
                        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => {
                            MediaPlaybackStatus::Paused
                        }
                        _ => MediaPlaybackStatus::Stopped,
                    })
                    .unwrap_or(MediaPlaybackStatus::Stopped);

                let props = session
                    .TryGetMediaPropertiesAsync()
                    .and_then(|op| op.get())
                    .ok();

                let (title, artist, album) = if let Some(ref p) = props {
                    (
                        p.Title().map(|h| h.to_string()).unwrap_or_default(),
                        p.Artist().map(|h| h.to_string()).unwrap_or_default(),
                        p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default(),
                    )
                } else {
                    (String::new(), String::new(), String::new())
                };

                let source_app = session
                    .SourceAppUserModelId()
                    .map(|h| h.to_string())
                    .unwrap_or_default();
                let track_key = format!("{source_app}\x1f{artist}\x1f{title}\x1f{album}");
                let has_active_track = !title.is_empty() || !artist.is_empty();
                has_active_track_last = has_active_track;
                let now = Instant::now();

                let mut attempt_thumb = false;
                if track_key != last_track_key {
                    last_track_key = track_key;
                    cached_thumb_url = None;
                    cached_thumb_rgba_b64 = None;
                    cached_palette = None;
                    retry_tracker.on_track_changed(now);
                    attempt_thumb = has_active_track;
                } else if retry_tracker.should_attempt_fetch(now, has_active_track) {
                    attempt_thumb = true;
                }

                if attempt_thumb {
                    if let Some(ref p) = props {
                        if let Some(decoded) = fetch_and_decode_thumbnail(p) {
                            if retry_tracker.record_fetch_result(Some(decoded.hash)) {
                                cached_thumb_url = Some(decoded.data_url);
                                cached_thumb_rgba_b64 = decoded.rgba_b64;
                                cached_palette = decoded.palette;
                            }
                        } else {
                            let _ = retry_tracker.record_fetch_result(None);
                        }
                    }
                }

                NowPlayingInfo {
                    available: has_active_track,
                    title,
                    artist,
                    album,
                    status,
                    thumbnail_data_url: cached_thumb_url.clone(),
                    extracted_palette: cached_palette,
                }
            }
            Err(_) => {
                has_active_track_last = false;
                if !last_track_key.is_empty() {
                    last_track_key.clear();
                    cached_thumb_url = None;
                    cached_thumb_rgba_b64 = None;
                    cached_palette = None;
                    retry_tracker.clear(Instant::now());
                }
                NowPlayingInfo::default()
            }
        };

        let sys_vol = cached_endpoint
            .read_volume()
            .unwrap_or(last_emitted.system_volume);
        let vol_changed = (sys_vol - last_emitted.system_volume).abs() > 0.005;
        let info_changed = current_info != last_emitted.info
            || cached_thumb_rgba_b64 != last_emitted.thumbnail_rgba_b64;

        if info_changed || vol_changed {
            let snap = HudSmtcSnapshot {
                info: current_info,
                thumbnail_rgba_b64: cached_thumb_rgba_b64.clone(),
                system_volume: sys_vol,
            };
            if let Ok(mut guard) = latest.lock() {
                *guard = snap.clone();
            }
            on_update(snap.clone());
            last_emitted = snap;
        }

        // Adaptive polling: 250 ms during active thumbnail retry, 1500 ms idle.
        // `recv_timeout` wakes instantly on user media/volume commands or shutdown.
        let poll_interval = if retry_tracker.has_pending_retry(has_active_track_last) {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(1500)
        };
        match action_rx.recv_timeout(poll_interval) {
            Ok(action) => {
                if !handle_smtc_action(&manager, &mut cached_endpoint, action) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(cached_endpoint);
    if com_ok {
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
fn handle_smtc_action(
    manager: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    cached_endpoint: &mut CachedEndpointVolume,
    action: SmtcAction,
) -> bool {
    match action {
        SmtcAction::Stop => return false,
        SmtcAction::SetVolume(vol) => {
            if !cached_endpoint.set_volume(vol) {
                warn!(volume = vol, "Failed to set system master volume");
            }
        }
        media_action => {
            if let Ok(session) = manager.GetCurrentSession() {
                let res = match media_action {
                    SmtcAction::PlayPause => {
                        session.TryTogglePlayPauseAsync().and_then(|op| op.get())
                    }
                    SmtcAction::Next => session.TrySkipNextAsync().and_then(|op| op.get()),
                    SmtcAction::Previous => session.TrySkipPreviousAsync().and_then(|op| op.get()),
                    SmtcAction::SetVolume(_) | SmtcAction::Stop => unreachable!(),
                };
                if let Err(err) = res {
                    warn!(?media_action, "SMTC media control command failed: {err}");
                }
            }
        }
    }
    true
}

#[cfg(windows)]
#[derive(Default)]
struct CachedEndpointVolume {
    endpoint: Option<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume>,
    last_device_gen: u64,
}

#[cfg(windows)]
impl CachedEndpointVolume {
    fn ensure_endpoint(
        &mut self,
    ) -> Option<&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> {
        use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        use windows::Win32::Media::Audio::{
            eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

        let cur_gen = audio_engine::adapters::device_monitor::default_render_device_generation();
        if self.endpoint.is_none() || self.last_device_gen != cur_gen {
            self.endpoint = None;
            self.last_device_gen = cur_gen;
            unsafe {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                let device = enumerator
                    .GetDefaultAudioEndpoint(eRender, eMultimedia)
                    .ok()?;
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
                self.endpoint = Some(endpoint);
            }
        }
        self.endpoint.as_ref()
    }

    fn read_volume(&mut self) -> Option<f32> {
        let level = unsafe { self.ensure_endpoint()?.GetMasterVolumeLevelScalar() };
        match level {
            Ok(v) => Some(v.clamp(0.0, 1.0)),
            Err(_) => {
                self.endpoint = None;
                None
            }
        }
    }

    fn set_volume(&mut self, level: f32) -> bool {
        let clamped = level.clamp(0.0, 1.0);
        let res = unsafe {
            let Some(endpoint) = self.ensure_endpoint() else {
                return false;
            };
            if clamped > 0.01 {
                let _ = endpoint.SetMute(false, std::ptr::null());
            }
            endpoint.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
        };
        if res.is_err() {
            self.endpoint = None;
            false
        } else {
            true
        }
    }
}

#[cfg(windows)]
fn read_thumbnail_bytes(
    thumb_ref: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<(Vec<u8>, String)> {
    use windows::Storage::Streams::DataReader;

    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let content_type = stream
        .ContentType()
        .map(|h| h.to_string())
        .unwrap_or_default();
    let mime = if content_type.starts_with("image/") {
        content_type
    } else {
        "image/png".to_string()
    };

    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some((bytes, mime))
}

#[cfg(windows)]
fn decode_image_bytes_wic_scaled(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32, Vec<u8>, u32, u32)> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnLoad,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;

        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut width = 0u32;
        let mut height = 0u32;
        frame.GetSize(&mut width, &mut height).ok()?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = width * 4;
        let mut rgba = vec![0u8; (stride * height) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut rgba)
            .ok()?;

        // Compute aspect-preserving target dimensions capped at 128×128 for UI data URLs.
        let max_dim = DATA_URL_THUMBNAIL_MAX_DIM;
        let (sw, sh) = if width <= max_dim && height <= max_dim {
            (width, height)
        } else if width >= height {
            (max_dim, ((height * max_dim) / width).max(1))
        } else {
            (((width * max_dim) / height).max(1), max_dim)
        };

        let small_rgba = if sw == width && sh == height {
            rgba.clone()
        } else {
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&converter, sw, sh, WICBitmapInterpolationModeFant)
                .ok()?;
            let s_stride = sw * 4;
            let mut out = vec![0u8; (s_stride * sh) as usize];
            scaler
                .CopyPixels(std::ptr::null(), s_stride, &mut out)
                .ok()?;
            out
        };

        Some((rgba, width, height, small_rgba, sw, sh))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_retry_tracker_schedules_fast_retries_and_bg_polling() {
        let t0 = Instant::now();
        let mut tracker = ThumbnailRetryTracker::default();
        tracker.on_track_changed(t0);

        // Before 250ms: no retry yet.
        assert!(!tracker.should_attempt_fetch(t0 + Duration::from_millis(120), true));
        // At 250ms: stage 0 retry triggers.
        assert!(tracker.should_attempt_fetch(t0 + Duration::from_millis(260), true));
        // Before 700ms: no duplicate retry.
        assert!(!tracker.should_attempt_fetch(t0 + Duration::from_millis(500), true));
        // At 700ms: stage 1 retry triggers.
        assert!(tracker.should_attempt_fetch(t0 + Duration::from_millis(710), true));
        // At 1500ms: stage 2 retry triggers.
        assert!(tracker.should_attempt_fetch(t0 + Duration::from_millis(1510), true));
        // After fast retries exhausted, polls lightly every ~2s while still empty.
        assert!(!tracker.should_attempt_fetch(t0 + Duration::from_millis(2500), true));
        assert!(tracker.should_attempt_fetch(t0 + Duration::from_millis(3600), true));

        // Once a fresh cover arrives, retrying stops.
        let hash_a = fnv1a_64(b"cover-a-bytes");
        assert!(tracker.record_fetch_result(Some(hash_a)));
        assert!(!tracker.should_attempt_fetch(t0 + Duration::from_millis(10_000), true));

        // On next track change, returning stale `hash_a` does NOT lock out retries.
        let t1 = t0 + Duration::from_millis(11_000);
        tracker.on_track_changed(t1);
        assert!(tracker.record_fetch_result(Some(hash_a)));
        assert!(tracker.should_attempt_fetch(t1 + Duration::from_millis(260), true));

        // Receiving new `hash_b` confirms fresh artwork and stops retrying.
        let hash_b = fnv1a_64(b"cover-b-bytes");
        assert!(tracker.record_fetch_result(Some(hash_b)));
        assert!(!tracker.should_attempt_fetch(t1 + Duration::from_millis(5000), true));
    }
}
