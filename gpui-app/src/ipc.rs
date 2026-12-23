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
            "tx.commit" | "EndCommit" => {
                let tx_id = params.get("tx_id").and_then(|v| v.as_u64()).unwrap_or(0);
                Ok(Self::TxCommit { tx_id })
            }
            "tx.rollback" => {
                let tx_id = params.get("tx_id").and_then(|v| v.as_u64()).unwrap_or(0);
                Ok(Self::TxRollback { tx_id })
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
        }
    }

    /// Start the IPC bridge with an optional Unix domain socket listener on a background thread.
    /// Returns immediately without blocking the UI thread.
    #[cfg(unix)]
    pub fn start(socket_path: Option<PathBuf>) -> Result<Self, String> {
        use std::os::unix::net::UnixListener;

        let t0 = Instant::now();
        let (tx, rx) = mpsc::channel::<IpcEnvelope>();
        let stop = Arc::new(AtomicBool::new(false));
        let tx_count = Arc::new(AtomicU64::new(0));
        let waker: WakerSlot = Arc::new(Mutex::new(None));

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

            let stop_bg = Arc::clone(&stop);
            let tx_bg = tx.clone();
            let count_bg = Arc::clone(&tx_count);
            let waker_bg = Arc::clone(&waker);
            thread::Builder::new()
                .name("kicad-blood-ipc".to_string())
                .spawn(move || {
                    while !stop_bg.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let tx_conn = tx_bg.clone();
                                let count_conn = Arc::clone(&count_bg);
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
                                        );
                                    });
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(5));
                            }
                            Err(_) => break,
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
        })
    }

    #[cfg(not(unix))]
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
        if let Some(ref path) = self.socket_path {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn handle_unix_stream(
    stream: std::os::unix::net::UnixStream,
    tx: mpsc::Sender<IpcEnvelope>,
    tx_count: Arc<AtomicU64>,
    waker: WakerSlot,
    stop: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let mut writer = writer_stream;
    let mut reader = BufReader::new(stream);
    if reader.fill_buf().is_ok_and(|b| b.first() == Some(&0)) {
        let _ = reader.get_ref().set_read_timeout(Some(Duration::from_secs(2)));
        let changed = || {
            tx_count.fetch_add(1, Ordering::Relaxed);
            fire_waker(&waker);
        };
        if let Err(e) = crate::nng::converse(reader, writer, &stop, changed) {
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
        let client = bridge.in_process_client();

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
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_roundtrips_ndjson_request() {
        use std::os::unix::net::UnixStream;

        let dir = std::env::temp_dir().join(format!(
            "kicad-blood-ipc-test-{}",
            std::process::id()
        ));
        let sock = dir.join("ipc.sock");
        let bridge = IpcBridge::start(Some(sock.clone())).unwrap();
        assert!(bridge.ready_ms() < 50.0);

        let sock_c = sock.clone();
        let client_thread = thread::spawn(move || {
            let mut stream = UnixStream::connect(&sock_c).unwrap();
            writeln!(
                stream,
                "{}",
                json!({"id": 42, "cmd": "camera.set", "params": {"actor_id": "agent-rf", "document": "rf.kicad_pcb", "tx_id": 7, "x_mm": 12.0, "y_mm": 34.0, "px_per_mm": 8.0}})
            )
            .unwrap();
            stream.flush().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        });

        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            let reqs = bridge.drain_requests();
            if !reqs.is_empty() {
                for env in reqs {
                    let cmd = env.command.clone();
                    let actor = env.actor.clone();
                    let doc = env.document.clone();
                    let tx_id = env.tx_id;
                    match cmd {
                        IpcCommand::CameraSet {
                            center_mm,
                            px_per_mm,
                        } => env.reply_ok(json!({
                            "center_mm": center_mm,
                            "px_per_mm": px_per_mm,
                            "actor": actor,
                            "document": doc,
                            "tx_id": tx_id,
                        })),
                        other => env.reply_err(format!("unexpected: {:?}", other)),
                    }
                }
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }

        let resp = client_thread.join().unwrap();
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["result"]["px_per_mm"], 8.0);
        assert_eq!(resp["result"]["actor"], "agent-rf");
        assert_eq!(resp["result"]["document"], "rf.kicad_pcb");
        assert_eq!(resp["result"]["tx_id"], 7);
        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
