#!/usr/bin/env python3
"""Run one jobset job per setting through KiCad and the native CLI and compare what they write.

usage: jobset_settings.py CLI PROJECT.kicad_pro... [--only WORD] [-v]
KICAD_CLI names KiCad's kicad-cli. Each job ends as SAME (same files, dates aside), BRIDGE (the native
CLI leaves it to KiCad), KNOWN (a format whose own differences are listed below), or DIFF; a DIFF is a
setting that was ignored or misread, and fails the run.
"""
import hashlib, json, os, pickle, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HOME = os.path.expanduser("~")
KICAD = os.environ.get("KICAD_CLI", HOME + "/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
TMP = os.environ.get("BP_TMP", HOME + "/.cache/bp-tmp")
CACHE = os.path.join(TMP, "jobset-settings")

PLOT = [{"mirror": True}, {"black_and_white": True}, {"negative": True}, {"plot_footprint_values": False}, {"plot_ref_des": False},
        {"hide_dnp_footprints_on_fab_layers": True}, {"sketch_dnp_footprints_on_fab_layers": False}, {"crossout_dnp_footprints_on_fab_layers": False},
        {"sketch_pads_on_fab_layers": True}, {"sketch_pads_on_fab_layers": True, "plot_pad_numbers": True}, {"plot_drawing_sheet": True},
        {"plot_drawing_sheet": False}, {"subtract_solder_mask_from_silk": True}, {"use_drill_origin": True}, {"drill_shape": "none"},
        {"drill_shape": "small"}, {"check_zones": True}, {"all_copper_layers": True}, {"layers_to_include_on_all_layers": ["Edge.Cuts"]},
        {"variant": "Variant A"}, {"variant": "None such"}, {"variant": "Variant A", "output_filename": "${VARIANT}.out"}, {"drawing_sheet": "/none.kicad_wks"}]
VARIANTS = [{"variant_names": ["Variant A"]}, {"variant_names": ["Variant A", "None such"]}, {"variant_names": ["None such", "Variant A"]}, {"variant_names": [""]}, {"variant_names": ["all"]}]
L = {"layers": ["F.Cu", "B.Cu", "F.SilkS", "F.Mask", "F.Fab", "Edge.Cuts"]}
NAMED = [{}, {"output_filename": "named.out"}, {"output_filename": "sub/named.out"}, {"output_filename": "${PROJECTNAME}-x.out"}]
CASES = {
    "pcb_export_gerbers": ({**L, "plot_drawing_sheet": False}, NAMED[:1] + [{"layers": []}, {"output_filename": "sub"}] + PLOT + [{"include_netlist_attributes": False}, {"use_x2_format": False},
        {"disable_aperture_macros": True}, {"use_protel_file_extension": False}, {"precision": 6}, {"create_gerber_job_file": False}]),
    "pcb_export_drill": ({}, [{}, {"output_dir": "sub"}, {"excellon.mirror_y": True}, {"excellon.minimal_header": True}, {"excellon.combine_pth_npth": False},
        {"excellon.oval_drill_route": True}, {"format": "gerber"}, {"format": "gerber", "gerber_precision": 6}, {"drill_origin": "plot"}, {"units": "mm"}, {"units": "in"},
        {"zero_format": "surpress_leading"}, {"zero_format": "surpress_trailing"}, {"zero_format": "keep_zeros"}, {"generate_tenting": True}, {"generate_report": True},
        {"generate_report": True, "report_filename": "r.txt"}] + [{"generate_map": True, "map_format": f} for f in ("pdf", "gerberx2", "dxf", "svg", "postscript")]),
    "pcb_export_pos": ({}, NAMED + [{"format": "csv"}, {"format": "gerber"}, {"use_drill_place_file_origin": False}, {"smd_only": True}, {"exclude_footprints_with_th": True},
        {"exclude_dnp": True}, {"exclude_bom": True}, {"negate_bottom_x": True}, {"single_file": True}, {"side": "front"}, {"side": "back"}, {"side": "back", "negate_bottom_x": True},
        {"units": "in"}, {"format": "csv", "single_file": True}, {"format": "gerber", "gerber_board_edge": False}, {"format": "gerber", "side": "back"}]),
    "pcb_export_dxf": (L, [{}, {"units": "mm"}, {"polygon_mode": False}, {"plot_graphic_items_using_contours": False}, {"plot_graphic_items_using_contours": False, "polygon_mode": False}, {"use_kicad_font": False}, {"gen_mode": "single"}, {"scale": 2.0}] + PLOT),
    "pcb_export_pdf": (L, NAMED + PLOT + [{"scale": 2.0}, {"scale": 0.0}, {"pdf_metadata": False}, {"single_document": True}, {"front_fp_property_popups": False}, {"back_fp_property_popups": False},
        {"pdf_gen_mode": "all-layers-separate-files"}, {"pdf_gen_mode": "one-page-per-layer-one-file"}, {"pdf_gen_mode": "one-page-per-layer-one-file", "single_document": True}, {"pdf_gen_mode": "all-layers-separate-files", "single_document": True}, {"background_color": "rgb(10,20,30)"}, {"color_theme": "_builtin_classic"}]),
    "pcb_export_svg": (L, NAMED + PLOT + [{"scale": 2.0}, {"fit_page_to_board": True}, {"precision": 6}, {"gen_mode": "multi"}, {"color_theme": "_builtin_classic"}]),
    "pcb_export_ipcd356": ({}, NAMED),
    "pcb_export_copper_json": ({}, NAMED + [{"merge_polygons": False}, {"max_error_mm": 0.05}, {"check_zones": True}]),
    "pcb_drc": ({}, NAMED + [{"format": "json"}, {"units": "in"}, {"units": "mils"}, {"severity": 32}, {"severity": 16}, {"severity": 48}, {"severity": 52}, {"fail_on_error": False}, {"parity": False},
        {"report_all_track_errors": True}, {"refill_zones": True}]),
    "pcb_export_ps": (L, [{}, {"scale": 2.0}, {"scale": 0.0}, {"gen_mode": "single"}, {"gen_mode": "single", "output_filename": "one.ps"}, {"track_width_correction": 0.1}, {"x_scale_factor": 1.1, "y_scale_factor": 0.9},
        {"force_a4": True}, {"color_theme": "_builtin_classic"}] + [{"use_drill_origin": True, **c} for c in ({"scale": 2.0}, {"force_a4": True}, {"mirror": True})] + PLOT),
    "pcb_export_stackup": ({}, NAMED + [{"output_format": f, **c} for f in ("csv", "json") for c in [{}, {"units": "in"}] + [{"include_" + w: False} for w in
        ("color", "material", "thickness", "epsilon_r", "loss_tangent", "finish", "board_options")]]),
    "pcb_export_gencad": ({}, NAMED + [{w: True} for w in ("flip_bottom_pads", "use_individual_shapes", "store_origin_coords", "use_drill_origin", "use_unique_pins")]),
    "pcb_export_hyperlynx": ({}, NAMED),
    "pcb_export_specctra_dsn": ({}, NAMED),
    "pcb_export_idf": ({}, NAMED + [{"units": n} for n in (0, 1, 2)]  # numbers in this job alone: KiCad drops it for a word
        + [{"origin": o, "units": u, "user_origin.x": 10.0, "user_origin.y": 20.0} for o in range(5) for u in (0, 1)]
        + [{"include_unspecified": False}, {"include_dnp": False}, {"calculate_height_from_models": False}, {"part_number_field": "MPN"}]),
    "pcb_export_stats": ({}, NAMED + [{"output_format": f, **c} for f in ("report", "json", 0, 1) for c in [{}, {"units": "in"}, {"units": "mm"}]] + [{w: True} for w in
        ("exclude_footprints_without_pads", "subtract_holes_from_board", "subtract_holes_from_copper")]),
    "sch_erc": ({}, NAMED + [{"format": "json"}, {"units": "in"}, {"units": "mils"}, {"severity": 32}, {"severity": 16}, {"severity": 52}, {"fail_on_error": False}]),
    "sch_export_netlist": ({}, NAMED + [{"format": f} for f in ("kicad", "xml", "allegro", "pads", "cadstar", "orcadpcb2", "spice", "spicemodel")]
        + [{"format": "spice", "spice.save_all_" + w: True} for w in ("voltages", "currents", "events", "dissipations")]
        + VARIANTS + [{**VARIANTS[0], "format": "xml"}]),
    "sch_export_bom": ({"field_delimiter": ",", "string_delimiter": '"', "ref_delimiter": ",", "fields_ordered": ["Reference", "Value", "Footprint", "${QUANTITY}"],
        "fields_labels": ["Refs", "Value", "Footprint", "Qty"], "fields_group_by": ["Value", "Footprint"], "sort_field": "Reference"}, NAMED + [{"field_delimiter": ";"}, {"string_delimiter": ""},
        {"ref_delimiter": " "}, {"ref_range_delimiter": "-"}, {"sort_asc": False}, {"sort_field": "Value"}, {"filter_string": "R*"}, {"exclude_dnp": True}, {"group_symbols": False},
        {"include_byte_order_mark": True}, {"keep_tabs": True}, {"fields_group_by": []}, {"fields_labels": []}, {"fields_ordered": [], "fields_labels": []},
        {"fields_ordered": ["Reference", "__Value", "Footprint", "${QUANTITY}"]}, {"bom_preset_name": "Default Editing"}]
        + VARIANTS + [{**VARIANTS[1], "output_filename": "${VARIANT}.csv"}]),
    "sch_export_pythonbom": ({}, NAMED),
}
SCH_PLOT = [{"plot_drawing_sheet": False}, {"black_and_white": True}, {"show_hop_over": True}, {"page_size": "A4"}, {"page_size": "A"}, {"use_background_color": False}, {"min_pen_width": 3000},
            {"plot_all": False}, {"color_theme": "_builtin_classic"}, {"color_theme": "user"},
            {"drawing_sheet": "/none.kicad_wks"}, {"variant_name": "Variant A"}, {"variant_name": "Variant A", "variant_names": ["None such"]}] + VARIANTS
# A sheet of KiCad's demo complex_hierarchy; other projects have none of that name.
AMPLI = "/5b9623a5-6d01-41fc-9865-e1bc779418c8/00000000-0000-0000-0000-00004b3a1333"
SCH_PLOT += [{"min_pen_width": 0}, {"page_size": "A4", "plot_drawing_sheet": False, "min_pen_width": 3000}, {"page_size": "B"}, {"sheet_path": AMPLI}, {"plot_all": False, "sheet_path": AMPLI},
             {"plot_all": False, "sheet_path": AMPLI + "/"}, {"plot_all": False, "sheet_path": AMPLI[37:]}, {"plot_all": False, "sheet_path": "/nowhere"}]
for kind in ("svg", "pdf", "dxf", "ps"):
    CASES["sch_export_plot_" + kind] = ({"format": "post" if kind == "ps" else kind}, [{}, {"output_dir": "sub"}, {"output_filename": "named.out"}, {"format": "pdf"}, {"format": "pdf", "plot_all": False, "sheet_path": AMPLI}] + SCH_PLOT
        + ([{"pdf_property_popups": False}, {"pdf_hierarchical_links": False}, {"pdf_metadata": False}] if kind == "pdf" else []))

CASES["pcb_export_bom"] = (CASES["sch_export_bom"][0], list(CASES["sch_export_bom"][1]))
CASES["pcb_export_png"] = ({**L, "dpi": 100}, [{}, {"gen_mode": "single"}, {"gen_mode": "single", "output_filename": "one.png"}, {"dpi": 150}, {"antialias": False}, {"use_background_color": False},
    {"scale": 2.0}, {"scale": 0.0}, {"color_theme": "_builtin_classic"}]
    + [{"use_drill_origin": True, **c} for c in ({"mirror": True}, {"plot_drawing_sheet": False}, {"plot_drawing_sheet": False, "mirror": True})] + PLOT)

# A value KiCad does not know is the first of its words, which is seldom the usual one.
for kind, keys in {"pcb_export_stats": "output_format units", "pcb_export_pos": "side units format", "pcb_export_dxf": "units gen_mode drill_shape", "pcb_export_pdf": "pdf_gen_mode drill_shape",
        "pcb_export_svg": "gen_mode drill_shape", "pcb_export_ps": "gen_mode drill_shape", "pcb_export_stackup": "output_format units", "pcb_drc": "units format", "sch_erc": "units format",
        "pcb_export_drill": "format drill_origin units zero_format map_format", "sch_export_netlist": "format", "sch_export_bom": "filter_scope", "pcb_export_bom": "filter_scope", "pcb_export_png": "gen_mode drill_shape", "sch_export_plot_svg": "page_size format", "sch_export_plot_pdf": "page_size format"}.items():
    for key in keys.split(): CASES[kind][1].extend({key: v, **({"generate_map": True} if key == "map_format" else {})} for v in ("no such word", 2))

# Formats that differ from KiCad's with any settings, so that their files say nothing about the jobset.
KNOWN = [("pcb_drc", None, "the wording and lengths of the report"), 
         ("pcb_export_drill", "map_format", "the drawing of maps that are not PDF"),
         ("pcb_export_dxf", "subtract_solder_mask_from_silk", "KiCad loses the silkscreen when it draws in outlines"),
         ("pcb_export_pos", "format", "the corner a Gerber courtyard starts from")]

DATES = [rb"\d{4}-\d\d-\d\d[T ,]+\d\d:\d\d(:\d\d)?([+-]\d\d:?\d\d|Z)?", rb"\d{4}/\d\d/\d\d?[ .-]\d\d?:\d\d?:\d\d?", rb"/CreationDate ?\([^)]*\)", rb"\d{2}-\w{3}-\d{4}\s+\d\d:\d\d(:\d\d)?",
         rb"\w{3} \d\d \w{3} \d{4} \d\d:\d\d:\d\d [AP]M \w+", rb"\w{3} \w{3} +\d+ \d\d:\d\d:\d\d \d{4}", rb"D:\d{14}[^)]*", rb"\w+day \d\d \w+ \d{4} \d\d:\d\d:\d\d( \w\w)?", rb"\d{4}-\d\d-\d\d \d\d:\d\d"]

# Who wrote a file, and what is worked out from its bytes.
SELF = [rb"%TF\.GenerationSoftware.*|%TF\.CreationDate.*|%TF\.MD5,.*|G04 Created by .*|G04 #@! TF\.(GenerationSoftware|CreationDate|MD5).*",
        rb'\(pcb "?[^\s"]*"?', rb'\+blood', rb"; (DRILL file|#@! TF\.(CreationDate|GenerationSoftware)).*", rb"### (Footprint positions|Printed by) .*", rb"M02\*"]

def printed(data):
    """What PostScript draws, as coarse pictures: KiCad sets colours and pens over again where nothing changes."""
    pics = subprocess.run(["gs", "-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-sDEVICE=ppmraw", "-r40", "-sOutputFile=-", "-"], input=data, check=True, capture_output=True).stdout
    said = [l for l in data.split(b"\n") if l.startswith((b"%%BoundingBox", b"%%Pages", b"%%DocumentMedia", b"%%Orientation"))]
    return [pics], said, 0

def pages(data):
    """What a PDF shows: its pages as coarse pictures, its title and the number of its menus and links."""
    with tempfile.TemporaryDirectory(dir=TMP) as tmp:
        f = os.path.join(tmp, "a.pdf")
        open(f, "wb").write(data)
        subprocess.run(["pdftoppm", "-r", "40", "-gray", f, os.path.join(tmp, "p")], check=True, capture_output=True)
        pics = [open(os.path.join(tmp, n), "rb").read() for n in sorted(os.listdir(tmp)) if n.endswith(".pgm")]
        info = subprocess.run(["pdfinfo", f], capture_output=True, text=True).stdout
        said = [l for l in info.split("\n") if re.match("(Title|Author|Subject|Pages|Page size)", l)]
        return pics, said, len(re.findall(rb"/Subtype ?/Link|/Subtype ?/Widget|/S ?/JavaScript", data))

def alike(a, b):
    """Two pages may differ in the shade of a few pixels, where KiCad's own order of drawing decides."""
    (x, s, m), (y, t, n) = a, b
    if len(x) != len(y) or s != t or (m > 0) != (n > 0): return False
    return all(len(p) == len(q) and sum(abs(c - d) > 60 for c, d in zip(p, q)) <= len(p) // 2000 for p, q in zip(x, y))

def plain(data):
    if data[:4] == b"%PDF": return pages(data)
    if data[:4] == b"%!PS": return printed(data)
    for d in SELF: data = re.sub(d, b"", data)
    for d in DATES: data = re.sub(d, b"DATE", data)
    try: tree = json.loads(data) if data[:1] == b"{" else None
    except ValueError: tree = None
    if tree is not None:
        def even(v):
            if isinstance(v, dict): return {k: even(w) for k, w in sorted(v.items()) if k not in ("GenerationSoftware", "CreationDate", "date", "kicad_version", "generator")}
            if isinstance(v, list): return sorted((even(w) for w in v), key=lambda w: json.dumps(w))
            return round(v, 4) if isinstance(v, float) else v
        data = json.dumps(even(tree), indent=0).encode()
    # A GenCAD shape that several parts share is named after the one at the lowest address in KiCad.
    if data.lstrip().startswith(b"$HEADER"): data = re.sub(rb'(?m)^PART ".*"\r?$', b"PART", data)
    # KiCad lists the units of a part in the order of their addresses.
    data = re.sub(rb"<tstamps>[^<]*</tstamps>|\(tstamps( *\s*\"[0-9a-f-]+\")+", lambda m: b" ".join(sorted(re.findall(rb"[0-9a-f-]{36}", m[0]))), data)
    return b"\n".join(l for l in data.replace(b"\r\n", b"\n").split(b"\n") if l.strip())

def sheet_drawing(data):
    """What a schematic's DXF file draws; its header and handles are not KiCad's."""
    from pathlib import Path
    from sch_dxf_diff import drawing
    with tempfile.TemporaryDirectory(dir=TMP) as tmp:
        f = Path(tmp) / "a.dxf"
        f.write_bytes(data)
        return "\n".join(sorted(map(repr, drawing(f).items()))).encode()

def same(a, b): return alike(a, b) if isinstance(a, tuple) and isinstance(b, tuple) else a == b

def run(cli, pro, kind, settings):
    with tempfile.TemporaryDirectory(dir=TMP) as tmp:
        work = os.path.join(tmp, "p")
        shutil.copytree(os.path.dirname(pro), work, ignore=shutil.ignore_patterns(".git", "*-backups", "fp-info-cache"))
        os.chmod(work, 0o755)
        job = os.path.join(tmp, "one.kicad_jobset")
        json.dump({"meta": {"version": 1}, "jobs": [{"id": "j1", "type": kind, "description": "", "settings": settings}],
                   "outputs": [{"id": "o1", "type": "folder", "description": "", "only": [], "settings": {"output_path": "OUT/"}}]}, open(job, "w"))
        r = subprocess.run([cli, "jobset", "run", "-f", job, os.path.join(work, os.path.basename(pro))], cwd=work, capture_output=True, timeout=300,
                           env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": os.path.dirname(os.path.dirname(KICAD))})
        files, out = {}, os.path.join(work, "OUT")
        for d, _, names in os.walk(out):
            for n in names:
                p = os.path.join(d, n)
                files[os.path.relpath(p, out)] = open(p, "rb").read().replace(tmp.encode(), b"TMP")
        return r.returncode, files, (r.stdout + r.stderr).decode(errors="replace")

def kicad(pro, kind, settings):
    st = os.stat(KICAD)
    key = hashlib.sha256(json.dumps([KICAD, st.st_mtime, pro, os.path.getmtime(pro), kind, settings], sort_keys=True).encode()).hexdigest()
    path = os.path.join(CACHE, key)
    if os.path.exists(path): return pickle.load(open(path, "rb"))
    got = run(KICAD, pro, kind, settings)
    os.makedirs(CACHE, exist_ok=True)
    pickle.dump(got, open(path, "wb"))
    return got

def compare(cli, pro, kind, base, change):
    settings = {**base, **change}
    a, b = kicad(pro, kind, settings), run(cli, pro, kind, settings)
    if "unsupported command or options" in b[2]: return "BRIDGE", ""
    a, b = [(r[0], {n: sheet_drawing(d) if kind.startswith("sch_") and n.endswith(".dxf") else plain(d) for n, d in r[1].items()}) for r in (a, b)]
    if a[0] == b[0] and a[1].keys() == b[1].keys() and all(same(a[1][n], b[1][n]) for n in a[1]): return "SAME", ""
    why = [] if a[0] == b[0] else [f"exit {a[0]} != {b[0]}"]
    why += [f"missing {n}" for n in sorted(a[1].keys() - b[1].keys())] + [f"extra {n}" for n in sorted(b[1].keys() - a[1].keys())]
    for n in sorted(a[1].keys() & b[1].keys()):
        if isinstance(a[1][n], tuple) and not same(a[1][n], b[1][n]):
            why.append(f"{n}: {a[1][n][1:]} != {b[1][n][1:]}")
        elif not same(a[1][n], b[1][n]):
            x, y = a[1][n].split(b"\n"), b[1][n].split(b"\n")
            at = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
            why.append(f"{n}:{at + 1} {x[at][:60] if at < len(x) else 'end'} != {y[at][:60] if at < len(y) else 'end'}")
    # HyperLynx can split straight perimeter lines and rotate polygon rings.
    # Keep these visible as text differences, and fail on different geometry.
    if kind == "pcb_export_hyperlynx" and a[0] == b[0] == 0 and len(a[1]) == 1 and a[1].keys() == b[1].keys():
        from hyperlynx_diff import compare_hyp
        name = next(iter(a[1]))
        left, right = a[1][name].decode(), b[1][name].decode()
        if (left.startswith("{VERSION=") and right.startswith("{VERSION=")
                and left.splitlines()[:3] == right.splitlines()[:3] and not compare_hyp(left, right)):
            return "KNOWN", "HyperLynx comparison passed, text differs: " + why[0]
    if a[0] == b[0] and a[1].keys() == b[1].keys() and any(k == kind and (w is None or w in change) for k, w, _ in KNOWN): return "KNOWN", "; ".join(why[:1])
    return "DIFF", "; ".join(why[:3]) + (f" (+{len(why) - 3})" if len(why) > 3 else "")

def main():
    args = sys.argv[1:]
    verbose = "-v" in args
    only = args.pop(args.index("--only") + 1) if "--only" in args else ""
    cli, *projects = [os.path.abspath(a) for a in args if a not in ("-v", "--only")]
    todo = [(p, k, b, c) for p in projects for k, (b, cases) in CASES.items() if only in k for c in cases]
    count = {}
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "6"))) as pool:
        for (p, k, b, c), (what, why) in zip(todo, pool.map(lambda t: compare(cli, *t), todo)):
            count.setdefault(k, {}).setdefault(what, 0)
            count[k][what] += 1
            if what == "DIFF" or verbose: print(f"{what} {os.path.basename(p)} {k} {json.dumps(c)} {why}")
    for k, v in count.items(): print(f"{k}: " + ", ".join(f"{n} {w}" for w, n in sorted(v.items())))
    sys.exit(any("DIFF" in v for v in count.values()))

if __name__ == "__main__": main()
