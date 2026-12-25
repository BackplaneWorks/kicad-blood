# KiCad Blood — 10× Extended IPC Protocol (`v2`) & C-ABI Contract

This is the target wire contract for Backplane and the native editor. The tables describe requested behavior. A Blood function in a backing column establishes a potential integration point only. Check the running server's capabilities and exercise the RPC before depending on it. Full v1 parity, v2 dispatch and end-to-end latency remain unverified.

---

## 1. Target v1 Wire Compatibility (Backplane `10.99.0-bp.17.4`)

The compatibility target follows Backplane's existing KiCad IPC client (`native/host/src/kicad/{nng,proto,ipc,kedit,coedit}.rs`):

| Layer | Specification |
| --- | --- |
| Transport | Unix domain socket (`ipc://<socket_path>`) with NNG SP framing |
| Handshake | 8-byte SP hello: `[0x00, 'S', 'P', 0x00, proto_hi, proto_lo, 0x00, 0x00]` (`REQ0 = 0x0030`, `REP0 = 0x0031`) |
| Frame Format | `[0x01, len_u64_be, req_id_u32_be (bit 31 = 1), protobuf_payload]` |
| Envelope | `kiapi.common.ApiRequest` / `kiapi.common.ApiResponse` wrapping `google.protobuf.Any` (`type.googleapis.com/<full_name>`) |
| Introspection | `kicad-cli api-server --describe` JSON manifest (`apiVersion: 2`, `fileFormats: {board: 20261031, schematic: 20261130}`, all 49 `10.99.0-bp.17.4` capabilities + `v2-*` extensions) |
| Co-Edit Semantics | Actor attribution (`""` = person, non-empty = agent), per-actor undo/redo, exclusive/item holds, `ISC_DEFERRED` / `IDS_DEFERRED` statuses, `GetNotices` queue (`deferred`, `dropped`, `rebased`, `undo_took_back`) |
| Native File Compat | Preserve KiCad 10 project JSON and S-expressions (`.kicad_pcb` `20261031`, `.kicad_sch` `20261130`, `.kicad_sym`, `.kicad_mod`, `.kicad_pro`, `.kicad_dru`, `.kicad_wks`, `sym-lib-table`, `fp-lib-table`); fork-only metadata stays in `<file>.backplane.json` |

---

## 2. Extended `kiapi.backplane.v2.*` RPC Families (10× Engine)

All v2 RPCs travel inside the same `ApiRequest` / `ApiResponse` `google.protobuf.Any` envelope so existing clients continue working untouched while v2-aware clients unlock the full engine.

### 2.0 Live Human + Multi-Agent Concurrent Co-Editing (First-Class Pillar)

`kicad-blood` replaces single-writer whole-document lockouts with **fine-grained multi-actor concurrent editing**: 1+ humans and N simultaneous agents edit different regions or UUIDs of the same schematic or PCB at the same time, without blocking saves or edits in disjoint areas.

#### Core Invariants
1. **No whole-document exclusive lockout:** Editing or saving by one actor never blocks another actor working on disjoint UUIDs/regions. Whole-document locks are replaced by scoped item/region leases and optimistic concurrency.
2. **Actor identity + `base_seq`:** Every transaction carries `actor_id: str` (`""` or `"human:<id>"` for the person; `"agent:<id>"` for agents; v1 IPC clients map to a default actor ID for 100% backward compatibility) and `base_seq: u64`.
3. **Scoped Leases with TTL/Heartbeat:** Actors may acquire spatial corridor leases (`ClaimRegion`: `bbox_nm` + `layers`) and/or UUID set leases (`ClaimItems`: `uuids`) with a bounded `ttl_ms` renewed via `HeartbeatClaim`. Disjoint leases succeed concurrently; overlapping leases fail fast with a structured `ConflictDiagnostic` (never silent clobber).
4. **Optimistic Operation-Level Rebase & Merge:** If `base_seq < current_seq`, a transaction whose touched UUIDs and spatial footprint are disjoint from all commits in `(base_seq, current_seq]` and all foreign active leases **rebases and merges cleanly** onto `current_seq` (emitting `rebased: true` in the event log). Only true conflicts fail:
   - Same UUID modified or deleted since `base_seq`
   - Foreign active item or region lease overlap
   - Global invariant mutation (e.g., copper stackup or `Edge.Cuts` board outline modified concurrently)
5. **Human-Priority Presence & Preemption:** `UpdatePresence` publishes the person's active cursor, selection UUIDs, and active-tool edit envelope. Human presence automatically holds a high-priority soft/hard lease on the active selection/drag area and can preempt an overlapping agent lease (emitting a `preempted` notice to the agent via `GetNotices` / `SubscribeEvents`), while agents continue working uninterrupted everywhere else.
6. **Isolated Per-Actor Undo / Redo (`UndoActor` / `RedoActor`):** Human `Ctrl+Z` undoes only the human's own newest group — never rolling back an agent's parallel work elsewhere — and vice versa. If a later actor built on an item touched by the target group, undo reports exact dependency metadata (`dependent_actor`, `dependent_seq`, `shared_uuids`) rather than silently corrupting the dependent edit.

#### Co-Editing RPCs (`kiapi.backplane.v2.*`)

| RPC | Request Fields | Response Fields | Blood Backing (`pkg/kicad_doc`) |
| --- | --- | --- | --- |
| `ClaimRegion` | `doc_id`, `actor_id`, `bbox_nm: {x1, y1, x2, y2}`, `layer_mask: u64` (`0` = all), `ttl_ms: u64`, `is_human: bool` | `status` (`ok`/`conflict`/`invalid`), `token: u64`, `owner`, `id`, `region?`, `preempted: [u64]` | `kicad_doc.claim` (`LeaseBook`) |
| `ClaimItems` | `doc_id`, `actor_id`, `uuids: [str]`, `ttl_ms: u64`, `is_human: bool` | `status` (`ok`/`conflict`/`invalid`), `token: u64`, `owner`, `id`, `preempted: [u64]` | `kicad_doc.claim` (`LeaseBook`) |
| `HeartbeatClaim` | `doc_id`, `actor_id`, `token: u64`, `ttl_ms: u64` | `ok: bool` | `kicad_doc.heartbeat` |
| `ReleaseClaim` | `doc_id`, `actor_id`, `token: u64` | `ok: bool` | `kicad_doc.release_claim` |
| `ListClaims` | `doc_id` | `claims: [{token, actor_id, human, uuids, regions, expires_at}]`, `current_seq` | `Document.leases` (`LeaseBook`) |
| `UpdatePresence` | `doc_id`, `actor_id`, `is_human: bool`, `cursor_nm: {x, y}`, `active_layer: str`, `selected_uuids: [str]`, `editing_bbox_nm?`, `ttl_ms: u64` | `ok`, `preempted_tokens: [u64]`, `current_seq` | `kicad_doc.claim` (human preemption) |
| `GetPresence` | `doc_id` | `actors: [{actor_id, is_human, cursor_nm, active_layer, selected_uuids, editing_bbox_nm?, expires_ms}]` | `Document.leases` + presence state |
| `UndoActor` | `doc_id`, `actor_id` | `Outcome {status: OK\|EMPTY\|DEPENDENCY, seq, changed, conflict_actor, conflict_id, conflict_seq, delta: EventPage}` | `kicad_doc.undo_actor` |
| `RedoActor` | `doc_id`, `actor_id` | `Outcome {status: OK\|EMPTY\|STALE\|BUSY, seq, changed, conflict_actor, conflict_id, conflict_seq, delta: EventPage}` | `kicad_doc.redo_actor` |

#### Structured Conflict Diagnostic (`ConflictDiagnostic`)
Returned on any overlapping `ClaimRegion`, `ClaimItems`, or `AtomicCommit` (`base_seq` conflict / foreign lease violation):
```json
{
  "code": "LEASE_CONFLICT | MERGE_CONFLICT | GLOBAL_INVARIANT_CONFLICT",
  "conflicting_actor": "agent:router-2",
  "conflicting_claim_id": "clm_019...",
  "conflicting_uuids": ["000c4856-936a-401a-87e2-5dab0ec21dd1"],
  "conflicting_bbox_nm": {"min_x": 40000000, "min_y": 50000000, "max_x": 60000000, "max_y": 70000000},
  "current_seq": 42,
  "delta": { "events": [], "lost": false }
}
```

### 2.1 Transactions, Checkpoints & Event Streaming (`pkg/kicad_doc`)

The document functions below are available in `pkg/kicad_doc`. The transport must associate each cursor with a live document instance.

| RPC (`kiapi.backplane.v2.*`) | Request Fields | Response Fields | Blood Backing |
| --- | --- | --- | --- |
| `AtomicCommit` | `doc_id`, `expected_seq: u64`, `actor: str`, `description: str`, `edits: [ItemEdit]` | `status` (`OK`/`STALE`/`BUSY`/`INVALID_ID`/`INVALID_ITEM`/`MISSING_ITEM`), `seq: u64`, `changed: u64` | `kicad_doc.atomic` |
| `CreateCheckpoint` | `doc_id`, `name: str` | `ok`, `seq: u64` | `kicad_doc.checkpoint` |
| `RestoreCheckpoint` | `doc_id`, `expected_seq: u64`, `actor: str`, `name: str` | `status`, `seq: u64`, `changed: u64` | `kicad_doc.restore` |
| `ForgetCheckpoint` | `doc_id`, `name: str` | `ok` | `kicad_doc.forget` |
| `InspectUndoRedo` | `doc_id`, `redo: bool` | `groups: [{seq, actor, description, item_ids}]` | `kicad_doc.inspect` |
| `SubscribeEvents` | `doc_id`, `since_seq: u64`, `max_events: u32` | `events: [ChangeSummary]`, `current_seq: u64`, `lost: bool` (client must resnapshot if `true`) | `kicad_doc.subscribe` |

The replay function returns up to `max_events` changes after `since_seq` in ascending order. Zero selects 256. Each summary includes `seq`, `actor`, `description`, UUID arrays `created`, `modified`, `deleted`, and flags `rebased` and `undo`. Resume from the **last processed event sequence**. The response's `current_seq` is the document head and can exceed that cursor. A cursor ahead of the head or older than the 4,096-entry log returns `lost=true` with no events. Resnapshot on loss or document replacement. The replay function alone provides no live transport or push notifications.

### 2.2 Full Schematic IPC Parity (`pkg/eeschema`)

Programmatic read/write schematic engine with strict hierarchical discipline (**local and hierarchical labels only; `global_label` is rejected by default**):

| RPC (`kiapi.backplane.v2.*`) | Purpose |
| --- | --- |
| `SchGetHierarchy` | Returns sheet tree (root + child `.kicad_sch` sheets, sheet pins, UUIDs, sheet paths) |
| `SchHierarchyInstances` | Live sheet instances and counts. Optional `include_symbols` defaults to true and `include_pins` defaults to false. Reused sheets have distinct UUID paths. |
| `SchResolveSheetInstance` | Select by `sheet_path` (human path, UUID path, unique name or page) for symbols and sorted nets. Ambiguous selectors require a UUID path. |
| `SchResolveSymbolByRef` | Find all units by `reference`. Both lookup commands include pins unless `include_pins` is false. Use `doc_id` to select the open root. Unsaved changes to open children are included. |
| `SchUpsertWire` / `SchUpsertBus` | Create/update/delete orthogonal wires, junctions, no-connects, buses, bus entries in nanometer/mil grid |
| `SchUpsertSheet` | Create/update hierarchical sheet symbols, sheet pins, and backing `.kicad_sch` files |
| `SchUpsertLocalLabel` | Create/update local net labels and hierarchical labels (rejects `global_label` unless explicitly overridden) |
| `SchUpsertSymbol` | Place/update schematic symbols from library IDs with exact pin coordinates, unit selection, and BOM properties (`MPN`, `Value`, `Footprint`, `DNP`) |
| `SchAnnotate` | Deterministic reference designator annotation across sheet hierarchy (`keep_existing`, `sheet_order`, `xy_order`) |
| `SchRunErc` | In-process ERC returning structured diagnostics (`code`, `severity`, `message`, `sheet_path`, `uuids`, `at_nm`, `fix_hint`) |
| `SchExportNetlist` | In-process KiCad S-expr / SPICE netlist extraction (no subprocess) |
| `SchRunSpiceSim` | Run schematic SPICE deck (`op`, `dc`, `ac`, `tran`) with bounded point-cap & min-max thinning (`sim-run`, `sim-thin-minmax`) |

### 2.3 Spatial & Electrical Query RPCs (`pkg/kicad_geom` + `pkg/pcbnew`)

Spatial queries use `pkg/kicad_geom`'s packed immutable `RTree` with exact **129-bit squared Euclidean distance** (zero floating-point rounding):

| RPC (`kiapi.backplane.v2.*`) | Request | Response | Backing |
| --- | --- | --- | --- |
| `SpatialBBoxQuery` | `doc_id`, `box_nm: {min_x, min_y, max_x, max_y}`, `layers: [str]`, `kinds: [str]` | `item_ids: [u64]` / `uuids: [str]` | `kicad_geom.query` |
| `SpatialNearest` | `doc_id`, `point_nm: {x, y}`, `layers: [str]`, `kinds: [str]` | `item_id`, `uuid`, `dist_nm` | `kicad_geom.nearest` |
| `SpatialWithinClearance` | `doc_id`, `target_box_nm`, `clearance_nm: u64`, `exclude_net: i64` | `hits: [{item_id, uuid, clearance_nm}]` | `kicad_geom.within` |
| `QueryRatsnest` | `doc_id`, `net_ids: [i64]` (empty = all) | `airwires: [{net_id, from_nm, to_nm, from_uuid, to_uuid}]`, `unrouted_count` | `pkg/pcbnew` (`ratsnest.blood`) |
| `QueryConnectivityGraph` | `doc_id`, `net_ids: [i64]` | Connected components, pad/track/via/zone islands per net | `pkg/pcbnew` |
| `QueryNetPoursAndIslands` | `doc_id`, `layer`, `net_id` | Filled copper polygons, thermal spokes, isolated copper islands | `pkg/pcbnew` (`zones.blood`) |
| `QueryStackupImpedance` | `doc_id`, `layer`, `width_nm`, `gap_nm` (optional diff-pair) | Single-ended `Z0` / differential `Zdiff`, propagation delay, dielectric stackup | `pkg/pcbnew` (`stackup.blood`) |
| `QueryTraceLengthSkew` | `doc_id`, `net_ids: [i64]` | Exact routed length (nm), via barrel length, intra/inter-pair skew (nm & ps) | `pkg/pcbnew` |
| `PcbRunDrc` | `path`, `text`, `project`, `rules` (unsaved board, `.kicad_pro` and `.kicad_dru` text), `dirty_bbox_nm: {min_x, min_y, max_x, max_y}` (all but `path` optional) | `violations` (`key`, `rev`, `code`, `severity`, `message`, `layer`, `uuids`, `at_nm`, `actual_nm`, `required_nm`, `fix_hint`), `errors`, `warnings`, `not_checked` | `pkg/pcbnew` (`drc_dispatch.blood`) |
| `StreamIncrementalDrc` | as `PcbRunDrc`, and `known: {key: rev}` | `changed` violations, `removed` keys, `total`, `not_checked` | `pkg/pcbnew` (`drc_dispatch.blood`) |
| `StreamIncrementalErc` | `path`, `texts` (unsaved text by file path), `libraries: {config, data}`, `known: {key: rev}`, `sheet_path` (all but `path` optional) | `changed` violations with `key`, `rev` and `fix_hint`, `removed` keys, `total` | `pkg/eeschema` (`erc_dispatch.blood`) |

### 2.4 Placement, Routing & Copper Automation RPCs (`pkg/pcbnew`)

All long-running operations return a `job_id` and emit progress frames (`percent`, `stage`, `routed_count`, `remaining_count`) and participate in the caller's open transaction/commit (so rollback removes all created items atomically):

| RPC (`kiapi.backplane.v2.*`) | Scope |
| --- | --- |
| `RunFloorplan` | Constraint-guided placement with fixed anchors, keepouts, critical pin links, and face assignment |
| `RunInteractiveRoute` | Push-and-shove / walk-around single-net routing with live collision & shove preview |
| `RunDiffPairRoute` | Coupled differential-pair routing honoring `.kicad_dru` gap/width/phase rules |
| `RunLengthTune` | Meander / trombone length matching to target length or reference net |
| `RefillZones` | Deterministic polygon-boolean zone fill with thermal reliefs & island pruning |
| `ApplyTeardrops` | Pad, via, and T-junction teardrop generation/removal |
| `RunSketchRoute` | Bundle sketch router (`kiapi.board.commands.SketchRoute` v1 compat + v2 progress/width/layer-cost extensions) |
| `RunOptimizeTracks` | Post-route segment reduction, 45° cleanup, stub/via removal (`optimize_tracks.proto` compat + v2 metrics) |

### 2.5 Zero-Spawn In-Process Export & Render RPCs (`pkg/kicad_cli` + Wing 3)

Zero child processes spawned; all exports execute directly against the loaded `BoardModel` / `SchModel` in memory:

| RPC (`kiapi.backplane.v2.*`) | Format / Output | Backing |
| --- | --- | --- |
| `ExportGerbers` | Gerber X2 / RS-274X + `.gbrjob` (in-memory bytes or output dir) | `pkg/kicad_cli/src/gerber.blood` |
| `ExportExcellon` | Excellon metric/inch drill (merged or PTH/NPTH split, oval `G85` slots, X2 comments) | `pkg/kicad_cli/src/drill.blood` |
| `ExportPos` | Pick-and-place CSV / ASCII (`mm`/`in`, side/DNP/SMD filters) | `pkg/kicad_cli/src/pos.blood` |
| `ExportBom` | PCB/Schematic CSV (grouped/ungrouped, MPN/DNP) & legacy XML (`<export version="E">`) | `pkg/kicad_cli/src/bom.blood` |
| `ExportDxf` | AutoCAD DXF of the open board, as `pcb export dxf --mode-single` writes it (`mm`/`in`) | `pkg/kicad_cli/src/board_dxf.blood`, `pkg/kicad_plot/src/board_dxf.blood` |
| `ExportSvg` / `ExportPdf` | Vector SVG 1.1 / PDF 1.4 plot | `pkg/kicad_cli/src/{svg,pdf}.blood` |
| `ExportStepGlb` | 3D STEP / GLB export hook | Wing 3 / `backplane-step2glb` |
| `RenderLayer2D` | 2D flat display-list or raster PNG/SVG of requested layers & viewport | `pkg/kicad_scene` / `gpui-app/` |
| `Render3DView` | Camera-controlled photoreal 3D render hook via SexyRendr | `gpui-app/src/viewer3d/` (`sexcrandr`) |
| `DescribeApi` | Machine-readable schema, capabilities, RPC list, and latency telemetry | `pkg/kicad_ipc` |

### 2.6 Selection & Cross-Probing (`pkg/kicad_ipc/src/selection.blood`)

Capability `v2-selection`. Selections are not document edits: they do not modify a document, take claims or enter undo.

| RPC (`kiapi.backplane.v2.*`) | Request | Response |
| --- | --- | --- |
| `SetSelection` | `doc_id`, `sheet_path`, `uuids`, `references`, `pins: ["U3.4"]`, `nets`, `hover`, `add`, `actor`, `ttl_ms`, `all` | `ok`, `epoch`, `revision`, `client`, `actor`, `cleared`, `selection`, `not_found` |
| `GetSelection` | `doc_id`, `sheet_path`, `actor`, `epoch`, `since_revision`, `wait_ms` | `ok`, `epoch`, `revision`, `selections: [{client, actor, revision, expires_in_ms, target}]` |
| `CrossProbe` | `doc_id`, `sheet_path`, `uuids`, `references`, `pins`, `nets`, `actor`, `to_doc_id` | `ok`, `source`, `targets: [target]`, `not_found`, `unread` |

A **target** is `{document: {doc_id, kind, path, project}, sheet_path, sheet_file, uuids, references, pins, nets, counts, truncated}`, and `hover` in a selection.

- **Documents.** `kind` is `sch`, `pcb`, `mbsch` or `mbasm`. A schematic is one document with all its sheets; the `doc_id` of an open sheet stands for it. Multi-board files are named by path and read from disk as saved. `doc_id` may be left out while one document is open; with several the request is refused and the refusal lists them. `GetSelection` without `doc_id` covers all.
- **`sheet_path`** is the path of uuids from the root, `/root/sheet/...`, and empty for a board. `SetSelection` finds it from the items if they are all on one sheet, else it refuses and lists the sheets.
- **Who.** A selection belongs to client, `actor`, document and sheet. `actor` is any name the client gives to one of the people it speaks for and defaults to the client. A client cannot change another client's selections. Two views of one sheet share the actor's selection: clear it when the last of them closes.
- **Clearing.** Without items `SetSelection` clears that sheet, without `sheet_path` the document, with `all: true` alone everything of the actor. It also goes when the document closes or after `ttl_ms` (default 10 minutes, at most 24 hours), which setting it again renews. A dropped connection clears nothing, as clients reconnect between requests.
- **Waiting.** `GetSelection` waits up to `wait_ms` (at most 25000) while `revision` of the document, or of all without `doc_id`, is still `since_revision`. Expiry counts as a change. When the document closes the wait ends with a refusal. Give back `epoch` too: another run of the server answers at once.
- **Names.** Net names are whole, as `/Power/VBUS`. In a multi-board document names carry their board, `carrier:J1`, `carrier:J1.3`, `carrier:GND`; a plain `J1` means that of every board. Pins are symbol pins in a schematic and pads on a board; pin maps and stacked pins are followed. `hover` is kept as given.
- **Cross-probing** matches parts by the footprint's link to its symbol, then by reference, and only within one project. Without `to_doc_id` it answers for every open document that has a match, and for the multi-board files a client has named since the server started; each sheet is a target of its own. A sheet symbol stands for all parts on and below it, a board in a system for the whole board (a target without items). Without items it probes what `actor` has selected. `unread` lists documents that could not be read.
- **Limits.** Each list has at most 10000 entries; `counts` has the full numbers and `truncated` says that something is missing.

---

## 3. C-ABI Integration (`ffi/kicad_blood.h` & `pkg/kicad_ffi`)

The following interface is proposed for GPUI and Backplane. Use the actual header and link tests to determine supported signatures.

- **Opaque generation-checked handles** (`u64` via `std.hot` boxes; trapped calls return `0`, success returns `1`).
- **Caller-allocated output buffers** (size query followed by single copy into Rust/C slice) for display lists, hit-test results, serialized S-expressions, and export payloads.
- **Unified command dispatch**: `kb_ipc_dispatch(server, req_bytes, req_len, waited_ms, &reply, &len, &retry_ms)`, answer fetched with `kb_ipc_reply`, executes any v1 or v2 `ApiRequest` protobuf payload in-process without opening a socket.
- **Co-editing C-ABI surface** (for Wing 3 `gpui-app/` & Backplane):
  - `kb_claim_region` / `kb_claim_items` / `kb_heartbeat_claim` / `kb_release_claim` / `kb_list_claims`
  - `kb_update_presence` / `kb_get_presence` (drives live human + agent cursor/selection/region overlay badges on the GPUI canvas)
  - `kb_tx_commit_actor(handle, actor_id, base_seq, ...)` (optimistic disjoint rebase/merge + structured conflict output)
  - `kb_undo_actor(handle, actor_id, ...)` / `kb_redo_actor(handle, actor_id, ...)`
  - `kb_subscribe_events(handle, since_seq, max_events, ...)` (incremental delta feed for live GPUI scene refresh without full re-parse)

---

## 4. Performance Budgets & Verification

| Metric | Hard Budget | Verification Script |
| --- | --- | --- |
| CLI startup | `< 1 ms` | `scripts/test-parity.sh` (`60051b6`, 105-launch median `0.277 ms`, p95 `0.677 ms`; `bench-compare.sh`: `0.32 ms` vs `kicad-cli` `131.17 ms`, 416×) |
| IPC-ready startup | `< 2 ms` | `scripts/bench-compare.sh` / `scripts/test-ipc.sh` (`kicad-blood-ipc` start → `GetVersion` reply: `1.09–1.3 ms` median vs `kicad-cli api-server` `129.64 ms`, 118×; `--describe`: `0.39 ms`) |
| Typical board parse + syntax index (`usb-test-board`, `MVAVE_FM1`) | `< 50 ms` | `scripts/bench-parse.sh`, `scripts/bench-doc.sh` (`3.25–9.20 ms`) |
| Dense 6-layer board parse + index (`Quad_Power_Profiler`, 13,458 UUIDs) | `< 200 ms` | `scripts/bench-parse.sh`, `scripts/bench-doc.sh` (`44.41–65.12 ms`) |
| Library startup scans | `0` eager scans (lazy indexed lookup only) | Architectural invariant |
| Export parity vs `kicad-cli 10.99.0-bp.17.4` | 100% tool/component/layer/bbox/STEP/IPC-D-356 match | `scripts/test-parity.sh`, `scripts/test-step.sh` (`< 2.3 ppm`), `scripts/test-ipcd356.sh` (8,948/8,948 `cmp`-identical), `scripts/test-format-oracle.sh` |
| Live 1-human + 3-agent concurrency | 0 lost edits, deterministic overlap conflict, isolated actor undo, lossless KiCad 10 save | `scripts/test-coedit.sh`, `scripts/test-ipc.sh` (251 co-edit checks, 729/729 corpus comparisons) |
