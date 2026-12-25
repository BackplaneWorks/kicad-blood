//! The engine owns plan data. Only the pane knows the selection and view mode.
use super::*;
use std::{path::Path, time::Duration};

pub(super) const SELECT: &str = "kiapi.backplane.plan.SelectPlanItems";
pub(super) const GET: &str = "kiapi.backplane.plan.GetPlan";

fn payload<'a>(reply: &'a [u8], expected: &str) -> Option<&'a [u8]> {
    let body = part(reply, 3)?;
    let url = std::str::from_utf8(part(body, 1)?).ok()?;
    (url.rsplit('/').next()? == expected).then(|| part(body, 2).unwrap_or_default())
}

pub(super) fn documents(reply: &[u8]) -> Option<&[u8]> {
    part(
        payload(reply, "kiapi.backplane.v2.ListDocumentsResponse")?,
        1,
    )
}

pub(super) fn response(reply: &[u8], name: &str, data: &[u8]) -> Vec<u8> {
    let url = format!("type.googleapis.com/{name}");
    let any = [field(1, url.as_bytes()), field(2, data)].concat();
    [
        field(1, part(reply, 1).unwrap_or_default()),
        field(2, part(reply, 2).unwrap_or_default()),
        field(3, &any),
    ]
    .concat()
}

pub(super) fn capabilities(request: &[u8], reply: Vec<u8>) -> Vec<u8> {
    const NAME: &str = "kiapi.backplane.GetCapabilitiesResponse";
    if kind(request) == Some("kiapi.backplane.GetCapabilities")
        && let Some(body) = payload(&reply, NAME)
    {
        // Capabilities describe the GUI, while commands depend on open documents.
        let mut said = vec![];
        if fields(body, |key, _, data| said.push((key, data.to_vec()))).is_none() {
            return reply;
        }
        let has = |n: u64, name: &str| said.iter().any(|(k, d)| *k == (n << 3 | 2) && d == name.as_bytes());
        let mut data = body.to_vec();
        for (n, name, wanted) in [
            (5, "plan-select", true),
            (5, "runaction-frame", true),
            (5, "comment-key-63", true),
            (6, SELECT, has(6, GET)),
            (6, action::RUN, true),
        ] {
            if wanted && !has(n, name) {
                data.extend(field(n, name.as_bytes()));
            }
        }
        if data.len() != body.len() {
            return response(&reply, NAME, &data);
        }
    }
    reply
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        if shift == 63 && b > 1 {
            return None;
        }
        value |= u64::from(b & 127) << shift;
        if b < 128 {
            return Some(value);
        }
    }
    None
}

// Unlike part(), retain every occurrence of a repeated field.
pub(super) fn fields(mut bytes: &[u8], mut visit: impl FnMut(u64, u64, &[u8])) -> Option<()> {
    while !bytes.is_empty() {
        let key = varint(&mut bytes)?;
        if key < 8 {
            return None;
        }
        let size = match key & 7 {
            0 => {
                visit(key, varint(&mut bytes)?, &[]);
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut bytes)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (data, rest) = bytes.split_at_checked(size)?;
        bytes = rest;
        visit(key, 0, data);
    }
    Some(())
}

fn pane(request: &[u8], list: &[u8], client: &IpcClient, select: bool) -> Result<Value, String> {
    let raw = part(part(request, 2).ok_or("Missing command")?, 2).unwrap_or_default();
    let mut ids = vec![];
    let mut zoom = false;
    fields(raw, |k, v, b| match k {
        18 => ids.push(std::str::from_utf8(b).map(str::to_owned)),
        24 => zoom = v != 0,
        _ => {}
    })
    .ok_or("Malformed plan command")?;
    let ids = ids
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Invalid plan item id")?;
    let spec = part(raw, 1).unwrap_or_default();
    let mut ty = 0;
    fields(spec, |k, v, _| {
        if k == 8 {
            ty = v
        }
    })
    .ok_or("Invalid board specifier")?;
    if !spec.is_empty() && ty != 3 {
        return Err("Expected a PCB".into());
    }
    let project = part(spec, 5).unwrap_or_default();
    let text = |b| std::str::from_utf8(b).map_err(|_| "Invalid document name");
    let file = text(part(spec, 4).unwrap_or_default())?;
    let dir = text(part(project, 2).unwrap_or_default())?;
    let name = text(part(project, 1).unwrap_or_default())?;
    let docs: Value = serde_json::from_slice(list).map_err(|e| e.to_string())?;
    let mut paths = docs["documents"]
        .as_array()
        .ok_or("Missing documents")?
        .iter()
        .filter(|d| d["kind"] == "pcb")
        .filter_map(|d| d["doc_id"].as_str())
        .filter(|p| {
            let path = Path::new(p);
            (file.is_empty()
                || path == Path::new(file)
                || path.file_name().is_some_and(|f| f == file))
                && (dir.is_empty() || path.parent() == Some(Path::new(dir)))
                && (name.is_empty() || path.file_stem().is_some_and(|f| f == name))
        });
    let board = paths.next().ok_or("No matching open board")?;
    if paths.next().is_some() {
        return Err("Name one open board".into());
    }
    client.call_with(
        IpcCommand::Raw {
            cmd: if select {
                "plan.select"
            } else {
                "plan.view_state"
            }
            .into(),
            params: json!({"ids":ids,"zoom":zoom}),
        },
        IpcContext {
            document: Some(board.into()),
            ..Default::default()
        },
        Duration::from_secs(10),
    )
}

pub(super) fn get(request: &[u8], probe: &[u8], reply: Vec<u8>, client: &IpcClient) -> Vec<u8> {
    const NAME: &str = "kiapi.backplane.plan.PlanResponse";
    if let Some(raw) = payload(&reply, NAME)
        && let Some(list) = documents(probe)
        && let Ok(state) = pane(request, list, client, false)
        && state["in_plan_view"] == true
    {
        return response(&reply, NAME, &[raw, &[24, 1]].concat());
    }
    reply
}

pub(super) fn select(request: &[u8], probe: Vec<u8>, client: &IpcClient) -> Vec<u8> {
    let Some(list) = documents(&probe) else {
        return probe;
    };
    match pane(request, list, client, true) {
        Ok(value) => {
            let mut data = Vec::new();
            for (key, n) in [("selected", 1), ("missing", 2)] {
                for id in value[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    data.extend(field(n, id.as_bytes()));
                }
            }
            data.extend(field(
                3,
                value["active_layer"]
                    .as_str()
                    .unwrap_or_default()
                    .as_bytes(),
            ));
            data.extend([32, 1]);
            response(
                &probe,
                "kiapi.backplane.plan.SelectPlanItemsResponse",
                &data,
            )
        }
        Err(e) => {
            let status = if e == "Plan tool busy" { 7 } else { 3 };
            let message = [vec![8, status], field(2, e.as_bytes())].concat();
            [
                field(1, part(&probe, 1).unwrap_or_default()),
                field(2, &message),
            ]
            .concat()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str, data: &[u8]) -> Vec<u8> {
        field(2, &[field(1, name.as_bytes()), field(2, data)].concat())
    }

    #[test]
    fn capabilities_extend_only_the_expected_reply() {
        let req = request("kiapi.backplane.GetCapabilities", &[]);
        let name = "kiapi.backplane.GetCapabilitiesResponse";
        let existing = field(5, b"routing-plan");
        let initial = response(&field(2, &[8, 1]), name, &existing);
        let answer = capabilities(&req, initial.clone());
        assert_eq!(
            payload(&answer, name).unwrap(),
            [
                existing,
                field(5, b"plan-select"),
                field(5, b"runaction-frame"),
                field(5, b"comment-key-63"),
                field(6, action::RUN.as_bytes())
            ]
            .concat()
        );
        let board = field(6, GET.as_bytes());
        let command = field(6, SELECT.as_bytes());
        for caps in [vec![], field(5, b"plan-select")] {
            for prior in [vec![], command.clone()] {
                let raw = [board.clone(), prior, caps.clone()].concat();
                let input = response(&initial, name, &raw);
                let once = capabilities(&req, input);
                assert_eq!(capabilities(&req, once.clone()), once);
                let mut flags = 0;
                let mut commands = 0;
                fields(payload(&once, name).unwrap(), |key, _, data| {
                    if key == 42 && data == b"plan-select" {
                        flags += 1;
                    }
                    if key == 50 && data == SELECT.as_bytes() {
                        commands += 1;
                    }
                })
                .unwrap();
                assert_eq!((flags, commands), (1, 1));
            }
        }
        assert_eq!(capabilities(&request(GET, &[]), initial.clone()), initial);
        let denied = field(2, &[8, 3]);
        assert_eq!(capabilities(&req, denied.clone()), denied);
    }

    // A mocked PlanResponse cannot catch a dispatch failure before get() runs.
    #[test]
    #[ignore = "isolated process with a real Blood engine supporting full document paths"]
    fn get_plan_by_absolute_path_matches_project_spec() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("examples/multiboard_sample/carrier");
        let board = dir.join("carrier.kicad_pcb");
        let _doc = crate::engine::Document::open(&board).unwrap();
        let read = |file: &Path, project: &[u8]| {
            let spec = [
                vec![8, 3],
                field(4, file.to_str().unwrap().as_bytes()),
                project.to_vec(),
            ]
            .concat();
            let req = [
                field(1, &field(2, b"agent:plan-test")),
                request(&format!("type.googleapis.com/{GET}"), &field(1, &spec)),
            ]
            .concat();
            let Answer::Reply(reply) = agents::answer(&req, Duration::ZERO).unwrap() else {
                panic!("unexpected deferred GetPlan");
            };
            payload(&reply, "kiapi.backplane.plan.PlanResponse").map(<[u8]>::to_vec)
        };
        let project = [
            field(1, b"carrier"),
            field(2, dir.to_str().unwrap().as_bytes()),
        ]
        .concat();
        let qualified = read(Path::new("carrier.kicad_pcb"), &field(5, &project)).unwrap();
        assert_eq!(read(&board, &[]).unwrap(), qualified);
        // Never fall back to a basename match in a different directory.
        assert!(read(&dir.join("other/carrier.kicad_pcb"), &[]).is_none());
    }

    #[test]
    fn plan_wire_keeps_revision_routes_project_and_reports_busy() {
        let bridge = crate::ipc::IpcBridge::in_process();
        let client = bridge.in_process_client();
        let (tx, rx) = std::sync::mpsc::channel();
        bridge.set_waker(std::sync::Arc::new(move || tx.send(()).unwrap()));
        let docs = br#"{"documents":[{"kind":"pcb","doc_id":"one/main.kicad_pcb"},{"kind":"pcb","doc_id":"two/main.kicad_pcb"}]}"#;
        let base = [field(1, b"token"), field(2, &[8, 1])].concat();
        let probe = response(
            &base,
            "kiapi.backplane.v2.ListDocumentsResponse",
            &field(1, docs),
        );
        let spec = [
            vec![8, 3],
            field(4, b"main.kicad_pcb"),
            field(5, &field(2, b"two")),
        ]
        .concat();
        let data = [
            field(1, &spec),
            field(2, b"p-1"),
            field(2, b"c-1"),
            field(2, b"p-1"),
            vec![24, 1],
        ]
        .concat();
        let choose = request(SELECT, &data);
        let failed = field(2, &[8, 3]);
        assert_eq!(select(&choose, failed.clone(), &client), failed);
        let malformed = select(&request(SELECT, &[18, 128]), probe.clone(), &client);
        assert_eq!(part(&malformed, 2).unwrap()[..2], [8, 3]);
        let job = std::thread::spawn(move || {
            let selected = select(&choose, probe.clone(), &client);
            let body = payload(&selected, "kiapi.backplane.plan.SelectPlanItemsResponse").unwrap();
            assert_eq!(
                body,
                [
                    field(1, b"p-1"),
                    field(1, b"c-1"),
                    field(2, b"x"),
                    field(3, b"In4.Cu"),
                    vec![32, 1]
                ]
                .concat()
            );
            let busy = select(&choose, probe.clone(), &client);
            assert_eq!(part(&busy, 2).unwrap()[..2], [8, 7]);
            let raw = [field(1, b"{}"), vec![16, 17]].concat();
            let name = "kiapi.backplane.plan.PlanResponse";
            let got = get(
                &request(GET, &field(1, &spec)),
                &probe,
                response(&base, name, &raw),
                &client,
            );
            assert_eq!(payload(&got, name).unwrap(), [raw, vec![24, 1]].concat());
            assert_eq!(part(&got, 1).unwrap(), b"token");
        });
        for i in 0..3 {
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let env = bridge.drain_requests().pop().unwrap();
            assert_eq!(env.document.as_deref(), Some("two/main.kicad_pcb"));
            let IpcCommand::Raw { cmd, params } = &env.command else {
                panic!()
            };
            if i == 2 {
                assert_eq!(cmd, "plan.view_state");
                env.reply_ok(json!({"in_plan_view":true}));
            } else {
                assert_eq!(cmd, "plan.select");
                assert_eq!(params["ids"], json!(["p-1", "c-1", "p-1"]));
                assert_eq!(params["zoom"], true);
                if i == 1 {
                    env.reply_err("Plan tool busy")
                } else {
                    env.reply_ok(
                        json!({"selected":["p-1","c-1"],"missing":["x"],"active_layer":"In4.Cu"}),
                    );
                }
            }
        }
        job.join().unwrap();
    }
}
