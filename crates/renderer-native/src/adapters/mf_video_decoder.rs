//! Windows Media Foundation `IMFSourceReader` video decoder adapter.
//!
//! Runs decoding and presentation timing on a dedicated background thread so the
//! main DX12 `wgpu` render loop never blocks. Attempts DXVA/D3D11 hardware acceleration
//! first and safely falls back to the system software Media Foundation decoder with no
//! external DLLs or FFmpeg requirement.

use crate::ports::{DecodedVideoFrame, VideoPixelFormat};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Active handle to a background looping video decoder thread.
pub struct VideoDecoderHandle {
    playback_rate_bits: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    latest_frame: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
    worker: Option<JoinHandle<()>>,
}

impl VideoDecoderHandle {
    /// Opens a local video file and begins decoding frames on a dedicated background thread.
    pub fn open(path: &str, playback_rate: f32) -> anyhow::Result<Self> {
        let p = Path::new(path);
        if !p.exists() || !p.is_file() {
            anyhow::bail!("Video file does not exist: {path}");
        }

        let clamped_rate = playback_rate.clamp(0.25, 2.0);
        let playback_rate_bits = Arc::new(AtomicU32::new(clamped_rate.to_bits()));
        let paused = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let latest_frame = Arc::new(Mutex::new(None));

        let worker_path = path.to_string();
        let worker_rate = Arc::clone(&playback_rate_bits);
        let worker_paused = Arc::clone(&paused);
        let worker_stop = Arc::clone(&stop_flag);
        let worker_frame = Arc::clone(&latest_frame);

        let worker = std::thread::Builder::new()
            .name("substrata-video-decode".to_string())
            .spawn(move || {
                #[cfg(windows)]
                run_mf_decoder_thread(
                    worker_path,
                    worker_rate,
                    worker_paused,
                    worker_stop,
                    worker_frame,
                );
                #[cfg(not(windows))]
                {
                    let _ = (worker_path, worker_rate, worker_paused, worker_stop, worker_frame);
                }
            })?;

        Ok(Self {
            playback_rate_bits,
            paused,
            stop_flag,
            latest_frame,
            worker: Some(worker),
        })
    }

    pub fn set_playback_rate(&self, rate: f32) {
        let clamped = rate.clamp(0.25, 2.0);
        self.playback_rate_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn latest_frame(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.latest_frame.lock().ok().and_then(|g| g.clone())
    }

    /// Signals the decoder thread to stop and joins it on a detached reaper thread so the
    /// main render loop never stalls when removing video slots.
    pub fn stop_async(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = std::thread::Builder::new()
                .name("substrata-video-reap".to_string())
                .spawn(move || {
                    let _ = worker.join();
                });
        }
    }
}

impl Drop for VideoDecoderHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(windows)]
fn run_mf_decoder_thread(
    path: String,
    playback_rate_bits: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    latest_frame: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
) {
    use windows::core::{GUID, HSTRING, Interface};
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFDXGIDeviceManager, IMFSample, IMFSourceReader,
        MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType,
        MFCreateSourceReaderFromURL, MFShutdown, MFStartup, MFMediaType_Video, MFSTARTUP_NOSOCKET,
        MFVideoFormat_NV12, MFVideoFormat_RGB32, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
        MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
        MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
        MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
        MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VT_I8;

    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
        warn!(%path, "MFStartup failed: {err}");
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    }

    let video_stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let all_streams_idx = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

    let create_d3d11_device = || -> windows::core::Result<ID3D11Device> {
        let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        let levels_full = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        let levels_compat = [
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        let mut dev_out: Option<ID3D11Device> = None;
        let res = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                flags,
                Some(&levels_full),
                D3D11_SDK_VERSION,
                Some(&mut dev_out),
                None,
                None,
            )
        };
        if res.is_err() {
            dev_out = None;
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    windows::Win32::Foundation::HMODULE::default(),
                    flags,
                    Some(&levels_compat),
                    D3D11_SDK_VERSION,
                    Some(&mut dev_out),
                    None,
                    None,
                )?;
            }
        }
        let dev = dev_out.ok_or_else(|| {
            windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
        })?;
        // Required for thread-safe DXVA decoding across Media Foundation worker threads.
        if let Ok(mt) = dev.cast::<ID3D10Multithread>() {
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }
        Ok(dev)
    };

    let open_and_configure_reader = |with_hw: bool| -> windows::core::Result<(
        IMFSourceReader,
        Option<ID3D11Device>,
        Option<IMFDXGIDeviceManager>,
        u32,
        u32,
        VideoPixelFormat,
        i32,
        f64,
    )> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.expect("MFCreateAttributes produced Some");

            let mut d3d_dev: Option<ID3D11Device> = None;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;

            if with_hw {
                // Use ADVANCED_VIDEO_PROCESSING with IMFDXGIDeviceManager; combining
                // MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING with D3D_MANAGER triggers 0x80070057.
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;

                let dev = create_d3d11_device()?;
                let mut reset_token = 0u32;
                let mut mgr_out: Option<IMFDXGIDeviceManager> = None;
                MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr_out)?;
                let mgr = mgr_out.ok_or_else(|| {
                    windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
                })?;
                mgr.ResetDevice(&dev, reset_token)?;
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr)?;
                d3d_dev = Some(dev);
                dxgi_mgr = Some(mgr);
            } else {
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
            }

            let url = HSTRING::from(path.as_str());
            let reader = MFCreateSourceReaderFromURL(&url, &attrs)?;

            reader.SetStreamSelection(all_streams_idx, false)?;
            reader.SetStreamSelection(video_stream_idx, true)?;

            // Prefer NV12 (hardware native + WGSL shader conversion); fallback to RGB32.
            let try_set_subtype = |subtype: &GUID| -> windows::core::Result<()> {
                let mt = MFCreateMediaType()?;
                mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                mt.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                reader.SetCurrentMediaType(video_stream_idx, None, &mt)
            };

            let chosen_format = if try_set_subtype(&MFVideoFormat_NV12).is_ok() {
                VideoPixelFormat::Nv12
            } else {
                try_set_subtype(&MFVideoFormat_RGB32)?;
                VideoPixelFormat::Bgra8
            };

            let actual_mt = reader.GetCurrentMediaType(video_stream_idx)?;
            let size_u64 = actual_mt.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let width = ((size_u64 >> 32) as u32).max(2);
            let height = ((size_u64 & 0xFFFF_FFFF) as u32).max(2);

            let default_stride = actual_mt
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|v| v as i32)
                .unwrap_or_else(|_| match chosen_format {
                    VideoPixelFormat::Nv12 => width as i32,
                    VideoPixelFormat::Bgra8 => (width * 4) as i32,
                });

            let fps = actual_mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .ok()
                .and_then(|fr| {
                    let num = (fr >> 32) as f64;
                    let den = (fr & 0xFFFF_FFFF) as f64;
                    if den > 0.0 && num > 0.0 {
                        Some((num / den).clamp(1.0, 240.0))
                    } else {
                        None
                    }
                })
                .unwrap_or(30.0);

            Ok((reader, d3d_dev, dxgi_mgr, width, height, chosen_format, default_stride, fps))
        }
    };

    let open_best_reader = || {
        match open_and_configure_reader(true) {
            Ok((r, d, m, w, h, fmt, stride, fps)) => {
                let hw = m.is_some();
                Ok((r, d, m, w, h, fmt, stride, fps, hw))
            }
            Err(hw_err) => {
                warn!(%path, "Hardware MF reader init failed ({hw_err}); falling back to software MF decoder");
                open_and_configure_reader(false)
                    .map(|(r, d, m, w, h, fmt, stride, fps)| (r, d, m, w, h, fmt, stride, fps, false))
            }
        }
    };

    // Try DXVA/D3D11 hardware path first, then safely fall back to system MF software decoder.
    let (
        mut reader,
        mut d3d_dev,
        mut dxgi_mgr,
        mut width,
        mut height,
        mut pixel_format,
        mut default_stride,
        mut fps,
        used_hw,
    ) = match open_best_reader() {
        Ok(res) => res,
        Err(sw_err) => {
            warn!(%path, "Failed to open video via Media Foundation: {sw_err}");
            unsafe {
                let _ = MFShutdown();
                if com_ok {
                    CoUninitialize();
                }
            }
            return;
        }
    };

    info!(
        %path,
        width,
        height,
        ?pixel_format,
        fps,
        hardware = used_hw,
        "Media Foundation video decoder started"
    );

    const MAX_POOLED_BUFFERS: usize = 3;
    const MAX_PENDING_RECYCLE: usize = 4;

    let mut fallback_frame_dur = Duration::from_secs_f64(1.0 / fps);
    let mut seq = 1u64;
    let mut clock_origin: Option<Instant> = None;
    let mut first_pts_100ns: Option<i64> = None;
    let mut consecutive_errors = 0u32;
    let mut free_buffers: Vec<Vec<u8>> = Vec::with_capacity(MAX_POOLED_BUFFERS);
    let mut pending_recycle: Vec<Arc<DecodedVideoFrame>> = Vec::with_capacity(MAX_PENDING_RECYCLE);

    let reclaim_buffers =
        |pending: &mut Vec<Arc<DecodedVideoFrame>>, free: &mut Vec<Vec<u8>>| {
            let mut i = 0;
            while i < pending.len() {
                let arc = pending.swap_remove(i);
                match Arc::try_unwrap(arc) {
                    Ok(frame) => {
                        if free.len() < MAX_POOLED_BUFFERS {
                            free.push(frame.data);
                        }
                    }
                    Err(still_shared) => {
                        if pending.len() < MAX_PENDING_RECYCLE {
                            pending.push(still_shared);
                            i += 1;
                        }
                    }
                }
            }
        };

    while !stop_flag.load(Ordering::Acquire) {
        if paused.load(Ordering::Acquire) {
            clock_origin = None;
            first_pts_100ns = None;
            std::thread::sleep(Duration::from_millis(80));
            continue;
        }
        let mut flags = 0u32;
        let mut ts_100ns = 0i64;
        let mut sample_opt: Option<IMFSample> = None;

        let read_res = unsafe {
            reader.ReadSample(
                video_stream_idx,
                0,
                None,
                Some(&mut flags),
                Some(&mut ts_100ns),
                Some(&mut sample_opt),
            )
        };

        if let Err(err) = read_res {
            consecutive_errors += 1;
            if consecutive_errors >= 5 {
                warn!(%path, "ReadSample failed ({err}); attempting to reopen IMFSourceReader");
                // Release old reader/DXGI/D3D11 resources in strict reverse order.
                drop(reader);
                drop(dxgi_mgr.take());
                drop(d3d_dev.take());

                let mut backoff_ms = 250u64;
                let mut reopened = None;
                let mut missing_attempts = 0u32;
                while !stop_flag.load(Ordering::Acquire) {
                    let mut remaining = backoff_ms;
                    while remaining > 0 && !stop_flag.load(Ordering::Acquire) {
                        let slice = remaining.min(50);
                        std::thread::sleep(Duration::from_millis(slice));
                        remaining -= slice;
                    }
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    if !Path::new(&path).is_file() {
                        missing_attempts += 1;
                        if missing_attempts >= 3 {
                            warn!(%path, "Video file no longer exists; stopping decoder");
                            break;
                        }
                    } else {
                        missing_attempts = 0;
                    }
                    match open_best_reader() {
                        Ok(res) => {
                            reopened = Some(res);
                            break;
                        }
                        Err(reopen_err) => {
                            warn!(%path, backoff_ms, "Reopen IMFSourceReader failed: {reopen_err}");
                            backoff_ms = (backoff_ms * 2).min(5000);
                        }
                    }
                }

                if let Some((r, d, m, w, h, fmt, stride, next_fps, hw)) = reopened {
                    reader = r;
                    d3d_dev = d;
                    dxgi_mgr = m;
                    width = w;
                    height = h;
                    pixel_format = fmt;
                    default_stride = stride;
                    fps = next_fps;
                    fallback_frame_dur = Duration::from_secs_f64(1.0 / fps);
                    consecutive_errors = 0;
                    clock_origin = None;
                    first_pts_100ns = None;
                    info!(%path, width, height, ?pixel_format, fps, hardware = hw, "Reopened IMFSourceReader after error");
                    continue;
                } else {
                    // Nothing left to drop for `reader` (it was already moved/dropped above).
                    unsafe {
                        let _ = MFShutdown();
                        if com_ok {
                            CoUninitialize();
                        }
                    }
                    info!(%path, "Media Foundation video decoder stopped");
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        consecutive_errors = 0;

        if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
            // Seamlessly seek back to timestamp 0 for continuous looping.
            let mut zero_pos = PROPVARIANT::default();
            unsafe {
                (*zero_pos.Anonymous.Anonymous).vt = VT_I8;
                (*zero_pos.Anonymous.Anonymous).Anonymous.hVal = 0i64;
                let _ = reader.SetCurrentPosition(&GUID::zeroed(), &zero_pos);
            }
            clock_origin = None;
            first_pts_100ns = None;
            continue;
        }

        // Re-check dynamic stream dimensions and default stride on format change.
        let type_changed = (flags & (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32)) != 0;
        if type_changed {
            if let Ok(cur_mt) = unsafe { reader.GetCurrentMediaType(video_stream_idx) } {
                if let Ok(sz) = unsafe { cur_mt.GetUINT64(&MF_MT_FRAME_SIZE) } {
                    width = ((sz >> 32) as u32).max(2);
                    height = ((sz & 0xFFFF_FFFF) as u32).max(2);
                }
                default_stride = unsafe { cur_mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                    .map(|v| v as i32)
                    .unwrap_or_else(|_| match pixel_format {
                        VideoPixelFormat::Nv12 => width as i32,
                        VideoPixelFormat::Bgra8 => (width * 4) as i32,
                    });
            }
        }

        let Some(sample) = sample_opt else {
            continue;
        };

        if !type_changed {
            // Dimensions and stride only change when MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED is raised.
        }

        reclaim_buffers(&mut pending_recycle, &mut free_buffers);
        let mut data = free_buffers.pop().unwrap_or_default();
        let ok = unsafe {
            extract_sample_pixels(&sample, width, height, pixel_format, default_stride, &mut data)
        };
        if !ok {
            if free_buffers.len() < MAX_POOLED_BUFFERS {
                free_buffers.push(data);
            }
            continue;
        }

        // Pace presentation timing relative to `playback_rate`.
        let rate = f32::from_bits(playback_rate_bits.load(Ordering::Acquire)).clamp(0.25, 2.0) as f64;
        let target_instant = if let (Some(origin), Some(base_pts)) = (clock_origin, first_pts_100ns) {
            let delta_100ns = (ts_100ns - base_pts).max(0);
            let scaled_secs = (delta_100ns as f64 * 1e-7) / rate;
            origin + Duration::from_secs_f64(scaled_secs)
        } else {
            let now = Instant::now();
            clock_origin = Some(now);
            first_pts_100ns = Some(ts_100ns);
            now
        };

        // If the user changed playback_rate drastically, avoid huge stalls.
        let now = Instant::now();
        if target_instant > now {
            let max_wait = Duration::from_millis(250);
            let mut wait = (target_instant - now).min(max_wait);
            while !wait.is_zero() && !stop_flag.load(Ordering::Acquire) {
                let slice = wait.min(Duration::from_millis(12));
                std::thread::sleep(slice);
                wait = wait.saturating_sub(slice);
            }
        } else if now.duration_since(target_instant) > Duration::from_millis(250) {
            // Re-anchor clock after suspend / drag stall.
            clock_origin = Some(now);
            first_pts_100ns = Some(ts_100ns);
            let _ = fallback_frame_dur;
        }

        if stop_flag.load(Ordering::Acquire) {
            break;
        }

        let frame = Arc::new(DecodedVideoFrame {
            width,
            height,
            format: pixel_format,
            data,
            sequence: seq,
        });
        seq = seq.wrapping_add(1).max(1);
        if let Ok(mut slot) = latest_frame.lock() {
            if let Some(prev) = slot.replace(frame) {
                match Arc::try_unwrap(prev) {
                    Ok(old_frame) => {
                        if free_buffers.len() < MAX_POOLED_BUFFERS {
                            free_buffers.push(old_frame.data);
                        }
                    }
                    Err(still_shared) => {
                        if pending_recycle.len() < MAX_PENDING_RECYCLE {
                            pending_recycle.push(still_shared);
                        }
                    }
                }
            }
        }
    }

    drop(reader);
    drop(dxgi_mgr);
    drop(d3d_dev);
    unsafe {
        let _ = MFShutdown();
        if com_ok {
            CoUninitialize();
        }
    }
    info!(%path, "Media Foundation video decoder stopped");
}

#[cfg(windows)]
struct Buffer2DLockGuard<'a> {
    buf: &'a windows::Win32::Media::MediaFoundation::IMF2DBuffer,
}

#[cfg(windows)]
impl Drop for Buffer2DLockGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.buf.Unlock2D();
        }
    }
}

#[cfg(windows)]
struct MediaBufferLockGuard<'a> {
    buf: &'a windows::Win32::Media::MediaFoundation::IMFMediaBuffer,
}

#[cfg(windows)]
impl Drop for MediaBufferLockGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.buf.Unlock();
        }
    }
}

#[cfg(windows)]
unsafe fn extract_sample_pixels(
    sample: &windows::Win32::Media::MediaFoundation::IMFSample,
    width: u32,
    height: u32,
    format: VideoPixelFormat,
    default_stride: i32,
    out: &mut Vec<u8>,
) -> bool {
    use windows::core::Interface;
    use windows::Win32::Media::MediaFoundation::IMF2DBuffer;

    let Ok(buffer) = (unsafe { sample.ConvertToContiguousBuffer() }) else {
        return false;
    };
    if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
        let mut scanline0 = std::ptr::null_mut::<u8>();
        let mut pitch = 0i32;
        if unsafe { buf2d.Lock2D(&mut scanline0, &mut pitch) }.is_ok() {
            let _guard = Buffer2DLockGuard { buf: &buf2d };
            return unsafe { copy_packed_frame(scanline0, pitch, width, height, format, out) };
        }
    }

    let mut ptr = std::ptr::null_mut::<u8>();
    let mut cur_len = 0u32;
    if unsafe { buffer.Lock(&mut ptr, None, Some(&mut cur_len)) }.is_err() || ptr.is_null() {
        return false;
    }
    let _guard = MediaBufferLockGuard { buf: &buffer };

    if default_stride < 0 && format == VideoPixelFormat::Bgra8 {
        let abs_stride = default_stride.unsigned_abs() as usize;
        let needed = abs_stride * height as usize;
        if (cur_len as usize) >= needed {
            let bottom = unsafe { ptr.add(abs_stride * (height.saturating_sub(1) as usize)) };
            unsafe { copy_packed_frame(bottom, default_stride, width, height, format, out) }
        } else {
            false
        }
    } else {
        let pitch = if default_stride != 0 {
            default_stride
        } else {
            match format {
                VideoPixelFormat::Nv12 => width as i32,
                VideoPixelFormat::Bgra8 => (width * 4) as i32,
            }
        };
        let min_bytes = match format {
            VideoPixelFormat::Nv12 => pitch.unsigned_abs() as usize * (height as usize * 3 / 2),
            VideoPixelFormat::Bgra8 => pitch.unsigned_abs() as usize * height as usize,
        };
        if (cur_len as usize) >= min_bytes {
            unsafe { copy_packed_frame(ptr, pitch, width, height, format, out) }
        } else {
            false
        }
    }
}

#[cfg(windows)]
unsafe fn copy_packed_frame(
    scanline0: *mut u8,
    pitch: i32,
    width: u32,
    height: u32,
    format: VideoPixelFormat,
    out: &mut Vec<u8>,
) -> bool {
    if scanline0.is_null() || width < 2 || height < 2 {
        return false;
    }
    let w = width as usize;
    let h = height as usize;

    match format {
        VideoPixelFormat::Bgra8 => {
            let row_bytes = w * 4;
            let needed = row_bytes * h;
            if out.len() != needed {
                out.resize(needed, 0);
            }
            for y in 0..h {
                let src_row = if pitch >= 0 {
                    unsafe { scanline0.add(y * pitch as usize) }
                } else {
                    unsafe { scanline0.sub(y * pitch.unsigned_abs() as usize) }
                };
                let dst_start = y * row_bytes;
                unsafe {
                    std::ptr::copy_nonoverlapping(src_row, out.as_mut_ptr().add(dst_start), row_bytes);
                }
            }
            true
        }
        VideoPixelFormat::Nv12 => {
            let abs_pitch = pitch.unsigned_abs() as usize;
            if abs_pitch < w {
                return false;
            }
            let uv_h = h / 2;
            let y_size = w * h;
            let uv_row_bytes = (w / 2) * 2;
            let needed = y_size + uv_row_bytes * uv_h;
            if out.len() != needed {
                out.resize(needed, 0);
            }

            for y in 0..h {
                let src_row = if pitch >= 0 {
                    unsafe { scanline0.add(y * abs_pitch) }
                } else {
                    unsafe { scanline0.sub(y * abs_pitch) }
                };
                unsafe {
                    std::ptr::copy_nonoverlapping(src_row, out.as_mut_ptr().add(y * w), w);
                }
            }

            let uv_base = if pitch >= 0 {
                unsafe { scanline0.add(h * abs_pitch) }
            } else {
                unsafe { scanline0.sub(h * abs_pitch) }
            };
            for y in 0..uv_h {
                let src_row = if pitch >= 0 {
                    unsafe { uv_base.add(y * abs_pitch) }
                } else {
                    unsafe { uv_base.sub(y * abs_pitch) }
                };
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        src_row,
                        out.as_mut_ptr().add(y_size + y * uv_row_bytes),
                        uv_row_bytes,
                    );
                }
            }
            true
        }
    }
}
