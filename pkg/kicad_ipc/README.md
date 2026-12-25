# KiCad IPC server

`kicad_ipc.handle(mut server, request, arrived, now) -> Answer` answers one `kiapi.common.ApiRequest`. It touches no
socket, so the C ABI can call it directly. `kicad_ipc_server` puts it behind a Unix socket with NNG REQ/REP framing:

    blood build kicad_ipc_server.main.main --release -o build/kicad-blood-ipc
    build/kicad-blood-ipc --socket /tmp/k.sock --human-client gui /abs/board.kicad_pro

An `Answer` with `again` set is waiting for a change: ask again with the same bytes after any other request, or at
that time.

## Inside another program

`src/embed.blood` serves documents that a program already has open, so its person and the agents edit the same one.
`attach` registers a document. Each request is wrapped in `lend` and `take_back`. The C ABI does this in
`kb_ipc_dispatch`. Clients cannot open, close or revert documents there, or shut the server down (`AS_BUSY`). Routing
previews (`Run*`) use `handle_apart`, which lends nothing, so a new `Run*` command must not touch `docs`.

## Who edits

The client name in the request header is the actor. Only the name given by `--human-client` is the person; a request
cannot claim to be someone else. Claims, holds and undo in v1 and v2 share one document, so clients of both work side
by side. `AtomicCommit` is refused whole when it touches an item the person holds. `UpdateItems` and `DeleteItems`
wait instead (`ISC_DEFERRED`, `IDS_DEFERRED`), with the outcome in `GetNotices`.

## Open sheets

The sheets of a design can be open at once, each file as one document however often the design uses it. Checks,
netlists, connectivity, annotation, library updates, exports and the updates between board and schematic take the whole
design from its root sheet, whichever sheet the request names, with every open sheet as it is now. What they change
stays unsaved. A save, revert or question about unsaved changes covers all open sheets, or one named by its path.

## Not served

- Footprints, zones, graphics, text, dimensions and groups as protobuf messages (`AS_UNIMPLEMENTED`). Their file text
  is served by v2 `GetItem`, `ListItems` and `AtomicCommit`. Tracks, arcs and vias are served both ways.
- Selection, active layer and other editor state, as in `kicad-cli api-server`.
- `plan.*`, `sim.*` and `embed.*` (`AS_UNHANDLED`).
- Progress during a routing request. REQ/REP carries one reply, so the frames come back with the result.
- Teardrops are not regenerated. Deleting a track drops the generated ones it touched, and undo brings them back.
  Moving or resizing a track leaves the old ones: refill in KiCad before fabrication.
- `CommitRoute` keeps off every copper layer of a claimed area, also when the claim names one layer.

`scripts/test-ipc.sh` runs all checks. `test/oracle_diff.py` compares answers byte for byte with `kicad-cli
api-server`; `test/coedit_test.py` has one person and several agents edit one board, then opens the result in KiCad.
