#!/usr/bin/env python3
"""pcb/sch upgrade against kicad-cli: same exit status, output and file, and
no change at all when KiCad's writer is needed but not available."""
import concurrent.futures, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

BIN = os.path.abspath(sys.argv[1])
HOME = Path.home()
ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(HOME / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
ROOT = Path(__file__).resolve().parents[2]
QA = Path(os.environ.get("KICAD_QA", "/home/user/Documents/Backplane/kicad-blood/.ref/Backplane_KiCad/qa/data"))
WORK = Path("/home/user/Documents/i2cjak")
REAL = ["Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
        "usb-test-board/usb-test-board", "MVAVE_FM1/boards/fm1_main/fm1_main"]


def version(path):
    m = re.search(rb"\(version\s+\"?(\d+)", path.read_bytes()[:400])
    return int(m[1]) if m else 0


def cases():
    out = [WORK / f"{r}.kicad_{k}" for r in REAL for k in ("pcb", "sch")]
    # One file of every format version KiCad keeps for its own tests.
    for kind in ("pcb", "sch"):
        seen = {}
        for f in sorted(QA.rglob(f"*.kicad_{kind}"), key=lambda f: f.stat().st_size):
            seen.setdefault(version(f), f)
        out += seen.values()
    return out


def run(cli, src, folder, env):
    folder.mkdir()
    f = folder / src.name
    shutil.copy(src, f)
    kind = src.suffix[-3:]
    r = subprocess.run([cli, kind, "upgrade", src.name], cwd=folder, env=env, capture_output=True, text=True)
    # KiCad gives items without a UUID a random one and sorts by it, so two of
    # its own runs differ in those UUIDs and in line order.
    text = sorted(re.sub(rb"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", b"UUID", f.read_bytes()).split(b"\n"))
    err = re.sub(r"(?m)^\d\d:\d\d:\d\d( [AP]M)?: ", "", r.stderr)
    return r.returncode, r.stdout, err, text, f.read_bytes()


def check(args):
    i, src, tmp = args
    base = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    want = run(ORACLE, src, tmp / f"{i}o", base)
    linked = run(BIN, src, tmp / f"{i}b", base | {"BLOOD_KICAD_BRIDGE": ORACLE})
    alone = run(BIN, src, tmp / f"{i}n", base)
    bad = [n for n, a, b in zip(("status", "stdout", "stderr", "file"), want, linked) if a != b]
    untouched = alone[4] == src.read_bytes()
    if not untouched and alone[0]: bad.append("failed upgrade changed the input")
    native = alone[0] == 0
    if native and want != alone: bad.append("native result differs")
    if not native and alone[0] != 2: bad.append(f"status {alone[0]} without KiCad")
    return src, native, bad, native and not untouched


def main():
    if not QA.is_dir(): sys.exit(f"missing KiCad test files: {QA}")
    with tempfile.TemporaryDirectory(prefix="upgrade-", dir=os.environ.get("BP_TMP")) as t:
        work = [(i, f, Path(t)) for i, f in enumerate(cases())]
        with concurrent.futures.ThreadPoolExecutor(min(8, os.cpu_count() or 1)) as pool:
            results = list(pool.map(check, work))
    bad = [r for r in results if r[2]]
    for src, _, why, _ in bad: print(f"FAIL {src}: {', '.join(why)}")
    native = sum(r[1] for r in results)
    migrated = sum(r[3] for r in results)
    print(f"upgrade: {len(results) - len(bad)}/{len(results)} match kicad-cli ({native} natively including {migrated} migrations, {len(results) - native} through the bridge)")
    sys.exit(bool(bad) or migrated < 15)


main()
