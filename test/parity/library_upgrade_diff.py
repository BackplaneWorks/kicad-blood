#!/usr/bin/env python3
"""sym/fp upgrade and downgrade against kicad-cli: same exit status, output and files.
usage: library_upgrade_diff.py CLI [upgrade] [9.0] [10.0]
Ids that the source does not have are random in KiCad and count as equal."""
import concurrent.futures, itertools, multiprocessing, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

BIN = os.path.abspath(sys.argv[1])
ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
SRC = Path(os.environ.get("KICAD_SRC", "/home/user/Documents/Backplane/kicad-blood/.ref/Backplane_KiCad"))
WAYS = sys.argv[2:] or ["upgrade", "9.0", "10.0"]
NATIVE = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")


def texts(path):
    if path.is_dir():
        return {f.name: f.read_text(errors="replace") for f in sorted(path.iterdir())}
    return {"": path.read_text(errors="replace")} if path.exists() else {}


def one(job):
    lib, way = job
    words = ["upgrade", "--force"] if way == "upgrade" else ["downgrade", "--force", "--target", way]
    kind = "fp" if lib.suffix == ".pretty" else "sym"
    with tempfile.TemporaryDirectory() as d:
        known = " ".join(texts(lib).values()).lower()
        got = []
        for name, cli, env in (("a", ORACLE, os.environ), ("b", BIN, NATIVE)):
            out = Path(d, name) / ("out" + lib.suffix)
            out.parent.mkdir()
            r = subprocess.run([cli, kind, *words, "-o", str(out), str(lib)], capture_output=True, text=True, env=env, cwd=d)
            if name == "b" and "unsupported" in r.stderr:
                return job, "refused", r.stderr.strip()
            made = lambda m: m[0] if m[1].lower() in known else "(uuid)"
            got.append((r.returncode, r.stdout, {k: re.sub(r'\(uuid "([^"]*)"\)', made, v) for k, v in texts(out).items()}))
        return job, "same" if got[0] == got[1] else "differs", ""


libs = sorted(p for part in ("demos", "qa/data") for p in (SRC / part).rglob("*") if p.suffix in (".kicad_sym", ".pretty") and (p.is_file() or any(p.glob("*.kicad_mod"))))
with concurrent.futures.ProcessPoolExecutor(10, mp_context=multiprocessing.get_context("fork")) as pool:
    rows = list(pool.map(one, itertools.product(libs, WAYS)))
for (lib, way), state, why in rows:
    if state != "same":
        print(state, way, lib.relative_to(SRC), why)
count = lambda s: sum(r[1] == s for r in rows)
print(f"libraries: {count('same')}/{len(rows)} match kicad-cli, {count('refused')} refused, {count('differs')} differ")
sys.exit(1 if count("differs") or not rows else 0)
