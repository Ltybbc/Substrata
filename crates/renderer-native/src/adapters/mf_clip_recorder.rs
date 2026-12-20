//! Background MP4 (H.264) clip recorder using Windows Media Foundation `IMFSinkWriter`.

use chrono::Local;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::MediaFoundation::{
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video,
    MFShutdown, MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MFSTARTUP_FULL, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

struct ComMfGuard {
    mf_started: bool,
    com_inited: bool,
}

impl ComMfGuard {
    fn init() -> anyhow::Result<Self> {
        let hr_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_inited = hr_com.is_ok();
        let mf_res = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) };
        if let Err(err) = mf_res {
            if com_inited {
                unsafe { CoUninitialize() };
            }
            return Err(anyhow::anyhow!("MFStartup failed: {err}"));
        }
        Ok(Self {
            mf_started: true,
            com_inited,
        })
    }
}

impl Drop for ComMfGuard {
    fn drop(&mut self) {
        if self.mf_started {
            unsafe {
                let _ = MFShutdown();
            }
        }
        if self.com_inited {
            unsafe { CoUninitialize() };
        }
    }
}

#[inline]
fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

/// Builds the default clip output path inside `%USERPROFILE%\Pictures\Substrata\Clips`.
pub fn default_clip_output_path(monitor_index: usize) -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Pictures").join("Substrata").join("Clips");
    let ts = Local::now().format("%Y%m%d_%H%M%S");
    dir.join(format!("substrata_{ts}_m{monitor_index}.mp4"))
}

/// Background clip recorder encoding BGRA frames to H.264 MP4 without blocking the render thread.
pub struct ClipRecorder {
    pub monitor_index: usize,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub total_frames: u64,
    pub out_path: PathBuf,
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
    frames_pushed: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl ClipRecorder {
    pub fn start(
        monitor_index: usize,
        width: u32,
        height: u32,
        fps: u32,
        duration_secs: u32,
        out_path: PathBuf,
    ) -> anyhow::Result<Self> {
        let even_w = (width & !1).max(2);
        let even_h = (height & !1).max(2);
        let fps = fps.max(1);
        let total_frames = (duration_secs as u64) * (fps as u64);

        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(8);
        let frames_pushed = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));

        let t_done = Arc::clone(&done);
        let t_err = Arc::clone(&error);
        let t_path = out_path.clone();

        let worker = std::thread::Builder::new()
            .name("substrata-clip-encoder".to_string())
            .spawn(move || {
                let res = encode_loop(even_w, even_h, fps, &t_path, rx);
                if let Err(err) = res {
                    tracing::error!(?err, "MP4 clip encoding failed");
                    if let Ok(mut g) = t_err.lock() {
                        *g = Some(err.to_string());
                    }
                    let _ = std::fs::remove_file(&t_path);
                }
                t_done.store(true, Ordering::Release);
            })?;

        Ok(Self {
            monitor_index,
            width: even_w,
            height: even_h,
            fps,
            total_frames,
            out_path,
            tx: Some(tx),
            frames_pushed,
            done,
            error,
            worker: Some(worker),
        })
    }

    pub fn push_frame(&self, bgra: Vec<u8>) -> bool {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if bgra.len() < expected {
            return false;
        }
        if let Some(ref tx) = self.tx {
            if tx.try_send(bgra).is_ok() {
                self.frames_pushed.fetch_add(1, Ordering::AcqRel);
                return true;
            }
        }
        false
    }

    pub fn frames_pushed(&self) -> u64 {
        self.frames_pushed.load(Ordering::Acquire)
    }

    pub fn is_complete(&self) -> bool {
        self.frames_pushed() >= self.total_frames || self.done.load(Ordering::Acquire)
    }

    pub fn finish(&mut self) {
        self.tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|mut g| g.take())
    }

    pub fn progress_ms(&self) -> (u64, u64) {
        let elapsed_ms = (self.frames_pushed() * 1000) / (self.fps.max(1) as u64);
        let total_ms = (self.total_frames * 1000) / (self.fps.max(1) as u64);
        (elapsed_ms.min(total_ms), total_ms)
    }
}

impl Drop for ClipRecorder {
    fn drop(&mut self) {
        self.finish();
    }
}

fn encode_loop(
    width: u32,
    height: u32,
    fps: u32,
    out_path: &std::path::Path,
    rx: mpsc::Receiver<Vec<u8>>,
) -> anyhow::Result<()> {
    let _guard = ComMfGuard::init()?;

    let url = HSTRING::from(out_path.as_os_str());
    let writer = unsafe { MFCreateSinkWriterFromURL(PCWSTR(url.as_ptr()), None, None) }?;

    // Output H.264 stream
    let out_type = unsafe { windows::Win32::Media::MediaFoundation::MFCreateMediaType() }?;
    unsafe {
        out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out_type.SetUINT32(&MF_MT_AVG_BITRATE, 12_000_000)?;
        out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
        out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
        out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
    }
    let stream_idx = unsafe { writer.AddStream(&out_type) }?;

    // Input RGB32 (BGRA) stream
    let in_type = unsafe { windows::Win32::Media::MediaFoundation::MFCreateMediaType() }?;
    unsafe {
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
        in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
        writer.SetInputMediaType(stream_idx, &in_type, None)?;
        writer.BeginWriting()?;
    }

    let frame_bytes = (width as usize) * (height as usize) * 4;
    let frame_dur_100ns = 10_000_000i64 / (fps.max(1) as i64);
    let mut frame_index = 0i64;

    while let Ok(bgra) = rx.recv() {
        let len = bgra.len().min(frame_bytes);
        unsafe {
            let buffer = MFCreateMemoryBuffer(frame_bytes as u32)?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            let mut cur_len = 0u32;
            buffer.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))?;
            if !ptr.is_null() && max_len as usize >= len {
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), ptr, len);
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(len as u32)?;

            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(frame_index * frame_dur_100ns)?;
            sample.SetSampleDuration(frame_dur_100ns)?;
            writer.WriteSample(stream_idx, &sample)?;
        }
        frame_index += 1;
    }

    if frame_index > 0 {
        unsafe { writer.Finalize()? };
    } else {
        let _ = std::fs::remove_file(out_path);
    }
    Ok(())
}
