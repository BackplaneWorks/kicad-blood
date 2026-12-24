# KiCad Blood + GPUI — Feature Parity Matrix

Canonical parity ledger for porting `Backplane_KiCad` (`10.99.0-bp.17.4`) to **Blood** (`0.0.20`) + **GPUI** (`0.2.2`, Rust) with **zero wxWidgets / GTK / Qt / C++ UI**.

## 1. Reference Baseline

| Field | Value |
| --- | --- |
| Live C++ Oracle | `~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli` (`10.99.0-bp.17.4`) |
| Fork Source | `https://github.com/BackplaneWorks/Backplane_KiCad` (`aa7c2c7203` / `.ref/Backplane_KiCad` tag `backplane-kicad-v10.99.0-bp.17.3` `b4f63751`) |
| Upstream Base | KiCad `10.99.0` (`261e1b10f3`) |
| File Format Versions | Board: `20261031` · Schematic: `20261130` · Downgrade targets: `10.0`, `9.0` |
| Fork Companion Metadata | `<native-filename>.backplane.json` (preserves stock KiCad 10 compatibility) |
| Blood Toolchain | `blood 0.0.20` (`~/.blood/bin/blood`) |
| Test Corpus (Real Boards) | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1`, `kicad-symbols`, `kicad-footprints` |

**Status legend:**
- `Planned` — Scoped, not yet implemented
- `In Progress` — Active implementation on a wing
- `Implemented` — Builds & passes unit tests (`blood test` / `cargo test`)
- `Verified` — Passes real-board corpus / differential `kicad-cli` parity checks

---

## 2. Wing 1 — Toolchain, Core Data Model, FFI, IPC & CLI Exports

| Subsystem | Package / Path | Scope | Status |
| --- | --- | --- | --- |
| Workspace & Toolchain | `workspace.blood`, `.gitignore`, `.ref/` | Blood `0.0.20` workspace (`pkg/*`), shallow ref clone | Implemented |
| Architecture & C-ABI Contract | `docs/ARCHITECTURE.md`, `ffi/kicad_blood.h` | Shared Wing 1/2/3 architecture & opaque C-ABI header | In Progress |
| KiCad 10 S-Expression Engine | `pkg/kicad_sexpr` | Lossless round-trip lexer/parser/writer for `.kicad_pro`, `.kicad_sch`, `.kicad_sym`, `.kicad_pcb`, `.kicad_mod`, `.kicad_dru`, `sym-lib-table`, `fp-lib-table` | Verified (`scripts/test-roundtrip.sh`, 17 real files) |
| Exact Nanometer 2D Geometry | `pkg/kicad_geom` | `i64` nm points, segments, arcs, beziers, polygons with holes, bboxes, transforms, R-tree spatial index | In Progress |
| Document, Transactions & Co-Edit | `pkg/kicad_doc` | UUID-indexed document model, transaction log, undo/redo stack, actor attribution, `ISC_DEFERRED`/`IDS_DEFERRED` deferred-merge notices | In Progress |
| C-ABI FFI Library | `pkg/kicad_ffi`, `ffi/tests` | `cdylib`/`staticlib` exporting handles, edit commands, queries, zero-copy 2D display lists, hit-testing, `kb_ipc_dispatch`, `RefillZones` per-session cached `project`/`dru` rules (`6b9faeb`, `refill_rules_test.py`) | In Progress (`6b9faeb` landed; live-doc oracle suite landing from `w2-ffi`) |
| Backplane KiCad IPC Server | `pkg/kicad_ipc`, `pkg/kicad_ipc_server`, `scripts/test-ipc.sh` | NNG SP unix-socket framing (`REQ0`/`REP0`), `ApiRequest`/`ApiResponse` + `google.protobuf.Any`, descriptor-driven `DescribeApi`/`DescribeTypes`/`SearchApi`, `--describe` manifest, 21 advertised capabilities (+ `api-descriptor`/`api-introspection`, `footprint-partial-update`), 42 v2 RPCs, `KOT_PCB_FOOTPRINT` + `KOT_SCH_*` `GetItems`/`UpdateItems`, `FlipItems` (395×3 across 9 boards + asymmetric SOT-23-5 `<1 µm`), nested JSON + `.kicad_mbasm` assembly, 26 tests, 729/729 queries, 9 hierarchies, 257 co-edit checks (`1.2–1.3 ms` startup) | Verified (Core + Co-Edit + Rules + Routing + Replicate/Lib + Hierarchy + Footprints/Sch + FlipItems + Plan/Assembly); Partial on Sim/OpenEMS |
| CLI Exports (`blood-kicad-cli`) | `pkg/kicad_cli` | Native Gerber X2/RS-274X (all 37/37 plots incl. both silkscreens + 92,912 X2 primitives + 145 file attrs), Excellon drill, POS/CPL, BOM CSV/XML, DXF, STEP (`<2.3 ppm`), binary STL, glTF 2.0 GLB, OpenEMS `copper-json`, byte-identical IPC-D-356A (8,948 test points), native hierarchical `sch erc` (11/11) & `pcb drc` (FCC/FM1/QPP), plus `BLOOD_KICAD_BRIDGE` for `ipc2581`/`odb`/`jobset run`/legacy `upgrade` | Verified (`0.277 ms` median `--version` enforced `<1 ms` in `60051b6`; 46/46 CLI tests + `test-parity.sh` + `test-ipcd356.sh` + `test-cli-erc.sh` + `test-cli-drc.sh` + `test-step.sh` green) |
| Full Unicode / Newstroke Scene Font | `pkg/kicad_scene` | All 23,929 KiCad `newstroke_font.cpp` glyphs (2,953 non-CJK + 20,976 CJK `U+4E00..U+9FFF`), zero `?` fallbacks, `~{}`/`_{}`/`^{}`/`{var}` markup, exact `text_bounds` picking (`15879b3`) | Verified (`11/11` native + `11/11` VM, `test-core.sh` `44/44`) |
| Differential Parity Harness | `scripts/test-parity.sh`, `test/parity/` | Automated comparison of `blood-kicad-cli` vs `kicad-cli 10.99.0-bp.17.4` on real boards | In Progress |

---

## 3. Wing 2 — EDA Engines (Eeschema & Pcbnew)

| Subsystem | Package | Scope | Status |
| --- | --- | --- | --- |
| Schematic Model & Hierarchy | `pkg/eeschema` | Multi-sheet hierarchy, sheets, sheet pins, buses, local/global/hierarchical labels, power symbols, `sch-workflow` (`e9d06c4`/`ef35c62`), `library` (`4ee9913`) | Verified (`87de17c`: 1,112/1,112 exact nets across QPP/FM1/FCC; lossless KiCad 10 round-trip) |
| Schematic Connectivity & Netlist | `pkg/eeschema` | Pin-to-net resolution, KiCad `.net` (vE, multi-unit `tstamps`, `pinfunction`, flags/fields in `157d69c`), BOM CSV, `sym-lib-table` + `.kicad_sym` (`extends`) | Verified (`netlist_test.blood` 19/19 native, 3-board BOM & netlist parity; simulation in the `sim-run` row) |
| Schematic Annotator & ERC | `pkg/eeschema` | Spatial/multi-unit reference annotation (`workflow.blood` 489/490 real projects), ERC rules, library comparison, JSON/`.rpt` report, incremental cache (`erc*.blood`) | Verified (`fab07da`: 3/3 real boards identical & in order, 205/206 QA schematics, 6,414/6,414 items, 0 extra) |
| PCB Model & Polygon Booleans | `pkg/pcbnew` | Tracks, arcs, vias, pads, footprints, graphics, exact integer Y-sweep + X-bucketed polygon booleans & `ERROR_OUTSIDE` offsetting | Verified (`53d44a0`/`add6419`, 39/39 native + 39/39 VM) |
| Copper Zone Filler & Teardrops | `pkg/pcbnew` | Board perimeter clipping, `.kicad_dru` custom rules, clipped connecting-spoke thermals + opposing spoke bridging, area-based island pruning, teardrops, footprint-local zones, horizontal-ray `fracture()` | Verified (`add6419`: 0 zone errors, 0 unconnected & 0 triangulation warnings on QPP/FM1/FCC full multi-layer refills; 0.045%/0.073%/0.1005% oracle parity) |
| Stackup, Netclasses & Ratsnest | `pkg/pcbnew` | `.kicad_pcb` stackup + IPC-2141A microstrip/stripline Z0, `.kicad_pro` wildcard netclasses, DSU+Prim MST ratsnest, OpenEMS merged `copper-json` (`5bad090`) | Verified (`ratsnest_test.blood`, `openems_tests.blood`: 35/35 slabs, 3,840/3,840 vias, 3,234/3,234 net-layer buckets) |
| Design Rules (`.kicad_dru`) & DRC | `pkg/pcbnew` | Custom `.kicad_dru` parser/evaluator, parallel full and incremental DRC (`261dd5b`, 4,426 sampled moves agreed with full checks, worst-case latency still open), caller-owned `DrcCache` (`7530fcc`), strict-overlap `contacts()` (`a26d720`), `flex_drc` (`1c96cb4`) | Partial (3/3 project boards and 374/374 comparable QA reports in each of two caches with strict edge and endpoint checks at `de9056f`, subject to KiCad report caps) |
| Forward / Back Annotation | `pkg/eeschema`, `pkg/pcbnew` | Update PCB from schematic (UUID/path + ref relink, locked guard, `157d69c` multi-unit `tstamps`), geographic back-annotation | Verified (`update_from_sch.blood`, W3 `593180e`) |
| PCB Routers & Fork Engines | `pkg/pcbnew` | Interactive PNS (drag, shove, walk-around, differential pairs, tuning, OptimizeTracks), `rules_merge`, `structure`, `rigid_flex`, `assembly`+`multiboard` (`4c037ba`), `routing-plan` (`9f8205a`) | Partial. 109/109 router tests on VM and native. Assembly and multiboard 10/10, plan 6/6, replicate-layout 1,500 generated boards against live 17.4. [Drag coverage and limits](pkg/pcbnew/ROUTER.md#interactive-routing-and-dragging) |

---

## 4. Wing 3 — Native GPUI Editor, 2D GPU Canvas, 3D & Backplane Embed

| Subsystem | Package / Path | Scope | Status |
| --- | --- | --- | --- |
| Desktop App Shell | `gpui-app/` | Rust + GPUI 0.2.2, 172 SVG icons, dark and light themes, tooltips and command palette | In progress. All 172 icons checked in both themes at 100%, 125% and 150%. The gallery scrolls both themes together on compact displays. Warm first frame below 180 ms at median only. Overlapping X11 setup with Vulkan reduced the median from 194.4 to 174.2 ms across 44 paired QPP launches (release, RTX 5080, private Xvfb at 1500×950 and 1600×1000, before rebase). Faster in 35 pairs, below 180 ms in 24 launches. Host contention matters. Earlier `2164d9e` empty-window medians on a busy host were 124.5 ms on lavapipe and 371.5 ms on RTX 5080. |
| 2D GPU Canvas | `gpui-app/src/canvas/` | Layer stack, pan/zoom, hit tests, Unicode text and pin/pad outlines | Light canvas verified on Linux X11 with FCC board and schematic at 100%, QPP board and FM1 symbol at 125%, FM1 board and FCC footprint at 150%, and FCC review focus. Exported PNGs keep the dark palette. PCB visual checks passed on usb-test-board, Quad_Power_Profiler and MVAVE_FM1 at 100%, 125% and 150% on `a2b1f92`. Release `2164d9e`, QPP (54,558 primitives), five warm opens per driver with `KB_PROFILE_GPU=1 BENCH_SECONDS=5 scripts/bench_startup.sh 5 FILE`. First complete CPU paint median/max 2.7/5.9 ms on lavapipe and 1.8/2.7 ms on RTX 5080. Full board presentation median 1,348/422.6 ms respectively. A separate RTX run missed a 4 s timeout under heavy load. Text is drawn in KiCad's own letters with its pen, mirrored on the back, upright on turned parts and in saved outline fonts; compared side by side with KiCad's plots of all three boards, StickHub, Tiny Tapeout and the Thor baseboard. Schematics show net class colours, stroke colours and dashed lines, lightened where they are too dark for the canvas; the classes of all 1,112 nets of the three projects are KiCad's. After an edit these colours follow about a quarter of a second later. Buses, bus entries, sheet pins and labels follow their classes too, and so do net class labels and rule areas. Compared with KiCad's plots of the three projects, all 5,286 wires, buses and bus entries on 24 sheets have its colour and width, and all free text its place. On the Thor baseboard 287 of 293 nets get the class their labels give and none a wrong one. Parts marked Do Not Populate are grey with a red cross, on the same texts as in KiCad's plots. Bodies of parts have their outline round the fill. Junction dots that KiCad adds to older sheets are drawn (`46ef4ab`). Missing: classes from labels for six Thor nets (two names with bars, four on its USB debug sheet), the exact width of the cross over parts marked Do Not Populate (same as KiCad's on mounting holes, about 0.2 mm short a side on two parts with pins), fill colours picked for a library symbol's own body, new letters for a text in an outline font whose words are changed here (drawn in the stroke font until KiCad saves the board). |
| Schematic & PCB Editors | `gpui-app/src/editors/` | Hierarchy, symbol browser, BOM, tool options, inspector, checks and co-edit | Partial. On all three boards move/save/undo/save restored identical bytes. DRC and ERC counts match KiCad 10.99 on all three, honoring `.kicad_pro` DRC/ERC exclusions (`44f8efa`, `2b931c2`: active counts stay exact while excluded markers appear in the panel `Excluded` filter). Routes save and undo to identical bytes. Update PCB from Schematic leaves 0 schematic parity issues in KiCad after adding, deleting and re-linking parts, and undoes to identical bytes. Zone refill, saved and checked by KiCad without its own refill, adds no DRC issue on any of the three (`eb805b5`). With parallel `RefillBoard` (`495ee04`), one Linux debug run from desktop IPC request through editor refresh took 0.32 s on usb-test-board, 1.01 s on MVAVE_FM1 and 5.04 s on Quad_Power_Profiler (previously 5.7 s and originally 42 s). A separate QPP run took 2.65 s to prepare and decode 110 zone-layer results for 107 zones, before installation. On all three saved boards KiCad DRC without refill reported unchanged counts by issue type and severity, and one undo restored identical bytes. Differential pairs (key 6) route side by side with vias: replaying the boards' own pairs, with a click at each of their corners, redrew 1 of 1 on MVAVE_FM1, 10 of 15 on usb-test-board (8 of them end on new vias) and 0 of 2 on Quad_Power_Profiler. Length and skew tuning (keys 7 and 9) reached the test length in full on 20 of 40, 31 of 40 and 21 of 40 nets on usb-test-board, MVAVE_FM1 and Quad_Power_Profiler; most of the rest had no room. KiCad found no clearance errors or shorts on the results. Of 80 tuned nets, 76 measure within 0.2 mm of KiCad's own length; the worst is 2.2 mm off on an 873 mm net. The ratsnest shows what is unrouted, live, and matches KiCad's count on every net of nine boards with tracks removed, as far as KiCad's 499-line report goes. The Objects switches hide what they name, and hidden things are not picked; the last picture stays up while a switch redraws (`2b02b5a`). The net inspector lists every net's class, pads, vias, track length, length through vias and open connections, sorted by any column, filtered, live after edits, and lights the net up. Of the nets KiCad's length rule reported, 98 of 107 on usb-test-board, 191 of 199 on Quad_Power_Profiler and 141 of 154 on MVAVE_FM1 agree within 0.1 mm; the worst is +12VA on Quad_Power_Profiler, 276.6 for KiCad's 283.0 mm. With pushing on, single tracks and pairs move other tracks and vias aside, along their lines past free bends, and go round what cannot move. Tracks redrawn 0.1 or 0.2 mm nearer their neighbours found room 59 times of 154 on the three boards (29 of 157 before `543c1b6`), with no new KiCad DRC issue. The rest are refused, often because the neighbour ends at a pad beside the new track; KiCad's own router has not been compared on them. A pushed track leaves its line only beside what pushes it; where that finds no room, it shifts along its whole length (`0dece12`). Live on usb-test-board a pair's two vias pushed three tracks and two vias aside in one step. The nets being drawn stand out until they are done; a highlighted net lights its own pads, not their whole footprints, and only tints its pours. Pair tuning (key 8, `8e76576`) gives both halves the same bumps in one step: 1.5 mm fitted whole on 6 of 7 pairs on usb-test-board and on MVAVE_FM1's, 0.7 mm on Quad_Power_Profiler's. Live on all three, KiCad found no new issue, both halves grew alike, and undo gave identical bytes; KiCad measured 32.956, 65.934 and 27.000 mm for 33, 66 and 27. Live on `2164d9e`: a full pair on usb-test-board left KiCad 0 unconnected and no new issue. On MVAVE_FM1 and Quad_Power_Profiler the USB pairs ran side by side cleanly but could not be finished onto the far pads. Since then each half can leave or reach its pad alone when another pad is between them: MVAVE_FM1's pair is drawn whole between U101 and U201, and Quad_Power_Profiler's between U1101 and U1102, from either end, without a new DRC issue. The person still leads the way: Quad_Power_Profiler took one click between the ends and MVAVE_FM1 three, none of them exact (0.25 to 0.5 mm off still finishes; both also done live in the app; MVAVE_FM1 only with clicks along its one open gap, other routes can be refused). Four short runs on usb-test-board still cannot be drawn. Typed length and skew tuning landed within 0.06 mm of the target by KiCad's own measure where checked, except skew on Quad_Power_Profiler, which had room for only 0.7 of 4.4 mm. Each undid to identical bytes. Board Setup edits the stackup, layer count, constraints, net classes, track/via/pair sizes, severities and `.kicad_dru` rules. On all three boards KiCad's DRC applied the saved limits, class and rule, an unchanged project was written byte for byte, a stackup edit changed only its own lines and undid to identical bytes. Save writes every changed sheet of the schematic; Update PCB opens the board itself and waits until all sheets are saved. Pushing single tracks aside: five of five live cases on Quad_Power_Profiler and MVAVE_FM1, no new DRC issue, undone to identical bytes. Sheets used more than once show, find and rename the references of the copy on screen; for every symbol of the three schematics (1,648) these match KiCad's netlist, and a rename reaches it, changes two lines of the file and undoes to identical bytes. Before, a rename changed only the text on screen. Every wire on the three schematics (repeated sheets counted per copy) shows its net under a name in KiCad's netlist, and only bus labels show none; whether each is the right net was not compared wire by wire. The highlight key lights the whole net on the sheet (`28d7c36`). Go to the Selected Part (toolbar, Ctrl+K) goes from a part, wire or track to the same part or net in the other editor and opens the right copy of a repeated sheet: checked live on all three projects. On one MVAVE_FM1 and one Quad_Power_Profiler route a pair drawn with the mouse pushed other nets aside, ended connected without a new DRC issue and undid to identical bytes; after `a159722` MVAVE_FM1's also keeps following the mouse after a click that pushed. Change Symbol gives placed parts another library symbol and keeps number, value, position and own fields; on four real parts of the three projects, one with five units, KiCad's netlist kept every net's pins, ERC had no new message and undo restored identical bytes. Units on other sheets are named, not changed. Update Symbols from Library brings drawings and pins up to date on every sheet and keeps all text: after the hub's and MVAVE_FM1's own libraries were edited, it cleared all five of KiCad's symbol mismatches, and on the 17 unedited sheets it finds nothing to update, as KiCad does. Update Footprints from Library brings pads and drawing of a board's parts up to date and keeps nets, texts, fields and clearances: KiCad's own mismatch count went from 5 to 0 on usb-test-board and from 117 to 1 on its Tiny Tapeout demo, where the last one is a mask setting the board has of its own. MVAVE_FM1 needs nothing, as KiCad says; Quad_Power_Profiler had 15 parts with silkscreen lines wider than in the library, which KiCad does not report, and the library's finer lines then give 30 line width warnings. On KiCad's StickHub, CM5 and other demos with parts on the back it added no DRC issue. 3D models that differ are only exchanged on selected parts, and library fields are not added to parts. Footprints holding groups are left as they are. Change Footprint gives parts another footprint; on four parts of each board every pad kept its net, and undo restored identical bytes. The chooser finds footprints by any words of their names, also for placing, and shows no picture. Footprints now come from the KiCad that runs the checks. Old `(module …)` files, as easyeda2kicad writes them, can be placed: 53 of 53 read as after KiCad's own upgrade. The symbol browser lists every installed library (22,900 symbols) and places from project libraries; the macOS and Windows library folders have not been tried. A sheet in the background that Annotate or another program rewrote is read again when opened, unless it has unsaved changes. Saving a board or sheet checks for a disk change before replacing the file. The editor keeps pending edits for Save As. On all three boards and their USB_Output, audio and channel sheets, a human save succeeded after an API save, then an external replacement blocked overwrite and Save As recovered the edits. The routing plan (Ctrl+Shift+R) is drawn over the board in KiCad's file format and shaped with the mouse: corridors, planes and notes are drawn, moved, reshaped, widened, ordered, merged, split, moved to another layer, approved, rejected, locked and undone; lines lead to the pads of the parts named in the plan, a column shows every planned layer, and the panel gives the likely length and skew of each bus, equal to KiCad's on all three boards. Approving is not reachable from the editor's sockets. KiCad 10.99 read plans drawn, reshaped and split here with the same content. Seen on all three boards at 100, 125 and 150 %; the mouse edits were made on usb-test-board, splitting on Quad_Power_Profiler too. KiCad's plan view does not start the routing either; that is `RoutePlan` over IPC (row Floorplan & Placement). Plan changes have their own undo, in plan view. Cut, copy and paste (Ctrl+X, C, V) use KiCad's clipboard text, so parts go between sheets, boards and KiCad: on usb-test-board and the `pic_programmer` demo pcbnew and eeschema took what was copied here, and the app what they copied, with footprints written as the board's format has them. Every sheet used once was cut and pasted in place on all three projects and KiCad's netlist kept all parts and nets; a third of the parts and copper of each board, and KiCad's DRC counts stayed; undo gave identical bytes. Pasted symbols whose number is taken get the first free one, on sheets used more than once `?`. Whole board groups and hierarchical sheets can be copied too. Tracks (KiCad's keys): `U` grows a selection to the next via, pad or junction, then to the pads, then to all that is joined; from five starts on usb-test-board and `pic_programmer` it selected exactly what pcbnew selected in all 15 steps, with one departure, that a track up to 10 nm beside a pad's centre still counts as joined to it. Select or deselect the net's tracks, unroute the selection to its pads, Backspace to take a route back piece by piece, Shift+Delete, lock and unlock (`L`), track width (`W`, Shift+W) and via size (`'`, `\`) from Board Setup, copper layer (`+`, `-`). Several items change in one undo step; KiCad read back every lock and size written on all three boards. Seen live on usb-test-board only. `U` on a pad starts from its whole footprint, and lines that are not copper do not grow. Edit Tracks & Vias, Global Deletions and Swap Layers (command palette) change many items in one undo step, with filters by net, net class, layer, size, selection and lock, and say before how many. On working copies of all three boards undo restored identical bytes, and KiCad read back the same board after F.Cu and B.Cu were swapped. Their results were not compared with KiCad's own dialogs. "As the net class has it" leaves out custom rules, annular rings and via protection are not offered, and a swap leaves its zones unfilled until `B`. Move Exactly (Shift+M), Position Relative (Shift+P, from a part or an origin) and Create Array (Ctrl+T, grid or circle, copies numbered on or the selection itself arranged) follow KiCad's source, each in one undo step. On all three boards undo restored identical bytes after 45° moves and 30° copies of up to 36 mixed items, and KiCad read back every position, outline and fill area the same. The dialogs were not run side by side. Two departures: the original stays first in the array, where KiCad moves it to the last place, and "arrange" goes by reference, not by the order of clicking. Text boxes, pictures, dimensions and tables turn by quarters only. `O` adds the parts at the end of the open connections. A selected zone or drawing shows handles: drag its corners, sides, ends, centre or curve points, add a corner or split a line or arc (Ins), remove one (Shift+Ins). Outlines that would cross themselves are refused. Zones go up or down in priority among those they overlap, by KiCad's rules, and are emptied with Ctrl+B. Up to 60 zones and drawings a board were changed on all three: undo restored identical bytes and KiCad read back every point. A changed zone keeps its old copper until `B`. Outlines with arcs in them, text boxes, pictures and pads have no handles yet, and zones cannot be merged or cut. Dimensions of all five kinds are drawn with `Ctrl+Shift+H` (aligned, orthogonal, radial, leader, centre mark), start from the project's defaults, have handles for their ends, line and text, and show and set their units, precision, text and style in the properties. On six KiCad sample boards all 358 lines lie within 0.00005 mm of KiCad's plots, and KiCad read back new and changed ones the same. Dimensions inside footprints are not drawn this way yet. The drill and placement file origin and the grid origin are set with a click, which takes corners, ends, middles and centres of items nearby, or reset; both are marked and the grid starts at its origin. On all three boards undo restored identical bytes and KiCad read both back. Find (Ctrl+F, F3) lists parts by any field, labels, text and sheets across the project, or a board's parts, nets and text, and goes there. Replace (Ctrl+Alt+F) changes text on all sheets of a schematic after showing each change; on the three projects KiCad's netlist kept every net's pins, except where a net was renamed without its bus, which the app warns about. The Symbol Fields Table shows every part of the project once per copy of its sheet, alike parts in one row by any fields, starting with the project's own BOM columns from KiCad. Values, marks such as DNP, new and renamed fields are typed or pasted from a spreadsheet and written to all sheets together, or to none. Its part list has the same lines as `kicad-cli sch export bom` on usb-test-board, MVAVE_FM1, Quad_Power_Profiler and the Thor baseboard, grouped and not (one row of Thor stands elsewhere). An edit of 16 parts on four copies of a sheet was read back by KiCad with nothing else changed. KiCad's named BOM views can be loaded, switched and saved to the project (`fa32191`). Its CSV formats are those of the project and can be edited (`d7e883f`, `c7c6cd4`: the same lines as KiCad's on all three projects); variants that exist can be chosen, edited per part and exported (`5f14dbe`). Not there: making and deleting variants, marks a part inherits from its sheet, text variables written out in the part list. Edit Text & Graphics Properties (command palette) changes layer or colour, font, size, pen, bold, italic, alignment, visibility and line style of many texts and drawings on a board (one undo step) or on all sheets of a schematic (one undo step per sheet), to typed values or, on boards, those of Board Setup; filters by kind, layer, part and library, and it says before how many will change. With every text and line of the three boards and of three schematic sheets changed at once (up to 23,020 items), undo restored identical bytes and KiCad read back the same number of each; 16 texts on MVAVE_FM1 are missing there, which KiCad drops from the untouched file too. Live on usb-test-board a new height reached its four board texts and nothing else. KiCad's own dialog was not run beside it. Not there: filter by net, centring texts on their footprint, the direction of labels, Board Setup's dimension settings. Import Graphics (Ctrl+Shift+F) brings DXF and SVG files onto a board or a sheet, with the mouse or at a point, in one undo step: scale or width, line width, one layer or one for each layer of a DXF, gaps closed, all in a group. Outline and front silkscreen of all three boards, exported to DXF by KiCad and imported again, came out of KiCad's next export twice, every one of the 53,148 lines, arcs and circles within 2 nm of its twin; undo restored identical bytes. Live, KiCad's own test drawing (243 items) went onto usb-test-board and an SVG with a hole onto its sheet, and KiCad read both. Not there: binary DXF, hatches, dimensions and texts of an SVG (counted in the form, not brought in), pictures traced into outlines, import into footprints and symbols, the preview. Ellipses become Bézier curves, where KiCad has a shape of their own; closed SVG outlines stay lines and curves, where KiCad makes a polygon. |
| Page Settings | `gpui-app/src/editors/pane/page_settings.rs` | Paper size, orientation, custom dimensions, title, date, revision, company and nine comments | Linux verified with `14b5950`, `bd511cd` and `81b4f48`. On all eight files (FCC, FM1 and QPP boards and child sheets plus the stock multichannel mixer board and schematic without prior title blocks), `page_settings_real_document` used Save As to create a temporary copy, changed paper to A5, title and comment 9 together, saved, reopened and checked the fields. A stale Apply was refused. One Undo and Save restored the original bytes. With the worksheet fix in `db850d0`, Apply and Undo changed the visible title on FM1 audio at 100% and QPP ADC at 125%. FCC PCB at 150% checked in the dialog only. Native macOS and Windows runs remain unverified. |
| Review Focus | `gpui-app/src/canvas/review.rs`, `engine/review.rs`, `editors/schematic_review.rs` | Lit nets and parts, dimming, notes, unrouted connections, banner, live IPC and PNG | Checked live on all three boards and one schematic (`df777e7`). Finished boards show nothing unrouted. All 505 local named nets connected to components across 17 schematic files match KiCad 10.99 netlist component sets, including the 29 formerly skipped aliases. Verified live project-name focus on QPP channel and separate GND2 and +3V3_{ISO} highlights on FCC. Local labels remain available if the project netlist cannot be read. |
| Symbol & Footprint Editors | `gpui-app/src/editors/library/` | Graphic tools, pin/pad table, units, alternate bodies, derived symbols, footprint creation and model paths | Verified. 23/23 unit tests pass; `stock_libraries_round_trip` passed across all 38,310 installed KiCad 10.99 `.kicad_sym`/`.kicad_mod` files (35,567 byte-identical, 2,743 generator-relaid, 0 differ). Live GUI + `kicad-cli 10.99` plot parity verified for graphic tools, pin/pad tables, multi-unit & alternate bodies (`4c7b4bb`), derived symbols, `kicad_footprint_lib` wrappers (`ac01e7c`), new footprint creation (`6b0758d`), and 3D model chooser (`6ed8c8a`). |
| 3D Viewer | `gpui-app/src/viewer3d/` + `sexcrandr` | SexyRendr only. Native studio, layer and camera controls, scene cache, selection locator, reload, PNG save and clipboard | Linux X11 child window verified on all three boards. Cold Linux GPU captures with Blood CLI 3457c02, no classic KiCad bridge, the STEP mesher and SexyRendr helper 7e8ddf201b passed on FCC, FM1 and QPP (26.30, 9.44 and 18.98 s including preparation and PNG capture with an unoptimized CLI). The ignored test `blood_only_scene_capture` checks the private scene, eleven assets and the 960 × 640 PNG. With the CLI discovered via `BACKPLANE_KICAD_BLOOD`, FCC reopened from the in-process scene cache in 37.2 ms excluding GPU startup. Requires the SexyRendr bundle and Blood CLI. Use `BACKPLANE_STEP2GLB` for a separately installed mesher. Linux X11 and Windows dock Studio by default. macOS displays the native renderer’s `--serve` frames in GPUI. Use `KICAD_BLOOD_STUDIO_STREAM=1` for the same mode on Linux and Windows or `KICAD_BLOOD_STUDIO_WINDOW=1` for a separate window. Linux FM1 stream verified at 100% and 150%, including orbit, zoom, Top, Flip, component visibility and live-camera clipboard PNG (2560 × 1406). Roll, background, exposure and aperture commands require the updated companion (`bed03e8265`). Wing 4B verified standalone macOS ARM64 Metal with the same companion. On e6cbfef, `blood_only_scene_capture` passed on FCC (5.15 s), QPP (9.16 s) and FM1 (7.63 s). On 829a837, `studio_stream` passed on all three with Top → Copy → Exposure +1 EV → Save. Both 2560 × 1706 PNGs decoded independently on each board and mean luma increased on all three. The harness intercepted clipboard and path selection, so the macOS clipboard and save dialog remain unverified. Windows GNU compile passed. Native Windows docking still needs a runtime check. |
| Backplane Embed View | `gpui-app/` (`KicadBloodPane`) | Direct GPUI pane for 2D editing, IPC client and authenticated hub handoff | Linux X11 verified. `cargo run --example embed -- FILE NET` mounts the pane inside a GPUI host without a socket. Confirmed complete frames, focus readback and clear with unchanged document sequence on all three boards (GND) and QPP channel (/Acquisition/VDAC1). NNG takeover and revocation tested separately (`39a605d`). Windows GNU compile check passed. Windows and macOS runtime checks remain open. Wing 4 tracks desktop, host and web integration. |

---

## 5. CLI Export Parity Matrix (`blood-kicad-cli` vs `kicad-cli 10.99.0-bp.17.4`)

| Export Command | Format / Spec | Module | Oracle Tested | Status |
| --- | --- | --- | --- | --- |
| `pcb export gerbers` | Gerber X2 / RS-274X (`%TF.*`, `%TA.*`, rounded/custom pads, mask/paste margins, named X2 nets, `--no-netlist`, Unicode Newstroke) | `pkg/kicad_cli/src/gerber.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`cf0b025`, `a59661d`: all 37/37 plots incl. both silkscreens — 37,581 flashes, 53,053 strokes, 2,278 regions, 92,912 X2 primitives, 145 file attrs, 3 `.gbrjob` project IDs match KiCad) |
| `pcb export drill` | Excellon metric/inch (`M48`, `FMAT,2`, `T*C*`, PTH/NPTH split or merged, oval `G85` slots, X2 comments) | `pkg/kicad_cli/src/drill.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `pcb export pos` | CSV (`Ref,Val,Package,PosX,PosY,Rot,Side`) & ASCII table (`mm`/`in`, side filter, Y-negated) | `pkg/kicad_cli/src/pos.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `pcb export bom` | CSV (`"Refs","Value","Footprint","Qty","DNP"`, grouping & DNP) | `pkg/kicad_cli/src/bom.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `sch export bom` | Schematic BOM CSV (hierarchical sheet traversal, grouping) | `pkg/kicad_cli/src/bom.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `sch export python-bom` | Legacy KiCad XML BOM (`<export version="E">`, `<design>`, `<components>`) | `pkg/kicad_cli/src/bom.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `pcb export dxf` | AutoCAD DXF (`AC1009`/`R12`, `HEADER`, `TABLES`, `ENTITIES`: `LINE`, `ARC`, `CIRCLE`) | `pkg/kicad_cli/src/dxf.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`test-parity.sh` passing) |
| `pcb export svg` / `sch export svg` | SVG 1.1 vector plot | `pkg/kicad_cli/src/svg.blood` / `pkg/kicad_plot` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | In Progress (`pkg/kicad_plot` full plotter in flight) |
| `pcb export pdf` / `sch export pdf` | PDF 1.4 vector plot | `pkg/kicad_cli/src/pdf.blood` / `pkg/kicad_plot` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | In Progress (`pkg/kicad_plot` full plotter in flight) |
| `pcb export copper-json` | OpenEMS copper polygons + stackup Z-heights + vias (`schema_version: 1`) | `pkg/kicad_cli/src/copper_json.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Implemented (`b04d23b`; exact stackup/vias/bbox on FCC, unmerged polygons) |
| `pcb export ipcd356` | IPC-D-356A 80-col bare-board test netlist (`NNAME` aliases, `317`/`327`, aux origin, tenting) | `pkg/kicad_cli/src/ipcd356.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`48608d7`, `scripts/test-ipcd356.sh` `cmp`-identical on 8,948 test points) |
| `pcb export ipc2581` | IPC-2581C XML (routed to `BLOOD_KICAD_BRIDGE` by default; `BLOOD_KICAD_UNVERIFIED=1` runs partial native emitter for `test/parity/interchange_diff.py`) | `pkg/kicad_cli/src/ipc2581.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Bridged (`3a385a7`; native emitter partial, missing full BOM grouping/packages/padstacks/arcs) |
| `pcb export odb` | ODB++ v8.1 (routed to `BLOOD_KICAD_BRIDGE` by default; `BLOOD_KICAD_UNVERIFIED=1` runs partial native emitter for `test/parity/interchange_diff.py`) | `pkg/kicad_cli/src/odb.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Bridged (`3a385a7`; native emitter partial, missing `eda/data`, netlists, layer naming & zip/tgz) |
| `pcb export step` / `stl` / `glb` | AP214 STEP substrate (`<2.3 ppm` vol / `<10 µm` bbox), binary STL, glTF 2.0 GLB (W4 `--board-only`/`--no-board-body` flags noted for native GLB) | `pkg/kicad_cli/src/{step,mesh3d}.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`scripts/test-step.sh` passing STEP `<2.3 ppm` + GLB + STL) |
| `pcb upgrade` / `sch upgrade` | Current KiCad 10 files handled natively (`48889e2`); older format versions routed to `BLOOD_KICAD_BRIDGE` (126-file oracle in `test-parity.sh`) | `pkg/kicad_cli/src/jobset.blood` | 126 QA + real files (`upgrade_diff.py`) | Bridged (5/126 current files native, 121/126 older formats bridged) |
| `jobset run` | `.kicad_jobset` execution (routed to `BLOOD_KICAD_BRIDGE`) | `pkg/kicad_cli/src/main.blood` | `scripts/test-cli-bridge.sh` | Bridged (`3a385a7`) |
| `sch erc` | Native hierarchical ERC with project settings, JSON & `.rpt` reports, severity filters, units, exit codes | `pkg/kicad_cli/src/erc.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`1d74436`, `scripts/test-cli-erc.sh` 11/11 checks passing) |
| `pcb drc` | Native DRC via `pcbnew.drc` (`-o`, `--format json\|report`, `--units`, `--severity-*`, `--all-track-errors`, `--exit-code-violations`; `--schematic-parity`/`--refill-zones` bridged) | `pkg/kicad_cli/src/drc.blood` | `Quad_Power_Profiler`, `usb-test-board`, `MVAVE_FM1` | Verified (`e5f0a5e`, `a51d35e`, `scripts/test-cli-drc.sh`: FCC 22/22, FM1 0/0, QPP 0/0) |
| `sch export netlist` | Opt-in `BLOOD_KICAD_BRIDGE` fallback (`eeschema.erc.Model` available natively via IPC/FFI) | `pkg/kicad_cli/src/main.blood` | `scripts/test-cli-bridge.sh` | Bridged |

---

## 6. Backplane Fork Capabilities Matrix (`10.99.0-bp.17.4`)

Audited from `kicad-cli api-server --describe` (49 capabilities) and `.ref/Backplane_KiCad/api/proto/backplane/*.proto` (15 proto services). `kicad-blood-ipc --describe` advertises only capabilities verified in full (currently 20 + `api-descriptor`/`api-introspection` when descriptor is configured):

| Proto / Area | Capabilities (`api-server --describe`) | Target Package | Status |
| --- | --- | --- | --- |
| Core Headless IPC | `api-server`, `parent-pid`, `capabilities`, `idle-exit`, `shutdown`, `api-descriptor`, `api-introspection`, `headless-no-lock`, `footprint-partial-update` (`headless-pcb`, `headless-sch`, `export-v10`, `no-load-migration`, `global-tables-seeded`) | `pkg/kicad_ipc`, `pkg/kicad_ipc_server` | Verified (`e9132f9`, `9ae4e31`, `99972a1`, `2295159`, `9aa55c9`, `38d673b`, `eb58548`: 729/729 oracle diffs, 9-project `GetSchematicHierarchy`, `KOT_PCB_FOOTPRINT` + `KOT_SCH_*` `GetItems`/`UpdateItems`, `FlipItems` 395×3 across 9 boards + SOT-23-5 `<1 µm`, `DescribeApi`/`DescribeTypes`/`SearchApi`, `1.2–1.3 ms` startup) |
| Co-Edit & Attribution (`coedit.proto`) | `coedit`, `task-gate-reads`, `api-handler-order`, `api-field-fixes` (`ISC_DEFERRED`, `IDS_DEFERRED`, actor undo isolation, notices) | `pkg/kicad_doc`, `pkg/kicad_ipc` | Verified (`1ba640c`: `scripts/test-ipc.sh` 257 co-edit checks + `scripts/test-coedit.sh` green) |
| Routing & Optimization (`sketch_route.proto`, `optimize_tracks.proto`) | `sketch-route`, `sketch-route-width`, `sketch-route-2`, `optimize-tracks` | `pkg/pcbnew`, `pkg/kicad_ipc/src/routes.blood` | Verified (`0246eef`, `9fe537b`, `7d012aa` DRC-checked v2 `CommitRoute`) |
| Rules & DRC (`coedit.proto`, `.kicad_dru`) | `rules-merge`, `rules-insert-position`, `drc-zone-guard` | `pkg/pcbnew`, `pkg/kicad_ipc/src/custom_rules.blood` | Verified (`0bf443f`: reads, upserts, insert-before/first, removals, per-client 3-way `Set` merge on QPP/FCC/FM1; advanced rule options open) |
| Floorplan & Placement (`plan.proto`, `replicate_layout.proto`) | `routing-plan`, `plan-keys`, `plan-view-api`, `plan-select`, `replicate-layout` | `pkg/kicad_ipc/src/{backplane_meta,replicate_lib}.blood` | Partial (`1846717`, `3242b74`, `9fe537b`, `335c3c1`: `ReplicateLayout`, plan editing, & live `VerifyPlan` wired; `RoutePlan` returns `UNIMPLEMENTED`) |
| Library & Symbols (`footprint_library.proto`) | `footprint-library`, `library-authoring` (`symbol-from-libid`, `footprint-partial-update`, `sch-workflow`) | `pkg/pcbnew`, `pkg/kicad_ipc/src/replicate_lib.blood` | Partial (`1846717`, `4669aa6`, `3242b74`: `SaveFootprintToLibrary` wired; `sch-workflow`/`symbol-from-libid` in progress) |
| Board Structure & Rigid-Flex (`structure.proto`, `rigid_flex.proto`, `assembly.proto`, `multiboard.proto`) | `board-structure`, `rigid-flex`, `assembly`, `multiboard` | `pkg/kicad_ipc/src/{backplane_meta,assembly_electrical,assembly_nested}.blood` | Partial (`15b0123`, `9fe537b`, `4739044`, `3595499`, `335c3c1`, `7dd00a3`, `8e34f5f`: structure, rigid-flex, multiboard, nested JSON + `.kicad_mbasm` assembly read projection (`multiboard-mezzanine` 11.6 mm standoff), 1,521-footprint `ListAssemblyComponents`, mates/linked electrical snapshots/multi-instance STEP wired & live-tested; `ApplyMultiBoardEco`, folded boards & part STEP open) |
| Simulation (`sim.proto`, `openems.proto`) | `sim-run`, `sim-run-points-cap`, `sim-thin-minmax`, `sim-frame`, `em-sim-frame`, `openems` | `pkg/kicad_ipc/src/openems_sim.blood` | Partial (`77b64c1`, `3242b74`: settings/models/setup wired; `ngspice` runs through `eeschema.sim` in the standalone server; `openEMS` solver execution excluded until verified) |
| Embedded Host UI (`embed.proto`, `lifecycle.proto`) | `embed-autopanels`, `embed-gl-fallback`, `comment-key-63`, `runaction-frame`, `pcb-sync-3d` | `pkg/kicad_ipc/src/embed.blood`, `gpui-app/` | In Progress (`KicadBloodPane` + `kb_ipc_dispatch` live embedded server) |

### Wing 2 Measured Wall-Clock Benchmarks (`scripts/bench-compare.sh --markdown`, `2f6ecde`, median of 3 cold runs)

| Benchmark | `kicad-cli 10.99.0-bp.17.4` | `kicad-blood` | Speedup |
| --- | ---: | ---: | ---: |
| Cold CLI `--version` | 131.17 ms | 0.32 ms | 416.2× |
| IPC `--describe` manifest | 126.87 ms | 0.39 ms | 327.9× |
| IPC `start -> first reply` | 129.64 ms | 1.09 ms | 118.4× |
| Export gerbers (QPP / FCC / FM1) | 819.0 / 349.1 / 351.1 ms | 219.8 / 60.2 / 77.0 ms | 3.7–5.8× |
| Export drill (QPP / FCC / FM1) | 865.0 / 264.5 / 275.5 ms | 190.6 / 25.4 / 29.1 ms | 4.5–10.4× |
| Export pos CSV (QPP / FCC / FM1) | 812.3 / 302.8 / 243.8 ms | 183.2 / 29.1 / 38.3 ms | 4.4–10.4× |
| Export BOM CSV (QPP / FCC / FM1) | 944.9 / 321.1 / 335.1 ms | 178.5 / 33.3 / 37.7 ms | 5.3–9.7× |
| Export DXF (QPP / FCC / FM1) | 902.9 / 390.1 / 397.7 ms | 207.1 / 27.8 / 43.2 ms | 4.4–14.0× |
| Export SVG (QPP / FCC / FM1) | 930.1 / 455.8 / 380.4 ms | 186.1 / 28.3 / 32.2 ms | 5.0–16.1× |
| Export PDF (QPP / FCC / FM1) | 1962.7 / 467.4 / 395.9 ms | 172.3 / 27.6 / 29.4 ms | 11.4–17.0× |
| Export STEP (QPP / FCC / FM1) | 1017.1 / 454.3 / 450.8 ms | 133.9 / 30.1 / 30.7 ms | 7.6–15.1× |
| Export `copper-json` (QPP / FCC / FM1) | 7395.2 / 574.9 / 637.6 ms | 281.7 / 42.1 / 63.7 ms | 10.0–26.3× |
| Export `IPC-2581` (QPP / FCC / FM1) | 7744.5 / 1120.9 / 1911.5 ms | 322.1 / 33.7 / 38.1 ms | 24.0–50.2× |
| Export `IPC-D-356` (QPP / FCC / FM1) | 1063.4 / 276.2 / 414.6 ms | 185.3 / 33.2 / 61.2 ms | 5.7–8.3× |

---

## 7. Real-Board Corpus Verification Targets

| Project | Path | Files Verified |
| --- | --- | --- |
| Quad Power Profiler | `$BOARD_ROOT/Quad_Power_Profiler/boards/quad_power_profiler/` | `quad_power_profiler.kicad_pcb`, `quad_power_profiler.kicad_pro`, 7 hierarchical `.kicad_sch` sheets |
| usb test board | `$BOARD_ROOT/usb-test-board/` | `usb-test-board.kicad_pcb`, `.kicad_sch`, `.kicad_pro`, `sch/USB_Output.kicad_sch` |
| MVAVE FM1 | `$BOARD_ROOT/MVAVE_FM1/boards/fm1_main/` | `fm1_main.kicad_pcb`, `.kicad_pro`, 6 hierarchical `.kicad_sch` sheets |
| KiCad Standard Libraries | `~/Documents/KiCad/kicad-symbols`, `~/Documents/KiCad/kicad-footprints` | `.kicad_sym`, `.kicad_mod` corpus |

## 8. PCB engine measurements

### Polygon and zone kernel (05f6e88, 1b0659c, 53d44a0, f9e25c7, add6419)

Blood 0.0.20 passed **39/39 native and 39/39 VM** tests across `polygon_test.blood zone_board_tests.blood zone_io_tests.blood zone_delta_tests.blood` (`blood check` green). The kernel uses exact integer predicates (1,000,000,000 nm span per axis), Y-sweep + X-bucketed active sets for symmetric intersection splitting (flat cut list + dirty-Y-span refinement) and single-pass active-edge winding classification with per-bucket strict-straddle sums, `CornerStrategy` (`Round`/`Chamfer`/`Miter`), KiCad `arc_steps(radius, max_error)`, and `ERROR_OUTSIDE` tangent-arc construction (`capsule_outside`, `offset_with_mode(..., outside=true)`).

The zone filler (`zones.blood`, `zone_board.blood`, `zone_io.blood`) implements board perimeter clipping (`Edge.Cuts` outer + internal cutouts via `pcbnew.outline.join`) + `Edge.Cuts`/`Margin` `edge_clearance` knockouts, through-hole and `*.Mask`-only NPTH hole clearance on all copper layers, `.kicad_pro` netclass and `.kicad_dru` custom rule resolution (`prepare_with_rules`), equal-priority UUID tie-broken subtraction against filled copper, `preDeflate` intersection for `min_thickness` opening, centerline-probed connecting-spoke thermal reliefs with opposing spoke-to-spoke bridging & `thermal_bridge_angle` support (`classify_thermal_spokes`), area-based & single-thermal-pad orphaned island pruning (`island_area_nm2` / `island_area_min`), pad/via/T-junction teardrops (straight & curved), footprint-local zones (`query_all(..., include_footprints=true)`), and exact `+X` horizontal-ray hole-bridging `fracture()`. Full multi-layer refills on QPP, FM1, and FCC pass live `kicad-cli 10.99.0-bp.17.4 pcb drc` with **0 zone errors, 0 unconnected, and 0 triangulation warnings** (confirmed end-to-end by W3 `593180e`).

From `pkg/pcbnew`, build `blood build --release --opt=3 --lto=thin zone_probe.fill.main -o FILL` and `zone_probe.board.main -o BOARD_READER` and run `python3 zone_oracle.py --cli KICAD_CLI --board-engine BOARD_READER FILL BOARD...` against KiCad 10.99.0-bp.17.4 Gerbers (`--check-zones`, all regions per net including all 59 FM1 ground regions).

| Project | Zones / F.Cu | Reference regions | Board within 1% | Board exact | Worst board error | Board batch (`--opt=3`) | CLI F.Cu export | Refilled `kicad-cli pcb drc` zone clearance errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Quad Power Profiler | 33/78 | 33 | 33/33 | 0 | 0.1005% | 231.3 ms | 3151.8 ms | **0** (all 78 F.Cu zones refilled; 0 triangulation warnings) |
| usb test board | 2/2 | 3 | 2/2 | 1 | 0.0454% | 19.8 ms | 415.0 ms | **0** (all 4 F.Cu zones refilled; 0 triangulation warnings) |
| MVAVE FM1 | 1/1 | 59 | 1/1 | 0 | 0.0729% | 486.0 ms (154 ms pre-`preDeflate` in-process fill) | 516.3 ms | **0** (F.Cu GND refilled; 0 triangulation warnings) |

#### FM1 in-process fill at `230d330`

The table above records an earlier board batch and CLI export. The following measurements time only `pcbnew.polygon.fill`, including the minimum-thickness opening. Parsing, indexing, preparation, fracture and serialization are outside the timer. KiCad area and region counts come from 10.99.0-bp.17.4 Gerbers exported with `--check-zones`.

| Plane | Regions, Blood / KiCad | Blood mm² | KiCad mm² | Absolute area error | Median pinned (20 fills) | Median unpinned (12 fills) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| F.Cu GND | 59 / 59 | 10344.76872 | 10345.01018 | 0.00233% | 143.5 ms | 174.5 ms |
| B.Cu GND | 53 / 53 | 10825.19068 | 10825.90818 | 0.00663% | 66 ms | 66 ms |

On a Ryzen 9 9950X3D under variable load, the front plane exceeded the 150 ms target in the unpinned run. Region counts and total areas do not establish identical polygon boundaries.

Build `blood build zone_probe.bench.main --release -o BENCH` and run `./BENCH BOARD PROJECT LAYER UUID...`. Repeat the same UUID five times per invocation in four processes pinned to CPU 4, or twelve times in one unpinned process. Take the median of `fill_ms` per layer. FM1 uses `7285586a-ae24-4438-9255-c55c5c9ac2d8` on F.Cu and `de24c559-2b25-4ebd-87ad-9e44032492f2` on B.Cu.

Stored copper geometry verification (`zone_io_oracle.py`) matched **1,941/1,941** cached copper regions across 16 layers (QPP 1,750, FCC 74, FM1 117; 0 stored-only, 0 Gerber-only). All three refilled/fractured boards reopened cleanly in live `kicad-cli 10.99.0-bp.17.4` (`pcb export gerbers` + `pcb drc`) with 0 errors and 0 triangulation warnings.

### Routing, tuning and document commits

The [routing API](pkg/pcbnew/ROUTER.md) supports collision highlighting, walk-around, cascading track and via shove, automatic guide lanes, rounded differential pairs, signed skew tuning and whole-line optimization. The Blood job adapter reports progress and discards cancelled previews. All five [IPC v2 §2.4](docs/IPC_10X.md) routing names passed external buffer-sizing and geometry checks through the compiled stateless C ABI (`aaa44ad`).

- The router suite passed **113/113 native** (four cached) before the final rebase of `cb93f6e` and **113/113 VM** at `128a235`. The DRC drill changes matched 374 comparable QA reports and three project reports with strict edge and ratsnest matching.
- [Gesture replays](pkg/pcbnew/ROUTER.md#replaying-router-fixtures) matched both final segments of `backspace1` and all three removals and replacements of `walk_drag_seg_against_board_edge`. The 103-event lone-via recording ends before commit. It exercises crash handling only.
- Via drags retain stationary junctions, padstack diameters and original path and stack membership during rule checks (`70a5ad3`, `ba8ba33`, `e7b225a`). The loose microvia stack probe (`29494bd`) moved and undid nine selections and refused four non-stack selections across six fixtures using a 0.075 mm annular minimum. Generated stacks and ambiguous contacts remain open.
- Backdrilled via drags (`a5a191b`, `cb93f6e`) and DRC (`128a235`) use the maximum bore for hole pairs and layer-specific bores for copper. The [backdrill probe](pkg/router_probe/src/backdrill.blood) moved all four vias in issue25021 independently, including three with machining. Blood checked the edits in memory. KiCad 17.4 reported zero violations and zero opens on the original. The 1 nm drag boundary and opposite-face drill pair are synthetic unit cases.
- The [fanout probe](pkg/router_probe/src/fanout.blood) moved one via 0.1 mm on each of FCC, FM1 and QPP. After refill, Blood reported the same error identities as before the move (8, 0, 0), and undo restored each original board byte for byte. Live KiCad 17.4 confirmed those error counts on the originals. The edited boards were tested in memory only.
- SketchRoute ranks terminals at both ends of the guide and offsets each bend (`bd227ae`). It snaps freehand strokes to 45° increments (`c20ed4a`), trims tight hairpins (`a7816d6`) and tries a shared bundle detour before routing individual lanes (`d3f8aaf`). Tests cover reversed and overshooting guides, a shared obstruction and agreement between direct and indexed paths. The search uses capsule corners. KiCad uses a weighted grid, and interactive path equivalence remains unverified.
- Board previews check physical clearance for proposed via drills and copper barcodes (`8ca0224`) and permit electrical contact with unassigned free pins (`c3acab7`). These cases have unit tests and fork source comparisons. The live CLI confirmed the 1 mm barcode default on `api_kitchen_sink`.
- Board-backed shove keeps stationary branches anchored (`3511616`, `88713ba`, `2c14303`). KiCad reopened both branched and unbranched via-shove fixtures with zero DRC errors. The v2 `CommitRoute` handler uses staged before/after DRC by default and reports unchecked rules (`91e5a51`, `7d012aa`). On the three project boards the merged edits preserved CLI finding counts by type and severity, including the 23 existing FCC findings.
- Project and custom rule checks matched the item UUIDs of six track findings across issue24853, issue16566 and multinetclasses_drc (`890a3ee`).
- Pair routing uses concentric arcs. Length tuning accepts oblique spans and tests measured target length or signed skew within 1 nm (`fa31f1e`, `316115f`). KiCad reopened the [square, diagonal and rotated fixtures](pkg/router_probe/src/pair.blood) with zero errors and four open-end warnings each.
- The [OptimizeTracks comparison](pkg/router_probe/selection.py) matched the 17.4 API server on the original three two-UUID selections (`27f7dfd`) and **36/36** seeded selections (`98bbfe0`). Run `--sample 40` with each `--seed` from 1 through 6 on FCC, FM1 and QPP, then repeat with `--strict`. Counts and removed UUIDs matched in both modes (1,301 default, 1,303 strict). All unordered replacement endpoint pairs matched in nanometres (965 default, 978 strict). These comparisons exercise the Blood engine directly and exclude replacement UUID generation and segment ordering.
- Strict mode repairs a terminal right, acute or reversing corner by choosing the clear elbow enclosing the least area with the old corner. Before the final rebase of `98bbfe0`, uncached tests passed for **427/427 native pcbnew** and **67/67 VM router**. Package checks passed after rebase.
- The optimizer checks proposed shortcuts before simplifying straight joins (`bbab12a`), tries both postures for short fanouts (`003b724`) and ranks pad exits by corner cost and breakout length (`27f7dfd`). The board shove engine can move both nets of a pair (`e6b55c3`) and tries a local detour before shifting the entire span (`0dece12`).
- With `--all-track-errors`, [router_oracle.py](pkg/pcbnew/router_oracle.py) matched KiCad 17.4 on all 218 violating straight-track UUID pairs among 11,510 candidates across 15 uncapped boards, including FCC, FM1 and QPP. Four more boards hit the 499-clearance limit. Issue22475 and issue22826 matched the emitted pairs. The strict comparison fails on stickhub-extra-via and issue832 with 105 and 606 additional Blood pairs respectively and none missed. See the [fixture list and limits](pkg/pcbnew/ROUTER.md#verification).
- Three actors planned disjoint FCC edits against one revision, merged and independently undid them in memory with byte-exact restoration (`aa53f24`, `fcea3d1`). On QPP, FCC and FM1 the [compiled handle test](pkg/kicad_ffi/router_abi_test.py) verified collinear merges, holds on either UUID, stale rejection, hit-set invalidation and byte-exact undo (`0ad7027`, `607beef`).
- The board index found all 12,750 straight tracks queried against themselves as anonymous copper (`5a16560`). This measures coverage only. A single-segment C ABI collision query measured the following latencies in milliseconds. Warm samples repeat the same request 100 times on one revision.

| Board | First call | Warm median | Warm p95 |
| --- | ---: | ---: | ---: |
| QPP | 114.134 | 0.0069 | 0.0072 |
| FCC | 9.768 | 0.0034 | 0.0036 |
| FM1 | 15.608 | 0.0036 | 0.0037 |

The table records the earlier C ABI baseline. In separate five-run engine measurements (`6a12399`), QPP median syntax parsing took 50.5 ms, geometry construction 102.1 ms and spatial indexing 3.33 ms. Indexing alone took 0.262 ms on FCC and 0.473 ms on FM1. A QPP delete, query and reinsertion took 26.8 µs using stable slots (`940aa46`).

The opt-in C ABI opens `kb_doc_open_routable` and `kb_doc_open_bytes_routable` reuse the scene syntax tree to build the editor document and routing geometry together (`ff6a0a5`, `171f53f`). Ordinary opens still load geometry lazily. The [open comparison](pkg/router_probe/open_compare.py) ran seven alternating pairs per board on CPU 4 with the release shared library built at `363e60f`. Each fresh handle queried the first front copper track returned by the live 17.4 API. Both modes returned byte-identical hit lists containing that UUID and preserved the original board bytes.

| Board | Default open | Default first query | Default total | Routable open | Routable first query | Routable total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| QPP | 102.378 | 124.603 | 229.457 | 159.370 | 2.363 | 161.750 |
| FCC | 6.968 | 7.989 | 14.956 | 12.351 | 0.193 | 12.543 |
| FM1 | 11.867 | 17.165 | 29.306 | 22.074 | 0.524 | 22.593 |

Times are independent medians in milliseconds for the in-memory opens and an anonymous `route.board_hits` request without project or custom rules. Totals include scene construction and exclude file I/O, oracle setup and serialization checks. The routable handle meets the 25 ms QPP first-query goal. Opening plus querying still exceeds 25 ms.

The FFI retains the snapshot across eligible single-track and via translations (`5856fd0`). Other edits, including insertion and deletion, can still force a reparse. IPC OptimizeTracks calls the whole-line optimizer for explicit UUIDs and passes the angle restriction (`fe7ca3c`). The IPC handler returns an empty response for an empty selection and refuses legacy numbered nets. Broader interactive routing and custom rule comparisons remain open.

### Eeschema symlib, annotator, netlist/BOM/SPICE & PCB stackup/ratsnest/update

Blood 0.0.20 passed 13/13 tests (`blood check` OK; `blood test pkg/pcbnew/ratsnest_test.blood pkg/eeschema/netlist_test.blood`).

| Project | BOM rows (Blood) | BOM rows (`kicad-cli 10.99.0-bp.17.4`) | PCB stackup copper layers |
| --- | ---: | ---: | ---: |
| usb test board | 140 | 140 (exact; 156/156 netlist comps) | 6 (`usb-test-board.kicad_pcb`) |
| MVAVE FM1 | 215 | 215 (exact) | 4 (`fm1_main.kicad_pcb`) |
| Quad Power Profiler | 1084 | 1084 (exact across 4x `channel.kicad_sch`) | 6 (`quad_power_profiler.kicad_pcb`; `.kicad_pro` netclasses `USB90`/`Rail`/`Default` verified) |

JSON IPC dispatch entrypoints ready for Wing 1 `pkg/kicad_ffi`:
- `eeschema.netlist.dispatch`: `sch.export_netlist`, `sch.export_bom`, `sch.export_spice`, `sch.annotate`, `sch.symlib_lookup` (typed `LookupResult`: `Found`, `MissingTableRow`, `UnloadableFile`, `MissingSymbol`).
- `pcbnew.stackup.dispatch`: `pcb.query_stackup`, `pcb.query_impedance`, `pcb.query_netclass`.

### Reading stored zone geometry (a98f2ec)

The Blood reader matched 1,941/1,941 cached copper regions across 16 layers against KiCad CLI 10.99.0-bp.17.4 Gerbers exported without refill. Quad Power Profiler matched 1,750/1,750 over six layers, usb test board 74/74 over six, and MVAVE FM1 117/117 over four. The comparison checks the multiset of undirected nonzero edges per region in nm, including repeated hole bridges. It ignores winding, start index, net identity and region order. Regeneration results remain separate in the polygon section above.

From `pkg/pcbnew`, run `blood build zone_probe.cache.main -o PROBE` and `python3 zone_io_oracle.py --cli KICAD_CLI PROBE BOARD...`. The combined polygon and zone suites passed 13/13 on both VM and native. The in-memory `pcbnew.zone_io.dispatch` supports `QueryNetPoursAndIslands` on board text and `zone.patch` on one UUID-checked zone. The host must supply resolved net names, pre-fractured contours and transaction checks. Transport binding, footprint-local zones, thermal spoke classification and reopening changed boards in KiCad remain unverified.

### Eeschema loader, connectivity solver & lossless save (35ac9a2, 87de17c)

Blood 0.0.20 passed `blood check` (`ok: check`) and **11/11** tests in `pkg/eeschema/src/connectivity_tests.blood`. The O(W+P) X/Y-bucketed connectivity solver (`pkg/eeschema/src/{schematic,connectivity}.blood`) handles hierarchical multi-instance sheets, prefixed group buses (`KB{SCK MOSI}`), vector buses (`D[0..7]`), bus aliases, bus entries, power symbols vs `PWR_FLAG`, KiCad 10 stacked pins (`[17,26]`), overbar/subscript markup (`~{EN}`, `+3V3_{ISO}`), multi-unit / De Morgan `body_style`, KiCad `conn_claims.h` priority-ordered net naming (including bus-member priority, named-pin preference over `-PadN`, unit-letter suffixes, and `_1`/`_2` collision disambiguation), and `.kicad_pro` 12×12 ERC `pin_map`/severities/exclusions.

| Project | Non-empty nets (Blood) | Non-empty nets (`kicad-cli 10.99.0-bp.17.4`) | Exact pin-partition parity | Exact net-name matches |
| --- | ---: | ---: | ---: | ---: |
| MVAVE FM1 | 174 | 174 | **174/174 (100.00%)** | **174/174 (100.00%)** |
| usb test board | 155 | 155 | **155/155 (100.00%)** | **155/155 (100.00%)** |
| Quad Power Profiler | 783 | 783 | **783/783 (100.00%)** | **783/783 (100.00%)** |
| **Total** | **1,112** | **1,112** | **1,112/1,112 (100.00%)** | **1,112/1,112 (100.00%)** |

Lossless KiCad 10 S-expr round-trip mutations (`eeschema.connectivity.dispatch`: `SchGetHierarchy`, `SchQueryConnectivity`, `SchUpsertWire`, `SchUpsertBus`, `SchUpsertLocalLabel` rejecting `global_label` by default) were verified by reopening saved `.kicad_sch` output in real `kicad-cli sch export netlist` with zero errors. Mixed multi-actor PCB co-editing (footprint placement + segment routing + via + copper zone edits, human-priority lease preemption, isolated per-actor undo/redo, `DEPENDENCY` diagnostics, lossless KiCad 10 save + `kicad-cli pcb drc` reopen across QPP, FCC, and FM1) and schematic human-priority preemption (`acquire_lease_preempt`, `kicad-cli sch export netlist` reopen on FM1) are verified in `pkg/kicad_coedit_test/main.blood` and `pkg/eeschema/src/coedit_tests.blood` (`60bd7cb`).


### Concurrent zone edits (52b57cd)

`pcbnew.zone_delta.prepare` stages UUID edits with the trusted actor, base sequence, net names and old/new extents. `operation` maps these to `pcbnew.coedit.OperationDelta` using host net IDs. `apply` checks recorded intervening changes and calls `kicad_doc.atomic_at` with live item and region leases. Use one journal per document, calling `observe` with trusted swept extents and affected nets for commits from other engines. Missing history, changed shared nets or overlapping edits require a fresh plan. The layer R-tree and net lookup return dirty zone indices. Arc outlines conservatively reserve the entire board.

Run `blood test zone_delta_tests.blood zone_io_tests.blood polygon_test.blood` from `pkg/pcbnew` (17/17 native and 17/17 VM). Coverage includes late human leases, whole-batch rejection, actor undo, and a synthetic route invalidating nearby copper while allowing a distant edit.

Build `blood build zone_probe.replay.main -o PROBE` and run `PROBE BOARD` on Quad Power Profiler. In five runs, three actors starting at one snapshot changed three disjoint contour start vertices, preserving copper. Each run merged all three changes, rejected a stale retry, verified the resulting contours across all 82 front-layer zone records and restored byte-identical text after three actor undos. Median preparation was 69 µs. Median commit plus dirty-index query time for all three changes was 21 µs. These measurements exclude loading, indexing, rendering and fill computation. The replay simulates interleaved commits in memory. Live IPC, concurrent mixed routing/placement and ERC/DRC after a geometry-changing refill remain unverified.

### DRC against `kicad-cli pcb drc`

At `de9056f`, one probe matched 3/3 project reports and both KiCad 17.4 QA caches with strict edge and endpoint checks. The two sets started with identical SHA-256 hashes for all 375 board files. The invalid `fakeboard` text fixture has no report in either cache. Each cache covers the same 374 usable boards.

| QA input | Reports matched | Reported findings matched | Capped board and rule combinations |
| --- | ---: | ---: | ---: |
| Original files, including legacy project inputs and board structure sidecars where present | 374/374 | 28,197/28,197 | 61 |
| Boards upgraded with `kicad-cli pcb upgrade --force`, retaining only matching `.kicad_pro` and `.kicad_dru` companions | 374/374 | 28,266/28,266 | 61 |

The per-rule table below uses the upgraded cache. The original cache includes six rigid-flex findings absent from the upgraded set. On `stacked_pad_clearance/bb-ch340t`, three fresh 17.4 runs on the original board returned 39 clearances and 3 shorts twice, then 38 clearances and 4 shorts once. Blood matched the cached 38 and 4. All three upgraded runs returned 75 clearances and 1 short. The comparator normalizes generated item IDs absent from the source file and retains repeated findings. These results establish agreement with the cached reports. Additional findings on capped rules remain unverified.

On usb-test-board the oracle needs access to installed fonts. With an isolated home, retaining the installed XDG data directory restored the three outline-font findings.

For either cache, build with `blood build drc_probe.check.main --release -o PROBE` and run `python3 pkg/pcbnew/drc_oracle.py PROBE CORPUS --strict-edges --strict-ratsnest` with `KICAD_SHARE` set to the oracle installation's `share/kicad`. Reference reports use KiCad 10.99.0-bp.17.4 with `--severity-all --all-track-errors`. The comparison counts repeated findings by type and item UUIDs and checks severity and exclusions. It does not compare messages, positions or measured distances. For each board and type with 199 or more reference findings, the script ignores extra findings. The table below counts extras only on uncapped reports.

At `cc2ff99`, the strict comparison matched all 374 readable QA boards with the 17.4 libraries. Omitting `KICAD_SHARE` selected this host's `/usr/share/kicad` and added six `lib_footprint_mismatch` warnings across `api_kitchen_sink`, `issue25101` and `KiCAD_Fiducial`. The invalid `fakeboard` fixture has no KiCad report. Across the 374 boards and three projects, incremental and full Blood checks agreed for 970 sampled moves (`PROBE BOARD 3`), 659 deletions and 659 restorations (`PROBE BOARD 3 splice`).


| Set | Result |
| --- | --- |
| FM1 main, Quad Power Profiler, usb-test-board | 3/3 matched with both strict flags, including library checks and the three previously missing text strokes |
| KiCad QA and plugin boards | 374/374 matched with both strict flags. The original and upgraded caches each use the same board set. |

On `vme-wren`, Blood reported 755 `items_not_allowed` findings after applying default restrictions to placement areas. All 199 findings reported by KiCad matched. The cap leaves 556 additional findings unverified.

KiCad visits candidate edges in Hilbert order within each layer. Blood now uses that order for edge IDs. With `--strict-edges`, all 468 silk and 362 copper edge findings matched both IDs. Without this flag, another edge is accepted for the same affected item, severity and exclusion status. A separate live check matched all 245 edge findings across seven affected fixtures. Ten malformed-outline markers across eight fixtures also matched their graphic IDs, grades and positions. General curve intersection tests still use flattened contours.

The default drawing sheet uses title-block fields, project variables and four printed comments. A separate live CLI comparison matched the coordinates of all nine unresolved-variable markers across four boards. The probe reads legacy `.pro` text variables when the modern project is absent, eliminating a false positive on issue4257. The engine also supports sheet error and warning assertions in unit tests.

| Rule | KiCad | Matched | Missed | Extra | Capped boards | Grade or exclusion differences |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `clearance` | 4791 | 4791 | 0 | 0 | 7 | 0 |
| `unconnected_items` | 2638 | 2638 | 0 | 0 | 4 | 0 |
| `hole_clearance` | 2294 | 2294 | 0 | 0 | 5 | 0 |
| `lib_footprint_issues` | 1699 | 1699 | 0 | 0 | 1 | 0 |
| `silk_over_copper` | 1412 | 1412 | 0 | 0 | 4 | 0 |
| `lib_footprint_mismatch` | 1165 | 1165 | 0 | 0 | 0 | 0 |
| `silk_overlap` | 1065 | 1065 | 0 | 0 | 3 | 0 |
| `solder_mask_bridge` | 897 | 897 | 0 | 0 | 3 | 0 |
| `line_width` | 671 | 671 | 0 | 0 | 2 | 0 |
| `shorting_items` | 633 | 633 | 0 | 0 | 2 | 0 |
| `silk_edge_clearance` | 468 | 468 | 0 | 0 | 1 | 0 |
| `annular_width` | 363 | 363 | 0 | 0 | 1 | 0 |
| `copper_edge_clearance` | 362 | 362 | 0 | 0 | 0 | 0 |
| `items_not_allowed` | 265 | 265 | 0 | 0 | 1 | 0 |
| `copper_outside_board` | 212 | 212 | 0 | 0 | 0 | 0 |
| `courtyards_overlap` | 146 | 146 | 0 | 0 | 0 | 0 |
| `diff_pair_gap_out_of_range` | 143 | 143 | 0 | 0 | 0 | 0 |
| `invalid_outline` | 109 | 109 | 0 | 0 | 0 | 0 |
| `starved_thermal` | 95 | 95 | 0 | 0 | 0 | 0 |
| `creepage` | 86 | 86 | 0 | 0 | 0 | 0 |
| `malformed_courtyard` | 36 | 36 | 0 | 0 | 0 | 0 |
| `connection_width` | 18 | 18 | 0 | 0 | 0 | 0 |
| `unresolved_variable` | 10 | 10 | 0 | 0 | 0 | 0 |
| `skew_out_of_range` | 10 | 10 | 0 | 0 | 0 | 0 |
| `copper_sliver` | 7 | 7 | 0 | 0 | 0 | 0 |

At `474167e` with `--strict-ratsnest`, all 2,638 reported open connections matched by unordered endpoint UUID pair, severity and exclusion. On `vme-wren`, the two candidate P1V8 connections round to the same length. The empty-circle test removes the edge that KiCad's triangulation excludes. A separate live CLI check on the refilled Quad Power Profiler fixture matched the via and R639 pad 1 on `Net-(Q606-D)` and the marker at (79.9, 115.95) mm.

Incremental tests compare retained findings plus a partial check with a full check after each edit. At `1a8ebb6`, `PROBE BOARD 5` produced zero differences across 1,537 moves on 370 boards with eligible items. `PROBE BOARD 3 splice` removes up to three sampled tracks, arcs or vias separately and restores each in place. At `1a8ebb6`, 659 deletions and 659 restorations across 244 routed boards produced zero differences. The incremental probe compares engine findings before external library checks. `pkg/kicad_ffi/drc_abi_test.py` deletes tracks through `kb_engine_dispatch`, compares streams with full runs, and runs 4 callers at once.

Single sequential runs of `PROBE BOARD 5` at `1a8ebb6`, in milliseconds. Preparation rebuilds lookup tables. The partial column reports the slowest move, while preparation and full check are for the last move. The probe skips footprints and items without geometry.

| Board | Items | Moves | Worst partial check | Last preparation | Last full check |
| --- | --- | --- | --- | --- | --- |
| VCU118 | 254k | 5 | 360.94 | 251.30 | 461.11 |
| vme-wren | 134k | 3 | 72.83 | 71.91 | 94.22 |
| Quad Power Profiler | 40k | 4 | 17.30 | 28.61 | 140.75 |
| FM1 main | 7.9k | 4 | 2.71 | 5.33 | 6.97 |

At `261dd5b`, all 4,426 sampled moves on 370 boards matched full Blood checks after merging retained findings. Seven more boards had no eligible sample. The release probe requested 16 moves per readable QA board and 80 per project board on four CPUs. The timings below cover only the partial check after preparation. They exclude the merge, serialization and I/O. Strict comparisons against KiCad also matched on 374 readable QA boards and three projects, subject to KiCad report caps. The edited states were compared to full Blood runs.

| Board | Moves | Worst partial (ms) |
| --- | ---: | ---: |
| VCU118 | 15 | 9.77 |
| Quad Power Profiler | 56 | 7.80 |
| usb test board | 58 | 3.26 |
| MVAVE FM1 | 63 | 7.26 |

The 10 ms target remains open. The same QPP sample peaked at 15.33 ms before rebase. Three QA boards exceeded 10 ms after merge (`issue21482` 86.16 ms, `issue22475` 37.46 ms and `stickhub-extra-via` 26.51 ms).

Supply previous net names and fresh contacts. Unknown previous nets force a check of every open net. For a single translation, provide the previous bounds in `Change.area` and set `translation_only`. Diagonal tracks restrict contact searches to the old and new strips. A standalone board edge still requires global containment, outline and creepage checks. Mixed edge edits fall back to full DRC.

At `89aafd0`, keep one `pcbnew.drc.DrcCache.new()` per open document. Use `dispatch_cached(mut cache, op, input)` for JSON or `dispatch_live(mut cache, op, options, text)` for a borrowed document. Both compare exact board text, path, project and rules. The cache retains the full report and the latest dirty-area report. Each scope can retain up to 8 MiB of additional serialized output for requests without known revisions. Larger replies still include every finding.

For an unchanged document, save `cache.preparations` after a successful live request. Pass that token to `dispatch_snapshot(mut cache, token, op, options)` with the same path and no text field. The token identifies a preparation within this cache only. Discard it on any edit or document replacement. Fall back to `dispatch_live` on `.None`, including changes to project or rules. Each request reevaluates companion data, library inputs and subscriber revisions. IPC and FFI callers must manage the cache lifetime. For a changed document, `prepare_reusing` retains fill tips and unchanged layer/net width candidates (`6cd4ffb`). Small edits can retain packed spatial order (`678571c`). Equal-size indexes refit changed pages. A size change rebuilds the page hierarchy. Single-item edits can also retain contact edges after checking copper, drill shapes and layer policies (`a3d0dd1`). The engine recomputes connected components because removing a bridge can split an island. Parsing and scanning the new board still take time.

At `61c04a3`, `PROBE BOARD 8 splice` exercised retained preparation on both deletion and restoration, comparing each merged partial result with a full check from an independent parse. All 1,429 deletions and 1,429 restorations matched on 244 routed boards. Another 133 boards had no routes to sample and `fakeboard` failed to parse.

For direct edits to a prepared board, `translate_route` accepts tracks, arcs and vias whose contacts remain stable. `translate_drawing` handles eligible graphics. On `.None` the caller must apply the edit through the normal preparation path. At `f5f687d`, the release build of `PROBE BOARD 512 route-profile` translated the first 512 accepted routes by 10 µm in X and alternating ±5 µm in Y. The final merged report on each board matched a fresh Blood check. The probe times the update and partial check together. It excludes initial preparation, merging prior findings, serialization, rejected attempts and a separate serial replay of the checks.

| Board | Accepted | Rejected | Median (ms) | P95 (ms) | Worst (ms) | ≥10 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| VCU118 | 512 | 3 | 1.000 | 2.300 | 9.662 | 0 |
| QPP | 512 | 3 | 0.221 | 0.914 | 2.575 | 0 |
| FM1 | 512 | 3 | 0.235 | 0.902 | 3.472 | 0 |
| FCC | 512 | 1 | 2.248 | 6.948 | 22.770 | 9 |

All nine FCC outliers spent over 10 ms updating the prepared state. Eight were vias and one was a track. A via extending past the same-net pour can invalidate width checks on several layers. The engine now recognizes paired reverse segments that bridge holes within a pour, so those internal cuts alone do not force a rebuild. Three subsequent FCC runs of `PROBE BOARD 512 route-refit` without the serial replay peaked at 9.312, 9.476 and 9.776 ms. All three final reports matched. A separate release run at `d5bad8c` moved 40 VCU118 items by 150 µm in X and alternating +100/−250 µm in Y, allowing contacts to change. All 40 merged reports matched fresh full DRC. The partial checks alone took 242.98 ms in total and peaked at 21.22 ms. That timing excludes rebuilding the prepared board, merging and serialization. Consistent sub-10 ms updates under load and end-to-end edit latency remain open.

`PROBE BOARD stream` compared whole and dirty replies byte for byte against fresh dispatch. Each board used one preparation, seven state hits and six report hits. Single-run timings below used an empty subscriber revision map and an unchanged dirty area from (0, 0) to (1, 1) mm. Snapshot calls skip comparing board text.

| Board | Repeated live dirty (ms) | Repeated snapshot dirty (ms) | Dirty reply bytes | Snapshot full (ms) |
|---|---:|---:|---:|---:|
| FCC | 0.165 | 0.011 | 415 | 0.014 |
| FM1 | 0.297 | 0.011 | 415 | 0.022 |
| QPP | 2.175 | 0.022 | 415 | 0.016 |
| VCU118 | 21.472 | 1.210 | 5,436,451 | 192.526 |

VCU118's uncapped full response contained 205,849,624 bytes.

`PROBE BOARD stream-known` replays an unchanged snapshot with every revision from the first dirty reply. At `cc2ff99`, net propagation invalidates only contact components touching the dirty region. For the same VCU118 box, the initial reply fell from 174,999 findings (65,700,832 bytes) to 12,844 (5,436,813 bytes). Five subsequent calls returned 425 bytes each with no changes or removals. Median dispatch took 0.243 ms. This measurement excludes request construction, parsing and actual board edits.

The engine now handles exclusions, tuning profile diagnostics, length and skew constraints, differential arcs, cached text outlines and custom `.kicad_wks` drawing sheets (`8685faa`, verified 9/9 against live `kicad-cli` + 10/10 native & 1/1 VM). Remaining gaps include merged-trace clipping and delay rounding at pads and vias, curved return-path boundaries, differential arc gap measurements, slivers where drawings or pads overlap other copper (a sharp filled polygon poking out of another gives one in KiCad and none here: 264 on 12 boards of `sliver_oracle.py` with `poly`, in work) and uncached or multi-contour TrueType glyphs. Schematic parity has a separate engine in `pcbnew.drc_parity`. The board-only corpus above excludes that comparison. Library checks depend on the supplied tables and library paths.

#### Timing and net-chain DRC

- `63015f0` evaluates length and skew limits in fs, ps and ns. Measurements use attoseconds and include per-layer propagation, barrel height, via overrides and pad-to-die delay. The live 17.4 `time_calculations` board and eight skew references matched. The live fixture caught an 80 fs error from extending an off-centre trace to a pad centre.
- `2fd9b81` follows the path between terminal pads across layer changes, T contacts and series footprints. A missing terminal, disconnected path or reachable loop selects the per-chain sum with a bridge allowance for each footprint.
- `bfc136c` checks stub length and delay per branch. It groups uncovered trace copper by physical contact for `return_path`, using filled zones on the requested layer and falling back to outlines where no fill exists. The three live chain boards (`issue25065`, `test_drc_net_chain_tuning_profiles`, `net_chain_bridging_tuning_profiles`) matched before rebase. None exercises a failing chain length, stub or return-path constraint. Positive cases are covered by in-memory Blood tests in `drc_profile_tests.blood` and `drc_return_path.blood`.

#### Custom rules, net classes and scaled footprints

Each script writes random boards or projects and compares every finding with `kicad-cli pcb drc` 10.99.0-bp.17.4. All take `KICAD_CLI PROBE BOARDS SEED`.

| Script in `pkg/pcbnew` | Compares | Latest result |
|---|---|---|
| `property_oracle.py` | Item properties in rule expressions (`5aa490c`) | 5,300 boards at landing, 100 at `62b5f71`: 0 differ. 177 properties seen |
| `function_oracle.py` | Rule functions, among them `fromTo`, `isStackedVia` and `hasNetChain` (`70601a7`) | 100 boards, 4,159 findings: 0 differ |
| `membership_oracle.py` | Groups, sheets and child sheets | 100 boards, 3,145 findings: 0 differ |
| `netclass_oracle.py` | Net class resolver `kicad_doc.netclass`: patterns, expressions, buses, old project formats (`74fcaaf`) | 3,200 projects at landing, 60 at `62b5f71`: 0 differ |
| `stitch_oracle.py` | Overlapping stitching areas, tracks on drilled-away layers (`1ca4450`) | 100 boards, 3,476 findings: 0 differ |
| `scaled_oracle.py` | Pads, drawings and texts of scaled footprints, arc ends, annular rings, default text sizes (`fb1d086`) | 350 boards of all kinds, 21,055 findings: 2 boards differ. 400 text boards: 0 differ |

Known differences and limits:

- A custom pad whose primitives enclose a gap can report another annular width. KiCad joins the gap to the outline with a zero-width cut and measures to its end, which depends on Clipper's point order. Both boards above are this case.
- Too few arguments to a function inside a compound expression, and `(A).Type`, behave differently from KiCad on purpose.
- The 100-board property run saw no value for 28 properties, among them `Region`, `Regional Stack`, `Allowed Copper` and `Barcode Type`. The script prints the list. Footprint variants are not compared either.
- Dimension texts are worked out again on load, as KiCad does.
- Boards built with `build_parsed` have no source text. Rules that name a property read from the file then add a note.

#### Drawings in the DRC

`drawing_drc_oracle.py PROBE KICAD_CLI BOARDS SEED` writes boards of ellipses, arcs, polygons, dimensions of every type, text boxes and tables with random rules, and compares each finding and its distance (within 1 µm; for silk overlaps ours may be the smaller) with `kicad-cli pcb drc`. At 40 boards a seed, 3,433 of the 3,440 boards of seeds 1 to 86 agree in full. The rest have a copper sliver missing (seeds 50, 68, 74, 82 and 84), a silkscreen-over-mask finding missing (seed 82), or in seed 47 a nearly straight arc whose clearance KiCad reports at a position 1.6 m off the board, which is not reproduced. Arcs are measured from the arc itself, in KiCad's order of ends and items. Pads that are only a hole join no copper. Loose copper now takes the net it touches as KiCad does when it loads a board, except in the router's own route check, which keeps the nets as written. Physical clearance and physical hole clearance run between all kinds of items; the generated boards exercise them only on F.Fab and F.CrtYd, and one unit case on copper was confirmed with KiCad. Physical hole checks use the largest padstack opening on copper layers reached by a backdrill or post-machining operation. A native test checks a 0.15 mm gap on the drilled side against a 0.2 mm rule and verifies the other side passes. The three backdrill QA boards lack this specific rule.

**Barcode clearance.** Board and footprint barcodes use the drawn bars or modules, caption and knockout geometry. The reader resolves title, project and footprint fields before drawing and mirrors back-layer ink before rotating it. On `api_kitchen_sink`, the QR clearance against Edge.Cuts matched KiCad 10.99.0-bp.17.4 at (236.5, 120.5) mm with a reported gap of 0.8611 mm. The QA corpus lacks equivalent positive board cases for the other formats. Caption contour accuracy has no separate live comparison.

The following comparisons used the fork's bundled Zint encoder. They cover symbol encoding independently of placement and DRC. `barcode_linear_tests.blood`, `barcode_qr_tests.blood` and `barcode_dm_tests.blood` retain representative cases.

| Format | Observed agreement |
| --- | --- |
| Code 39 and Code 128 | All 400 generated bar and space width sequences matched. |
| QR Model 2 | All 64 initial grids matched. Four additional UTF-8 ECI cases matched after the international text change. |
| Micro QR M1–M4 | 159 grids and 27 rejected inputs matched. A separate Shift JIS run matched 318 grids and 45 rejections. |
| Data Matrix ECC 200 | All 1,118 generated symbols matched on dimensions and row-major module checksums. Macro 05 and 06 have separate tests. |

`sliver_oracle.py KICAD_CLI PROBE BOARDS SEED` crosses tracks at shallow angles: 360 of 360 boards agree, 554 slivers. `silk_edge_oracle.py` puts texts across round, slotted and straight cutouts: 351 of 360 boards agree, about 8,800 findings. The rest differ by one or two findings each; those looked at lie on slots, where the corner KiCad starts from depends on 1 nm of rounding. `membership_oracle.py` checks `memberOfGroup`, `memberOfSheet` and `memberOfSheetOrChildren` with nested groups and root sheets: 480 of 480 boards agree.

### ERC against `kicad-cli sch erc` (87de17c, fab07da)

Compared by rule, severity, message, sheet, items and position with `pkg/eeschema/src/erc_oracle.py`, KiCad 10.99.0-bp.17.4, `--severity-all`.

| Set | kicad-cli findings | Identical | Items matched | Extra | Files identical |
| --- | ---: | ---: | ---: | ---: | --- |
| 3 real projects (`MVAVE_FM1`, `usb-test-board`, `Quad_Power_Profiler`) | 10 | 10 | 10 | 0 | **3 of 3** (3/3 in order) |
| 206 KiCad QA root schematics | 6414 | 6398 | **6414** | **0** | **205 of 206** (160 in order) |

Closed QA corpus gaps: `api_kitchen_sink` (`pin_map_bad_pad`), `issue22371` (unresolved exclusions), `issue23403` (multiple top-level sheets), `issue25508` (`${INTERSHEET_REFS}`), `noconnects` (hidden NC pin wire split), `test1243` (stacked NC pin implied junction). Only `test_hier_renaming` (two subsheets with empty page numbers tying) remains.

Implemented features (`blood check` OK; 18/18 `erc_tests.blood` native tests passing):
- Pin map checks (`PinMapStalePin`, `PinMapDuplicatePad`, `PinMapBadPad`, `PinMapUnmappedPin`), simulation model checks (`SimulationModelIssues`), variant symbols (`VariantSymbolInvalid`, `VariantSymbolIncompatible`), reused-sheet suffixes (`DuplicateSheetSuffix`, `RefSuffixMismatch`), unreleased parts (`LibPartNotReleased`), net-chain drive propagation, multiple top-level sheets (honoring `schematic.top_level_sheets[i].uuid`), structured KiCad 10.99 `{marker, comment}` `erc_exclusions` (all 64 `ERCET_*` enums), `.kicad_wks` drawing-sheet text checks, title-block variables (`TITLE`, `ISSUE_DATE`, `REVISION`, `COMPANY`, `COMMENT1..9`, `PAPER`, `FILENAME`, `FILEPATH`), `${REF:FIELD}` cross-symbol field references, and plain-text `.rpt` report output (`Report.rpt`, `--format rpt`, `"format": "rpt"`).
- Real incremental ERC caching (`ErcCache`, `run_erc_cached`, `dispatch_cached` in `erc_dispatch.blood`) caching parsed+repaired `Screen`s by content hash, `.kicad_pro` settings, and full-run signatures across edits.

`pkg/kicad_ffi/erc_abi_test.py` runs `SchRunErc` and `StreamIncrementalErc` through `kb_engine_dispatch`. Wiring `ErcCache` into the retained FFI handle remains a Wing 2 integration step.

### Backplane Fork Pure-Blood Engines (Wing 1)

| Engine | Module(s) | Commit(s) | Verification |
| --- | --- | --- | --- |
| Symbol & Footprint Libraries | `pkg/eeschema/src/{library,symbol_format}.blood`, `pkg/pcbnew/src/footprint_library.blood` | `4ee9913` | 722/722 randomized live 17.4 `api-server` replies & files identical; 6,268/6,268 stock + 4,606/4,607 project symbols match |
| Schematic Workflow (`sch-workflow`) | `pkg/eeschema/src/workflow.blood` | `e9d06c4`, `ef35c62` | Live 17.4 `api-server`: Annotate 489/490 real projects, Place 200/200, Update 300/300, ERC rules 240/240, Sheet pins 120/120; 10/10 native |
| Rules Merge, Structure & Rigid-Flex | `pkg/pcbnew/src/{rules_merge,structure,rigid_flex,flex_drc,drc_flex}.blood` | `1c96cb4` | `flex_drc` live 17.4: 1,620 runs, 54,462/54,463 violations (0 extra); integrated into `PcbRunDrc` (`6/6` rigid-flex fixture IDs/severities) |
| 3D Assembly & Multi-Board | `pkg/pcbnew/src/{assembly,multiboard}.blood` | `4c037ba` | `blood check` ok; 10/10 native + 10/10 VM (`assembly.*` 5 ops + `multiboard.*` 4 ops incl. `ApplyMultiBoardEco`) |
| Routing Plan (`plan.proto`) | `pkg/pcbnew/src/plan.blood` | `9f8205a` | `blood check` ok; 6/6 native + 6/6 VM (`plan.*` 8 ops; wired to live IPC/C ABI in W2 `d269c11`, `f2f91bc`, `a574d21`) |
| OpenEMS Merged `copper-json` | `pkg/pcbnew/openems.blood` | `5bad090` | Live `kicad-cli pcb export copper-json` across FCC/FM1/QPP: 35/35 stackup slabs, 3,840/3,840 vias, 3,234/3,234 net-layer buckets, 0.000%–0.033% merged area diff |
| `sch.export_netlist` Parity | `pkg/eeschema/netlist.blood`, `src/schematic.blood` | `157d69c` | Multi-unit `tstamps`, `"${name}_${num}"` `pinfunction` (2,529/2,529 pins on QPP/FM1/FCC), `(fields ...)` & valueless flags; 19/19 native |
| `contacts()` Strict Overlap (`!rim`) | `pkg/pcbnew/src/drc.blood` | `a26d720` | Confirmed by W2 `opus-2`: QPP single-segment repro + all 8 random cuts + seed 7 (`34 = 34`) match `kicad-cli` identically |
| `sim-run` (ngspice): netlist, runs, models, setup, assignment, IBIS, embedded libraries | `pkg/eeschema/src/sim_*.blood` | Verified on Linux, with limits | `f06848a` against 17.4. Netlists: 186/192 identical to `kicad-cli`, 5 differ in directive order, 1 in a relative library path. Live models/netlist/setup 140/140. Runs, 102: 31 identical, 62 differ only in the log, 9 in more (error wording, last digits, time steps, where a timed-out run stops). Assignment 71/72, setup 24/24. IBIS decks, 560: 534 identical, 8 refused by both, 18 differ on purpose where KiCad's deck is unusable. Embedded libraries, 36: 25 fully equal, 9 same deck, 2 files KiCad refuses to load. Limits: `ngspice` must be installed or shipped; Windows/macOS never run; time and value limits act only while a request waits; no Simulator window sync, tuners or `current_sheet_as_root`; waveform IBIS decks need `dispatch_solving` |
| `replicate-layout` | `pkg/pcbnew/src/{replicate,topo_match,turn}.blood`, op `board.replicate_layout` | Engine verified, IPC wiring open | `pkg/board_probe/oracle/replicate_oracle.py` compares replies and saved boards with live 17.4 on generated boards: 1,500 of 1,500 agree (seeds 21 28 31-33 41-43 61-67, 100 each). Accepted differences: 4 nm rounding, KiCad answers that change with memory order, copied drawings KiCad reuses ids for and leaves out of its counts. Component classes are read only as written in the board file; boxes of images and tuning patterns are approximate. `pkg/kicad_ipc/src/replicate_lib.blood` still uses its own simplified version |
| Schematic-to-PCB Parity DRC | `pkg/pcbnew/src/drc_parity.blood` | `57c28c2` | 0/0/0 false positives on FCC/FM1/QPP and 4/4 exact match on mutated FCC vs live `kicad-cli pcb drc --schematic-parity` |
| Board Sync, 3D Models & Embedded Codec | `pkg/pcbnew/src/{pcb_sync,embedded_codec}.blood` | `fa24419`, `d74c0b7`, `b0c95e5`, `b9de28b` | Native RFC 8878 zstd raw-frame + 76-col `\|base64\|` + seeded MMH3 checksum (11/11 C++ vectors + live 17.4 reopen); wired in W2 `fe76809` |
| 3D Component Assembly & Placement | `pkg/pcbnew/src/models3d.blood` | `19e63be`, `ca2e670` | Outer copper Z-datum + `BOARD_OFFSET = 0.05 mm`; confirmed by W2 `f82acac` at 1,432/1,432 exact GLB origins/bounds/tris on FCC/FM1/QPP |
| Multi-Instance Sheet Hierarchy | `pkg/eeschema/src/hierarchy.blood` | `12ddaea` | Verified on QPP: 12 sheet instances, 1,888 symbol instances, 783 nets, 4× `channel.kicad_sch` path resolution |
| Undoable Board Header Sections | `pkg/kicad_doc/{definitions,source}.blood` | `ce10ea3` | `kicad_doc.section_id("general"\|"layers"\|"setup")` with byte-identical undo/redo for W3 Board Setup; 17/17 native + 1/1 VM |
| Hatched Zones, Via Teardrops & Parallel Refill | `pkg/pcbnew/{zones,zone_board}.blood`, `src/via_drops.blood` | `4a15b63`, `87de042`, `8ae9c10`, `7837a86`, `aaf7ce8`, `1cb780a`, `d39e2a1` | 9/9 boards pass W2 `refill_test.py` (`7709f2c`, `KNOWN` empty), `private_flex` `0/0` DRC (`d39e2a1`), 167/167 parallel == serial pours (`1cb780a`) |
