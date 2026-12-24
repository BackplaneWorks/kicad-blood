#!/usr/bin/env python3
"""Compare a board's text exports, line by line, between KiCad and the native CLI.

usage: text_export_diff.py CLI FORMAT[,FORMAT...] BOARD.kicad_pcb... [--options] [--keep DIR]
FORMAT is gencad, stats, hyperlynx, specctra or idf. `--options` runs every option of the format too. Only dates
and the part value KiCad picks by where its parts lie in memory (GenCAD's DEVICE of several equal parts) are left out.
"""
import os, re, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

HOME = os.path.expanduser("~")
KICAD = os.environ.get("KICAD_CLI", HOME + "/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
TMP = os.environ.get("BP_TMP", HOME + "/.cache/bp-tmp")
OPTIONS = {
    "gencad": [["-f"], ["--unique-pins"], ["--unique-footprints"], ["--use-drill-origin"], ["--store-origin-coord"], ["-f", "--unique-pins", "--use-drill-origin", "--store-origin-coord"]],
    "stats": [["--format", "json"], ["--units", "in"], ["--exclude-footprints-without-pads"], ["--subtract-holes-from-board"], ["--subtract-holes-from-copper"], ["--format", "json", "--units", "in", "--subtract-holes-from-copper"]],
}
DATES = [rb'"date": "[^"]*"', rb"- Date: .*", rb"\d{4}[-/]\d\d[-/]\d\d[T .]\d\d[:.]\d\d[:.]\d\d"]

def lines(data, fmt):
    for d in DATES: data = re.sub(d, b"DATE", data)
    if fmt == "gencad":
        # Of equal footprints, KiCad gives a device the value of any one.
        shared = Counter(re.findall(rb'^DEVICE "DEV_.*$', data, re.M))
        data = re.sub(rb'^(DEVICE "DEV_.*)\nPART ".*"$', lambda m: m[1] + b"\nPART ANY" if shared[m[1]] > 2 else m[0], data, flags=re.M)
    return data.split(b"\n")

def export(cli, fmt, opts, board, dest):
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": os.path.dirname(os.path.dirname(KICAD))}
    try: code = subprocess.run([cli, "pcb", "export", fmt, *opts, "-o", dest, board], capture_output=True, timeout=300, env=env).returncode
    except subprocess.TimeoutExpired: code = "time"
    got = dest if os.path.exists(dest) else os.path.splitext(dest)[0] + ".emn"
    return code, lines(open(got, "rb").read(), fmt) if os.path.exists(got) else []

def compare(cli, keep, job):
    n, (board, fmt, opts) = job
    (a, x), (b, y) = [export(c, fmt, opts, board, os.path.join(keep, f"{n}{w}.x")) for c, w in ((KICAD, "k"), (cli, "n"))]
    name = " ".join([f"{n:3}", fmt, *opts, os.path.basename(board)])
    if a == b and x == y: return "SAME", f"SAME {name} ({len(x)} lines)"
    p, q = Counter(x), Counter(y)
    miss, more = list((p - q).elements()), list((q - p).elements())
    if a == b and not miss and not more: return "ORDER", f"ORDER {name}"
    return "DIFF", f"DIFF {name}: exit {a}/{b}, {len(miss)} of {len(x)} lines missing, {len(more)} extra" + "".join(f"\n    {m} {l[:150].decode(errors='replace')}" for m, l in [("<", l) for l in miss[:3]] + [(">", l) for l in more[:3]])

def main():
    args = sys.argv[1:]
    keep = args.pop(args.index("--keep") + 1) if "--keep" in args else tempfile.mkdtemp(dir=TMP)
    every = "--options" in args
    cli, fmts, *boards = [a for a in args if a not in ("--keep", "--options", "-v")]
    os.makedirs(keep, exist_ok=True)
    jobs = [(b, f, o) for f in fmts.split(",") for b in boards for o in [[]] + (OPTIONS.get(f, []) if every else [])]
    count = Counter()
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for what, why in pool.map(lambda j: compare(os.path.abspath(cli), keep, j), enumerate(jobs)):
            count[what] += 1
            if what != "SAME" or "-v" in args: print(why)
    print(", ".join(f"{n} {w}" for w, n in sorted(count.items())), "in", keep)
    sys.exit(count["DIFF"] + count["ORDER"] > 0)

if __name__ == "__main__": main()
