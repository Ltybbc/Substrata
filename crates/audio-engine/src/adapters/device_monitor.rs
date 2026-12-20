//! Event-driven Windows audio endpoint change monitor via `IMMNotificationClient`.
//!
//! Replaces repeated `CoCreateInstance(MMDeviceEnumerator)` polling across
//! `wasapi_loopback`, `cpal_output`, and `win32_smtc` with a single atomic generation counter.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;

static DEFAULT_RENDER_GENERATION: AtomicU64 = AtomicU64::new(1);
static MONITOR_ACTIVE: AtomicBool = AtomicBool::new(false);
static MONITOR_INIT: OnceLock<()> = OnceLock::new();

/// Ensures the background `IMMNotificationClient` listener thread is started (once per process)
/// and returns the current default render device generation counter.
pub fn default_render_device_generation() -> u64 {
    ensure_monitor_started();
    DEFAULT_RENDER_GENERATION.load(Ordering::Acquire)
}

/// Returns `true` when the event-driven `IMMNotificationClient` callback is registered.
pub fn is_device_monitor_active() -> bool {
    ensure_monitor_started();
    MONITOR_ACTIVE.load(Ordering::Acquire)
}

fn ensure_monitor_started() {
    MONITOR_INIT.get_or_init(|| {
        #[cfg(windows)]
        {
            let _ = std::thread::Builder::new()
                .name("substrata-audio-devmon".to_string())
                .spawn(run_notification_thread);
        }
    });
}

#[cfg(windows)]
fn run_notification_thread() {
    use windows::core::{implement, Result, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator,
        IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    #[implement(IMMNotificationClient)]
    struct DeviceChangeListener;

    impl IMMNotificationClient_Impl for DeviceChangeListener_Impl {
        fn OnDeviceStateChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> Result<()> {
            DEFAULT_RENDER_GENERATION.fetch_add(1, Ordering::Release);
            Ok(())
        }

        fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
            Ok(())
        }

        fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            role: ERole,
            _pwstrdefaultdeviceid: &PCWSTR,
        ) -> Result<()> {
            if flow == eRender && (role == eConsole || role == eMultimedia) {
                DEFAULT_RENDER_GENERATION.fetch_add(1, Ordering::Release);
            }
            Ok(())
        }

        fn OnPropertyValueChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> Result<()> {
            Ok(())
        }
    }

    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let enumerator: Result<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
    let Ok(enumerator) = enumerator else {
        tracing::warn!("device_monitor: CoCreateInstance(MMDeviceEnumerator) failed");
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    };

    let client: IMMNotificationClient = DeviceChangeListener.into();
    if let Err(err) = unsafe { enumerator.RegisterEndpointNotificationCallback(&client) } {
        tracing::warn!("device_monitor: RegisterEndpointNotificationCallback failed: {err}");
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    }

    MONITOR_ACTIVE.store(true, Ordering::Release);
    tracing::debug!("IMMNotificationClient audio device monitor registered");

    // Keep the COM apartment and callback alive for the process lifetime at 0% CPU.
    loop {
        std::thread::park();
    }
}
