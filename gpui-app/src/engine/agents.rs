//! KiCad API clients on the documents that are open here: an agent's edit is in the person's
//! document at once, and the other way round. `crate::nng` moves the bytes.
//!
//! The person's calls and the agents' requests take turns. One turn covers everything a click
//! needs, so no agent can commit between looking an item up and changing it. The person goes
//! first whenever both are waiting.
//!
//! A document is attached at the first request, on the caller's thread: attaching parses the file,
//! which would double the time a large board takes to open.
use super::blood::{Api, library, read, status};
use super::{Stamp, mm};
use crate::canvas::Rect;
use kicad_blood_sys::*;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard},
    thread::ThreadId,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Turns {
    owner: Option<ThreadId>,
    depth: usize,
    /// People's threads that wait for theirs.
    people: Vec<ThreadId>,
}
static TURNS: Mutex<Turns> = Mutex::new(Turns { owner: None, depth: 0, people: Vec::new() });
static NEXT: Condvar = Condvar::new();

/// The documents are this thread's until it is dropped. A thread may take it again.
pub struct Turn(());
impl Drop for Turn {
    fn drop(&mut self) {
        let mut t = lock(&TURNS);
        t.depth -= 1;
        if t.depth == 0 {
            t.owner = None;
            NEXT.notify_all();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn take(person: bool) -> Turn {
    let me = std::thread::current().id();
    let mut t = lock(&TURNS);
    if t.owner != Some(me) {
        if person {
            t.people.push(me);
        }
        while t.owner.is_some() || (!person && !t.people.is_empty()) {
            t = NEXT.wait(t).unwrap_or_else(|e| e.into_inner());
        }
        t.people.retain(|p| *p != me);
        t.owner = Some(me);
    }
    t.depth += 1;
    Turn(())
}
pub(super) fn person() -> Turn {
    take(true)
}
/// A turn that lets the person go first.
pub(super) fn background() -> Turn {
    take(false)
}
/// The turn if no one has it, for work that can wait a frame.
pub(super) fn person_now() -> Option<Turn> {
    let me = std::thread::current().id();
    let mut t = lock(&TURNS);
    if t.owner.is_some_and(|o| o != me) {
        return None;
    }
    t.owner = Some(me);
    t.depth += 1;
    Some(Turn(()))
}

/// A claim an agent holds, or the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Claim {
    pub token: u64,
    pub actor: String,
    pub human: bool,
    pub uuids: Vec<String>,
    pub areas: Vec<Rect>,
    pub expires: Instant,
}

enum State {
    Waiting,
    Attached,
    /// The file is not what was read or saved here, so a save by an agent would undo that change.
    Changed,
}

struct Entry {
    doc: u64,
    path: PathBuf,
    /// The file as it was read or saved here, and whether that is still to be compared.
    stamp: Option<Stamp>,
    compare: bool,
    state: State,
    claims: Vec<Claim>,
    merges: Vec<MergeNotice>,
    pending_review: Option<Value>,
}

struct Desk {
    server: u64,
    /// The client name that means the person. No one else can know it.
    person: String,
    docs: Vec<Entry>,
    closed: Vec<u64>,
}
static DESK: Mutex<Desk> = Mutex::new(Desk { server: 0, person: String::new(), docs: Vec::new(), closed: Vec::new() });

/// Strip Windows verbatim path prefixes (`\\?\C:\...` -> `C:\...`, `\\?\UNC\s\x` -> `\\s\x`)
/// so paths passed to Blood FFI/IPC and serialized as `doc_id` never trigger `/?/C:/...` read errors.
pub(crate) fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(s) = path.to_str() else { return path };
    match strip_verbatim_str(s) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

fn strip_verbatim_str(s: &str) -> Option<String> {
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(..4).is_some_and(|b| b.eq_ignore_ascii_case(br"UNC\")) {
            return Some(format!(r"\\{}", &rest[4..]));
        }
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return Some(rest.to_owned());
        }
    } else if let Some(rest) = s.strip_prefix("//?/") {
        if rest.as_bytes().get(..4).is_some_and(|b| b.eq_ignore_ascii_case(b"UNC/")) {
            return Some(format!("//{}", &rest[4..]));
        }
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return Some(rest.to_owned());
        }
    }
    None
}

/// Canonicalize `path` and strip any Windows `\\?\` verbatim prefix.
pub(crate) fn canonical_path(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize().map(strip_verbatim_prefix)
}

/// Offer a document to agents. `stamp` is the file from before it was read.
pub(super) fn offer(doc: u64, path: &Path, stamp: Option<Stamp>) {
    let Ok(path) = canonical_path(path) else { return };
    if !path.extension().is_some_and(|e| e == "kicad_pcb" || e == "kicad_sch") {
        return;
    }
    let entry = Entry { doc, path, stamp, compare: true, state: State::Waiting, claims: vec![], merges: vec![], pending_review: None };
    lock(&DESK).docs.push(entry);
}
pub(super) fn withdraw(doc: u64) {
    let mut desk = lock(&DESK);
    if desk.docs.iter().any(|d| d.doc == doc && matches!(d.state, State::Attached)) {
        desk.closed.push(doc);
    }
    desk.docs.retain(|d| d.doc != doc);
}
/// The document was written here, perhaps under a new name.
pub(super) fn saved(doc: u64, path: &Path, stamp: Option<Stamp>) {
    let Ok(path) = canonical_path(path) else { return };
    let mut desk = lock(&DESK);
    let Some(d) = desk.docs.iter_mut().find(|d| d.doc == doc) else { return };
    let attached = matches!(d.state, State::Attached);
    let moved = attached && d.path != path;
    if moved || !attached {
        d.state = State::Waiting;
    }
    (d.path, d.stamp, d.compare) = (path, stamp, true);
    if moved {
        desk.closed.push(doc);
    }
}
pub(super) fn saved_stamp(doc: u64) -> Option<Stamp> {
    lock(&DESK).docs.iter().find(|d| d.doc == doc)?.stamp
}

// A SaveDocument on a schematic root may write several open sheets. Check each
// changed file against the exact live writer output while still holding the
// request turn. A rejected request or a third-party rewrite must not silently
// authorize the next human save to overwrite a different version.
fn remember_api_saves(a: Api) {
    let mut desk = lock(&DESK);
    for entry in &mut desk.docs {
        if !matches!(entry.state, State::Attached) {
            continue;
        }
        let Some(stamp) = Stamp::of(&entry.path) else { continue };
        if Some(stamp) == entry.stamp {
            continue;
        }
        let Ok(bytes) = read(0, |p, n, r| unsafe {
            a.kb_doc_serialize(entry.doc, p, n, r)
        }) else { continue };
        if std::fs::read(&entry.path).is_ok_and(|disk| disk == bytes)
            && Stamp::of(&entry.path) == Some(stamp)
        {
            entry.stamp = Some(stamp);
        }
    }
}

/// Whether agents can be editing this document.
pub(super) fn attached(doc: u64) -> bool {
    lock(&DESK).docs.iter().any(|d| d.doc == doc && matches!(d.state, State::Attached))
}
/// Whether agents are kept out because the file changed on disk.
pub(super) fn changed_on_disk(doc: u64) -> bool {
    lock(&DESK).docs.iter().any(|d| d.doc == doc && matches!(d.state, State::Changed))
}
pub(super) fn claims(doc: u64) -> Vec<Claim> {
    let now = Instant::now();
    let desk = lock(&DESK);
    let found = desk.docs.iter().find(|d| d.doc == doc);
    found.map_or(vec![], |d| d.claims.iter().filter(|c| c.expires > now).cloned().collect())
}
/// The person ended this claim; do not show it until the next request lists them afresh.
pub(super) fn forget(doc: u64, tokens: &[u64]) {
    if let Some(d) = lock(&DESK).docs.iter_mut().find(|d| d.doc == doc) {
        d.claims.retain(|c| !tokens.contains(&c.token));
    }
}

static BELL: Mutex<u64> = Mutex::new(0);
static RUNG: Condvar = Condvar::new();
/// Something may have changed that a waiting request is waiting for.
pub(super) fn ring() {
    *lock(&BELL) += 1;
    RUNG.notify_all();
}
pub fn bell() -> u64 {
    *lock(&BELL)
}
/// Sleep until the bell rings after `seen`, or for `limit`.
pub fn wait(seen: u64, limit: Duration) {
    let bell = lock(&BELL);
    let _ = RUNG.wait_timeout_while(bell, limit, |b| *b == seen);
}

pub enum Answer {
    Reply(Vec<u8>),
    /// It waits for a change. Ask again when the bell rings, or after this long.
    Later(Duration),
}

/// Answer one `kiapi.common.ApiRequest` that first came `waited` ago. Blocks; never call it on the
/// UI thread.
pub fn answer(request: &[u8], waited: Duration) -> Result<Answer, String> {
    answer_from(request, waited, || None)
}

/// What the person asks for with a button here and the server does, such as routing the plan. The
/// edits are the person's own. Gives the answer's message. Blocks as `answer` does.
pub(crate) fn person_call(kind: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let a = library()?;
    let start = Instant::now();
    loop {
        let seen = bell();
        let turn = take(false);
        let answer = if prepare(a, false)? {
            let (server, person) = {
                let desk = lock(&DESK);
                (desk.server, desk.person.clone())
            };
            dispatch(a, server, &call(&person, kind, body), start.elapsed())?.map(|answer| (answer, person))
        } else {
            None
        };
        drop(turn);
        match answer {
            Some((Answer::Reply(bytes), person)) => {
                ring();
                return message(&bytes).map_err(|e| e.replace(&person, "the person"));
            }
            Some((Answer::Later(limit), _)) => wait(seen, limit),
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}
fn message(reply: &[u8]) -> Result<Vec<u8>, String> {
    match part(reply, 3) {
        Some(any) => Ok(part(any, 2).unwrap_or_default().to_vec()),
        None => {
            let why = part(reply, 2).and_then(|status| texts(status, 2).pop());
            Err(why.unwrap_or_else(|| "The engine gave no answer".into()))
        }
    }
}
/// Names an open board, as KiCad's API does.
pub(crate) fn board_spec(path: &Path) -> Vec<u8> {
    let path = canonical_path(path).unwrap_or_else(|_| strip_verbatim_prefix(path.to_owned()));
    let of = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let dir = of(path.parent().map(Path::as_os_str));
    // DOCTYPE_PCB, the file and its project's folder.
    [vec![8, 3], field(4, of(path.file_name()).as_bytes()), field(5, &field(2, dir.as_bytes()))].concat()
}

// The authenticated hub also multiplexes agents. Only the exact person
// alias on its registered connection gets the private desk identity.
fn person_request(request: &[u8], pid: u32, person: &str) -> Option<Vec<u8>> {
    let header = part(request, 1)?;
    if part(header, 2)? != format!("person:backplane-{pid}").as_bytes() {
        return None;
    }
    let rpc = kind(request)?;
    let any = part(request, 2)?;
    if matches!(
        rpc,
        "kiapi.backplane.v2.ClaimRegion" | "kiapi.backplane.v2.ClaimItems"
    ) {
        let args: Value = serde_json::from_slice(part(part(any, 2)?, 1)?).ok()?;
        if args["is_human"] != true || !Path::new(args["doc_id"].as_str()?).is_absolute() {
            return None;
        }
    }
    // SetAgentActivity records the client name as a public activity label.
    if rpc == "kiapi.backplane.coedit.SetAgentActivity" {
        return Some(request.to_vec());
    }
    let mut h = field(2, person.as_bytes());
    if let Some(token) = part(header, 1) {
        h.extend(field(1, token));
    }
    Some([field(1, &h), field(2, any)].concat())
}

pub(crate) fn rejected(reason: &str) -> Answer {
    let mut status = vec![8, 3]; // ApiStatusCode.AS_BAD_REQUEST
    status.extend(field(2, reason.as_bytes()));
    Answer::Reply(field(2, &status))
}

pub(crate) fn answer_from(
    request: &[u8],
    waited: Duration,
    active_hub: impl Fn() -> Option<u32>,
) -> Result<Answer, String> {
    let client = part(request, 1)
        .and_then(|h| part(h, 2))
        .and_then(|b| std::str::from_utf8(b).ok())
        .filter(|s| !s.is_empty())
        .unwrap_or("agent");
    let human = client.starts_with("person:backplane-");
    let a = library()?;
    // A preview works on what it carries and may take long, so it takes no turn.
    let apart = kind(request).is_some_and(|k| k.starts_with("kiapi.backplane.v2.Run"));
    loop {
        let turn = (!apart).then(|| take(false));
        let done = match prepare(a, apart) {
            Ok(true) => {
                let server = {
                    let desk = lock(&DESK);
                    if client == desk.person {
                        return Ok(rejected("Reserved editor client"));
                    }
                    desk.server
                };
                if human {
                    let person = lock(&DESK).person.clone();
                    let Some(translated) =
                        active_hub().and_then(|pid| person_request(request, pid, &person))
                    else {
                        return Ok(rejected("Human requests require the registered local hub"));
                    };
                    let result = dispatch(a, server, &translated, waited)?;
                    // Some v1 and v2 errors echo the client name. Never publish it.
                    if let Some(Answer::Reply(bytes)) = &result {
                        if part(bytes, 2).is_some_and(|status| {
                            status.windows(person.len()).any(|w| w == person.as_bytes())
                        }) {
                            return Ok(rejected("Invalid human transaction or actor"));
                        }
                    }
                    result
                } else {
                    dispatch(a, server, request, waited)?
                }
            }
            Ok(false) => None,
            Err(e) => return Err(e),
        };
        if let Some(answer) = done {
            if !apart {
                if kind(request) == Some("kiapi.common.commands.SaveDocument")
                    && matches!(answer, Answer::Reply(_))
                {
                    remember_api_saves(a);
                }
                if matches!(kind(request), Some("kiapi.backplane.v2.SetReviewFocus" | "kiapi.backplane.v2.ClearReviewFocus"))
                    && let Answer::Reply(bytes) = &answer
                    && let Ok(state) = review_reply(bytes)
                    && state["ok"] == true
                    && let Some(path) = state["doc_id"].as_str()
                    && let Some(d) = lock(&DESK).docs.iter_mut().find(|d| d.path == Path::new(path))
                {
                    // This runs inside the turn. Two concurrent callers cannot
                    // install an older revision over a newer one.
                    d.pending_review = Some(state);
                }
                list_claims(a, client);
            }
            drop(turn);
            if matches!(answer, Answer::Reply(_)) {
                ring();
            }
            return Ok(answer);
        }
        // Another client's preview has the server. The person must not wait for it.
        drop(turn);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Start the server and attach what is open. False when the server is busy. The desk is free while
/// Blood works, so the UI can always ask about a document.
fn prepare(a: Api, apart: bool) -> Result<bool, String> {
    let (server, closed) = {
        let mut desk = lock(&DESK);
        if desk.server == 0 {
            let name = format!("person-{}", crate::editors::library::uuid().text());
            let mut server = 0;
            status("start agent server", unsafe { a.kb_ipc_new(name.as_ptr(), name.len(), &mut server) })?;
            (desk.server, desk.person) = (server, name);
        }
        (desk.server, desk.closed.clone())
    };
    let detach = |doc| {
        let done = unsafe { a.kb_ipc_detach(server, doc) } != KB_E_BUSY;
        if done {
            lock(&DESK).closed.retain(|d| *d != doc);
        }
        done
    };
    if !closed.into_iter().all(detach) {
        return Ok(false);
    }
    if apart {
        return Ok(true);
    }
    let docs: Vec<u64> = lock(&DESK).docs.iter().map(|d| d.doc).collect();
    for doc in docs {
        let (path, attach) = {
            let desk = lock(&DESK);
            let Some(d) = desk.docs.iter().find(|d| d.doc == doc) else { continue };
            let attach = matches!(d.state, State::Waiting);
            // When the same file is being opened again, the old one goes first.
            let twin = desk.docs.iter().any(|o| o.path == d.path && matches!(o.state, State::Attached));
            if (attach && twin) || !(attach || d.compare && matches!(d.state, State::Attached)) {
                continue;
            }
            (d.path.clone(), attach)
        };
        if attach {
            let Some(name) = path.to_str() else { continue };
            let code = unsafe { a.kb_ipc_attach(server, doc, name.as_ptr(), name.len()) };
            if code == KB_E_BUSY {
                return Ok(false);
            }
            if let Err(e) = status("attach", code) {
                eprintln!("{name} is not served to agents: {e}");
                continue;
            }
            let mut desk = lock(&DESK);
            let Some(d) = desk.docs.iter_mut().find(|d| d.doc == doc) else {
                desk.closed.push(doc);
                continue;
            };
            d.state = State::Attached;
        }
        // The server notes the file's size and time when it attaches, and when it next sees a
        // document that was saved here. Compare after that with what was really read or written.
        if dispatch(a, server, &call("", "kiapi.common.commands.Ping", &[]), Duration::ZERO)?.is_none() {
            return Ok(false);
        }
        let now = Stamp::of(&path);
        let mut desk = lock(&DESK);
        let Some(d) = desk.docs.iter_mut().find(|d| d.doc == doc) else { continue };
        d.compare = false;
        if now.is_none() || now != d.stamp {
            d.state = State::Changed;
            d.claims.clear();
            desk.closed.push(doc);
            drop(desk);
            if !detach(doc) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `None` when the server is busy.
fn dispatch(a: Api, server: u64, request: &[u8], waited: Duration) -> Result<Option<Answer>, String> {
    let (mut reply, mut len, mut retry) = (0, 0, 0);
    let waited = waited.as_millis() as u64;
    let code = unsafe {
        a.kb_ipc_dispatch(server, request.as_ptr(), request.len(), waited, &mut reply, &mut len, &mut retry)
    };
    if code == KB_E_BUSY {
        return Ok(None);
    }
    status("agent request", code)?;
    if retry > 0 {
        return Ok(Some(Answer::Later(Duration::from_millis(retry))));
    }
    // Another request may have the server for a moment; the reply waits.
    loop {
        let mut busy = false;
        let bytes = read(len, |p, n, r| unsafe {
            let code = a.kb_ipc_reply(server, reply, p, n, r);
            busy = code == KB_E_BUSY;
            code
        });
        if !busy {
            return bytes.map(|b| Some(Answer::Reply(b)));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// A separate, bounded view of the agents' notices. Never consume GetNotices.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct MergeNotice {
    pub actor: String,
    pub kind: String,
    pub item: String,
    pub revision: u64,
}

impl super::Document {
    pub(crate) fn merge_history(&self) -> Vec<MergeNotice> {
        let handle = self.engine.handle();
        lock(&DESK).docs.iter().find(|d| d.doc == handle)
            .map(|d| d.merges.clone()).unwrap_or_default()
    }
}

fn record(history: &mut Vec<MergeNotice>, notices: Vec<MergeNotice>) {
    let skip = notices.len().saturating_sub(64);
    for notice in notices.into_iter().skip(skip) {
        if !history.contains(&notice) {
            history.push(notice);
        }
    }
    history.drain(..history.len().saturating_sub(64));
}

fn list_claims(a: Api, client: &str) {
    let (server, person, docs) = {
        let desk = lock(&DESK);
        let docs: Vec<_> = desk.docs.iter().filter(|d| matches!(d.state, State::Attached)).map(|d| (d.doc, d.path.clone())).collect();
        (desk.server, desk.person.clone(), docs)
    };
    for (doc, path) in docs {
        // Read before replying, even if the agent will immediately clear its queue.
        // A different client may have released the hold on an earlier edit.
        let mut actors = vec![client.to_owned()];
        if let Some(d) = lock(&DESK).docs.iter().find(|d| d.doc == doc) {
            for (i, n) in d.merges.iter().enumerate() {
                if n.kind == "deferred" && !actors.contains(&n.actor)
                    && !d.merges[i+1..].iter().any(|m| m.actor == n.actor && m.item == n.item) {
                    actors.push(n.actor.clone());
                }
            }
        }
        for actor in actors {
            let Ok(raw) = read(0, |p, n, r| unsafe {
                a.kb_notices(doc, actor.as_ptr(), actor.len(), 0, p, n, r)
            }) else { continue };
            let Ok(rows) = serde_json::from_slice::<Vec<MergeNotice>>(&raw) else { continue };
            if !rows.is_empty() {
                if let Some(d) = lock(&DESK).docs.iter_mut().find(|d| d.doc == doc) {
                    record(&mut d.merges, rows);
                }
            }
        }
        let input = json!({ "doc_id": path }).to_string();
        let request = call(&person, "kiapi.backplane.v2.ListClaims", &field(1, input.as_bytes()));
        let Ok(Some(Answer::Reply(reply))) = dispatch(a, server, &request, Duration::ZERO) else { continue };
        let Some(claims) = read_claims(&reply) else { continue };
        if let Some(d) = lock(&DESK).docs.iter_mut().find(|d| d.doc == doc) {
            d.claims = claims;
        }
    }
}

fn read_claims(reply: &[u8]) -> Option<Vec<Claim>> {
    let body = part(part(reply, 3)?, 2)?;
    let value: Value = serde_json::from_slice(part(body, 1)?).ok()?;
    let now = Instant::now();
    let claim = |c: &Value| {
        let area = |r: &Value| {
            let at = |k: &str| r[k].as_i64().map(mm);
            Some([at("x1")?, at("y1")?, at("x2")?, at("y2")?])
        };
        Some(Claim {
            token: c["token"].as_u64()?,
            actor: c["actor_id"].as_str()?.to_owned(),
            human: c["human"].as_bool()?,
            uuids: c["uuids"].as_array()?.iter().filter_map(|u| u.as_str().map(str::to_owned)).collect(),
            areas: c["regions"].as_array()?.iter().filter_map(area).collect(),
            expires: now + Duration::from_millis(c["expires_in_ms"].as_u64()?),
        })
    };
    value["claims"].as_array()?.iter().map(claim).collect()
}

// Just enough protobuf to name a request and read a JSON answer.

fn varint(mut n: u64, out: &mut Vec<u8>) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
pub(crate) fn field(number: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    varint(number << 3 | 2, &mut out);
    varint(data.len() as u64, &mut out);
    out.extend_from_slice(data);
    out
}
fn call(client: &str, kind: &str, body: &[u8]) -> Vec<u8> {
    let any = [field(1, format!("type.googleapis.com/{kind}").as_bytes()), field(2, body)].concat();
    [field(1, &field(2, client.as_bytes())), field(2, &any)].concat()
}
/// The last number with this field number, 0 when there is none.
pub(crate) fn number(b: &[u8], number: u64) -> u64 {
    let mut found = 0;
    each(b, |n, value, _| if n == number { found = value });
    found
}
/// All texts with this field number.
pub(crate) fn texts(b: &[u8], number: u64) -> Vec<String> {
    let mut found = vec![];
    each(b, |n, _, data| if n == number { found.extend(data.map(|d| String::from_utf8_lossy(d).into_owned())) });
    found
}
/// Every field until the first that cannot be read: its number, then its value or its bytes.
fn each<'a>(mut b: &'a [u8], mut see: impl FnMut(u64, u64, Option<&'a [u8]>)) {
    fn int(b: &mut &[u8]) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let (&c, rest) = b.split_first()?;
            *b = rest;
            n |= u64::from(c & 127) << shift;
            if c < 128 {
                return Some(n);
            }
        }
        None
    }
    while !b.is_empty() {
        let Some(key) = int(&mut b) else { return };
        let len = match key & 7 {
            0 => {
                let Some(value) = int(&mut b) else { return };
                see(key >> 3, value, None);
                continue;
            }
            1 => 8,
            2 => match int(&mut b).and_then(|n| usize::try_from(n).ok()) {
                Some(n) => n,
                None => return,
            },
            5 => 4,
            _ => return,
        };
        let Some((data, rest)) = b.split_at_checked(len) else { return };
        b = rest;
        if key & 7 == 2 {
            see(key >> 3, 0, Some(data));
        }
    }
}
/// The last length-delimited field with this number.
pub(crate) fn part(mut b: &[u8], number: u64) -> Option<&[u8]> {
    fn int(b: &mut &[u8]) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let (&c, rest) = b.split_first()?;
            *b = rest;
            n |= u64::from(c & 127) << shift;
            if c < 128 {
                return Some(n);
            }
        }
        None
    }
    let mut found = None;
    while !b.is_empty() {
        let key = int(&mut b)?;
        let len = match key & 7 {
            0 => {
                int(&mut b)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(int(&mut b)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (data, rest) = b.split_at_checked(len)?;
        b = rest;
        if key == number << 3 | 2 {
            found = Some(data);
        }
    }
    found
}
pub(crate) fn kind(request: &[u8]) -> Option<&str> {
    let url = std::str::from_utf8(part(part(request, 2)?, 1)?).ok()?;
    Some(url.rsplit('/').next().unwrap_or(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the actual attached desktop server, including sheets it
    // discovers itself. No live project is used as a save destination.
    #[test]
    #[ignore = "isolated process with KB_TEST_QPP_DIR and real Blood library"]
    fn schematic_commit_covers_child_sheet() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = PathBuf::from(std::env::var_os("KB_TEST_QPP_DIR").unwrap());
        for file in std::fs::read_dir(dir).unwrap() {
            let file = file.unwrap();
            if file.path().extension().is_some_and(|e| e == "kicad_sch") {
                std::fs::copy(file.path(), tmp.path().join(file.file_name())).unwrap();
            }
        }
        let root = tmp.path().join("quad_power_profiler.kicad_sch");
        let power = tmp.path().join("power.kicad_sch");
        let before = std::fs::read(&power).unwrap();
        let _root = crate::engine::Document::open(&root).unwrap();
        let _child = std::env::var_os("KB_ATTACH_CHILD")
            .map(|_| crate::engine::Document::open(&power).unwrap());
        let rpc = |name: &str, body: &[u8]| {
            let req = call("agent:hierarchy", &format!("kiapi.common.commands.{name}"), body);
            let Answer::Reply(reply) = answer(&req, Duration::ZERO).unwrap() else { panic!("busy") };
            assert!(part(&reply, 2).unwrap().starts_with(&[8, 1]), "{name}: {:?}", String::from_utf8_lossy(&reply));
            part(&reply, 3).and_then(|r| part(r, 2)).unwrap_or_default().to_vec()
        };
        let root_doc = field(1, &[8, 1]);
        let header = field(1, &root_doc);
        let child = [vec![8, 1], field(3, &field(2, b"power.kicad_sch"))].concat();
        let child_header = field(1, &field(1, &child));
        let marker = b"DESKTOP_COMMIT_CHILD";
        for action in [2, 1] {
            let tx = rpc("BeginCommit", &header);
            assert!(_root.served());
            if let Some(child) = &_child {
                assert!(child.served());
            }
            let query = [child_header.clone(), vec![16, 35]].concat();
            let items = rpc("GetItems", &query);
            let any = part(&items, 3).unwrap();
            let symbol = part(any, 2).unwrap();
            let mut changed = field(1, part(symbol, 1).unwrap());
            changed.extend(field(2, part(symbol, 2).unwrap()));
            changed.extend(field(3, part(symbol, 3).unwrap()));
            changed.extend(field(8, &field(3, &field(5, marker))));
            let item = [field(1, part(any, 1).unwrap()), field(2, &changed)].concat();
            rpc("UpdateItems", &[child_header.clone(), field(2, &item)].concat());
            let end = [field(1, part(&tx, 1).unwrap()), vec![16, action], field(4, &root_doc)].concat();
            rpc("EndCommit", &end);
            rpc("SaveDocument", &root_doc);
            let saved = std::fs::read(&power).unwrap();
            if action == 2 {
                assert!(before == saved, "CMA_DROP leaked a child edit into SaveDocument");
            } else {
                assert!(saved.windows(marker.len()).any(|v| v == marker), "missing child edit");
            }
        }
    }

    #[test]
    #[ignore = "isolated KiCad API server, KB_TEST_BOARD with footprints or symbols and real Blood library"]
    fn api_save_then_external_rewrite() {
        use crate::engine::{Document, Edit};
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let source = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
        let path = tmp.path().join(source.file_name().unwrap());
        let (item_kind, doc_kind) = if path.extension().unwrap() == "kicad_sch" {
            ("symbol", 1)
        } else {
            ("footprint", 3)
        };
        fs::copy(&source, &path).unwrap();
        let mut doc = Document::open(&path).unwrap();
        let item = doc.scene().unwrap().items().iter()
            .find(|i| doc.kind(i.id).is_ok_and(|(k, locked)| k == item_kind && !locked))
            .unwrap().id;
        let movement = Edit::Move { ids: vec![item], delta: [0.25, 0.] };
        doc.apply(&movement).unwrap();
        let req = call("agent:save", "kiapi.common.commands.SaveDocument", &field(1, &[8, doc_kind]));
        assert!(matches!(answer(&req, Duration::ZERO).unwrap(), Answer::Reply(_)));
        assert_eq!(fs::read(&path).unwrap(), doc.text().unwrap().as_bytes());
        assert!(!doc.written_elsewhere());
        doc.apply(&movement).unwrap();
        doc.save().unwrap();
        doc.apply(&movement).unwrap();
        let replacement = tmp.path().join("replacement");
        fs::copy(&source, &replacement).unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(replacement, &path).unwrap();
        assert!(doc.written_elsewhere());
        assert!(doc.save().unwrap_err().contains("Save As"));
        assert!(doc.dirty());
        assert_eq!(fs::read(&source).unwrap(), fs::read(&path).unwrap());
        let copy = tmp.path().join("recovered").with_extension(path.extension().unwrap());
        doc.save_as(&copy).unwrap();
        assert_eq!(fs::read(copy).unwrap(), doc.text().unwrap().as_bytes());
        assert!(!doc.dirty());
    }

    #[test]
    fn notice_history_survives_repeated_reads_and_is_bounded() {
        let mut history = vec![];
        let row = |revision| MergeNotice { actor: "agent".into(), kind: "deferred".into(), item: "a".into(), revision };
        record(&mut history, vec![row(0), row(0)]);
        assert_eq!(history.len(), 1);
        record(&mut history, (1..=100).map(row).collect());
        assert_eq!(history.len(), 64);
        assert_eq!(history.last(), Some(&row(100)));
    }

    #[test]
    fn requests_are_named_and_answers_read() {
        let request = call("agent:a", "kiapi.backplane.v2.RunSketchRoute", &field(1, b"{}"));
        assert_eq!(kind(&request), Some("kiapi.backplane.v2.RunSketchRoute"));
        assert_eq!(kind(&request[..request.len() - 1]), None);
        assert_eq!(part(part(&request, 1).unwrap(), 2), Some(&b"agent:a"[..]));
        let long = "x".repeat(300);
        assert_eq!(part(&field(9, long.as_bytes()), 9), Some(long.as_bytes()));
        let json = r#"{"claims":[{"token":3,"actor_id":"a","human":false,"uuids":["u"],
            "regions":[{"x1":1000000,"y1":0,"x2":2000000,"y2":5000000,"layer_mask":1}],"expires_in_ms":50}]}"#;
        let reply = field(3, &field(2, &field(1, json.as_bytes())));
        let claims = read_claims(&reply).unwrap();
        assert_eq!((claims[0].token, claims[0].areas[0]), (3, [1., 0., 2., 5.]));
    }

    #[test]
    fn the_person_goes_before_waiting_agents_and_may_nest() {
        use std::sync::{Arc, mpsc};
        let order = Arc::new(Mutex::new(vec![]));
        let first = person();
        let nested = person();
        let (tx, rx) = mpsc::channel();
        let spawn = |who: &'static str| {
            let (order, tx) = (order.clone(), tx.clone());
            std::thread::spawn(move || {
                tx.send(()).unwrap();
                let _turn = take(who == "person");
                order.lock().unwrap().push(who);
            })
        };
        let agent = spawn("agent");
        rx.recv().unwrap();
        let other = spawn("person");
        // Other tests' people may be waiting as well.
        while !lock(&TURNS).people.contains(&other.thread().id()) {
            std::thread::yield_now();
        }
        drop(nested);
        assert!(order.lock().unwrap().is_empty());
        drop(first);
        agent.join().unwrap();
        other.join().unwrap();
        assert_eq!(*order.lock().unwrap(), ["person", "agent"]);
    }
}

/// KiCad v1 DeleteItems for one held board item. Only used in an isolated test process.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn test_delete_held(uuid: &str) {
    let board = field(1, &field(1, &[8, 3]));
    let item = field(2, &field(1, uuid.as_bytes()));
    let request = call("agent-layout", "kiapi.common.commands.DeleteItems", &[board, item].concat());
    let Answer::Reply(reply) = answer(&request, Duration::ZERO).unwrap() else {
        panic!("expected a deferred delete reply");
    };
    let body = part(part(&reply, 3).unwrap(), 2).unwrap();
    let row = part(body, 3).unwrap();
    assert!(row.ends_with(&[16, 100]), "expected IDS_DEFERRED: {reply:?}");
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod takeover_tests {
    use super::*;

    #[test]
    fn only_registered_person_alias_is_translated() {
        let args = field(1, br#"{"doc_id":"/board","is_human":true}"#);
        let client = "person:backplane-123";
        for rpc in [
            "kiapi.backplane.v2.ClaimRegion",
            "kiapi.backplane.v2.ClaimItems",
        ] {
            let request = call(client, rpc, &args);
            let trusted = person_request(&request, 123, "private").unwrap();
            assert_eq!(part(part(&trusted, 1).unwrap(), 2), Some(&b"private"[..]));
            assert!(person_request(&request, 124, "private").is_none());
            assert!(person_request(&call("agent:x", rpc, &args), 123, "private").is_none());
            let agent = field(1, br#"{"doc_id":"/board"}"#);
            assert!(person_request(&call(client, rpc, &agent), 123, "private").is_none());
        }
        for rpc in [
            "kiapi.common.commands.SaveDocument",
            "kiapi.common.commands.UpdateItems",
            "kiapi.backplane.v2.UndoActor",
            "kiapi.backplane.v2.RedoActor",
        ] {
            let request = call(client, rpc, &args);
            assert_eq!(
                person_request(&request, 123, "private").unwrap(),
                call("private", rpc, &args)
            );
            assert!(person_request(&request, 321, "private").is_none());
        }
    }

    #[test]
    #[ignore = "isolated process with KB_TEST_BOARD and Blood library"]
    fn registered_hub_preempts_over_nng() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixStream;
        let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
        let mut doc = crate::engine::Document::open(&path).unwrap();
        let original = doc.text().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("editor.sock");
        let bridge = crate::ipc::IpcBridge::start(Some(sock.clone())).unwrap();
        let connect = || {
            let mut stream = UnixStream::connect(&sock).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            stream.write_all(b"\0SP\0\0\x30\0\0").unwrap();
            let mut reply = [0; 8];
            stream.read_exact(&mut reply).unwrap();
            assert_eq!(&reply, b"\0SP\0\0\x31\0\0");
            stream
        };
        let claim = |stream: &mut UnixStream, client: &str, human: bool| {
            let input = json!({"doc_id":path,"is_human":human,
                "bbox_nm":{"x1":0,"y1":0,"x2":50000,"y2":50000}});
            let req = call(
                client,
                "kiapi.backplane.v2.ClaimRegion",
                &field(1, input.to_string().as_bytes()),
            );
            stream.write_all(&[1]).unwrap();
            stream
                .write_all(&((req.len() + 4) as u64).to_be_bytes())
                .unwrap();
            stream.write_all(&[128, 0, 0, 1]).unwrap();
            stream.write_all(&req).unwrap();
            let mut header = [0; 9];
            stream.read_exact(&mut header).unwrap();
            let n = u64::from_be_bytes(header[1..].try_into().unwrap()) as usize;
            let mut bytes = vec![0; n];
            stream.read_exact(&mut bytes).unwrap();
            let result = part(&bytes[4..], 3)
                .and_then(|any| part(any, 2))
                .and_then(|v| part(v, 1));
            result.map(|data| serde_json::from_slice::<Value>(data).unwrap())
        };
        let pid = std::process::id();
        let who = format!("person:backplane-{pid}");
        let mut untrusted = connect();
        let token = claim(&mut untrusted, "agent:test", false).unwrap()["token"].clone();
        assert!(token.is_number());
        let private = lock(&DESK).person.clone();
        assert!(claim(&mut untrusted, &private, true).is_none());
        bridge
            .in_process_client()
            .set_takeover_hub(Some(pid))
            .unwrap();
        assert!(claim(&mut untrusted, &who, true).is_none());
        let mut trusted = connect();
        assert!(claim(&mut trusted, "agent:test", true).is_none());
        crate::ipc::set_trusted_hub_pid(Some(pid));
        let result = claim(&mut trusted, &who, true).unwrap();
        assert_eq!(result["preempted"], json!([token]));
        assert!(doc.claims().iter().any(|c| c.human));
        crate::ipc::set_trusted_hub_pid(None);
        assert!(claim(&mut trusted, &who, true).is_none());
        assert!(claim(&mut trusted, &who, false).is_none());
        assert_eq!(doc.text().unwrap(), original);
    }
}

pub(crate) fn take_review(path: &Path) -> Option<Value> {
    let mut desk = lock(&DESK);
    if desk.docs.iter().all(|d| d.pending_review.is_none()) {
        return None;
    }
    let canonical = canonical_path(path).ok()?;
    desk.docs.iter_mut().find(|d| d.path == canonical)?.pending_review.take()
}

fn review_reply(bytes: &[u8]) -> Result<Value, String> {
    if let Some(json) = part(bytes, 3).and_then(|b| part(b, 2)).and_then(|b| part(b, 1)) {
        return serde_json::from_slice(json).map_err(|e| e.to_string());
    }
    Err(part(bytes, 2).and_then(|status| part(status, 2))
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .unwrap_or_else(|| "The engine did not return review state".into()))
}

/// Use the same revision, actor and subscription state as KiCad API clients.
/// As with answer(), call on a worker only.
pub(crate) fn review_state(cmd: &str, actor: &str, params: Value) -> Result<Value, String> {
    let request = call(actor, &format!("kiapi.backplane.v2.{cmd}"), &field(1, params.to_string().as_bytes()));
    let start = Instant::now();
    loop {
        let seen = bell();
        match answer(&request, start.elapsed())? {
            Answer::Reply(bytes) => return review_reply(&bytes),
            Answer::Later(limit) => wait(seen, limit),
        }
    }
}

#[test]
#[ignore = "isolated process with KB_TEST_BOARD and Blood library with review support"]
fn review_revision_and_pending_focus() {
    use crate::ipc::review::{SET,GET,CLEAR};
    let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let mut doc = crate::engine::Document::open(&path).unwrap();
    let original = doc.text().unwrap();
    let actor = "agent:review";
    let spec = json!({"nets":["GND*"],"refs":["U1"],"dim_others":0.18});
    let set = review_state(SET,actor,json!({"doc_id":"pcb","spec":spec,"if_revision":0})).unwrap();
    assert_eq!(set["revision"],1);
    assert_eq!(set["spec"],spec);
    assert_eq!(take_review(&path),Some(set.clone()));
    assert_eq!(review_state(GET,actor,json!({"doc_id":path})).unwrap(),set);
    assert_eq!(review_state(CLEAR,actor,json!({"if_revision":0})).unwrap()["ok"],false);
    assert!(take_review(&path).is_none());
    let cleared=review_state(CLEAR,actor,json!({"if_revision":1})).unwrap();
    assert_eq!(cleared["revision"],2);
    assert!(cleared["spec"].is_null());
    assert_eq!(take_review(&path),Some(cleared));
    assert_eq!(original,doc.text().unwrap());
    assert!(!doc.dirty());
}

#[test]
fn strip_verbatim_prefix_handles_drive_unc_and_plain_paths() {
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"\\?\C:\bp\proj\channel.kicad_sch")),
        PathBuf::from(r"C:\bp\proj\channel.kicad_sch")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\server\share\proj\board.kicad_pcb")),
        PathBuf::from(r"\\server\share\proj\board.kicad_pcb")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"\\?\unc\server\share\board.kicad_pcb")),
        PathBuf::from(r"\\server\share\board.kicad_pcb")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from("//?/C:/bp/proj/channel.kicad_sch")),
        PathBuf::from("C:/bp/proj/channel.kicad_sch")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from("/home/user/proj/channel.kicad_sch")),
        PathBuf::from("/home/user/proj/channel.kicad_sch")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"C:\bp\proj\channel.kicad_sch")),
        PathBuf::from(r"C:\bp\proj\channel.kicad_sch")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"\\?\C:\測試\board.kicad_pcb")),
        PathBuf::from(r"C:\測試\board.kicad_pcb")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from("//?/C:/測試/board.kicad_pcb")),
        PathBuf::from("C:/測試/board.kicad_pcb")
    );
    assert_eq!(
        strip_verbatim_prefix(PathBuf::from(r"\\?\Volume{01234567}\board.kicad_pcb")),
        PathBuf::from(r"\\?\Volume{01234567}\board.kicad_pcb")
    );
}
