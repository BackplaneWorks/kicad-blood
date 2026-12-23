# Architecture

```
.kicad_* bytes
  -> kicad_sexpr   lossless preorder spans over the original text
  -> kicad_doc     UUID-owned items, transactions, per-actor undo, leases, notices
  -> kicad_scene   flat primitives + items + R-tree, rebuilt from the document
  -> kicad_ffi     C ABI, one handle per open document  -> gpui-app (Rust)
kicad_cli          exports, reads kicad_sexpr directly
kicad_ipc          KiCad/Backplane protobuf API over kicad_doc
eeschema, pcbnew   connectivity, ERC/DRC, zones, routing
```

`kicad_doc` is the only place a document changes. Everything drawn or indexed is
derived from it and can be thrown away. Packages other than `kicad_ffi`,
`kicad_cli` and `kicad_ipc` are pure: no files, clock or FFI.

## Units

`i64` nanometres and `i32`/`i64` microdegrees (counterclockwise), y down, for
boards and schematics alike. KiCad writes at most six decimals of a millimetre,
so a coordinate read and written unchanged is the same text.

## Saving

A save is the original text with only the edited items replaced. Unknown tokens
survive because nothing re-prints them. Move and rotate replace just the numbers
involved. The edit granularity is the top-level UUID: a pad is edited by
replacing its footprint.

## C ABI

`ffi/kicad_blood.h` is generated from `pkg/kicad_ffi` by `scripts/build-ffi.sh`,
which also builds `build/libkicad_blood.{so,a}`. Do not edit it by hand.

- **Status.** `KB_OK` is 1, errors are negative. **0 means the call trapped**:
  read `blood_last_trap_msg()`. `kb_doc_error` explains a failure on a handle.
- **Handles** are generation-checked. A closed one answers `KB_E_HANDLE`.
- **Threads.** Any thread may call. Calls on one document do not queue: one that
  overlaps another answers `KB_E_BUSY` having done nothing, so retry it or put a
  mutex around the handle. Call `blood_thread_leave` before a thread you created
  exits.
- **Arrays** are copied into memory the caller owns. Pass length 0 to get the
  size in `needed` with `KB_E_SMALL`. Blood cannot hand out pointers into its own
  buffers, so there is no zero-copy form; the largest test board (54,558
  primitives, 1.07 M points) copies in about 2 ms.
- **Reading a scene.** `kb_doc_info` rebuilds it if needed and gives every
  length, valid until the document next changes. `revision` tells when to reread.
- **Strings** are `(offset, length)` into `kb_scene_strings`, UTF-8, no NUL.
- **Items** list parents before children. A footprint's `first_prim..+prim_count`
  covers its pads, so hiding or highlighting it is one range.
- **Layers** keep the ordinals from the file. 1000 and up are ours: holes, zone
  outlines, and all schematic layers.
- **Pours** are drawn from the stored `filled_polygon`. Zone outlines sit on
  `KB_LAYER_ZONE_OUTLINE`.
- **Text** arrives unshaped (string, size, angle, justification flags). Its
  bounds and picking use an average glyph width.
- **Draw order** is file order. Sort by layer yourself, or pours cover silkscreen.
- **Markup** such as `~{RESET}` is left in strings for the text shaper.
- **Symbol libraries** draw every symbol at the origin as unit 1; show one by its
  primitive range.
- **Transactions** belong to an actor and any number can be open at once. An
  empty actor is the person. `kb_tx_commit` applies all of it or none.
- **Claims** (`kb_claim`) cover items, areas or both and expire without a
  heartbeat. A commit is checked by UUID and by the area each item covers before
  and after the edit. `human` takes agents' claims over. A refused call explains
  itself in `kb_conflict`, kept per actor.
- **Following others**: poll `kb_changes` from the last revision seen, then reread
  the scene. Each change lists its items, `areas`, their union `bounds` (empty when
  unknown) and `nets`, so DRC, ratsnest and canvas can refresh only that part. `kb_notices` reports edits that waited on a held item.
- **Agents over IPC, in the person's own document**: `kb_ipc_new`, `kb_ipc_attach`
  an open document, then pass each `ApiRequest` (v1 or v2) to `kb_ipc_dispatch` and
  fetch the answer with `kb_ipc_reply`. The host owns the socket. Edits, claims,
  holds, undo and saves on either side are the same ones; redraw when `kb_doc_info`
  shows a new revision. Ask waiting requests (`retry_ms`) again after the person's
  own edits too. Clients cannot open, close or revert documents, or quit.
- **Placing**: `kb_tx_put` with one complete s-expression and fresh UUIDs. A symbol
  needs its definition in the sheet: definitions in `lib_symbols`, and symbols of a
  `.kicad_sym`, are items too, under the id `kb_definition_id` gives for their name
  (`Lib:Name` in a sheet). Put both in one transaction and undo takes both back.
  Removing a definition that another symbol uses answers `KB_E_DEPENDENCY`.
- The ABI is additive within a version: new functions and constants may appear,
  existing layouts do not change without raising `kb_abi_version`.
