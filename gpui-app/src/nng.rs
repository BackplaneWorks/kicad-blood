//! The KiCad API's socket framing: NNG request/reply, the reply side.
use crate::engine::agents::{self, Answer, field, kind, part};
use crate::ipc::{IpcClient, IpcCommand, IpcContext, review};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

mod action;
mod plan;

const MAX_FRAME: u64 = 1 << 30;

fn broken(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The next request as (header words to echo, payload), or `None` when the client is gone.
/// `idle` is asked whenever a read times out before a frame begins; false hangs up.
fn receive(
    from: &mut impl Read,
    idle: impl Fn() -> bool,
) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut head = [0u8; 9];
    loop {
        match from.read(&mut head[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if !idle() {
                    return Ok(None);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    from.read_exact(&mut head[1..])?;
    let size = u64::from_be_bytes(head[1..].try_into().expect("eight bytes"));
    if head[0] != 1 || !(4..=MAX_FRAME).contains(&size) {
        return Err(broken("not an NNG message"));
    }
    // Grows as bytes arrive: a large number alone reserves nothing.
    let mut body = Vec::new();
    if from.take(size).read_to_end(&mut body)? as u64 != size {
        return Ok(None);
    }
    // Words up to the one whose top bit is set, the request id. Devices prepend theirs.
    for at in (0..body.len().min(64)).step_by(4) {
        if body[at] >= 128 && at + 4 <= body.len() {
            let payload = body.split_off(at + 4);
            return Ok(Some((body, payload)));
        }
    }
    Err(broken("no request id"))
}

/// Serve one client until it hangs up or `stop` is set. `changed` is called after each answer.
pub fn converse(
    mut from: impl Read,
    mut to: impl Write,
    stop: &AtomicBool,
    changed: impl Fn(),
    peer: crate::ipc::takeover::Peer,
    client: IpcClient,
) -> io::Result<()> {
    let mut hello = [0u8; 8];
    from.read_exact(&mut hello)?;
    if hello != *b"\0SP\0\0\x30\0\0" {
        return Err(broken("not a request socket"));
    }
    to.write_all(b"\0SP\0\0\x31\0\0")?;
    let going = || !stop.load(Ordering::Relaxed);
    while let Some((id, request)) = receive(&mut from, going)? {
        let review_cmd = kind(&request)
            .and_then(|k| k.strip_prefix("kiapi.backplane.v2."))
            .filter(|k| *k == review::RENDER && wants_pane_png(&request));
        // Validate the original client/token through the engine before invoking
        // the pane. Leave all engine turns before waiting for the GPUI thread.
        let select = kind(&request) == Some(plan::SELECT);
        let run = kind(&request) == Some(action::RUN);
        let probe =
            (review_cmd.is_some() || select || run || kind(&request) == Some(plan::GET)).then(|| {
                let any = [
                    field(1, b"type.googleapis.com/kiapi.backplane.v2.ListDocuments"),
                    field(2, &field(1, b"{}")),
                ]
                .concat();
                [
                    field(1, part(&request, 1).unwrap_or_default()),
                    field(2, &any),
                ]
                .concat()
            });
        let came = Instant::now();
        let dispatch = |input: &[u8]| -> io::Result<Option<Vec<u8>>> {
            loop {
                let seen = agents::bell();
                match agents::answer_from(input, came.elapsed(), || peer.active_pid())
                    .map_err(io::Error::other)?
                {
                    Answer::Reply(bytes) => return Ok(Some(bytes)),
                    Answer::Later(limit) => agents::wait(seen, limit),
                }
                if !going() {
                    return Ok(None);
                }
            }
        };
        let Some(reply) = dispatch(probe.as_ref().unwrap_or(&request))? else {
            return Ok(());
        };
        let reply = if let Some(cmd) = review_cmd {
            review_answer(cmd, &request, reply, &client)
        } else {
            if kind(&request) == Some(plan::GET) && plan::documents(&reply).is_some() {
                let Some(real) = dispatch(&request)? else {
                    return Ok(());
                };
                plan::get(&request, &reply, real, &client)
            } else if select {
                plan::select(&request, reply, &client)
            } else if run {
                action::run(&request, reply, &client)
            } else {
                plan::capabilities(&request, reply)
            }
        };
        changed();
        let mut head = vec![1];
        head.extend(((id.len() + reply.len()) as u64).to_be_bytes());
        head.extend(id);
        to.write_all(&head)?;
        to.write_all(&reply)?;
        to.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(body: &[u8]) -> Vec<u8> {
        [&[1][..], &(body.len() as u64).to_be_bytes(), body].concat()
    }

    #[test]
    fn frames_keep_their_header_words_and_bad_ones_are_refused() {
        let read = |bytes: &[u8]| receive(&mut &bytes[..], || false);
        let routed = frame(b"\0\0\0\x05\x80\0\0\x01hi");
        assert_eq!(
            read(&routed).unwrap(),
            Some((b"\0\0\0\x05\x80\0\0\x01".to_vec(), b"hi".to_vec()))
        );
        assert_eq!(read(b"").unwrap(), None);
        assert_eq!(read(&routed[..12]).unwrap(), None);
        assert!(read(&frame(b"\0\0\0\x05hi")).is_err());
        assert!(read(&[2; 20]).is_err());
        let huge = [&[1][..], &u64::MAX.to_be_bytes()].concat();
        assert!(read(&huge).is_err());
    }
}

fn review_answer(cmd: &str, request: &[u8], probe: Vec<u8>, client: &IpcClient) -> Vec<u8> {
    let Some(body) = part(&probe, 3) else {
        return probe; // engine rejected the header or client
    };
    if !part(body, 1).is_some_and(|name| name.ends_with(b".ListDocumentsResponse")) {
        return probe;
    }
    let run = || -> Result<Value, String> {
        let any = part(request, 2).ok_or("Missing command")?;
        let input = match part(any, 2) {
            None | Some([]) => json!({}),
            Some(raw) => serde_json::from_slice(part(raw, 1).ok_or("Expected string json = 1")?)
                .map_err(|e| e.to_string())?,
        };
        if !input.is_object() {
            return Err("Expected a JSON object".into());
        }
        let doc_id = input.get("doc_id").and_then(Value::as_str).unwrap_or("");
        let list: Value = serde_json::from_slice(
            part(part(body, 2).ok_or("Missing documents")?, 1).ok_or("Missing document list")?,
        )
        .map_err(|e| e.to_string())?;
        let documents = list["documents"].as_array().ok_or("Missing documents")?;
        let mut found = documents.iter().filter(|d| {
            doc_id.is_empty()
                || d["kind"] == doc_id
                || d["doc_id"].as_str().is_some_and(|name| {
                    name == doc_id
                        || std::path::Path::new(name)
                            .file_name()
                            .is_some_and(|n| n == doc_id)
                })
        });
        let target = found.next().ok_or("No matching document is open")?;
        if found.next().is_some() {
            return Err("Name one open document in doc_id".into());
        }
        let document = Some(target["doc_id"].as_str().ok_or("Missing doc_id")?.into());
        let ctx = IpcContext {
            document,
            ..Default::default()
        };
        client.call_with(
            IpcCommand::from_wire(cmd, input)?,
            ctx,
            std::time::Duration::from_secs(30),
        )
    };
    let mut reply = field(1, part(&probe, 1).unwrap_or_default());
    match run() {
        Ok(value) => {
            reply.extend(field(2, part(&probe, 2).unwrap_or_default()));
            let url = format!("type.googleapis.com/kiapi.backplane.v2.{cmd}Response");
            let any = [
                field(1, url.as_bytes()),
                field(2, &field(1, value.to_string().as_bytes())),
            ]
            .concat();
            reply.extend(field(3, &any));
        }
        Err(e) => {
            if let Answer::Reply(status) = agents::rejected(&e) {
                reply.extend(status);
            }
        }
    }
    reply
}

#[test]
fn review_keeps_session_and_routes_the_requested_document() {
    let bridge = crate::ipc::IpcBridge::in_process();
    let client = bridge.in_process_client();
    let (tx, rx) = std::sync::mpsc::channel();
    bridge.set_waker(std::sync::Arc::new(move || tx.send(()).unwrap()));
    let documents = br#"{"documents":[{"kind":"pcb","doc_id":"one.kicad_pcb"},{"kind":"sch","doc_id":"one.kicad_sch"}]}"#;
    let envelope = [
        field(1, b"token"),
        field(2, &[8, 1]),
        field(
            3,
            &[
                field(
                    1,
                    b"type.googleapis.com/kiapi.backplane.v2.ListDocumentsResponse",
                ),
                field(2, &field(1, documents)),
            ]
            .concat(),
        ),
    ]
    .concat();
    let request = |params: &[u8]| field(2, &field(2, &field(1, params)));
    let denied = review_answer(review::RENDER, &request(b"{}"), envelope.clone(), &client);
    assert_eq!(part(&denied, 3), None);
    assert_eq!(part(&denied, 1), Some(b"token".as_slice()));
    let failed = field(2, &[8, 3]);
    assert_eq!(
        review_answer(review::RENDER, &[], failed.clone(), &client),
        failed
    );
    let sent = std::thread::spawn(move || {
        review_answer(
            review::RENDER,
            &request(br#"{"doc_id":"sch","nets":["GND"]}"#),
            envelope,
            &client,
        )
    });
    rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    let env = bridge.drain_requests().pop().unwrap();
    assert_eq!(env.document.as_deref(), Some("one.kicad_sch"));
    assert!(
        matches!(&env.command,IpcCommand::Raw{cmd,params} if cmd==review::RENDER && params["nets"][0]=="GND")
    );
    env.reply_ok(json!({"active":true}));
    let reply = sent.join().unwrap();
    assert_eq!(part(&reply, 1), Some(b"token".as_slice()));
    let any = part(&reply, 3).unwrap();
    assert!(
        part(any, 1)
            .unwrap()
            .ends_with(b".RenderReviewViewResponse")
    );
    assert_eq!(
        part(part(any, 2).unwrap(), 1),
        Some(br#"{"active":true}"#.as_slice())
    );
}

// The v2 protocol defaults to SVG, which the engine renders from the live
// document. Explicit PNG requests include the GPUI decorations and camera.
fn wants_pane_png(request: &[u8]) -> bool {
    let Some(input) = part(request, 2)
        .and_then(|any| part(any, 2))
        .and_then(|msg| part(msg, 1))
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
    else {
        return false;
    };
    input
        .get("format")
        .or_else(|| input["spec"].get("format"))
        .is_some_and(|v| v == "png")
}
