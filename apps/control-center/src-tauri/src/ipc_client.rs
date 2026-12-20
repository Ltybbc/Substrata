//! Async Windows Named Pipe client connecting Control Center to `core-daemon`.
//!
//! Keeps a single persistent `NamedPipeClient` connection guarded by an async mutex
//! and transparently reconnects once on broken pipe / EOF.

use shared_protocol::config::AppLocale;
use shared_protocol::i18n::{detect_os_locale, tr, tr_format, TextKey};
use shared_protocol::ipc::{read_frame, write_frame, IpcCommand, IpcResponse, CONTROL_PIPE_NAME};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
#[cfg(windows)]
use tokio::sync::Mutex;

static UI_LOCALE: OnceLock<AtomicU8> = OnceLock::new();

#[cfg(windows)]
static PIPE_CLIENT: OnceLock<Mutex<Option<NamedPipeClient>>> = OnceLock::new();

fn locale_slot() -> &'static AtomicU8 {
    UI_LOCALE.get_or_init(|| AtomicU8::new(detect_os_locale().as_u8()))
}

#[cfg(windows)]
fn pipe_slot() -> &'static Mutex<Option<NamedPipeClient>> {
    PIPE_CLIENT.get_or_init(|| Mutex::new(None))
}

pub fn set_cached_locale(locale: AppLocale) {
    locale_slot().store(locale.as_u8(), Ordering::Release);
}

pub fn cached_locale() -> AppLocale {
    AppLocale::from_u8(locale_slot().load(Ordering::Acquire))
}

#[cfg(windows)]
async fn open_pipe(locale: AppLocale) -> Result<NamedPipeClient, String> {
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);

    loop {
        match ClientOptions::new().open(CONTROL_PIPE_NAME) {
            Ok(c) => return Ok(c),
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(tr(locale, TextKey::ErrPipeBusy).to_string());
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(tr(locale, TextKey::ErrDaemonNotRunning).to_string());
            }
            Err(err) => {
                let err_str = err.to_string();
                return Err(tr_format(
                    locale,
                    TextKey::ErrConnectPipeFailed,
                    &[("err", &err_str)],
                ));
            }
        }
    }
}

/// Sends one RPC command over the persistent Named Pipe connection, reconnecting once on error.
pub async fn send_command(cmd: IpcCommand) -> Result<IpcResponse, String> {
    if let IpcCommand::SetLocale { locale } = &cmd {
        set_cached_locale(*locale);
    }
    let locale = cached_locale();

    #[cfg(windows)]
    {
        let mut guard = pipe_slot().lock().await;
        let mut last_err: Option<String> = None;

        for attempt in 0..2u8 {
            if guard.is_none() {
                *guard = Some(open_pipe(locale).await?);
            }
            let client = guard.as_mut().expect("pipe client initialized");
            let exchange = tokio::time::timeout(Duration::from_secs(6), async {
                write_frame(client, &cmd).await.map_err(|e| {
                    let err_str = e.to_string();
                    tr_format(locale, TextKey::ErrWritePipeFrameFailed, &[("err", &err_str)])
                })?;
                match read_frame::<_, IpcResponse>(client).await {
                    Ok(Some(resp)) => Ok(resp),
                    Ok(None) => Err(tr(locale, TextKey::ErrPipeClosedUnexpectedly).to_string()),
                    Err(e) => {
                        let err_str = e.to_string();
                        Err(tr_format(
                            locale,
                            TextKey::ErrReadPipeResponseFailed,
                            &[("err", &err_str)],
                        ))
                    }
                }
            })
            .await;

            match exchange {
                Ok(Ok(resp)) => {
                    if let IpcResponse::FullState { state } = &resp {
                        set_cached_locale(state.config.locale);
                    }
                    return Ok(resp);
                }
                Ok(Err(err_msg)) => {
                    // Drop dead pipe handle and retry once transparently.
                    *guard = None;
                    last_err = Some(err_msg);
                    if attempt == 0 {
                        continue;
                    }
                }
                Err(_) => {
                    *guard = None;
                    return Err(tr(locale, TextKey::ErrDaemonTimeout).to_string());
                }
            }
        }

        Err(last_err.unwrap_or_else(|| tr(locale, TextKey::ErrPipeClosedUnexpectedly).to_string()))
    }

    #[cfg(not(windows))]
    {
        let _ = cmd;
        Err(tr(locale, TextKey::ErrPipeWindowsOnly).to_string())
    }
}
