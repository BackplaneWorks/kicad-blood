//! The KiCad API's socket framing: NNG request/reply, the reply side.
use crate::engine::agents::{self, Answer};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const MAX_FRAME: u64 = 1 << 30;

fn broken(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The next request as (header words to echo, payload), or `None` when the client is gone.
/// `idle` is asked whenever a read times out before a frame begins; false hangs up.
fn receive(from: &mut impl Read, idle: impl Fn() -> bool) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut head = [0u8; 9];
    loop {
        match from.read(&mut head[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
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
) -> io::Result<()> {
    let mut hello = [0u8; 8];
    from.read_exact(&mut hello)?;
    if hello != *b"\0SP\0\0\x30\0\0" {
        return Err(broken("not a request socket"));
    }
    to.write_all(b"\0SP\0\0\x31\0\0")?;
    let going = || !stop.load(Ordering::Relaxed);
    while let Some((id, request)) = receive(&mut from, going)? {
        let came = Instant::now();
        let reply = loop {
            let seen = agents::bell();
            match agents::answer_from(&request, came.elapsed(), || peer.active_pid()).map_err(io::Error::other)? {
                Answer::Reply(bytes) => break bytes,
                Answer::Later(limit) => agents::wait(seen, limit),
            }
            if !going() {
                return Ok(());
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
        assert_eq!(read(&routed).unwrap(), Some((b"\0\0\0\x05\x80\0\0\x01".to_vec(), b"hi".to_vec())));
        assert_eq!(read(b"").unwrap(), None);
        assert_eq!(read(&routed[..12]).unwrap(), None);
        assert!(read(&frame(b"\0\0\0\x05hi")).is_err());
        assert!(read(&[2; 20]).is_err());
        let huge = [&[1][..], &u64::MAX.to_be_bytes()].concat();
        assert!(read(&huge).is_err());
    }
}
