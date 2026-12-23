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
| meander | single-segment path, extra, count | tuned path or null |

SketchRoute uses supplied connection order and offsets intermediate guide
anchors per lane. A* visits capsule corners with 45-degree elbows, default
margin 2 mm and budget 256 expansions per leg. For two-via fallback give
the connection alternate, via_width and via_layers covering the whole span.
Shove reroutes movable blockers between fixed endpoints. Split paths at
fixed junctions and rule changes before optimization.

Missing features include board selection and IPC commit, arbitrary polygons,
automatic lane assignment, recursive shove, mid-leg vias, arcs, general skew
tuning and drill, annulus and topology verification. Review candidates with
full DRC. Distance comparisons use f64. FFI integration remains pending.

## Verification

Run blood test src/router_tests.blood and blood check src/router.blood
src/router_oracle.blood. With blood on PATH and KICAD_CLI set to the fork,
run python3 router_oracle.py BOARD.kicad_pcb ... from pkg/pcbnew. The
driver reads tab-indented boards with UUIDs, matching projects and uniform
clearance. It compares straight track UUID pairs against clearance and
shorting_items reports, applying 500 nm DRC epsilon and explicit P/N and
+/- narrow pair gaps. Custom clearance rules and exclusions are unsupported.

Blood 0.0.20 isolated package passed 6/6 VM and 6/6 native tests. Against
CLI 10.99.0-bp.17.4 candidate counts were 4,902 QPP, 835 usb-test-board,
3,118 FM1 and 38 issue23868. Both sides reported zero violations for these
pairs. Positive cases are unit tests only. Router parity remains unverified.
