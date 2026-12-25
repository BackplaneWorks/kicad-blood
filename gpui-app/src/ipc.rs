//! 10× Extended Live IPC server & in-process bridge for the GPUI KiCad editor.
//!
//! Supports two zero-reload-jitter transports:
//! 1. **In-process channel** (`IpcBridge::in_process_client`) for direct Backplane GPUI embedding.
//! 2. **External Unix domain socket** (NDJSON request/reply on a background thread) for
//!    Backplane's `kicad_ipc` / `kicad_edit` and external automation tools. The same socket
//!    answers KiCad API clients (NNG, `crate::nng`): their first byte tells them apart.
//!
//! Startup is strictly non-blocking on the UI thread (`<1 ms` to bind and spawn the listener).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) mod review;

type WakerSlot = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

fn fire_waker(slot: &WakerSlot) {
    let cb = slot.lock().ok().and_then(|g| g.clone());
    if let Some(f) = cb {
        f();
    }
}

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A 2D marker streamed over IPC (ERC/DRC violations, agent annotations).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcMarker {
    pub at: [f64; 2],
    pub color: u32,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub message: String,
}

/// How a caller names an item: this session's number, or a UUID or reference such as `U4`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Address {
    Id(u64),
    Name(String),
}

/// A list of items. Absent means none; anything that is not an address is an error, because
/// dropping it would act on the wrong set.
fn addresses(params: &Value, key: &str) -> Result<Vec<Address>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(list) => serde_json::from_value(list.clone())
            .map_err(|_| format!("{key} must be a list of item ids, UUIDs or references")),
    }
}

/// 10× Extended IPC commands (plus KiCad IPC aliases like `Ping`, `GetVersion`, `BeginCommit`).
#[derive(Debug, Clone, PartialEq)]
pub enum IpcCommand {
    Ping,
    Version,
    Timings,
    Open {
        path: PathBuf,
    },
    Save,
    SaveAs {
        path: PathBuf,
    },
    Export {
        format: String,
        output_dir: PathBuf,
    },
    CameraGet,
    CameraSet {
        center_mm: [f64; 2],
        px_per_mm: f64,
    },
    CameraFit,
    SelectionGet,
    SelectionSet {
        ids: Vec<Address>,
    },
    HighlightSet {
        ids: Vec<Address>,
        net: Option<String>,
    },
    HighlightClear,
    MarkersSet {
        markers: Vec<IpcMarker>,
    },
    MarkersClear,
    TxBegin {
        label: String,
    },
    TxCommit {
        tx_id: u64,
    },
    TxRollback {
        tx_id: u64,
    },
    Undo,
    Redo,
    UndoActor {
        actor_id: String,
    },
    RedoActor {
        actor_id: String,
    },
    SubscribeEvents {
        since_seq: u64,
    },
    LeaseAcquire {
        actor_id: String,
        label: String,
        bbox_mm: [f64; 4],
        item_ids: Vec<Address>,
        op_label: String,
    },
    LeaseRelease {
        lease_id: Option<u64>,
        actor_id: Option<String>,
    },
    PresenceUpdate {
        actor_id: String,
        label: String,
        cursor_mm: Option<[f64; 2]>,
        op_label: String,
    },
    DeltaApply {
        seq: u64,
        actor_id: String,
        op: String,
        added_ids: Vec<Address>,
        updated_ids: Vec<Address>,
        removed_ids: Vec<Address>,
        affected_bbox_mm: Option<[f64; 4]>,
    },
    RunErc,
    RunDrc,
    EditApply {
        op: String,
        params: Value,
    },
    RenderCapture {
        mode: String,
        out_path: PathBuf,
        width: u32,
        height: u32,
    },
    Raw {
        cmd: String,
        params: Value,
    },
}

/// Wire JSON envelope received over the Unix socket.
#[derive(Debug, Deserialize)]
struct WireRequest {
    #[serde(default)]
    id: Value,
    cmd: String,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    actor: Option<String>,
    #[serde(default)]
    actor_id: Option<String>,
    #[serde(default)]
    document: Option<String>,
    #[serde(default)]
    tx_id: Option<u64>,
}

/// Optional routing/attribution context attached to every IPC call so concurrent agents
/// target a specific document and transaction without touching the person's active tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IpcContext {
    pub actor: Option<String>,
    pub document: Option<String>,
    pub tx_id: Option<u64>,
}

impl WireRequest {
    fn extract_context(&self) -> IpcContext {
        let actor = self
            .actor_id
            .clone()
            .or_else(|| self.actor.clone())
            .or_else(|| {
                self.params
                    .get("actor_id")
                    .or_else(|| self.params.get("actor"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|s| !s.is_empty());
        let document = self
            .document
            .clone()
            .or_else(|| {
                self.params
                    .get("document")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|s| !s.is_empty());
        let tx_id = self
            .tx_id
            .or_else(|| self.params.get("tx_id").and_then(|v| v.as_u64()));
        IpcContext {
            actor,
            document,
            tx_id,
        }
    }
}

impl IpcCommand {
    /// Parse a command name + JSON params (supporting both KiCad legacy names and 10× dot-names).
    pub fn from_wire(cmd: &str, params: Value) -> Result<Self, String> {
        if let Some(name) = review::command(cmd) {
            return Ok(Self::Raw { cmd: name.into(), params });
        }
        let norm = cmd.rsplit('.').next().unwrap_or(cmd);
        match cmd {
            "ping" | "Ping" => Ok(Self::Ping),
            "version" | "GetVersion" => Ok(Self::Version),
            "timings" | "perf.timings" => Ok(Self::Timings),
            "open" | "OpenDocument" => {
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "open requires string param 'path'".to_string())?;
                Ok(Self::Open {
                    path: PathBuf::from(path),
                })
            }
            "save" | "SaveDocument" => Ok(Self::Save),
            "save_as" | "SaveDocumentAs" => {
                let path = params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "save_as requires string param 'path'".to_string())?;
                Ok(Self::SaveAs {
                    path: PathBuf::from(path),
                })
            }
            "export" => {
                let format = params
                    .get("format")
                    .and_then(|v| v.as_str())
                    .unwrap_or("gerbers")
                    .to_string();
                let output_dir = params
                    .get("output_dir")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("mfg"));
                Ok(Self::Export { format, output_dir })
            }
            "camera.get" => Ok(Self::CameraGet),
            "camera.set" => {
                let x = params
                    .get("x_mm")
                    .or_else(|| params.get("center_mm").and_then(|c| c.get(0)))
                    .and_then(|v| v.as_f64())
                    .ok_or_else(|| "camera.set requires x_mm or center_mm[0]".to_string())?;
                let y = params
                    .get("y_mm")
                    .or_else(|| params.get("center_mm").and_then(|c| c.get(1)))
                    .and_then(|v| v.as_f64())
                    .ok_or_else(|| "camera.set requires y_mm or center_mm[1]".to_string())?;
                let px_per_mm = params
                    .get("px_per_mm")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(10.0);
                Ok(Self::CameraSet {
                    center_mm: [x, y],
                    px_per_mm,
                })
            }
            "camera.fit" => Ok(Self::CameraFit),
            "selection.get" | "GetSelection" => Ok(Self::SelectionGet),
            "selection.set" | "AddToSelection" => {
                let ids = addresses(&params, "ids")?;
                Ok(Self::SelectionSet { ids })
            }
            "highlight.set" => {
                let ids = addresses(&params, "ids")?;
                let net = params
                    .get("net")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                Ok(Self::HighlightSet { ids, net })
            }
            "highlight.clear" => Ok(Self::HighlightClear),
            "markers.set" => {
                let markers: Vec<IpcMarker> = params
                    .get("markers")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|e| format!("invalid markers: {e}"))?
                    .unwrap_or_default();
                Ok(Self::MarkersSet { markers })
            }
            "markers.clear" => Ok(Self::MarkersClear),
            "tx.begin" | "BeginCommit" => {
                let label = params
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ipc")
                    .to_string();
                Ok(Self::TxBegin { label })
            }
            "tx.commit" | "tx.rollback" | "EndCommit" => {
                let tx_id = params.get("tx_id").or_else(|| params.get("id"))
                    .map(|v| v.as_u64().ok_or("Expected a numeric transaction ID"))
                    .transpose()?.unwrap_or(0);
                let rollback = match (cmd, params.get("action")) {
                    ("EndCommit", Some(action)) => match action {
                        Value::String(s) if s == "CMA_DROP" || s == "drop" => true,
                        Value::String(s) if s == "CMA_COMMIT" || s == "commit" => false,
                        v if v.as_u64() == Some(2) => true,
                        v if v.as_u64() == Some(1) => false,
                        _ => return Err("Expected CMA_DROP or CMA_COMMIT".into()),
                    },
                    _ => cmd == "tx.rollback",
                };
                Ok(if rollback { Self::TxRollback { tx_id } } else { Self::TxCommit { tx_id } })
            }
            "undo" => Ok(Self::Undo),
            "redo" => Ok(Self::Redo),
            "undo.actor" | "UndoActor" => {
                let actor_id = params
                    .get("actor_id")
                    .or_else(|| params.get("actor"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("human")
                    .to_string();
                Ok(Self::UndoActor { actor_id })
            }
            "redo.actor" | "RedoActor" => {
                let actor_id = params
                    .get("actor_id")
                    .or_else(|| params.get("actor"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("human")
                    .to_string();
                Ok(Self::RedoActor { actor_id })
            }
            "events.subscribe" | "SubscribeEvents" => {
                let since_seq = params.get("since_seq").and_then(|v| v.as_u64()).unwrap_or(0);
                Ok(Self::SubscribeEvents { since_seq })
            }
            "lease.acquire" | "AcquireLease" => {
                let actor_id = params
                    .get("actor_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "lease.acquire requires 'actor_id'".to_string())?
                    .to_string();
                let label = params
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&actor_id)
                    .to_string();
                let b = params
                    .get("bbox_mm")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                    .ok_or_else(|| "lease.acquire requires 'bbox_mm' [x0,y0,x1,y1]".to_string())?;
                let corners: Vec<f64> = b.iter().filter_map(Value::as_f64).collect();
                let bbox_mm: [f64; 4] = corners
                    .try_into()
                    .map_err(|_| "bbox_mm must be four numbers".to_string())?;
                let item_ids = addresses(&params, "item_ids")?;
                let op_label = params
                    .get("op_label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Ok(Self::LeaseAcquire {
                    actor_id,
                    label,
                    bbox_mm,
                    item_ids,
                    op_label,
                })
            }
            "lease.release" | "ReleaseLease" => {
                let lease_id = params.get("lease_id").and_then(|v| v.as_u64());
                let actor_id = params
                    .get("actor_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                Ok(Self::LeaseRelease { lease_id, actor_id })
            }
            "presence.update" | "UpdatePresence" => {
                let actor_id = params
                    .get("actor_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "presence.update requires 'actor_id'".to_string())?
                    .to_string();
                let label = params
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&actor_id)
                    .to_string();
                let cursor_mm = params
                    .get("cursor_mm")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]));
                let op_label = params
                    .get("op_label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Ok(Self::PresenceUpdate {
                    actor_id,
                    label,
                    cursor_mm,
                    op_label,
                })
            }
            "delta.apply" | "DeltaEvent" => {
                let seq = params.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
                let actor_id = params
                    .get("actor_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("agent")
                    .to_string();
                let op = params
                    .get("op")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mutate")
                    .to_string();
                let affected_bbox_mm = params
                    .get("affected_bbox_mm")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                    .and_then(|a| {
                        Some([
                            a[0].as_f64()?,
                            a[1].as_f64()?,
                            a[2].as_f64()?,
                            a[3].as_f64()?,
                        ])
                    });
                Ok(Self::DeltaApply {
                    seq,
                    actor_id,
                    op,
                    added_ids: addresses(&params, "added_ids")?,
                    updated_ids: addresses(&params, "updated_ids")?,
                    removed_ids: addresses(&params, "removed_ids")?,
                    affected_bbox_mm,
                })
            }
            "erc.run" | "RunErc" => Ok(Self::RunErc),
            "drc.run" | "RunDrc" => Ok(Self::RunDrc),
            "edit.apply" | "CreateItems" | "UpdateItems" | "DeleteItems" => {
                let op = params
                    .get("op")
                    .and_then(|v| v.as_str())
                    .unwrap_or(norm)
                    .to_string();
                Ok(Self::EditApply { op, params })
            }
            "render.capture" => {
                let mode = params
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("2d")
                    .to_string();
                let out_path = params
                    .get("out_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "render.capture requires 'out_path'".to_string())?;
                let width = params
                    .get("width")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1280) as u32;
                let height = params
                    .get("height")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(800) as u32;
                Ok(Self::RenderCapture {
                    mode,
                    out_path: PathBuf::from(out_path),
                    width,
                    height,
                })
            }
            _ => Ok(Self::Raw {
                cmd: cmd.to_string(),
                params,
            }),
        }
    }
}

/// An incoming IPC request waiting to be executed on the UI/editor thread.
pub struct IpcEnvelope {
    pub command: IpcCommand,
    pub actor: Option<String>,
    pub document: Option<String>,
    pub tx_id: Option<u64>,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

impl IpcEnvelope {
    /// Reply with a JSON result (`ok: true`).
    pub fn reply_ok(self, value: Value) {
        let _ = self.reply_tx.send(Ok(value));
    }

    /// Reply with an error string (`ok: false`).
    pub fn reply_err(self, err: impl Into<String>) {
        let _ = self.reply_tx.send(Err(err.into()));
    }
}

/// Cloneable in-process client for Backplane GPUI embedding (zero socket overhead).
#[derive(Clone)]
pub struct IpcClient {
    tx: mpsc::Sender<IpcEnvelope>,
    tx_count: Arc<AtomicU64>,
    waker: WakerSlot,
}

impl IpcClient {
    /// Fallible equivalent of set_trusted_hub_pid for the connected desktop.
    /// All editor panes share a single document desk and trusted local hub.
    #[cfg(any(unix, windows))]
    pub fn set_takeover_hub(&self, pid: Option<u32>) -> std::io::Result<()> {
        TRUSTED_HUB.set(pid)
    }

    #[cfg(not(any(unix, windows)))]
    pub fn set_takeover_hub(&self, _pid: Option<u32>) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    /// Send a command to the GPUI editor and wait up to `timeout` for its response.
    pub fn call(&self, command: IpcCommand, timeout: Duration) -> Result<Value, String> {
        self.call_with(command, IpcContext::default(), timeout)
    }

    /// Send a command with explicit actor/document/transaction routing context.
    pub fn call_with(
        &self,
        command: IpcCommand,
        ctx: IpcContext,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx_count.fetch_add(1, Ordering::Relaxed);
        self.tx
            .send(IpcEnvelope {
                command,
                actor: ctx.actor,
                document: ctx.document,
                tx_id: ctx.tx_id,
                reply_tx,
            })
            .map_err(|_| "IPC bridge closed".to_string())?;
        fire_waker(&self.waker);
        reply_rx
            .recv_timeout(timeout)
            .map_err(|_| "IPC request timed out".to_string())?
    }
}

/// Live IPC bridge held by `KicadBloodPane`.
pub struct IpcBridge {
    rx: mpsc::Receiver<IpcEnvelope>,
    tx: mpsc::Sender<IpcEnvelope>,
    socket_path: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    tx_count: Arc<AtomicU64>,
    waker: WakerSlot,
    ready_ms: f64,
    /// Closing it, as dropping the bridge does, ends the listener's wait.
    #[cfg(unix)]
    _listening: Option<std::os::unix::net::UnixStream>,
}

impl IpcBridge {
    /// Start an in-process-only IPC bridge (zero filesystem sockets).
    pub fn in_process() -> Self {
        let t0 = Instant::now();
        let (tx, rx) = mpsc::channel();
        Self {
            rx,
            tx,
            socket_path: None,
            stop: Arc::new(AtomicBool::new(false)),
            tx_count: Arc::new(AtomicU64::new(0)),
            waker: Arc::new(Mutex::new(None)),
            ready_ms: t0.elapsed().as_secs_f64() * 1000.0,
            #[cfg(unix)]
            _listening: None,
        }
    }

    /// Start the IPC bridge with an optional Unix domain socket listener on a background thread.
    /// Returns immediately without blocking the UI thread.
    #[cfg(unix)]
    pub fn start(socket_path: Option<PathBuf>) -> Result<Self, String> {
        use std::os::unix::net::{UnixListener, UnixStream};

        let t0 = Instant::now();
        let (tx, rx) = mpsc::channel::<IpcEnvelope>();
        let stop = Arc::new(AtomicBool::new(false));
        let tx_count = Arc::new(AtomicU64::new(0));
        let waker: WakerSlot = Arc::new(Mutex::new(None));

        let mut listening = None;
        if let Some(ref path) = socket_path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create ipc socket dir {}: {e}", parent.display()))?;
            }
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            let listener = UnixListener::bind(path)
                .map_err(|e| format!("bind ipc socket {}: {e}", path.display()))?;
            {
                // Whoever can connect can edit and save the open documents.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| format!("ipc socket permissions: {e}"))?;
            }
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("nonblocking ipc socket: {e}"))?;
            let (open, closed) =
                UnixStream::pair().map_err(|e| format!("ipc shutdown socket: {e}"))?;
            listening = Some(open);

            let stop_bg = Arc::clone(&stop);
            let tx_bg = tx.clone();
            let count_bg = Arc::downgrade(&tx_count);
            let waker_bg = Arc::clone(&waker);
            thread::Builder::new()
                .name("kicad-blood-ipc".to_string())
                .spawn(move || {
                    while !stop_bg.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let peer = TRUSTED_HUB.peer(&stream);
                                let tx_conn = tx_bg.clone();
                                let Some(count_conn) = count_bg.upgrade() else { break };
                                let waker_conn = Arc::clone(&waker_bg);
                                let stop_conn = Arc::clone(&stop_bg);
                                let _ = thread::Builder::new()
                                    .name("kicad-blood-ipc-conn".to_string())
                                    .spawn(move || {
                                        handle_unix_stream(
                                            stream,
                                            tx_conn,
                                            count_conn,
                                            waker_conn,
                                            stop_conn,
                                            peer,
                                        );
                                    });
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                wait_for_client(&listener, &closed);
                            }
                            // A client that left before it was accepted, or
                            // no descriptor free just now.
                            Err(_) => thread::sleep(Duration::from_millis(50)),
                        }
                    }
                })
                .map_err(|e| format!("spawn ipc thread: {e}"))?;
        }

        Ok(Self {
            rx,
            tx,
            socket_path,
            stop,
            tx_count,
            waker,
            ready_ms: t0.elapsed().as_secs_f64() * 1000.0,
            _listening: listening,
        })
    }

    #[cfg(windows)]
    pub fn start(socket_path: Option<PathBuf>) -> Result<Self, String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        };

        let t0 = Instant::now();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let tx_count = Arc::new(AtomicU64::new(0));
        let waker: WakerSlot = Arc::new(Mutex::new(None));

        if let Some(ref raw_path) = socket_path {
            let pipe_name = normalize_windows_pipe_name(raw_path);
            let wide: Vec<u16> = OsStr::new(&pipe_name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();

            // Verify we can create the first pipe instance synchronously so startup errors surface.
            let make_pipe = move |w: &[u16]| -> Result<HANDLE, String> {
                // SAFETY: `w` is a NUL-terminated UTF-16 pipe name; null security attributes uses
                // the current process's default DACL and `PIPE_REJECT_REMOTE_CLIENTS` blocks SMB.
                let h = unsafe {
                    CreateNamedPipeW(
                        w.as_ptr(),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE
                            | PIPE_READMODE_BYTE
                            | PIPE_WAIT
                            | PIPE_REJECT_REMOTE_CLIENTS,
                        PIPE_UNLIMITED_INSTANCES,
                        65536,
                        65536,
                        0,
                        std::ptr::null(),
                    )
                };
                if h == INVALID_HANDLE_VALUE {
                    Err(format!(
                        "CreateNamedPipeW({pipe_name}): {}",
                        std::io::Error::last_os_error()
                    ))
                } else {
                    Ok(h)
                }
            };

            let first = make_pipe(&wide)? as usize;
            let stop_bg = Arc::clone(&stop);
            let tx_bg = tx.clone();
            let count_bg = Arc::downgrade(&tx_count);
            let waker_bg = Arc::clone(&waker);
            thread::Builder::new()
                .name("kicad-blood-ipc-win".to_string())
                .spawn(move || {
                    let mut next_handle = Some(first as HANDLE);
                    while !stop_bg.load(Ordering::Relaxed) {
                        let h = match next_handle.take() {
                            Some(h) => h,
                            None => match make_pipe(&wide) {
                                Ok(h) => h,
                                Err(_) => break,
                            },
                        };
                        // SAFETY: `h` is a valid named pipe server handle.
                        let connected = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
                        let ok = connected != 0
                            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                        if !ok || stop_bg.load(Ordering::Relaxed) {
                            unsafe { CloseHandle(h) };
                            if stop_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            continue;
                        }
                        let pipe = Arc::new(WinPipe(h));
                        let peer = TRUSTED_HUB.peer_pipe(h);
                        let tx_conn = tx_bg.clone();
                        let Some(count_conn) = count_bg.upgrade() else { break };
                        let waker_conn = Arc::clone(&waker_bg);
                        let stop_conn = Arc::clone(&stop_bg);
                        let _ = thread::Builder::new()
                            .name("kicad-blood-ipc-conn".to_string())
                            .spawn(move || {
                                let reader = BufReader::new(WinPipeStream(Arc::clone(&pipe)));
                                let writer = WinPipeStream(pipe);
                                handle_stream(
                                    reader,
                                    writer,
                                    tx_conn,
                                    count_conn,
                                    waker_conn,
                                    stop_conn,
                                    peer,
                                );
                            });
                    }
                    if let Some(h) = next_handle {
                        unsafe { CloseHandle(h) };
                    }
                })
                .map_err(|e| format!("spawn windows ipc thread: {e}"))?;
        }

        Ok(Self {
            rx,
            tx,
            socket_path,
            stop,
            tx_count,
            waker,
            ready_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    #[cfg(not(any(unix, windows)))]
    pub fn start(_socket_path: Option<PathBuf>) -> Result<Self, String> {
        Ok(Self::in_process())
    }

    /// Register a wake callback invoked whenever an IPC request arrives (in-process or socket),
    /// so an idle GPUI window wakes up immediately without polling.
    pub fn set_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.waker.lock() {
            *guard = Some(waker);
        }
    }

    /// Create an in-process client handle for direct calls from Backplane.
    pub fn in_process_client(&self) -> IpcClient {
        IpcClient {
            tx: self.tx.clone(),
            tx_count: Arc::clone(&self.tx_count),
            waker: Arc::clone(&self.waker),
        }
    }

    /// Non-blocking drain of all queued IPC requests for the current UI frame.
    pub fn drain_requests(&self) -> Vec<IpcEnvelope> {
        let mut out = Vec::new();
        while let Ok(env) = self.rx.try_recv() {
            out.push(env);
        }
        out
    }

    pub fn socket_path(&self) -> Option<&Path> {
        self.socket_path.as_deref()
    }

    /// Only the bridge, in-process clients and accepted connections own the
    /// request counter. A listener waiting for its next client holds a weak reference.
    pub(crate) fn has_clients(&self) -> bool {
        Arc::strong_count(&self.tx_count) > 1
    }

    pub fn tx_count(&self) -> u64 {
        self.tx_count.load(Ordering::Relaxed)
    }

    pub fn ready_ms(&self) -> f64 {
        self.ready_ms
    }
}

impl Drop for IpcBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(unix)]
        if let Some(ref path) = self.socket_path {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Normalize a socket path or `ipc://` URI into a Windows named pipe path (`\\.\pipe\...`).
pub fn normalize_windows_pipe_name(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix("ipc://").unwrap_or(&raw);
    if stripped
        .get(..9)
        .is_some_and(|start| start.eq_ignore_ascii_case(r"\\.\pipe\"))
    {
        stripped.to_string()
    } else {
        let cleaned = stripped.trim_start_matches(['/', '\\']).replace('/', "\\");
        format!(r"\\.\pipe\{cleaned}")
    }
}

#[cfg(windows)]
struct WinPipe(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: Windows pipe handles are kernel objects safe to transfer/use across threads.
#[cfg(windows)]
unsafe impl Send for WinPipe {}
#[cfg(windows)]
unsafe impl Sync for WinPipe {}

#[cfg(windows)]
impl Drop for WinPipe {
    fn drop(&mut self) {
        unsafe {
            let _ = windows_sys::Win32::Storage::FileSystem::FlushFileBuffers(self.0);
            let _ = windows_sys::Win32::System::Pipes::DisconnectNamedPipe(self.0);
            let _ = windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
struct WinPipeStream(Arc<WinPipe>);

#[cfg(windows)]
impl std::io::Read for WinPipeStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let to_read = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` is valid for `to_read` bytes; `n` receives bytes read.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::ReadFile(
                self.0.0,
                buf.as_mut_ptr(),
                to_read,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE as i32) {
                return Ok(0);
            }
            return Err(err);
        }
        Ok(n as usize)
    }
}

#[cfg(windows)]
impl std::io::Write for WinPipeStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let to_write = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buf` is valid for `to_write` bytes; `n` receives bytes written.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::WriteFile(
                self.0.0,
                buf.as_ptr(),
                to_write,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let ok = unsafe { windows_sys::Win32::Storage::FileSystem::FlushFileBuffers(self.0.0) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Sleep until a client connects or the bridge is dropped. No timer: macOS
/// stretches those to 25 ms for a window nobody sees, and each one wakes an
/// idle machine.
#[cfg(unix)]
fn wait_for_client(
    listener: &std::os::unix::net::UnixListener,
    closed: &std::os::unix::net::UnixStream,
) {
    use std::os::fd::AsRawFd;
    let mut fds = [listener.as_raw_fd(), closed.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: `fds` outlives the call and both descriptors are borrowed open.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
}

#[cfg(unix)]
fn handle_unix_stream(
    stream: std::os::unix::net::UnixStream,
    tx: mpsc::Sender<IpcEnvelope>,
    tx_count: Arc<AtomicU64>,
    waker: WakerSlot,
    stop: Arc<AtomicBool>,
    peer: takeover::Peer,
) {
    // macOS inherits O_NONBLOCK from the listener. A pause between requests
    // would otherwise make BufRead::lines terminate on WouldBlock.
    if let Err(err) = stream.set_nonblocking(false) {
        eprintln!("Cannot set blocking mode on accepted KiCad IPC stream: {err}");
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    if reader.fill_buf().is_ok_and(|b| b.first() == Some(&0)) {
        let _ = reader.get_ref().set_read_timeout(Some(Duration::from_secs(2)));
    }
    handle_stream(reader, writer_stream, tx, tx_count, waker, stop, peer);
}

#[cfg(any(unix, windows))]
fn handle_stream<R: std::io::Read, W: Write>(
    mut reader: BufReader<R>,
    mut writer: W,
    tx: mpsc::Sender<IpcEnvelope>,
    tx_count: Arc<AtomicU64>,
    waker: WakerSlot,
    stop: Arc<AtomicBool>,
    peer: takeover::Peer,
) {
    if reader.fill_buf().is_ok_and(|b| b.first() == Some(&0)) {
        let changed = || {
            tx_count.fetch_add(1, Ordering::Relaxed);
            fire_waker(&waker);
        };
        let client = IpcClient { tx, tx_count: tx_count.clone(), waker: waker.clone() };
        if let Err(e) = crate::nng::converse(reader, writer, &stop, changed, peer, client) {
            eprintln!("KiCad API client dropped: {e}");
        }
        return;
    }

    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<WireRequest>(trimmed) {
            Ok(req) => {
                let ctx = req.extract_context();
                match IpcCommand::from_wire(&req.cmd, req.params) {
                    Ok(command) => {
                        tx_count.fetch_add(1, Ordering::Relaxed);
                        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                        if tx
                            .send(IpcEnvelope {
                                command,
                                actor: ctx.actor,
                                document: ctx.document,
                                tx_id: ctx.tx_id,
                                reply_tx,
                            })
                            .is_err()
                        {
                            json!({"id": req.id, "ok": false, "error": "editor shutting down"})
                        } else {
                            fire_waker(&waker);
                            match reply_rx.recv_timeout(Duration::from_secs(30)) {
                                Ok(Ok(result)) => {
                                    json!({"id": req.id, "ok": true, "result": result})
                                }
                                Ok(Err(err)) => json!({"id": req.id, "ok": false, "error": err}),
                                Err(_) => {
                                    json!({"id": req.id, "ok": false, "error": "ipc timeout"})
                                }
                            }
                        }
                    }
                    Err(err) => json!({"id": req.id, "ok": false, "error": err}),
                }
            }
            Err(err) => json!({"id": null, "ok": false, "error": format!("invalid json: {err}")}),
        };

        let mut bytes = serde_json::to_vec(&resp).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
        bytes.push(b'\n');
        if writer.write_all(&bytes).is_err() {
            break;
        }
        let _ = writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_commit_respects_action() {
        let end = |action: Value| IpcCommand::from_wire("EndCommit", json!({"id": 7, "action": action}));
        for action in [json!("CMA_DROP"), json!("drop"), json!(2)] {
            assert!(matches!(end(action), Ok(IpcCommand::TxRollback { tx_id: 7 })));
        }
        for action in [json!("CMA_COMMIT"), json!("commit"), json!(1)] {
            assert!(matches!(end(action), Ok(IpcCommand::TxCommit { tx_id: 7 })));
        }
        assert!(end(json!("CMA_DR0P")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn inherited_nonblocking_stream_survives_delayed_second_ping() {
        let (server, client) = std::os::unix::net::UnixStream::pair().unwrap();
        // Reproduce Darwin's accepted socket flags even on Linux.
        server.set_nonblocking(true).unwrap();
        let timeout = Duration::from_secs(3);
        client.set_read_timeout(Some(timeout)).unwrap();
        let mut client = BufReader::new(client);
        let (tx, rx) = mpsc::channel();
        let send_ping = |client: &mut BufReader<std::os::unix::net::UnixStream>, id: u64| {
            writeln!(client.get_mut(), "{}", json!({"id": id, "cmd": "ping"})).unwrap();
        };
        // Queue the first request before the worker starts, so the regression
        // exercises the idle gap after a successful response.
        send_ping(&mut client, 1);
        let worker = thread::spawn(move || {
            let peer = TRUSTED_HUB.peer(&server);
            handle_unix_stream(
                server,
                tx,
                Arc::new(AtomicU64::new(0)),
                Arc::new(Mutex::new(None)),
                Arc::new(AtomicBool::new(false)),
                peer,
            );
        });
        for id in 1..=2 {
            if id == 2 {
                thread::sleep(Duration::from_millis(50));
                send_ping(&mut client, id);
            }
            let req = rx.recv_timeout(timeout).unwrap();
            assert_eq!(req.command, IpcCommand::Ping);
            req.reply_tx.send(Ok(json!("pong"))).unwrap();
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap(),
                json!({"id": id, "ok": true, "result": "pong"})
            );
        }
        drop(client);
        worker.join().unwrap();
    }

    #[test]
    fn items_may_be_named_and_a_bad_one_is_refused() {
        let set = |ids| IpcCommand::from_wire("selection.set", json!({ "ids": ids }));
        assert_eq!(
            set(json!([7, "U4"])),
            Ok(IpcCommand::SelectionSet { ids: vec![Address::Id(7), Address::Name("U4".into())] })
        );
        assert!(set(json!([7, null])).is_err());
        assert!(set(json!([-1])).is_err());
        assert!(set(json!("U4")).is_err());
        let lease = json!({ "actor_id": "rf", "bbox_mm": [0, 0, "x", 9] });
        assert!(IpcCommand::from_wire("lease.acquire", lease).is_err());
    }

    #[test]
    fn parses_legacy_kicad_and_extended_10x_commands() {
        assert_eq!(IpcCommand::from_wire("Ping", json!({})).unwrap(), IpcCommand::Ping);
        assert_eq!(
            IpcCommand::from_wire("GetVersion", json!({})).unwrap(),
            IpcCommand::Version
        );
        assert_eq!(
            IpcCommand::from_wire("RunDrc", json!({})).unwrap(),
            IpcCommand::RunDrc
        );
        assert_eq!(
            IpcCommand::from_wire("camera.set", json!({"center_mm": [10.5, -4.0], "px_per_mm": 24.0}))
                .unwrap(),
            IpcCommand::CameraSet {
                center_mm: [10.5, -4.0],
                px_per_mm: 24.0
            }
        );
        assert_eq!(
            IpcCommand::from_wire(
                "markers.set",
                json!({"markers": [{"at": [1.0, 2.0], "color": 0xff0000ffu32, "severity": "error", "message": "clearance"}]})
            )
            .unwrap(),
            IpcCommand::MarkersSet {
                markers: vec![IpcMarker {
                    at: [1.0, 2.0],
                    color: 0xff0000ff,
                    severity: "error".into(),
                    message: "clearance".into(),
                }]
            }
        );
    }

    #[test]
    fn in_process_client_roundtrips_without_socket() {
        let bridge = IpcBridge::in_process();
        let wakes = Arc::new(AtomicU64::new(0));
        let wakes_c = Arc::clone(&wakes);
        bridge.set_waker(Arc::new(move || {
            wakes_c.fetch_add(1, Ordering::Relaxed);
        }));
        assert!(!bridge.has_clients());
        let client = bridge.in_process_client();
        assert!(bridge.has_clients());

        let h = thread::spawn(move || {
            client.call_with(
                IpcCommand::Ping,
                IpcContext {
                    actor: Some("agent-power".into()),
                    document: Some("boards/main.kicad_pcb".into()),
                    tx_id: Some(9),
                },
                Duration::from_secs(2),
            )
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            let reqs = bridge.drain_requests();
            if !reqs.is_empty() {
                for env in reqs {
                    assert_eq!(env.command, IpcCommand::Ping);
                    assert_eq!(env.actor.as_deref(), Some("agent-power"));
                    assert_eq!(env.document.as_deref(), Some("boards/main.kicad_pcb"));
                    assert_eq!(env.tx_id, Some(9));
                    env.reply_ok(json!({"pong": true, "engine": "kicad-blood"}));
                }
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }

        let res = h.join().unwrap().unwrap();
        assert_eq!(res["pong"], true);
        assert_eq!(bridge.tx_count(), 1);
        assert!(!bridge.has_clients());
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "startup benchmark, run on an idle machine"]
    fn unix_socket_startup_budget() {
        let dir = tempfile::tempdir().unwrap();
        let mut samples = Vec::new();
        for i in 0..21 {
            let bridge = IpcBridge::start(Some(dir.path().join(format!("{i}.sock")))).unwrap();
            samples.push(bridge.ready_ms());
        }
        samples.sort_by(f64::total_cmp);
        eprintln!("Unix IPC ready (ms), median {:.3}, p95 {:.3}, max {:.3}",
            samples[10], samples[19], samples[20]);
        assert!(samples[10] < 50.0, "median startup exceeded 50 ms: {samples:?}");
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_roundtrips_ndjson_request() {
        use std::os::unix::net::UnixStream;

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("ipc.sock");
        let bridge = IpcBridge::start(Some(sock.clone())).unwrap();
        assert!(!bridge.has_clients());
        // The listener must accept a connection as soon as start returns.
        let mut stream = UnixStream::connect(&sock).unwrap();
        let timeout = Duration::from_secs(5);
        stream.set_read_timeout(Some(timeout)).unwrap();
        stream.set_write_timeout(Some(timeout)).unwrap();
        let (wake, ready) = mpsc::channel();
        bridge.set_waker(Arc::new(move || { let _ = wake.send(()); }));
        writeln!(
            stream,
            "{}",
            json!({"id": 42, "cmd": "camera.set", "params": {"actor_id": "agent-rf", "document": "rf.kicad_pcb", "tx_id": 7, "x_mm": 12.0, "y_mm": 34.0, "px_per_mm": 8.0}})
        )
        .unwrap();
        ready.recv_timeout(timeout).expect("socket request did not wake the UI");
        assert!(bridge.has_clients());
        let mut requests = bridge.drain_requests();
        assert_eq!(requests.len(), 1);
        let env = requests.pop().unwrap();
        let IpcCommand::CameraSet { center_mm, px_per_mm } = &env.command else {
            panic!("unexpected command: {:?}", env.command);
        };
        let reply = json!({
            "center_mm": center_mm,
            "px_per_mm": px_per_mm,
            "actor": env.actor,
            "document": env.document,
            "tx_id": env.tx_id,
        });
        env.reply_ok(reply);
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let resp = serde_json::from_str::<Value>(&line).unwrap();
        assert_eq!(resp["result"]["center_mm"], json!([12.0, 34.0]));
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["result"]["px_per_mm"], 8.0);
        assert_eq!(resp["result"]["actor"], "agent-rf");
        assert_eq!(resp["result"]["document"], "rf.kicad_pcb");
        assert_eq!(resp["result"]["tx_id"], 7);
        let until = Instant::now() + timeout;
        while bridge.has_clients() && Instant::now() < until {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!bridge.has_clients());
        drop(bridge);
        assert!(!sock.exists());
    }
}

/// Register the PID from the authenticated local hub session. Clear on
/// disconnect. Applies to new Unix socket and Windows named pipe connections.
/// Unsupported systems and failed process lookups leave person requests disabled.
pub fn set_trusted_hub_pid(pid: Option<u32>) {
    #[cfg(any(unix, windows))]
    if let Err(err) = TRUSTED_HUB.set(pid) {
        log::warn!("Could not register the local editor hub: {err}");
    }
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

#[cfg(any(unix, windows))]
static TRUSTED_HUB: std::sync::LazyLock<takeover::Slot> = std::sync::LazyLock::new(Default::default);

/// In-process registration for the shared document desk. An old connection
/// cannot gain authority when a new hub starts, even with the same PID.
#[cfg(any(unix, windows))]
pub(crate) mod takeover {
    use std::io;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    use std::os::fd::AsRawFd;
    #[cfg(unix)]
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};

    #[derive(Default, Clone)]
    pub(super) struct Slot(Arc<Mutex<Option<Arc<Hub>>>>);
    struct Hub {
        pid: u32,
        #[cfg(target_os = "linux")]
        fd: std::os::fd::OwnedFd,
        #[cfg(target_os = "macos")]
        start: (u64, u64),
        #[cfg(windows)]
        handle: windows_sys::Win32::Foundation::HANDLE,
    }

    // SAFETY: Windows process HANDLEs are safe to send/share across threads; closed on Drop.
    #[cfg(windows)]
    unsafe impl Send for Hub {}
    #[cfg(windows)]
    unsafe impl Sync for Hub {}

    #[cfg(windows)]
    impl Drop for Hub {
        fn drop(&mut self) {
            unsafe {
                let _ = windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }

    impl Slot {
        pub(super) fn set(&self, pid: Option<u32>) -> io::Result<()> {
            let mut slot = self
                .0
                .lock()
                .map_err(|_| io::Error::other("hub lock unavailable"))?;
            if slot.as_ref().is_some_and(|h| Some(h.pid) == pid && h.alive()) {
                return Ok(());
            }
            *slot = None;
            if let Some(pid) = pid {
                if pid == 0 || pid > i32::MAX as u32 {
                    return Err(io::Error::from(io::ErrorKind::InvalidInput));
                }
                *slot = Some(Arc::new(Hub::pin(pid)?));
            }
            Ok(())
        }

        #[cfg(unix)]
        pub(super) fn peer(&self, stream: &UnixStream) -> Peer {
            let hub = self
                .0
                .lock()
                .ok()
                .and_then(|slot| slot.clone())
                .filter(|h| peer_pid(stream) == Some(h.pid));
            Peer(self.clone(), hub)
        }

        #[cfg(windows)]
        pub(super) fn peer_pipe(&self, pipe: windows_sys::Win32::Foundation::HANDLE) -> Peer {
            let hub = self
                .0
                .lock()
                .ok()
                .and_then(|slot| slot.clone())
                .filter(|h| peer_pid_win(pipe) == Some(h.pid));
            Peer(self.clone(), hub)
        }
    }

    pub(crate) struct Peer(Slot, Option<Arc<Hub>>);
    impl Peer {
        pub(crate) fn active_pid(&self) -> Option<u32> {
            let hub = self.1.as_ref()?;
            let slot = self.0.0.lock().ok()?;
            (Arc::ptr_eq(slot.as_ref()?, hub) && hub.alive()).then_some(hub.pid)
        }
    }

    #[cfg(target_os = "linux")]
    impl Hub {
        fn pin(pid: u32) -> io::Result<Self> {
            use std::os::fd::FromRawFd;
            // SAFETY: pidfd_open returns a new owned descriptor on success.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                pid,
                fd: unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) },
            })
        }

        fn alive(&self) -> bool {
            let mut fd = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one initialized pollfd. Exit, errors and interrupts all deny.
            unsafe { libc::poll(&mut fd, 1, 0) == 0 }
        }
    }

    #[cfg(target_os = "linux")]
    fn peer_pid(stream: &UnixStream) -> Option<u32> {
        let mut c = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut n = size_of_val(&c) as libc::socklen_t;
        // SAFETY: c and n are live writable storage of the requested size.
        unsafe {
            (libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut c).cast(),
                &mut n,
            ) == 0
                && n as usize == size_of_val(&c)
                && c.uid == libc::geteuid()
                && c.pid > 0)
                .then_some(c.pid as u32)
        }
    }

    #[cfg(target_os = "macos")]
    impl Hub {
        fn pin(pid: u32) -> io::Result<Self> {
            let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
            let len = size_of_val(&info) as i32;
            // SAFETY: read the structure only when the kernel filled all bytes.
            let info = unsafe {
                if libc::proc_pidinfo(
                    pid as i32,
                    libc::PROC_PIDTBSDINFO,
                    0,
                    info.as_mut_ptr().cast(),
                    len,
                ) != len
                {
                    return Err(io::Error::last_os_error());
                }
                info.assume_init()
            };
            Ok(Self {
                pid,
                start: (info.pbi_start_tvsec, info.pbi_start_tvusec),
            })
        }
        fn alive(&self) -> bool {
            Self::pin(self.pid).is_ok_and(|h| h.start == self.start)
        }
    }

    #[cfg(target_os = "macos")]
    fn peer_pid(stream: &UnixStream) -> Option<u32> {
        let (mut pid, mut uid, mut gid) = (0i32, 0, 0);
        let mut n = size_of_val(&pid) as libc::socklen_t;
        let fd = stream.as_raw_fd();
        // SAFETY: PID, UID and GID outputs match the corresponding socket APIs.
        unsafe {
            (libc::getpeereid(fd, &mut uid, &mut gid) == 0
                && uid == libc::geteuid()
                && libc::getsockopt(
                    fd,
                    libc::SOL_LOCAL,
                    libc::LOCAL_PEERPID,
                    (&raw mut pid).cast(),
                    &mut n,
                ) == 0
                && n as usize == size_of_val(&pid)
                && pid > 0)
                .then_some(pid as u32)
        }
    }

    #[cfg(windows)]
    impl Hub {
        fn pin(pid: u32) -> io::Result<Self> {
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            };
            // SAFETY: OpenProcess returns a new owned HANDLE or null on failure.
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { pid, handle })
        }

        fn alive(&self) -> bool {
            const STILL_ACTIVE: u32 = 259;
            let mut code = 0u32;
            // SAFETY: `self.handle` is a valid owned process handle.
            unsafe {
                windows_sys::Win32::System::Threading::GetExitCodeProcess(self.handle, &mut code)
                    != 0
                    && code == STILL_ACTIVE
            }
        }
    }

    #[cfg(windows)]
    fn peer_pid_win(pipe: windows_sys::Win32::Foundation::HANDLE) -> Option<u32> {
        let mut pid = 0u32;
        // SAFETY: `pipe` is a valid connected named pipe server handle.
        unsafe {
            (windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId(pipe, &mut pid) != 0
                && pid > 0)
                .then_some(pid)
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    impl Hub {
        fn pin(_: u32) -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn alive(&self) -> bool {
            false
        }
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    fn peer_pid(_: &UnixStream) -> Option<u32> {
        None
    }
}

#[test]
fn windows_pipe_name_normalization_handles_uris_and_paths() {
    assert_eq!(
        normalize_windows_pipe_name(Path::new(r"\\.\pipe\kicad-blood")),
        r"\\.\pipe\kicad-blood"
    );
    assert_eq!(
        normalize_windows_pipe_name(Path::new("ipc://backplane-kicad-123")),
        r"\\.\pipe\backplane-kicad-123"
    );
    assert_eq!(
        normalize_windows_pipe_name(Path::new("/tmp/kicad/api.sock")),
        r"\\.\pipe\tmp\kicad\api.sock"
    );
    // A letter of two bytes where the prefix would end.
    assert_eq!(
        normalize_windows_pipe_name(Path::new("/tmp/abc\u{e9}.sock")),
        "\\\\.\\pipe\\tmp\\abc\u{e9}.sock"
    );
}

#[cfg(all(test, unix))]
#[test]
fn a_dropped_bridge_ends_its_listener_and_an_idle_one_answers_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("c");
    let bridge = IpcBridge::start(Some(path.clone())).unwrap();
    let (tx, rx) = mpsc::channel();
    bridge.set_waker(Arc::new(move || drop(tx.send(Instant::now()))));
    let mut waits = Vec::new();
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(7));
        let t = Instant::now();
        let mut client = std::os::unix::net::UnixStream::connect(&path).unwrap();
        client.write_all(b"{\"id\":1,\"cmd\":\"ping\"}\n").unwrap();
        waits.push(rx.recv_timeout(Duration::from_secs(5)).unwrap() - t);
        drop(bridge.drain_requests());
    }
    waits.sort();
    eprintln!("connect to wake: median {:?}, worst {:?}", waits[10], waits[19]);

    let stop = Arc::downgrade(&bridge.stop);
    drop(bridge);
    let t = Instant::now();
    while stop.upgrade().is_some() {
        assert!(t.elapsed() < Duration::from_secs(5), "the listener outlived its bridge");
        thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn takeover_authority_follows_one_registered_peer() {
    let slot = takeover::Slot::default();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("peer.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let _client = std::os::unix::net::UnixStream::connect(&path).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let pid = std::process::id();
    assert_eq!(slot.peer(&stream).active_pid(), None);
    // Same OS account, different process. A name in the payload cannot
    // make our connection belong to the registered hub.
    let mut other = std::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    slot.set(Some(other.id())).unwrap();
    assert_eq!(slot.peer(&stream).active_pid(), None);
    drop(other.stdin.take());
    other.wait().unwrap();
    slot.set(Some(pid)).unwrap();
    let old = slot.peer(&stream);
    assert_eq!(old.active_pid(), Some(pid));
    slot.set(Some(pid)).unwrap();
    assert_eq!(old.active_pid(), Some(pid));
    slot.set(None).unwrap();
    slot.set(Some(pid)).unwrap();
    assert_eq!(old.active_pid(), None);
    assert_eq!(slot.peer(&stream).active_pid(), Some(pid));
    assert!(slot.set(Some(0)).is_err());
    assert_eq!(slot.peer(&stream).active_pid(), None);
}
