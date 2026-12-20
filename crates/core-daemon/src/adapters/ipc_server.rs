//! Asynchronous Windows Named Pipe IPC servers:
//! 1. `DEFAULT_PIPE_NAME` (`substrata-ipc-v1`): daemon -> `renderer-native`
//! 2. `CONTROL_PIPE_NAME` (`substrata-control-v1`): `control-center` -> daemon

use shared_protocol::config::AppLocale;
use shared_protocol::i18n::{tr, tr_format, TextKey};
use shared_protocol::ipc::{read_frame, write_frame, IpcCommand, IpcResponse};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{info, warn};

/// Outbound command queued for `renderer-native` with an optional response channel.
pub struct RendererRequest {
    pub cmd: IpcCommand,
    pub reply: Option<oneshot::Sender<IpcResponse>>,
}

impl RendererRequest {
    pub fn fire_and_forget(cmd: IpcCommand) -> Self {
        Self { cmd, reply: None }
    }

    pub fn with_reply(cmd: IpcCommand) -> (Self, oneshot::Receiver<IpcResponse>) {
        let (tx, rx) = oneshot::channel();
        (
            Self {
                cmd,
                reply: Some(tx),
            },
            rx,
        )
    }
}

/// Async callback contract for Control Center IPC requests.
pub trait ControlCommandHandler: Send + Sync {
    fn handle<'a>(
        &'a self,
        cmd: IpcCommand,
    ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + 'a>>;
}

/// Runs the Named Pipe server loop for `renderer-native`.
pub async fn run_pipe_server(
    pipe_name: String,
    mut outbound_rx: mpsc::Receiver<RendererRequest>,
    sync_request_tx: mpsc::UnboundedSender<()>,
    renderer_connected: Arc<AtomicBool>,
    locale: Arc<AtomicU8>,
    mut shutdown_rx: broadcast::Receiver<()>,
) {
    let mut first_instance = true;

    loop {
        let server = match create_pipe_instance(&pipe_name, first_instance) {
            Ok(s) => {
                first_instance = false;
                s
            }
            Err(err) => {
                warn!("Failed to create Named Pipe server on {pipe_name}: {err}");
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => continue,
                    _ = shutdown_rx.recv() => break,
                }
            }
        };

        info!(%pipe_name, "Named Pipe server listening for renderer connection");

        tokio::select! {
            res = server.connect() => {
                if let Err(err) = res {
                    warn!("Named Pipe connect failed: {err}");
                    continue;
                }
            }
            _ = shutdown_rx.recv() => break,
        }

        info!("renderer-native connected to IPC pipe");
        renderer_connected.store(true, Ordering::Release);
        let _ = sync_request_tx.send(());

        let should_exit =
            handle_renderer_client(server, &mut outbound_rx, &locale, &mut shutdown_rx).await;
        renderer_connected.store(false, Ordering::Release);
        if should_exit {
            break;
        }
        info!("renderer-native IPC connection closed; awaiting next connection");
    }
}

/// Runs the multi-client Named Pipe server loop for `control-center.exe`.
pub async fn run_control_pipe_server(
    pipe_name: String,
    handler: Arc<dyn ControlCommandHandler>,
    mut shutdown_rx: broadcast::Receiver<()>,
) {
    let mut first_instance = true;

    loop {
        let server = match create_pipe_instance(&pipe_name, first_instance) {
            Ok(s) => {
                first_instance = false;
                s
            }
            Err(err) => {
                warn!("Failed to create Control Named Pipe on {pipe_name}: {err}");
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => continue,
                    _ = shutdown_rx.recv() => break,
                }
            }
        };

        tokio::select! {
            res = server.connect() => {
                if let Err(err) = res {
                    warn!("Control pipe accept failed: {err}");
                    continue;
                }
            }
            _ = shutdown_rx.recv() => break,
        }

        let client_handler = Arc::clone(&handler);
        let mut client_shutdown = shutdown_rx.resubscribe();
        tokio::spawn(async move {
            handle_control_client(server, client_handler, &mut client_shutdown).await;
        });
    }
}

fn create_pipe_instance(pipe_name: &str, first: bool) -> std::io::Result<NamedPipeServer> {
    let mut opts = ServerOptions::new();
    opts.reject_remote_clients(true);
    if first {
        opts.first_pipe_instance(true);
    }
    opts.create(pipe_name)
}

async fn handle_renderer_client(
    mut stream: NamedPipeServer,
    outbound_rx: &mut mpsc::Receiver<RendererRequest>,
    locale: &Arc<AtomicU8>,
    shutdown_rx: &mut broadcast::Receiver<()>,
) -> bool {
    loop {
        tokio::select! {
            maybe_req = outbound_rx.recv() => {
                let Some(req) = maybe_req else {
                    return true;
                };
                let current_locale = AppLocale::from_u8(locale.load(Ordering::Acquire));
                let is_shutdown = matches!(req.cmd, IpcCommand::Shutdown);
                if let Err(err) = write_frame(&mut stream, &req.cmd).await {
                    warn!("Failed to send IPC command to renderer: {err}");
                    if let Some(reply) = req.reply {
                        let err_str = err.to_string();
                        let _ = reply.send(IpcResponse::Error {
                            message: tr_format(current_locale, TextKey::ErrIpcWriteFailed, &[("err", &err_str)]),
                        });
                    }
                    return false;
                }
                match read_frame::<_, IpcResponse>(&mut stream).await {
                    Ok(Some(resp)) => {
                        match &resp {
                            IpcResponse::SnapshotSaved { paths } => {
                                info!(?paths, "Snapshot saved");
                            }
                            IpcResponse::Error { message } => {
                                warn!(%message, "Renderer returned IPC error");
                            }
                            IpcResponse::Ack
                            | IpcResponse::FullState { .. }
                            | IpcResponse::NowPlaying { .. }
                            | IpcResponse::CustomShaders { .. }
                            | IpcResponse::RuntimeStatus { .. } => {}
                        }
                        if let Some(reply) = req.reply {
                            let _ = reply.send(resp);
                        }
                    }
                    Ok(None) => {
                        if let Some(reply) = req.reply {
                            let _ = reply.send(IpcResponse::Error {
                                message: tr(current_locale, TextKey::ErrRendererDisconnectedBeforeReply).to_string(),
                            });
                        }
                        return false;
                    }
                    Err(err) => {
                        warn!("Failed reading IPC response: {err}");
                        if let Some(reply) = req.reply {
                            let err_str = err.to_string();
                            let _ = reply.send(IpcResponse::Error {
                                message: tr_format(current_locale, TextKey::ErrIpcReadFailed, &[("err", &err_str)]),
                            });
                        }
                        return false;
                    }
                }
                if is_shutdown {
                    // Return `false` so `run_pipe_server` keeps listening for a restarted renderer
                    // after `SetRenderMode` / `restart()`. Full daemon exit is driven by `shutdown_rx`.
                    return false;
                }
            }
            _ = shutdown_rx.recv() => {
                let _ = write_frame(&mut stream, &IpcCommand::Shutdown).await;
                return true;
            }
        }
    }
}

async fn handle_control_client(
    mut stream: NamedPipeServer,
    handler: Arc<dyn ControlCommandHandler>,
    shutdown_rx: &mut broadcast::Receiver<()>,
) {
    loop {
        tokio::select! {
            frame = read_frame::<_, IpcCommand>(&mut stream) => {
                match frame {
                    Ok(Some(cmd)) => {
                        let resp = handler.handle(cmd).await;
                        if let Err(err) = write_frame(&mut stream, &resp).await {
                            warn!("Control pipe write failed: {err}");
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        warn!("Control pipe read error: {err}");
                        break;
                    }
                }
            }
            _ = shutdown_rx.recv() => break,
        }
    }
}
