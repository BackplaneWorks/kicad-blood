#!/usr/bin/env python3
"""`sch export bom` and `sch export netlist` with `--variant` against KiCad's, for each variant and an unknown one.

  variants_diff.py CLI [SCHEMATIC ...]

Without a schematic: those with variants in the KiCad sources' qa and demos. Files are read where they are.
Only dates are left out of the comparison. JOBS sets how many run at once."""
import concurrent.futures, difflib, os, re, subprocess, sys, tempfile
from collections import Counter
from pathlib import Path

import bom_diff

ROOT = Path(__file__).resolve().parents[2]
KICAD = bom_diff.KICAD
ENV = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": str(Path(KICAD).resolve().parents[1])}
FORMATS = ["kicadsexpr", "kicadxml", "orcadpcb2", "pads", "cadstar", "allegro", "spice", "spicemodel"]
TABLES = [
    [], ["--exclude-dnp"], ["--preset", "Default Editing"], ["--preset", "Attributes"],
    ["--fields", "Reference,Value,Footprint,${VARIANT},${VARIANT_DESC},${DNP},${EXCLUDE_FROM_BOARD},${EXCLUDE_FROM_SIM}", "--group-by", "Value,${DNP}"],
    ["--fields", "*", "--filter", "1", "--filter-scope", "all"],
]
NAME = re.compile(r'\(variant\s+\(name "([^"]*)"')
DATE = re.compile(r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d\S*")


def names(schematic):
    out = set()
    for f in Path(schematic).parent.glob("*.kicad_sch"): out |= set(NAME.findall(f.read_text(errors="replace")))
    return sorted(out)


def netlist(cli, schematic, variant, form, folder):
    dest = os.path.join(folder, "out")
    r = subprocess.run([cli, "sch", "export", "netlist", "--format", form, "--variant", variant, "-o", dest, schematic], capture_output=True, text=True, env=ENV, timeout=120)
    text = open(dest, errors="replace").read() if os.path.exists(dest) else None
    return r.returncode, text and DATE.sub("DATE", text)


def check(cli, schematic, variant, form, options):
    if form == "bom": return bom_diff.check(cli, schematic, ["--variant", variant, *options])
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        want, got = netlist(KICAD, schematic, variant, form, a), netlist(cli, schematic, variant, form, b)
    if want == got: return "SAME", ""
    if want[1] is None or got[1] is None: return "FAIL", f"exit {want[0]} / {got[0]}"
    d = [l.strip() for l in difflib.unified_diff(want[1].splitlines(), got[1].splitlines(), n=0, lineterm="") if l[:3] not in ("---", "+++") and l[:2] != "@@"]
    return "FAIL", f"{len(d)} lines: " + " ".join(d[:4])[:300]


def main():
    cli, *files = sys.argv[1:]
    if not files:
        for top in ("qa", "demos"):
            for f in sorted((ROOT / ".ref/Backplane_KiCad" / top).rglob("*.kicad_sch")):
                if f.with_suffix(".kicad_pro").exists() and names(f): files.append(str(f))
    jobs = [(f, v, form, o) for f in files for v in names(f) + ["No such variant"] for form in ["bom", *FORMATS] for o in (TABLES if form == "bom" else [[]])]
    count = Counter()
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS", "5"))) as pool:
        for job, (state, why) in zip(jobs, pool.map(lambda j: check(cli, *j), jobs)):
            count[("bom" if job[2] == "bom" else "netlist") + " " + state] += 1
            if state != "SAME": print(state, os.path.basename(job[0]), *job[1:], why)
    print(f"variants, {len(files)} schematics: " + ", ".join(f"{k} {n}" for k, n in sorted(count.items())))
    return 0 if count and all(k.endswith("SAME") for k in count) else 1


if __name__ == "__main__": sys.exit(main())
