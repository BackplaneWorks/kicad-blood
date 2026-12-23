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
| `StreamIncrementalDrc` | `doc_id`, `dirty_bbox_nm` (optional), `rules_override` | Streamed DRC violations (`code`, `severity`, `uuids`, `at_nm`, `actual_nm`, `required_nm`, `fix_hint`) | `pkg/pcbnew` (`.kicad_dru`) |
| `StreamIncrementalErc` | `doc_id`, `sheet_path` (optional) | Streamed ERC violations with `fix_hint` | `pkg/eeschema` |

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
| `ExportDxf` | AutoCAD DXF (`LINE`, `ARC`, `CIRCLE` per layer, `mm`/`in`) | `pkg/kicad_cli/src/dxf.blood` |
| `ExportSvg` / `ExportPdf` | Vector SVG 1.1 / PDF 1.4 plot | `pkg/kicad_cli/src/{svg,pdf}.blood` |
| `ExportStepGlb` | 3D STEP / GLB export hook | Wing 3 / `backplane-step2glb` |
| `RenderLayer2D` | 2D flat display-list or raster PNG/SVG of requested layers & viewport | `pkg/kicad_scene` / `gpui-app/` |
| `Render3DView` | Camera-controlled photoreal 3D render hook via SexyRendr | `gpui-app/src/viewer3d/` (`sexcrandr`) |
| `DescribeApi` | Machine-readable schema, capabilities, RPC list, and latency telemetry | `pkg/kicad_ipc` |

---

## 3. C-ABI Integration (`ffi/kicad_blood.h` & `pkg/kicad_ffi`)

The following interface is proposed for GPUI and Backplane. Use the actual header and link tests to determine supported signatures.

- **Opaque generation-checked handles** (`u64` via `std.hot` boxes; trapped calls return `0`, success returns `1`).
- **Caller-allocated output buffers** (size query followed by single copy into Rust/C slice) for display lists, hit-test results, serialized S-expressions, and export payloads.
- **Unified command dispatch**: `kb_ipc_dispatch(handle, req_bytes, req_len, out_buf, out_cap, &out_len)` executes any v1 or v2 `ApiRequest` protobuf payload in-process without opening a socket.

---

## 4. Performance Budgets & Verification

| Metric | Hard Budget | Verification Script |
| --- | --- | --- |
| CLI startup | `< 50 ms` | `scripts/bench-compare.sh` |
| IPC-ready startup | `< 50 ms` | Requires a successful request on a freshly launched server |
| Typical board parse + syntax index (`usb-test-board`, `MVAVE_FM1`) | `< 50 ms` | `scripts/bench-parse.sh`, `scripts/bench-doc.sh` |
| Dense 6-layer board parse + index (`Quad_Power_Profiler`, 13,458 UUIDs) | `< 200 ms` | `scripts/bench-parse.sh`, `scripts/bench-doc.sh` |
| Library startup scans | `0` eager scans (lazy indexed lookup only) | Architectural invariant |
| Export parity vs `kicad-cli 10.99.0-bp.17.4` | 100% tool/component/layer/bbox match | `scripts/test-parity.sh`, `scripts/test-format-oracle.sh` |
