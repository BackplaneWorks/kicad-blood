#!/usr/bin/env python3
"""Compare odd uses of `pcb export` and `sch export` to PNG, SVG, PDF and PostScript, and `sch export` to DXF, with
kicad-cli's: exit code, what is printed, files, the bytes of PNG files and the entities of DXF files (the others have the
time in them; their own checks compare what they draw).

    plot_opts.py BLOOD_CLI [FORMAT ...] [WORD]      (only cases that have WORD)

The companion KiCad is switched off, so what isn't done natively shows as a difference.
"""
import concurrent.futures as cf, os, shutil, subprocess, sys, tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from sch_dxf_diff import drawing

ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
ROOT = Path(subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], capture_output=True, text=True, cwd=Path(__file__).parent).stdout.strip()).parent
REF = ROOT / ".ref/Backplane_KiCad"
B, S, Q = REF / "demos/pic_programmer/pic_programmer.kicad_pcb", REF / "demos/pic_programmer/pic_programmer.kicad_sch", REF / "qa/data/pcbnew"
F, LOW = ["-l", "F.Cu"], ["--dpi", "100"]
CASES = [
    ("pcb", [*F, "--dpi", d, "-o", "o/"], B) for d in ("0", "-5", "50", "72", "abc", "1.5", "2401", "99999999")
] + [
    ("sch", ["--dpi", d, "-o", "o/"], S) for d in ("0", "-5", "50", "abc", "99999999")
] + [
    ("pcb", [*LOW, "-o", "o"], B), ("pcb", [*F, *LOW], B), ("pcb", [*F, *LOW, "-o", "o"], B), ("pcb", [*F, *LOW, "-o", "a/b/c/"], B),
    ("pcb", [*F, *LOW, "-o", "o.png"], B), ("pcb", ["-l", "Nope.Cu", *LOW, "-o", "o/"], B), ("pcb", ["-l", "F.Cu,Nope", *LOW, "-o", "o/"], B),
    ("pcb", ["-l", "F.Cu,F.Cu", *LOW, "-o", "o/"], B), ("pcb", ["-l", "*", *LOW, "-o", "o/"], B), ("pcb", [*F, "--cl", "Edge.Cuts,F.Cu", *LOW, "-o", "o/"], B),
    ("pcb", [*F, "--scale", "0.5", *LOW, "-o", "o/"], B), ("pcb", [*F, "--scale", "x", *LOW, "-o", "o/"], B), ("pcb", [*F, "--scale", "-1", *LOW, "-o", "o/"], B),
    ("pcb", [*F, "--drill-shape-opt", "7", *LOW, "-o", "o/"], B), ("pcb", [*F, "--theme", "nothing", *LOW, "-o", "o/"], B),
    ("pcb", [*F, "--drawing-sheet", "none.kicad_wks", *LOW, "-o", "o/"], B), ("pcb", [*F, "-D", "TITLE=x", "--ibt", *LOW, "-o", "o/"], B),
    ("pcb", [*F, "--variant", "none", *LOW, "-o", "o/"], B), ("pcb", [*F, "--check-zones", *LOW, "-o", "o/"], B), ("pcb", F, "missing.kicad_pcb"), ("pcb", [], None),
    ("pcb", ["--help"], None), ("pcb", [*F, "--nope"], B),
    ("sch", LOW, S), ("sch", [*LOW, "-o", "o"], S), ("sch", [*LOW, "-o", "o.png"], S), ("sch", [*LOW, "-o", "a/b/"], S), ("sch", [*LOW, "--pages", "2", "-o", "o/"], S),
    ("sch", [*LOW, "--pages", "9", "-o", "o/"], S), ("sch", [*LOW, "--theme", "nothing", "-o", "o/"], S), ("sch", [*LOW, "--draw-hop-over", "-o", "o/"], S),
    ("sch", [*LOW, "--drawing-sheet", "none.kicad_wks", "-o", "o/"], S), ("sch", [*LOW, "-D", "TITLE=x", "-o", "o/"], S), ("sch", [*LOW, "--variant", "none", "-o", "o/"], S),
    ("sch", [*LOW, "-n", "-b", "-o", "o/"], S), ("sch", [*LOW, "--default-font", "Arial", "-o", "o/"], S), ("sch", LOW, "missing.kicad_sch"), ("sch", [], None), ("sch", ["--help"], None),
    ("sch", ["-o", "o/"], REF / "demos/tiny_tapeout/tinytapeout-demo.kicad_sch"), ("sch", ["-o", "o/"], REF / "demos/vme-wren/fpga.kicad_sch"),
    ("sch", ["-o", "o/"], REF / "demos/jetson-agx-thor-baseboard/usb.kicad_sch"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,User.1", "-o", "o/"], Q / "reference_images_load_save.kicad_pcb"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,Dwgs.User", "--mirror", "-o", "o/"], Q / "reference_images_load_save.kicad_pcb"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,User.Drawings,User.Comments", "-o", "o/"], Q / "api_kitchen_sink.kicad_pcb"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,User.Drawings", "--black-and-white", "-o", "o/"], Q / "stonehenge.kicad_pcb"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,User.Drawings", "-o", "o/"], Q / "issue24525/issue24525.kicad_pcb"),
    ("pcb", ["-l", "F.Cu,F.Silkscreen,User.Drawings", "-o", "o/"], Q / "prettifier/group_and_image.kicad_pcb"),
]


FORMATS = ["png", "svg", "pdf", "ps", "dxf"]
CASES += [
    ("sch", [], REF / "demos/complex_hierarchy/ampli_ht.kicad_sch"), ("sch", ["-t", "_builtin_classic", "-o", "o/"], S), ("sch", ["-b", "-t", "_builtin_classic", "-o", "o/"], S),
    ("sch", ["-e", "-o", "o/"], S), ("sch", ["-o", "o/"], REF / "qa/data/cli/variants/variants.kicad_sch"),
    ("sch", ["--variant", "Variant 1", "-o", "o/"], REF / "qa/data/cli/variants/variants.kicad_sch"),
]


def for_format(case, fmt):
    """The same case for another format, or None when it is about something only PNG has."""
    kind, args, file = case
    if fmt == "dxf" and kind == "pcb":
        return None
    if fmt == "png":
        return kind, "png", args, file
    args = list(args)
    if "--dpi" in args:
        i = args.index("--dpi")
        if args[i + 1] != "100":
            return None
        del args[i:i + 2]
    if fmt == "pdf":
        args = [a + "x.pdf" if a.endswith("/") else a for a in args]
    mode = {"svg": ["--mode-multi"], "pdf": ["--mode-separate"], "ps": ["--mode-multi"], "dxf": []}[fmt] if kind == "pcb" else []
    if mode and "-o" in args and fmt == "pdf":
        args = [a[:-5] if a.endswith("x.pdf") else a for a in args]
    return kind, fmt, mode + args, file


def run(cli, kind, fmt, args, file, native):
    d = Path(tempfile.mkdtemp(prefix="pngo_"))
    env = {k: v for k, v in os.environ.items() if not (native and k == "BLOOD_KICAD_BRIDGE")}
    try:
        r = subprocess.run([cli, kind, "export", fmt, *args, *([str(file)] if file else [])], cwd=d, capture_output=True, text=True, env=env, timeout=300)
        files = {str(p.relative_to(d)): p.read_bytes() for p in sorted(d.rglob("*")) if p.is_file()}
        return r.returncode, r.stdout.replace(str(d), "@"), r.stderr.replace(str(d), "@"), files
    finally:
        shutil.rmtree(d, ignore_errors=True)


def one(cli, case):
    want, got = run(ORACLE, *case, False), run(cli, *case, True)
    # Which font stands in for one that is missing is only said by ours.
    said = "".join(l for l in got[2].splitlines(True) if not l.startswith("warning: font "))
    got = (got[0], got[1], said, got[3])
    notes = [f"{n} {str(a)[-220:]!r} / {str(b)[-220:]!r}" for n, a, b in zip(("rc", "stdout", "stderr"), want, got) if a != b]
    for n in sorted(set(want[3]) | set(got[3])):
        a, b = want[3].get(n), got[3].get(n)
        if (a is None) != (b is None) or case[1] == 'png' and a != b:
            notes.append(f"{n}: {'only ours' if a is None else 'missing' if b is None else 'other bytes'}")
        elif case[1] == "dxf":
            with tempfile.TemporaryDirectory(prefix="pngo_") as d:
                both = [Path(d) / "a", Path(d) / "b"]
                for path, data in zip(both, (a, b)):
                    path.write_bytes(data)
                x, y = map(drawing, both)
            if x != y:
                notes.append(f"{n}: {(x - y).total()} entities missing, {(y - x).total()} extra: {(x - y).most_common(1)} / {(y - x).most_common(1)}")
    return notes, len(want[3])


def main():
    cli = str(Path(sys.argv[1]).resolve())
    formats = [a for a in sys.argv[2:] if a in FORMATS] or FORMATS
    word = ([a for a in sys.argv[2:] if a not in FORMATS] or [""])[0]
    cases = [t for f in formats for c in CASES if (t := for_format(c, f)) and word in f"{t[0]} {' '.join(t[2])} {t[3]}"]
    bad = files = 0
    with cf.ThreadPoolExecutor(int(os.environ.get("P", "3"))) as pool:
        for c, (notes, n) in zip(cases, pool.map(lambda c: one(cli, c), cases)):
            files += n
            if notes:
                bad += 1
                print(f"DIFF {c[0]} {c[1]} {' '.join(c[2])} {Path(c[3]).name if c[3] else ''}\n     " + "\n     ".join(x[:500] for x in notes[:5]), flush=True)
    print(f"{'PASS' if not bad else 'FAIL'}: {len(cases) - bad} of {len(cases)} uses alike, {files} files")
    sys.exit(bad != 0)


main()
