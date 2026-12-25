#!/usr/bin/env python3
"""sym/fp upgrade against kicad-cli: same exit status, output and files.
Ids that the source does not have are random in KiCad and count as equal."""
import concurrent.futures, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

BIN = os.path.abspath(sys.argv[1])
ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
SRC = Path(os.environ.get("KICAD_SRC", "/home/user/Documents/Backplane/kicad-blood/.ref/Backplane_KiCad"))
NATIVE = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")


def texts(path):
    if path.is_dir():
        return {f.name: f.read_text(errors="replace") for f in sorted(path.iterdir())}
    return {"": path.read_text(errors="replace")} if path.exists() else {}


def one(lib):
    kind = "fp" if lib.suffix == ".pretty" else "sym"
    with tempfile.TemporaryDirectory() as d:
        known = " ".join(texts(lib).values()).lower()
        got = []
        for name, cli, env in (("a", ORACLE, os.environ), ("b", BIN, NATIVE)):
            out = Path(d, name) / ("out" + lib.suffix)
            out.parent.mkdir()
            r = subprocess.run([cli, kind, "upgrade", "--force", "-o", str(out), str(lib)], capture_output=True, text=True, env=env, cwd=d)
            if name == "b" and "unsupported" in r.stderr:
                return lib, "refused", r.stderr.strip()
            made = lambda m: m[0] if m[1].lower() in known else "(uuid)"
            got.append((r.returncode, r.stdout, {k: re.sub(r'\(uuid "([^"]*)"\)', made, v) for k, v in texts(out).items()}))
        return lib, "same" if got[0] == got[1] else "differs", ""


libs = sorted(p for part in ("demos", "qa/data") for p in (SRC / part).rglob("*") if p.suffix in (".kicad_sym", ".pretty") and (p.is_file() or any(p.glob("*.kicad_mod"))))
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    rows = list(pool.map(one, libs))
for lib, state, why in rows:
    if state != "same":
        print(state, lib.relative_to(SRC), why)
count = lambda s: sum(r[1] == s for r in rows)
print(f"library upgrade: {count('same')}/{len(rows)} match kicad-cli, {count('refused')} refused, {count('differs')} differ")
sys.exit(1 if count("differs") or not rows else 0)
