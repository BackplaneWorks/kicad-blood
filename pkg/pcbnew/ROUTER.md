# Routing preview

Call `pcbnew.router.dispatch(input: str) -> str` with JSON. The caller owns
board snapshotting, rule resolution, collision capsules and application of
edits. Coordinates and widths are integer nm. Masks have one bit per copper
layer. Net 0 never joins. Use positive net IDs for routed connections.

```json
{"op":"SketchRoute","world":[],"connections":[{"start":{"x":0,"y":0},"finish":{"x":2000000,"y":500000},"trace":{"net":1,"width":150000,"layers":1,"clearance":150000},"offset":{"x":0,"y":0}}]}
```

Segments have a, b (points) and trace. Zero length represents a disk.
World and path are segment arrays. Clearance uses the larger trace rule.

| op | Additional inputs | Result |
| --- | --- | --- |
| highlight | path | colliding world indices |
| SketchRoute | connections, optional guide of intermediate points | placed segments and failed connection indices |
| shove | path | replacement world including path or null |
| optimize-tracks | path | simplified path or null |
| diff-pair | path, dx, dy, net, gap | positive and translated negative traces or null |
| meander | path, count and one of extra, target_nm or reference | tuned path or null |

### SketchRoute guides

Supply a start, finish, trace and offset for each connection. Results follow
input order even when the physical order of the lanes differs. The guide is
an array of points in nm. With no guide each connection runs between its
terminals. A single point acts as a shared intermediate anchor.

For a multi-point guide, set every offset to `{"x":0,"y":0}` for automatic
lane assignment. The pitch is the largest sum of width and clearance among
the connections. Blood samples the stroke along its length, trims tight
hairpins, and simplifies it within the larger of 0.3 mm and one pitch. It
snaps turns to 45° increments and ranks lanes by the angles at both ends.
A connection traverses the guide backwards when that gives a shorter pair
of terminal approaches. Each bend uses the adjoining segment normals to
keep the lanes separated. A nonzero offset on any connection selects
explicit translations for the whole bundle.

With automatic lanes on a shared copper layer, the router first tries a
detour wide enough for the bundle. It ignores member nets during this
search, then checks each lane against the full world and already placed
lanes. If the shared search fails, each lane follows the snapped guide.
The walk uses A* over capsule corners with 45° elbows. The defaults are
a 2 mm margin and 256 expansions per leg. KiCad's weighted grid search
can select a different detour. For two-via fallback supply `alternate`,
`via_width` and `via_layers` covering the whole span.

### Shove and tuning

Shove reroutes movable blockers between fixed endpoints. Split paths at
fixed junctions and rule changes before optimization.

For length tuning, use a connected path with a uniform trace. The tuner
tries each straight span, including diagonal and oblique spans. It keeps
the endpoints and inserts `count` rectangular lobes on one side. An explicit
`extra` must match the measured length increase in rounded nm. With
`target_nm` or a reference path plus signed `skew_nm`, the tolerance is
1 nm. A request that cannot fit returns null.

For a rounded pair, supply `radius_nm`, `side` (1 or -1), `net` and `gap`.
Set `match_skew` to tune positive length minus negative length to
`skew_nm`. The tuner adjusts a straight section while preserving the arcs.
The pair probe accepts `rotated` to exercise two diagonal legs with a bend.

For board selections, `optimize_selection` follows UUIDs through same-width
chains until a branch or terminal. As in KiCad, a chain also ends at a locked
track and where the mask layer or margin of straight tracks changes. The
passes are those of `PNS::OPTIMIZER` in its order: merge full, merge obtuse,
merge collinear, pad exits, short fanouts. New tracks keep the mask layer and
margin (`exposed` and `mask_margin` in `Trace`), keep the clearance to the new
tracks of lines optimized before them, and are left out where a track of the
net already lies. Use `selection_delta` with fresh IDs
and the same board revision. Review the staged result with
`commit_checked_route`, including its list of unchecked rules. Stateless
previews alone do not verify the complete board or commit changes.

## Verification

From the workspace root, run `blood test pkg/pcbnew/src/router*tests.blood`
and `blood check pkg/pcbnew pkg/router_probe`. With Blood on PATH and
`KICAD_CLI` set to the fork, run
`python3 pkg/pcbnew/router_oracle.py BOARD.kicad_pcb ...`. The driver
requires tab-indented straight tracks with UUIDs and uniform clearance.
Standalone boards without a project use KiCad's default 0.2 mm clearance.
The comparison uses `--all-track-errors` to include multiple violations
on one track. It compares unordered UUID pairs for clearance and shorts,
applying the default 500 nm DRC epsilon and explicit P/N and +/- narrow
pair gaps. Custom clearance rules and exclusions are unsupported. A board
with no eligible pairs fails the check. A report at the CLI limit emits
a warning and still requires exact equality to pass.

At `d5bad8c`, all 78 router tests passed on VM and native (five native
results cached). With the updated driver, KiCad 10.99.0-bp.17.4 and Blood
agreed on 218 violating pairs across 11,510 candidates on 15 uncapped
boards. The set included FCC, FM1, QPP, issue23868, issue8909, issue24835,
issue24951, stacked_pad_clearance/bb-ch340t, teardrop_qfn_thermal_pad_zone
and six odbpp fixtures (layer_name_collisions, net_name_collision,
pad_backdrill, pad_roles, reverse_backdrill and slot_machining).

Four further boards reached the board-wide clearance limit of 499.
Issue22475 and issue22826 matched the emitted track pairs. Blood found
all 52 reported pairs on stickhub-extra-via and all 324 on issue832, plus
105 and 606 additional pairs respectively. These two comparisons fail.
The capped reports cannot establish the status of the additional pairs.
These checks cover straight-track collisions only.

### Independent geometry check

For a second comparison on Linux, compile the test helper against the
fork's KiMath sources. From the workspace root with wxWidgets installed,
set `KICAD_CLI` as above and pass one or more board paths as arguments.

```sh
ref=.ref/Backplane_KiCad
out=$(mktemp -d)
touch "$out/config.h"
g++ -std=c++20 -O2 -ffunction-sections -fdata-sections -Wl,--gc-sections \
    $(wx-config --cxxflags) -I"$out" -I"$ref/libs/kimath/include" -I"$ref/include" \
    pkg/router_probe/segment_oracle.cpp "$ref/libs/kimath/src/geometry/seg.cpp" \
    "$ref/libs/kimath/src/math/util.cpp" $(wx-config --libs base) -o "$out/seg-oracle"
KIMATH_ORACLE="$out/seg-oracle" python3 pkg/pcbnew/router_oracle.py "$@"
```

The `libs/kimath` Git tree at reference commit `b4f63751` matches the
17.4 runtime's recorded source commit `aa7c2c72` (tree `d23c2190`).
Using the same clearance inputs, KiMath and Blood agreed on all 17,193
candidates across the 19 boards above, including all 1,320 hits. This
confirms the geometry of the 711 additional hits independently of report
limits. The helper does not evaluate design rules. The two strict CLI
comparisons still return failure even when every geometry check agrees.

## Atomic IPC previews

`route.batch` accepts SketchRoute arguments and returns all new segments
or null. Blood callers may retain `index(world)` for an unchanged snapshot,
query `collisions(tree, world, segment)`, and call
`batch(tree, world, connections, guide, margin, budget, progress)`.
Progress receives completed and total counts. Return false to cancel.
Failure and cancellation leave the original snapshot intact. Never reuse
an index after changing the world or its ordering.

`route.additions` accepts path, ids (one fresh lowercase UUID per item),
names (net and name), layers (mask and name in stack order) and drill in
nm. It returns id and sexpr for each addition or null on invalid input.
The caller must check that IDs are fresh against the snapshot and pass
all edits through kicad_doc.raw and a single revision-checked atomic
transaction. Only straight segments and through vias are supported.
No file is written. Actual KiCad reopen and commit parity remains untested.

After adding the index, atomic batch and record preparation, the shared
workspace passed targeted blood check and 9/9 router tests on each of
the VM and native engines. Lint advises that Segment copies 72 bytes.

## IPC v2 job adapter

For docs/IPC_10X.md §2.4, call
`pcbnew.router.run_job(job_id, rpc, input, emit)` with a caller-assigned
u64 job ID and a short or fully qualified kiapi.backplane.v2 RPC name.
The payload matches the preview JSON above. The RPC overrides any op
field. RunInteractiveRoute takes mode walk (connections), shove (path),
or highlight (path). RunSketchRoute routes a batch atomically.
RunDiffPairRoute, RunOptimizeTracks and RunLengthTune consume a path.
Supply the resolved paths, obstacles and applicable rule values upstream.
The optional JSON result is tentative. None means rejected or cancelled.

The callback receives job_id, percent, stage, routed_count and
remaining_count. Return false to discard the job. Counts refer to lanes
in a batch and to one operation for single previews. The callback runs
synchronously. The IPC layer owns scheduling, framing, and terminal status.

Use connection(line, layer_mask, rules) with a ratsnest line and resolved
netclass to initialize a lane. Use obstacles(pads, tracks, vias, gaps,
fallback) to convert ratsnest inputs with per-net clearances. Circular
pad approximations and the absence of zone polygons require final DRC.

Shared workspace verification reached 13/13 VM and 13/13 native router
tests with targeted blood check. No transport registration is implied.

## Co-editing and operation deltas

Use `pcbnew.router.plan_delta(actor_id, base_seq, input, registry)`
on a trusted board snapshot. It returns a shared
`pcbnew.coedit.OperationDelta` for route.batch, shove, diff-pair,
optimize-tracks or meander. Provide fresh ids for the added segments in
preview order, world_ids parallel to world for shove and item holds, and
replace_ids parallel to path for optimization and tuning. The adapter
must derive source geometry and UUIDs from the same snapshot and preserve
all locked or metadata-bearing items outside the replacement scope.

A foreign region becomes a conservative enclosing capsule on its layers.
An item hold makes its obstacle fixed even for same-net extensions. Soft
regions block by default. Set allow_soft only for explicitly advisory
boundaries. Preview calls can pass guards with actor_id, area (min_x,
min_y, max_x, max_y), layers, soft and optional item_id. Only a trusted
human adapter can supply human_input for an empty actor. Never apply a
preview world as a board replacement.

Call `commit_route(mut doc, prior, delta, now_ms)` under the document
writer lock. Mirror active hard holds in the document lease book.
The document checks UUIDs and per-item regions again via atomic_at.
The prior list is the trusted ordered delta journal since base_seq.
Leave it empty to reject all stale previews. Overlapping dirty boxes,
missing history and undo events require replanning. On success forward
dirty_bbox, touched_nets and touched_uuids to incremental consumers.

Run `blood run router_probe.board.main -- PATH_TO_FCC_BOARD` for the
in-memory three-actor probe on usb-test-board. Three original
straight segments receive fresh UUIDs with unchanged copper geometry.
The probe parses the merged result with kicad_doc, undoes independent
actors out of order, and requires byte-exact restoration. It writes no
board. It does not test CLI reopening, zone refill or merged DRC.

Targeted check, 17/17 VM tests, 17/17 native tests and the FCC probe
passed. The tests simulate interleaved edits from one common snapshot.

## C ABI previews

Call `kb_engine_dispatch` with any of the five job names above, optionally
prefixed by `kiapi.backplane.v2.`. Pass a JSON payload without an op field.
An outer RPC always takes precedence. Use `route.dispatch` for legacy
requests that specify op in the payload. The explicit aliases are
`route.batch`, `route.additions`, `route.highlight`, `route.shove`,
`route.optimize-tracks`, `route.diff-pair`, `route.meander` and
`route.SketchRoute`.

An undersized output buffer yields KB_E_SMALL and the required byte
count. Repeat with that capacity and read exactly the returned number
of bytes. A rejected preview returns JSON null. Unknown operations
return KB_E_NOT_FOUND and malformed routing JSON returns KB_E_PARSE.
This synchronous preview does not stream progress or change a document.

An external caller verified sizing and geometry for all five qualified
job names against the compiled shared library. The combined FFI and
routing suites passed 20/20 VM and 20/20 native tests.

## Document-backed optimization

Use a dedicated empty transaction from kb_tx_begin. Pass its tx ID, the
base_seq it was opened on, and the two UUIDs keep and remove to
`kb_doc_engine_dispatch` with `route.optimize.preview`. Inspect the
replacement, actor_id, touched_uuids, dirty_bbox, layer and net. Call
`route.optimize.commit` with the same request to apply the change.
Both operations derive the geometry from the current document. Only a
successful commit consumes the transaction. Buffer sizing is read-only.

This path only joins two plain straight tracks of equal width, layer
and net meeting end to end on the same line. It retains the first UUID.
Locked, decorated, overlapping and zero-length tracks are rejected.
The caller chooses the two UUIDs and must exclude branches, group
references and other dependencies on the removed UUID. The live lease
check covers both items and conservatively checks all layers at the
dirty bounds. A changed revision requires a fresh transaction.

Run `python3 pkg/kicad_ffi/router_abi_test.py LIBRARY BOARD...` against
a compiled shared library. QPP, FCC and FM1 passed preview, holds on
each UUID, geometry and style comparison, transaction consumption,
stale rejection, byte-exact undo and closed-handle rejection. This
test operates in memory. The CLI has not reopened the merged result.
The combined router and engine suite passed 23/23 VM and native tests.

## Shoving two lanes on a board

Use `pcbnew.router.snapshot_preview(mut snapshot, false, input)` or
`route.board_hits` with the following board query. The caller supplies
the planned geometry of each lane in nanometres.

```json
{
  "shove": true,
  "net": "D+",
  "mate_net": "D-",
  "mate_gap": 200000,
  "copper": 150000,
  "edge": 250000,
  "hole": 200000,
  "path": [
    {"a":{"x":3000000,"y":5000000},"b":{"x":7000000,"y":5000000},"trace":{"net":0,"width":250000,"layers":1}}
  ],
  "mate_path": [
    {"a":{"x":3000000,"y":5450000},"b":{"x":7000000,"y":5450000},"trace":{"net":0,"width":250000,"layers":1}}
  ]
}
```

Each lane must be continuous. Both net names must resolve to distinct
board nets. The planner replaces numeric trace net IDs, protects both
nets from displacement and tests all overlapping-layer leg pairs.
`mate_gap` sets a minimum edge gap in addition to trace clearances.
Supply `project` and `rules` strings to evaluate configured constraints.
The planner checks spacing in both directions and propagates obstacle
moves against both fixed paths together. The lanes can have different
segment counts. This operation accepts straight legs and through vias.
The caller chooses the lane shapes and handles skew and arc generation.

The returned `BoardShove.path` concatenates the first lane and its mate
in input order. Split at the original first lane length. To commit, supply
`ids_required` fresh UUIDs in `ids` on the original query and call
`plan_board_shove` on the same revision. Use `commit_checked_refill` when
copper pours may change. Use `commit_checked_route` to keep the saved
fills. A single undo restores both lanes, displaced obstacles and any
changed fills.
For more paths, list them in `mates`, next to `path` or to a pair:

```json
"mates": [
  {"net":"CLK","path":[…]},
  {"net":"GND","gap":100000,"path":[…]}
]
```

Up to 256 are accepted. Each path has its own shape and end. All of them
are checked against each other and stay fixed while the obstacles move
once around the whole group. If any path is blocked, nothing moves. `gap`
is the least distance from that path to every other one. Paths of one net
may touch unless a physical clearance rule separates them. Drills keep
the hole-to-hole distance within and across paths. `BoardShove.path` lists `path`, `mate_path`, then the `mates`
in order.

Tracks that are being dragged are still on the board in their old place.
List their UUIDs in `moving` and that copper is no obstacle, for tracks
and vias in a preview (`route.board_hits` with `shove`). The caller has
to take them away in the same transaction. `plan_board_shove` refuses
`moving`, as it would leave the old copper there.

### Curved shove previews

With `"shove":true,"curves":true`, `route.board_hits` may change the
radius of a rounded corner between two straight tracks of the same
width and net. The outer endpoints stay fixed. The search samples
midpoint changes up to 2 mm within the requested margin and checks
the arc with inner and outer line segments. Locked or grouped corners,
branches at the arc and unsupported shapes can prevent the shove.

Apply each `reshaped` entry in place by UUID, in the same transaction
as the other changes. Coordinates `a` and `b` are in nm. A non-null
`mid` denotes an arc. These items do not consume new IDs or appear in
`replaced` or `displaced`. Callers that cannot apply those edits must
omit `curves`. With `curves` enabled, `plan_board_shove` includes
the arc and both adjoining tracks in the same undo step as the new path.
It checks leases across both old and new copper. The `moving` list
remains preview-only.

The `router_probe.shove.main pair` fixture exercises a two-sided via move
and checks byte-exact undo before emitting the routed board.

## Open-board obstacle queries

Call `kb_doc_engine_dispatch` with `route.board_hits` to return unique
item indices and UUIDs, or `route.board_walk` to detour one segment on
one copper layer. Both are read-only. Example payload in nm:

```json
{"net":"","copper":150000,"edge":250000,"hole":200000,"path":[{"a":{"x":0,"y":0},"b":{"x":5000000,"y":0},"trace":{"net":0,"width":150000,"layers":1}}]}
```

The outer net name is authoritative for every leg. Empty means anonymous.
Layer masks use KiCad bit indices (F.Cu 1, B.Cu 4, In1.Cu 16). For walking,
optional keepouts are rectangles with min_x, min_y, max_x and max_y.
Collision and walk queries include cached pours by default. Shove
queries default to `cached_pours: false` in both preview and planning,
following KiCad’s PNS syncZone. Keepouts remain active in both modes.
Set `cached_pours: true` to protect existing fills when a refill is
unavailable. The existing `commit_checked_route` checks saved fills and
can reject a preview if those fills need updating.

`route.board_hits` checks full clearances by default. Pass `"slack": 500`
to allow a shortfall of up to 500 nm, KiCad's DRC epsilon. Clearances
at or below the requested slack stay strict. The value applies only to
this query and must be between 0 and 1,000,000,000 nm inclusive. Plain
`route.board_hits` (without `shove`) skips `track_width` limits so
pre-existing thin tracks can still be dragged against custom clearances,
keepouts, and `disallow` rules; `route.board_walk`, `shove`, via size
constraints, and `disallow` stay enforced.

Call `pcbnew.router.commit_checked_refill(mut source, delta, now, project, rules)`
under the document writer lock with a trusted route plan and a task
provider. It requires an exact base sequence, computes a full board refill
after staging the route, and submits changed zone texts and the route as
one transaction. A lease on a changed zone or its influence area blocks
the transaction. New DRC errors also prevent publication. Inspect the
returned `RouteReview` for status, issues and unchecked rules. Rebuild
the router snapshot and invalidate subscriber caches after publication.
This opt-in operation can change fills away from the route and incurs
full refill and DRC costs.

A rule area's edge is the limit itself, as in KiCad: no clearance is
added, a track may touch it, and `trace.clearance` does not apply. A
detour follows the edges of the area, so its hollows stay usable.

### Rigid-flex boards

Call `pcbnew.router.add_regions_from(mut b, source)` on a freshly parsed
board, before `snapshot(move b)`. `source` is the build as
`pcbnew.drc.structure_source(path, supplied)` returns it. Regions and
bends then become rule areas, and every operation on the snapshot
respects them: queries, walking, shoving, drags and the optimizer.
A copper layer is closed to tracks and vias wherever no region has it in
its stack. The curved part of a bend is closed to vias on all copper
layers, but tracks may cross it. The areas have an empty UUID and are not
part of the document. Reading the board again drops them, so call it
after each new parse, and again when the build changes. Without a closed
outline or regions it adds nothing. A through via is refused where its
region lacks one of the layers.

`pcbnew.router.layer_change(b, input)` answers a layer command during
routing. The input names the point (`at`), the current layer (`from`) and
a layer (`to`), a direction (`step`, 1 or -1), or a pair of board layers
(`"toggle":{"top":0,"bottom":2}`). Toggle routes from the top of the
pair to the bottom and from any other layer to the top. It ignores
visibility and respects region restrictions. The two layers must be
distinct and enabled. Omit `to` when using `toggle`.

Optional inputs include `structure`, `project`, the shown layers (`visible`)
and how to pick the via (`spans`: `through`, `smallest` or `board`).
Stepping passes over layers the region lacks. Asking for one by name is
refused with KiCad's message. The reply gives the layer, the start and end
of the via, its kind and, for a microvia over several layers, the stack
from the project to take it apart into.

For an explicit via command, add `via_kind` (`through`, `blind`, `buried`
or `micro`) with either `to` or `toggle`. This overrides `spans` and
bypasses automatic stack selection. With `"via_kind":"micro"` and
`"toggle":{"top":0,"bottom":2}`, a four-layer board steps from F.Cu
to In1.Cu or from B.Cu to In2.Cu. A direct `to` selects that layer.
Blind and buried commands use the endpoint layers to determine the type.
Any via spanning both outer faces is through.

For a through via with `toggle`, the caller may supply the nearest
ratsnest endpoint as `"anchor":{"layers":4,"hole_layers":0}`. Both
numbers are board layer masks. The hole mask defaults to zero. The
example targets B.Cu. A multilayer endpoint selects its first copper
layer in stack order. If its copper or hole spans the board, the
selected routing pair wins. An endpoint on the current layer switches
to the other member of the pair if the current layer belongs to it.

Build `router_probe.via_span.main` as `PROBE` and run
`python3 pkg/router_probe/via_span_oracle.py PROBE KICAD_SOURCE`.
The script compiles the via helpers from a trusted KiCad source tree
using a C++17 compiler. It checks every ordered pair of layer IDs 0–64
on even copper counts 2–32, including disabled layers and equal endpoints.
Each row covers automatic classification, explicit through, blind, buried
and microvia requests, then the target from each enabled copper layer.
The native probe matched all 67,600 classifications, 270,400 explicit
types and 1,149,200 targets from the reference checkout at `b4f63751`.
A separate comparison with the three functions in the installed Linux
17.4 `_pcbnew.kiface` produced identical rows. These checks cover layer
decisions independently of interactive routing.

`python3 pkg/pcbnew/region_oracle.py PROBE --boards 60 --seed 100`
compares with KiCad, where `PROBE` is `router_probe.selection.main`. It
has both engines straighten detours round regions and rule areas.

The obstacle
index covers loaded layer primitives, hole spans, edge strokes and
track/via keepouts. To enable rule evaluation, pass `project` as project
JSON text or `rules` as design rule text. A positive `drill` in nm also
enables this mode for proposed vias. For `route.board_hits`, pass
`"via_kind":"micro"`, `"blind"`, `"buried"` or `"through"` alongside
`drill`. Omission defaults to through. Unknown values reject the query.
The kind selects the project diameter and drill minima and applies to
via predicates in custom rules. The caller supplies the layer mask and
is responsible for choosing a valid span. Physical hole clearance applies even
against same-net copper. Either kind of user physical rule activates the
implicit 1 mm barcode separation unless a matching rule overrides it.

An unassigned pad with pin type `free` and a short net name starting with
`unconnected-(` permits electrical contact. The hole remains an obstacle
and physical constraints still apply. Once assigned a regular net name
the pad follows the usual electrical rules.

Walk-around tests a straight track against another straight track with
KiCad's integer hull allowance. An obstacle longer than one tenth of the
resolved clearance allows 5 nm of rounding, subject to the zero-clearance
clamp. A shorter or equal obstacle allows 1 nm. Detour construction
retains the full clearance. A direct walk preview can therefore succeed
where a strict `route.board_hits` query still reports a near-tangent pair.
The allowance does not apply to leases, shove checks or via obstacles.

These checks do not establish board containment. Candidate detours enclose
blocking shapes in capsules and may miss feasible paths. Each result is rechecked against
the parsed shapes. Final DRC and commit-time lease checks remain necessary.

Blood callers can retain board_index for an unchanged parsed board and
call board_hits or board_walk on the same worker. Queries temporarily
append a stroke to that snapshot's geometry pool. Use independent snapshots
for parallel workers. The handle ABI retains one lazy snapshot per document.
A sequence change invalidates the parsed board on the next query, including
after undo and redo. Changes to copper, hole, edge or cached_pours rebuild
the index on the existing geometry. Different net names, paths and
keepouts are evaluated anew. Closing the handle drops the snapshot.

`open_parsed_board` builds the editable document and router snapshot from
one syntax tree. Each retains its own source bytes so the router can
resolve custom properties after open. Temporary tracks and vias use their
proposed widths, diameters and drills in property conditions.

Seven alternating QPP runs of `router_probe.open.main` on CPU 14 measured
median shared-open peak RSS of 364,048 KiB with retained source and
334,868 KiB without. The plain first query after open took 4.35 ms with
retained source (median), excluding a 209.50 ms median open. The query
covered the segment at (119, 70.4) to (119, 72.4) mm on F.Cu. A separate
run adding a 1 mm clearance for `B.Width == 0.2mm` returned nine identical
hits on shared and lazy opens. That shared first query took 113 ms with
rule preparation included before the optimization below.

For collision and walk previews, `snapshot_preview`
can compile the rule index directly against the open board. Area,
courtyard, stack and path predicates still use full preparation. The local
index follows translations and track reshapes and is replaced when the project, limits
or rules change. Changing only the drill or via kind reuses compiled rules. The snapshot applies project settings during the
query and restores the board setup afterward. Project text variables,
barcode relettering and component assignments use full preparation. Targets and barcodes can still require a syntax pass for width.

The [via-kind probe](../router_probe/src/via_kind.blood) uses the first
through via as an occupied target and loads the sibling project and rules.
Run `blood build router_probe.via_kind.main --release -o "$OUT"` and
`"$OUT" "$BASE"` with the board path stripped of its extension.
The 69 MiB monkey corpus vme-wren board includes a 0.2 mm hole minimum
under the FPGA and DDR. The probe alternates 0.6/0.3 mm through vias
and 0.45/0.2 mm F.Cu to In1.Cu microvias (diameter/drill).

Three release runs on CPU 14 at `f47c45c` gave median first-query costs
of 256.59 ms through and 237.14 ms micro. After one warm-up, all 120
alternating replies matched the corresponding fresh snapshot byte for
byte. Median switch times were 8.72 ms through and 1.64 ms micro (60
each). Times include JSON decoding and reply encoding. They exclude
board loading, snapshot construction, client encoding and UI work.

Five alternating QPP samples per condition compared the first query
after shared open on CPU 14 with the previous implementation. Each rule
required 1 mm clearance. Every pair returned byte-identical hits.

| Condition | Hits | Previous median (ms) | Local median (ms) |
| --- | ---: | ---: | ---: |
| `B.Width == 0.2mm` | 9 | 99.47 | 4.23 |
| `B.NetName == '/Channel 2/RUN'` | 6 | 53.76 | 6.02 |
| `B.Diameter == 0.6mm` | 5 | 116.22 | 6.13 |

Repeating the comparison with QPP’s project settings gave the following
first-query medians over five alternating runs. Hit lists matched byte
for byte against full preparation in every run.

| Project query | Hits | Full median (ms) | Local median (ms) |
| --- | ---: | ---: | ---: |
| Project only | 4 | 58.79 | 6.50 |
| `B.Width == 0.2mm` | 9 | 52.75 | 7.62 |
| `B.Diameter == 0.6mm` | 5 | 44.89 | 6.07 |

Both comparisons exclude file I/O and document opening. Shove previews
and coedit plans use the same local index under the same eligibility
rules. With QPP project settings, tracing the existing F.Cu RUN segment
from (119, 70.4) to (119, 72.4) in shove mode took 6.24 ms median versus
69.20 ms with full preparation (five alternating runs on CPU 14 with
cached pours enabled). This measures a clear path with no displacement.
With cached pours, offsets of ±0.1 through ±0.5 mm in 0.1 mm steps
were rejected by both versions. With the new shove default all ten
offsets produced previews. Positive offsets of 0.4 and 0.5 mm each
replaced six items. These probes check preview results only. The two-lane
unit fixture checks actual displacement and byte-identical committed
board text against full preparation.

A release probe built with `blood build router_probe.obstacles.main` checked
each existing straight track as anonymous copper against its own layer.
Single-run measurements in milliseconds on this machine:

| Board | Self hits | Parse | Index | All queries | Before caching, one ABI call |
| --- | ---: | ---: | ---: | ---: | ---: |
| QPP | 9289/9289 | 109.76 | 1.91 | 55.63 | 123.0 |
| FCC | 1468/1468 | 9.53 | 0.27 | 5.71 | 9.3 |
| FM1 | 1993/1993 | 17.17 | 0.39 | 13.03 | 16.9 |

The ABI column includes serialization and parsing with a preallocated
buffer. The QPP call exceeds 50 ms. Self hits verify obstacle coverage
only and provide no evidence about false positives or DRC parity.


The compiled `router_abi_test.py` replay measured a single anonymous
segment query per board using a preallocated output buffer. Timings
cover the C call, including JSON decoding and response generation.
Warm statistics use 100 identical requests at the same document revision.

| Board | First call (ms) | Warm median (ms) | Warm p95 (ms) |
| --- | ---: | ---: | ---: |
| QPP | 114.134 | 0.0069 | 0.0072 |
| FCC | 9.768 | 0.0034 | 0.0036 |
| FM1 | 15.608 | 0.0036 | 0.0037 |

The replay checked that both source UUIDs were detected, only the retained
one remained after a merge, and undo restored the original hit set. QPP
still exceeds 50 ms on first use and may incur the same cost after edits.
These measurements cover collision queries only.

## Copper text differential

Run `python3 pkg/kicad_ffi/router_text_test.py LIBRARY BOARD` with the fork
CLI on PATH (or KICAD_CLI set) and its QA board
`qa/data/pcbnew/connection_width_rules.kicad_pcb`. This strict test reads
the six F.Cu labels from the CLI Gerber, samples the midpoint of every
stroke and two nearby points, and checks each label UUID through
route.board_hits. The back-layer control uses the same midpoints.

The 20220621 fixture stores the effective 40 µm bold pen width. Before
the loader fix, the router applied bold again and clamped the result to
50 µm. That produced 245 false positives among 425 front-layer misses.

For board versions before 20260826, the reader now divides an explicit
bold stroke width by 1.6, rounds to the nearest nanometre and keeps a
minimum of 2 nm to avoid automatic sizing. Outline faces keep their
stored widths. In this fixture the recovered base is 25 µm. KiCad uses
that base to align DRC shapes and the effective 40 µm pen to align the
Gerber strokes. The routing index uses the plotted placement for plain
copper stroke text and fields. Text boxes, knockout text and cached
outline glyphs retain their existing geometry.

The rebuilt C ABI matched all 2,244 probes against KiCad 10.99.0-bp.17.4
on this fixture, covering 1,258 front-layer hits, 425 front-layer misses
and 561 back-layer controls.

## Retaining a preview across track and via edits

After committing a rigid translation of a straight track or via, a Blood
caller can apply `pcbnew.router.translate_snapshot(mut snap, item_index,
uuid, delta)` with a `pcbnew.geom.P` displacement in nm. Supply the
original item slot and UUID. The caller must know that only the position
changed and apply each edit exactly once before the next preview.
Plain previews and most configured
previews retain their packed trees and use a second tree for changed
copper and drills. Shove and line selection query both. A translation
invalidates configured snapshots with `fromTo()` or `isStackedVia()`
conditions because it can change membership beyond the moved item.

For committed changes to straight segment endpoints and widths, use
`pcbnew.router.reshape_tracks(mut snap, changes)`. Each `TrackEdit`
contains the original `item` slot and `uuid`, both new endpoints
(`start`, `end`) and the new `width`, all in nm. The caller must verify
that layers, nets and other fields stayed unchanged. A batch with
duplicate slots, mismatched IDs, degenerate lines or out-of-range
geometry fails before any mutation. Successful updates reuse point
storage and refresh the plain and local rule indexes once per batch.
Full spatial and connectivity rule state is discarded.

Use `pcbnew.router.splice_tracks(mut snap, remove, add)` to append
ordinary straight tracks or replace a suffix of earlier appends. Pass
the removed UUIDs in original board order, followed by `NewTrack`
records in the order they appear in the committed document. Each record
has a UUID, existing net name, one copper layer bit in `layers`, both
endpoints and a width in nm. The caller must verify that each new item
is unlocked, with no group, mask, custom fields or other overrides.
Use an empty removal list for additions, and an empty addition list to
undo them. The operation checks IDs, geometry and nets before mutation.
It scans the existing item IDs on addition, reuses the packed base tree,
and invalidates spatial, connectivity and cached property bindings.
Boards with table cells require reopening after append because the
reader places cells at the end of the item list.

For deletions of original tracks, call `pcbnew.router.delete_tracks(mut snap, ids)`
with the committed removals only. This accepts unlocked, ungrouped
straight tracks when each named net already occurs on an earlier
surviving item. Use `splice_tracks` for deletion of an appended suffix.
The two operations use separate batches. Deleting original tracks
compacts the item list and remaps footprint ranges, tables, targets,
generated groups and live obstacles. Resolve item numbers again after
success. The plain packed tree retains retired entries and unused
primitives until the snapshot closes. The next configured query rebuilds
its rule state.

After the document undoes the most recent original-track deletion,
call `pcbnew.router.restore_tracks(mut snap, ids)` with exactly the
UUIDs restored by that undo, in any order. Deleted records reuse their
original geometry. Surviving tracks keep any later changes. The snapshot
retains one record per missing original track. Restore batches in reverse
deletion order. Reopen for a partial undo, an out-of-order undo or a
UUID that still belongs to an appended track. Resolve item numbers again on success.

For a mixed edit, keep the original UUIDs separate from the appended
suffix. For example, to replace an original segment while keeping its
UUID, call `delete_tracks` first and then append its replacement using
`splice_tracks`. On undo, remove that suffix with `splice_tracks` before
calling `restore_tracks`. An unrelated appended segment can remain in
place. The two calls are independent. Keep previews paused until both
succeed and reopen from the committed document if either fails.

The deletion replay removed 64 original tracks per board in a private
document and compared with a fresh parse. It then undid the document
edit, checked the original bytes and restored the snapshot. All item
UUIDs and net numbers agreed in order at both stages, as did 384
collision responses after deletion and 384 after restoration. The
following single-run measurements exclude document updates and
subsequent rule preparation.

| Board | Delete (ms) | Restore (ms) |
| --- | ---: | ---: |
| FCC | 0.256 | 0.122 |
| FM1 | 0.306 | 0.315 |
| QPP | 3.156 | 0.637 |

The [reshape probe](../router_probe/src/reshape.blood) appended 64 tracks
per board, removed them and reshaped 64 existing tracks. It compared
plain and project queries against fresh indexes after the append and
again after removal plus reshape. All 1,536 hit lists matched. Single-run
batch timings in µs include ID checks and exclude document changes,
initial index construction and queries.

| Board | Append | Remove | Reshape |
| --- | ---: | ---: | ---: |
| FCC | 69.2 | 18.1 | 17.4 |
| FM1 | 102.0 | 9.4 | 13.0 |
| QPP | 753.6 | 22.4 | 17.4 |

Run `blood run router_probe.reshape.main -- "$BASE"` with the board
path without its extension. These APIs update preview state only.
On false, discard the snapshot and parse the committed revision.
Do the same after reordering, zone refill and unsupported geometry
or metadata changes. The document remains authoritative for saving
and undo.

## Interactive routing and dragging

These are direct Blood functions in `pcbnew.router`. The caller owns the
gesture and commits only on an explicit fix. Use a board item index for
`seed`, a `Point` in nanometres for `cursor` and the same source revision
for each preview in a drag. Discard a refused preview.

- **Draw a single-layer route.** Start with `begin_gesture(origin, trace, start_diagonal)`.
  Call `gesture_move(mut g, mut board, index, cursor, leases, margin, budget)`
  for each motion. `gesture_fix(mut g)` transfers the current preview to
  `g.fixed`. `gesture_unfix(mut g)` removes the last fix, including every
  leg it contributed. Neither function writes the document.
- **Drag a straight segment.** Build `board_index(board, limits)` once.
  `drag_segment(mut board, index, seed, cursor)` returns `Option<LineChanges>`.
  Horizontal, vertical and diagonal segments move between two existing
  bends or with one or both ends loose. Each loose end moves perpendicular
  to the seed without a stub, while each connected flank keeps its outer
  endpoint fixed. Pads, vias and branches touching the swept seed block
  this simple drag. The replacements take over the mask layer and margin of
  the track they replace, as via drags and shoves do. A flank that differs
  in either counts as another track. The sweep stops at the first
  obstruction and rounds half-grid intersections toward the original line.
  Pass the result to `selection_delta(board, changes, actor, seq, ids, registry)`
  with one fresh UUID per segment in `changes.changed`.
- **Drag a via.** Create `snapshot(move board)`. Pass the project and custom
  rule contents to `preview_via_drag(mut snap, seed, cursor, project, rules, allow_tracks)`.
  Set `allow_tracks` to permit rerouting attached straight tracks.
  The nearest stationary junction stays fixed.
- **Shove during a via drag.** Use
  `preview_via_shove(mut snap, seed, cursor, project, rules)` for a
  single via with optional straight leads. A through via without
  post-machining can push movable tracks and through vias on other nets
  away from the landing or the new leads. If a direct route would use
  fewer lead segments than walking around an obstacle, the preview tries
  to push the obstacle while keeping stationary taps. If that fails, it
  keeps the walk or tries clearing just the landing and routing again.
  Displaced vias need a uniform diameter across layers and no machining.
  Each keeps its UUID and drill size and appears in `plan.companions`.
  The preview includes all replacement segments in the same `ViaDrag`.
- **Drag a stack.** For a loose microvia column or a generated stack,
  use `preview_stack_drag(mut snap, seed, cursor, project, rules)` instead.
  All members move by the same displacement. A shared coaxial landing
  trace moves once. Generated stacks also translate their origin. For a
  staggered stack, the router checks each via against the layer sequence
  and each connecting track against its two landings. Short hop lists
  extend at the saved pitch along the last direction, or along positive X
  from the origin when fewer than two points are stored. The edit preserves
  implicit points and the UUID of each connecting track. Select
  the stack by any member via.
- **Shove during a stack drag.** Use
  `preview_stack_shove(mut snap, seed, cursor, project, rules)` to try
  the ordinary stack drag first. When walking fails or a direct path
  saves lead segments, the translated vias, staggered bridges and
  attached leads can push movable straight tracks and through vias
  on other nets. Shared landings and bridge taps move each lead once. Each landing uses its own layer span, via type and drill.
  Displaced vias retain their straight leads and stay outside the generator.
  Each moving via must have a uniform diameter across its layers and
  no post-machining.
  All via previews return `Option<ViaDrag>`.
- **Commit the via preview.** Supply one fresh UUID per segment in
  `plan.tracks.changed` to `via_drag_delta(snap, plan, actor, seq, ids, registry)`.
  Existing via UUIDs and attributes survive the position edits.
  The [document commit](#co-editing-and-operation-deltas) checks the
  entire delta. Refill affected pours before assessing final DRC and
  rebuild the snapshot after a refill or track replacement.

Via previews check individual layer diameters and reserve the largest
annulus for leases. `isStackedVia()` and `fromTo()` refer to the connections
at drag start. Position rules see the proposed geometry. For backdrilled
vias, hole-to-hole spacing uses the largest tool on each stack whenever
the two holes share a layer. Copper clearance uses the enlarged bore only
on layers reached by machining. A removed annulus cannot carry a trace.
Straight tracks ending at staggered via centres reroute in the same edit.
A same-net straight lead with exactly one endpoint on the interior
of a staggered bridge follows the junction as the bridge moves. The
bridge stays in the generator and the replacement lead uses fresh
segment UUIDs. The new lead must meet project width and clearance
rules. A locked or grouped lead, an off-centre overlap or both lead
ends on the bridge prevent the move.
Nested generators, attached arcs, ambiguous off-centre taps and
locked members can prevent a move. Attached traces walk around obstacles.
When a landing hits another net's microvia column, the router can move
a blocking stack with its own generator and attached leads. It samples
eight directions in 0.1 mm coordinate steps within 2 mm. It tries up to
32 candidate positions per search. Stacks blocking the landing
can move in different directions. Each can push a chain of stacks by
its own offset. The limit is eight blocking stacks across all chains.
Each chain avoids the others' old sites and previously accepted
destinations. Each stack retains its own generator. If a later
branch is blocked, the router tries an alternative site on an earlier
branch, allowing eight extra branch searches across the whole shove.
Direct blockers joined by a straight centre-to-centre track first try
moving together. The track keeps its UUID and each generator moves
by the same offset. If that fails for two stacks with just one shared
track and no taps or staggered bridges, they can move independently.
The router then walks between the new endpoints around the displaced
copper. Supply one new UUID per replacement segment at commit.
Locked tracks and unsupported junctions can prevent the move. The search
can miss valid positions between samples. With custom rules the pair check
uses the full search radius as a clearance floor.

## Replaying router fixtures

Run from the workspace root. Set `QA` to the fork's `qa/data/pcbnew`
directory and `BASE` to a project board path without `.kicad_pcb`.

```sh
blood run router_probe.gesture.main -- "$QA/pns_regressions"
blood run router_probe.drag.main -- "$QA/pns_regressions"
blood run router_probe.via_drag.main -- "$QA/pns_regressions"
blood run router_probe.stack_drag.main -- "$QA/drc_via_stack"
blood run router_probe.backdrill.main -- "$QA/issue25021"
blood run router_probe.fanout.main -- "$BASE"
```

| Probe | What the result covers |
| --- | --- |
| `gesture` | `backspace1` recorded 334 events, 10 fixes and 9 unfixes. Both final segments matched. |
| `drag` | The 18-event ultrasound recording matched three removed UUIDs and three added segments by endpoints, layer, width and net. |
| `via_drag` | Issue 23449 completed 103 events. Four previews were movable. The recording has no committed result or expected cursor positions. |
| `stack_drag` | Fifteen via selections across six boards moved and undid exactly, including six generated-stack selections. Four selections across two non-stack boards were refused. Keep the sibling `via_stacks.kicad_pcb` beside `drc_via_stack/`. The probe sets a 0.075 mm annular minimum in memory. |
| `backdrill` | Four independent 0.1 mm moves, three on backdrilled vias. Each move preserved the via UUID, machining mask and bore size on reparse, passed Blood DRC and undid byte for byte. |
| `fanout` | The first eligible via with at least two attached tracks moves 0.1 mm in positive X. The probe commits in memory, refills a copy, checks Blood DRC error identities and verifies byte-exact undo of the route edit. |

On Linux, run the stack probe through the KiCad DRC loader with
`KICAD_CLI` set to the executable.

```sh
blood build router_probe.stack_drag.main -o "$TMPDIR/stack_drag"
python3 pkg/router_probe/stack_reopen.py "$TMPDIR/stack_drag" "$QA/drc_via_stack" --cli "$KICAD_CLI"
```

The probe emits committed bytes only after verifying undo. Original and
edited boards use anonymous buffers without project sidecars. KiCad 17.4
confirmed 33 moved via positions across 15 selections, each shifted by
(+0.1, −0.05) mm. The comparison checks finding type, severity, layer,
exclusion, item IDs and item positions. It normalizes the transient
board UUID for the missing outline and ignores marker positions and
message wording. The fixtures have existing errors. These are drag
checks and do not exercise the multi-stack shove search.

For a shove, give `fanout` a second argument containing a JSON request.
The probe loads the sibling project and design rules and allocates item
IDs for the preview. Add `"atomic":true` to exercise `commit_checked_refill`
and verify a single revision. Without it, the probe edits a private
document and refills a separate copy for comparison. This QPP request
detours from the
existing RUN track at x = 119 mm and reconnects at the other end.

```sh
blood run router_probe.fanout.main -- "$BASE" '{
  "net":"/Channel 2/RUN",
  "path":[
    {"a":{"x":119000000,"y":70400000},"b":{"x":119400000,"y":70400000},"trace":{"net":0,"width":200000,"layers":1}},
    {"a":{"x":119400000,"y":70400000},"b":{"x":119400000,"y":72400000},"trace":{"net":0,"width":200000,"layers":1}},
    {"a":{"x":119400000,"y":72400000},"b":{"x":119000000,"y":72400000},"trace":{"net":0,"width":200000,"layers":1}}
  ]
}'
```

With the QPP fixture, offsets of ±0.4 and ±0.5 mm in this connected
example all passed with zero errors after refill and byte-exact undo.
The two positive offsets replaced six items and created eleven each.
The two negative offsets added the three requested legs only. These
tests add a parallel path while leaving the original RUN segment in place.

Exit 12 means the error identities changed after refill. An isolated
test segment can introduce an open on the new item even if all displaced
copper remains connected. The probe includes that error. It compares
the rendered, refilled edit to the original board as loaded and checks
that undo of the route alone restores the input bytes.

### Native loader check on Linux

Append `--stdout` to either fanout invocation to emit the refilled
board bytes after the error and undo checks succeed. The Linux helper
passes that stream through an anonymous seekable buffer to the native
KiCad board loader. Supply the optional shove JSON as one more argument
after the base path. Pass `via-shove` there to require a via drag that
displaces at least one track on another net. Use `via-push-via` to require
a displaced via. Use `via-push-lead` to require fewer lead segments than
the ordinary walk on the same drag and displacement of foreign copper.

```sh
blood build router_probe.fanout.main -o "$TMPDIR/fanout"
python3 pkg/router_probe/fanout_reopen.py --exact-drc --cli "$KICAD_CLI" "$TMPDIR/fanout" "$BASE"
```

The helper runs `pcb downgrade --dry-run`. No downgraded board is
written. Compatibility messages describe potential changes on export
to an older format. The dry run establishes that KiCad can load the
rendered bytes. QPP reports 60 footprint simulation exclusions that
would be lost on downgrade.

With `--drc` or `--exact-drc`, the helper also runs KiCad `pcb drc --severity-all
--all-track-errors` on the original board and on the refilled edit.
KiCad reads the stored pours without refilling. The temporary board
alias retains the original basename and links to sibling project and
rule files, footprint table, local `.pretty` directories and worksheets.
Dependencies outside that layout may resolve differently.

- `--drc` counts each finding by section, rule type, severity, exclusion,
  layer and sorted item UUIDs.
- `--exact-drc` compares complete finding records, including marker and
  item positions, descriptions, exclusion comments and item order.
  Both modes preserve duplicate counts and ignore the order of findings
  within a section and metadata such as the report date.

KiCad 10.99.0-bp.17.4 matched all original finding records for a via drag and
a `via-push-lead` edit on each of FCC, FM1 and QPP. FCC retained 33
findings including eight active errors. FM1 and QPP had none.
The four connected QPP RUN offsets above and a 0.2 mm wide QPP
F.Cu GND shove at x = 91.2 mm from y = 71.2 to 71.6 mm also passed
with zero findings. In total, all 11 edits loaded and passed `--exact-drc`.

These probes leave the fixtures on disk unchanged. The recorded gestures
check final geometry where available. They do not establish equivalence
for every intermediate cursor position or for live editor interaction.
