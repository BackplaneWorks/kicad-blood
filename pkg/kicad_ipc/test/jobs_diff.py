"""What both servers answer to the board's export jobs, and the files these write.

usage: [ONLY=Drill,Gerbers] [EDIT=1] python3 jobs_diff.py SERVER_BINARY BOARD.kicad_pcb ...

With EDIT=1 a track is deleted first. Our jobs write the board as it is in the editor, saved or not, as KiCad's window
does. Its server without a window reads the file the first time it needs it, so there the board is saved. Saving sorts
the file, so the lines of the files are then compared without their order."""
import os, re, sys, tempfile, time, zlib
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side

C, J = "kiapi.common.commands.", "kiapi.board.jobs.RunBoardJobExport"
PLOT = "layers: [BL_F_Cu, BL_B_Cu, BL_F_SilkS, BL_F_Fab, BL_Edge_Cuts] "
FULL = PLOT + "scale: 1 plot_footprint_values: true plot_reference_designators: true drill_marks: PDM_FULL "
# (job, where it writes, its settings). A path with an end is a file.
JOBS = [
    ("Gerbers", "out/", ""),
    ("Gerbers", "out/", "plot_settings { %s }" % PLOT),
    ("Gerbers", "out", "plot_settings { %s common_layers: BL_Edge_Cuts } create_gerber_job_file: true include_netlist_attributes: true use_x2_format: true "
                       "use_protel_file_extensions: true precision: GP_6" % FULL),
    ("Gerbers", "out/", "plot_settings { %s subtract_solder_mask_from_silk: true use_drill_origin: true negative: true sketch_pads_on_fab_layers: true "
                        "plot_pad_numbers: true } disable_aperture_macros: true precision: GP_5" % PLOT),
    ("Gerbers", "out/", "use_board_plot_params: true use_x2_format: true precision: GP_6"),
    ("Drill", "out/", "units: U_MM"),
    ("Drill", "out/", "format: DF_EXCELLON units: U_INCH origin: DO_PLOT zeros_format: DZF_SUPPRESS_LEADING map_format: DMF_GERBER_X2 "
                      "excellon { mirror_y: true minimal_header: true combine_pth_npth: false route_oval_holes: true }"),
    ("Drill", "out", "format: DF_GERBER units: U_MM origin: DO_ABSOLUTE gerber_precision: DGP_4_5 gerber_generate_tenting: true map_format: DMF_SVG "
                     "report_format: DRF_STANDARD report_filename: \"ROOT/holes.rpt\""),
    ("Drill", "out/", "format: DF_EXCELLON units: U_MM zeros_format: DZF_KEEP_ZEROS excellon { combine_pth_npth: true } map_format: DMF_DXF report_format: DRF_STANDARD"),
    ("Position", "out.pos", "units: U_MM"),
    ("Position", "out.csv", "units: U_MM format: PF_CSV side: PS_BOTH naked_filename: true"),
    ("Position", "${PROJECTNAME}.csv", "units: U_MM format: PF_CSV side: PS_FRONT exclude_from_bom: true"),
    ("Position", "out.csv", "units: U_INCH format: PF_CSV side: PS_BOTH single_file: true use_drill_place_file_origin: false exclude_dnp: true"),
    ("Position", "out.pos", "units: U_MM format: PF_ASCII side: PS_BACK smd_only: true negate_bottom_x: true naked_filename: true"),
    ("Position", "out.gbr", "units: U_MM format: PF_GERBER side: PS_FRONT include_board_edge_for_gerber: true"),
    ("Position", "out.pos", ""),
    ("IpcD356", "out.d356", ""),
    ("Ipc2581", "out.xml", "units: U_MM version: IPC2581V_C ref_des: IPC2581RD_INCLUDE"),
    ("Ipc2581", "out.xml", "units: U_INCH version: IPC2581V_C precision: 3 bom_revision: \"B2\" ref_des: IPC2581RD_OMIT"),
    ("Gencad", "out.cad", ""),
    ("Gencad", "out.cad", "flip_bottom_pads: true use_individual_shapes: true store_origin_coords: true use_drill_origin: true use_unique_pins: true"),
    ("SpecctraDsn", "out.dsn", ""),
    ("Stats", "out.rpt", "units: U_MM"),
    ("Stats", "out.json", "format: SOF_JSON units: U_INCH exclude_footprints_without_pads: true subtract_holes_from_board_area: true subtract_holes_from_copper_areas: true"),
    ("Idf", "out.emn", "units: U_MM include_unspecified: true include_dnp: true only_use_explicit_heights: true"),
    ("Svg", "out.svg", "plot_settings { %s } precision: 4 page_mode: BJPM_ALL_LAYERS_ONE_PAGE" % FULL),
    ("Svg", "out/", "plot_settings { %s plot_drawing_sheet: true sketch_pads_on_fab_layers: true plot_pad_numbers: true } precision: 6 fit_page_to_board: true "
                    "page_mode: BJPM_EACH_LAYER_OWN_FILE" % FULL),
    ("Svg", "out.svg", "plot_settings { %s }" % PLOT),
    ("Dxf", "out/", "plot_settings { %s } polygon_mode: true units: U_MM page_mode: BJPM_EACH_LAYER_OWN_FILE" % FULL),
    ("Dxf", "out.dxf", "plot_settings { %s } polygon_mode: true plot_graphic_items_using_contours: true units: U_INCH page_mode: BJPM_ALL_LAYERS_ONE_PAGE" % FULL),
    ("Pdf", "out.pdf", "plot_settings { %s plot_drawing_sheet: true } page_mode: BJPM_ALL_LAYERS_ONE_PAGE" % FULL),
    ("Pdf", "out/", "plot_settings { %s hide_dnp_footprints_on_fab_layers: true } page_mode: BJPM_EACH_LAYER_OWN_FILE" % FULL),
    ("Pdf", "out.pdf", "plot_settings { %s } single_document: true page_mode: BJPM_EACH_LAYER_OWN_PAGE" % FULL),
    ("Png", "out/", "plot_settings { %s } dpi: 150 plot_background_color: true" % FULL),
    ("Png", "out.png", "plot_settings { %s black_and_white: true } antialiasing: AAM_NONE dpi: 150 page_mode: BJPM_ALL_LAYERS_ONE_PAGE" % PLOT),
    ("Png", "out", "plot_settings { %s } dpi: 20" % PLOT),
    ("Svg", "out", "plot_settings { %s } page_mode: BJPM_EACH_LAYER_OWN_PAGE" % PLOT),
    ("Drill", "out", "units: U_MILS"),
    ("Ps", "out/", "plot_settings { %s } page_mode: BJPM_EACH_LAYER_OWN_FILE x_scale_adjust: 1 y_scale_adjust: 1" % FULL),
    ("Ps", "out.ps", "plot_settings { %s mirror: true black_and_white: true } page_mode: BJPM_ALL_LAYERS_ONE_PAGE x_scale_adjust: 1 y_scale_adjust: 1 force_a4: true" % FULL),
]
if os.environ.get("ONLY"):
    JOBS = [j for j in JOBS if j[0] in os.environ["ONLY"].split(",")]
EDIT = os.environ.get("EDIT") == "1"
# Who made a file, and when.
OWN = re.compile(rb"Generat|GENERAT|Creat|CREAT|\"(Vendor|Application|Version)\"|SoftwarePackage|Person |[Dd]ate|DATE|DRILL file|\d{4}[-/]\d\d[-/]\d\d|^P  JOB")


def words(path, top):
    with open(path, "rb") as f:
        b = f.read().replace(top.encode(), b"DIR")
    if path.endswith(".png"):
        from PIL import Image
        with Image.open(path) as im:
            return [str(im.size).encode(), im.convert("RGB").tobytes()]
    if path.endswith(".pdf"):
        # The drawings alone: the order and the numbers of the objects are the writer's own.
        out = []
        for m in re.finditer(rb"stream\r?\n(.*?)endstream", b, re.S):
            try:
                out.append(zlib.decompressobj().decompress(m.group(1)))
            except zlib.error:
                pass
        b = re.sub(rb"/GS\d+ gs\n", b"", b"\n%%\n".join(sorted(s for s in out if b" m\n" in s or b" l " in s)))
    elif path.endswith(".svg"):
        # The groups that hold a colour are cut up in other places.
        b = re.sub(rb"</?g[^>]*>|</g>", b"", b)
    elif path.endswith(".xml"):
        b = re.sub(rb">\s*<", b">\n<", b)
    out, now, want = [], {}, {}
    for s in b.split(b"\n"):
        if not s.strip() or OWN.search(s):
            continue
        # A colour or a width counts where it takes effect.
        if s == b"%%":
            now, want = {}, {}  # Another drawing.
        kind = {b"RG": 0, b"rg": 0, b"setrgbcolor": 0, b"w": 1, b"setlinewidth": 1}.get(s.split()[-1] if s.split() else b"") if path.endswith((".pdf", ".ps")) else None
        if kind is not None:
            want[kind] = s.split(b" RG")[0].split(b" rg ")[-1] if kind == 0 else s
            continue
        for k in want if s not in (b"showpage", b"grestore", b"end") and not s.startswith(b"%") else ():
            if now.get(k) != want[k]:
                out.append(want[k])
                now[k] = want[k]
        # Of the parts that share a shape in GenCAD, KiCad names the one that lies first in its memory.
        if not s.startswith(b'PART "') and s.strip():
            out.append(s)
    return sorted(out) if EDIT else out


def same(name, a, b):
    if name.endswith(".png") and a[0] == b[0]:
        # The edges of lines are not blended alike.
        import numpy as np
        x, y = (np.frombuffer(p[1], np.uint8).reshape(-1, 3).astype(int) for p in (a, b))
        return (abs(x - y).max(axis=1) > 96).mean() < 0.001
    return a == b


def answer(side, n, job, where, settings):
    """The reply without the folder of the side, and what was written."""
    root = os.path.join(side.dir, f"job{n}")
    os.makedirs(root)
    head = 'job_settings { document { type: DOCTYPE_PCB board_filename: "%s" } output_path: "%s/%s" } ' % (side.file, root, where)
    status, said, kind, data = side.ask(J + job, encode(J + job, head + settings.replace("ROOT", root)))
    reply = f"{status} {said} " + (decode(kind, data) if kind else "")
    files = {}
    for at, _, names in os.walk(root):
        for f in names:
            files[os.path.relpath(os.path.join(at, f), root)] = words(os.path.join(at, f), side.dir)
    return reply.replace(root, "ROOT").replace(side.dir, "DIR"), files


def one_board(server, board):
    bad, clock = [], [0.0, 0.0]
    with tempfile.TemporaryDirectory(prefix="jobs", dir=os.environ.get("BP_TMP")) as root:
        sides = [Side(t, a, root, board) for t, a in (("k", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("b", [server]))]
        try:
            for s in sides:
                for _ in range(40):
                    status, said, _, _ = s.ask(C + "OpenDocument", varint(8) + varint(3) + ld(2, s.path))
                    if "not ready" not in said: break
                    time.sleep(0.5)
                if status != "AS_OK": return board, [("open", said)], clock
                with open(s.path, encoding="utf-8") as f:
                    gone = re.search(r'\n\t\(segment\n(?:\t\t.*\n)*?\t\t\(uuid "([^"]+)"', f.read())
                if gone and EDIT:
                    status, said, _, _ = s.ask(C + "DeleteItems", encode(C + "DeleteItems",
                        'header { document { type: DOCTYPE_PCB board_filename: "%s" } } item_ids { value: "%s" }' % (s.file, gone.group(1))))
                    if status == "AS_OK" and s.tag == "k":
                        status, said, _, _ = s.ask(C + "SaveDocument", encode(C + "SaveDocument", 'document { type: DOCTYPE_PCB board_filename: "%s" }' % s.file))
                    if status != "AS_OK": return board, [("delete", said)], clock
            for n, (job, where, settings) in enumerate(JOBS):
                got = []
                for k, s in enumerate(sides):
                    t = time.monotonic()
                    got.append(answer(s, n, job, where, settings))
                    clock[k] += time.monotonic() - t
                (ra, fa), (rb, fb) = got
                why = []
                if ra != rb: why.append(f"reply\n      - {ra.strip()[:600]!r}\n      + {rb.strip()[:600]!r}")
                for f in sorted(fa.keys() | fb.keys()):
                    if f not in fb: why.append(f"{f} missing")
                    elif f not in fa: why.append(f"{f} too many")
                    elif not same(f, fa[f], fb[f]):
                        a, b = fa[f], fb[f]
                        i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                        x, y = (z[i][:90] if i < len(z) else b"end" for z in (a, b))
                        why.append(f"{f} line {i} of {len(a)}: {x!r} <> {y!r}")
                if why: bad.append((f"{n} {job} {settings[:60]}", "\n    ".join(why[:6])))
            return board, bad, clock
        except (EOFError, OSError) as e:
            return board, bad + [("lost", repr(e))], clock
        finally:
            for s in sides:
                s.p.kill()
                s.p.wait()


if __name__ == "__main__":
    server, *boards = sys.argv[1:]
    wrong, clock = 0, [0.0, 0.0]
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "3"))) as pool:
        for board, bad, spent in pool.map(lambda b: one_board(server, b), boards):
            wrong += len(bad)
            clock = [a + b for a, b in zip(clock, spent)]
            for label, said in bad: print("DIFF", os.path.basename(board), label, "\n    " + said)
    total = len(boards) * len(JOBS)
    print(f"{total - wrong} of {total} jobs the same on {len(boards)} boards; KiCad {clock[0]:.1f} s, ours {clock[1]:.1f} s")
    sys.exit(1 if wrong else 0)
