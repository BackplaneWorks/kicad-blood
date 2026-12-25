//! KiCad's `RunAction`: the bytes. Which editor it means and what it does is
//! `editors::pane::actions`.
use super::*;
use std::time::Duration;

pub(super) const RUN: &str = "kiapi.common.commands.RunAction";

fn parse(request: &[u8]) -> Option<(String, u64)> {
    let raw = part(part(request, 2)?, 2).unwrap_or_default();
    let (mut action, mut frame) = (Some(String::new()), 0);
    plan::fields(raw, |key, value, data| match key {
        10 => action = String::from_utf8(data.to_vec()).ok(),
        800 => frame = value,
        _ => {}
    })?;
    Some((action?, frame))
}

/// `probe` is the engine's answer to a harmless question by the same client: its refusal stands.
pub(super) fn run(request: &[u8], probe: Vec<u8>, client: &IpcClient) -> Vec<u8> {
    if plan::documents(&probe).is_none() {
        return probe;
    }
    let refuse = |status: u8, why: &str| {
        let mut error = vec![8, status];
        if !why.is_empty() {
            error.extend(field(2, why.as_bytes()));
        }
        [field(1, part(&probe, 1).unwrap_or_default()), field(2, &error)].concat()
    };
    let Some((action, frame)) = parse(request) else {
        return refuse(3, "Malformed RunAction");
    };
    let raw = IpcCommand::Raw {
        cmd: "action.run".into(),
        params: json!({"action": action, "frame": frame}),
    };
    match client.call_with(raw, IpcContext::default(), Duration::from_secs(10)) {
        Ok(answer) => match answer["status"].as_u64() {
            Some(0) => plan::response(&probe, "kiapi.common.commands.RunActionResponse", &[8, 1]),
            Some(status) => refuse(status as u8, answer["error"].as_str().unwrap_or_default()),
            None => refuse(3, "No answer from the editor"),
        },
        Err(why) => refuse(3, &why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_goes_to_the_editor_and_its_refusal_comes_back() {
        let bridge = crate::ipc::IpcBridge::in_process();
        let client = bridge.in_process_client();
        let (tx, rx) = std::sync::mpsc::channel();
        bridge.set_waker(std::sync::Arc::new(move || tx.send(()).unwrap()));
        let head = [field(1, b"token"), field(2, &[8, 1])].concat();
        let probe = plan::response(&head, "kiapi.backplane.v2.ListDocumentsResponse", &field(1, b"{}"));
        let ask = |data: &[u8]| field(2, &[field(1, RUN.as_bytes()), field(2, data)].concat());
        // Frame is field 100, a varint.
        let undo = ask(&[field(1, b"common.Interactive.undo"), vec![0xa0, 6, 3]].concat());
        // Whom the engine turns away never reaches the editor.
        let denied = field(2, &[8, 6]);
        assert_eq!(run(&undo, denied.clone(), &client), denied);
        assert_eq!(part(&run(&ask(&[10, 200]), probe.clone(), &client), 2).unwrap()[..2], [8, 3]);
        let job = std::thread::spawn(move || {
            let done = run(&undo, probe.clone(), &client);
            assert_eq!(part(&done, 1).unwrap(), b"token");
            let any = part(&done, 3).unwrap();
            assert!(part(any, 1).unwrap().ends_with(b"/kiapi.common.commands.RunActionResponse"));
            assert_eq!(part(any, 2).unwrap(), [8, 1]);
            let busy = run(&undo, probe.clone(), &client);
            assert_eq!(part(&busy, 2).unwrap(), [vec![8, 7], field(2, b"busy")].concat());
            assert_eq!(part(&run(&undo, probe, &client), 2).unwrap(), [8, 5]);
        });
        for reply in [json!({"status": 0}), json!({"status": 7, "error": "busy"}), json!({"status": 5, "error": ""})] {
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let env = bridge.drain_requests().pop().unwrap();
            let IpcCommand::Raw { cmd, params } = &env.command else { panic!() };
            assert_eq!(cmd, "action.run");
            assert_eq!(params, &json!({"action": "common.Interactive.undo", "frame": 3}));
            env.reply_ok(reply);
        }
        job.join().unwrap();
    }
}
