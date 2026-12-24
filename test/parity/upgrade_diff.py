#!/usr/bin/env python3
"""pcb/sch upgrade against kicad-cli: same exit status, output and file, and
no change at all when KiCad's writer is needed but not available."""
import collections, concurrent.futures, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

BIN = os.path.abspath(sys.argv[1])
HOME = Path.home()
ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(HOME / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
ROOT = Path(__file__).resolve().parents[2]
QA = Path(os.environ.get("KICAD_QA", "/home/user/Documents/Backplane/kicad-blood/.ref/Backplane_KiCad/qa/data"))
WORK = Path("/home/user/Documents/i2cjak")
REAL = ["Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
        "usb-test-board/usb-test-board", "MVAVE_FM1/boards/fm1_main/fm1_main"]

# Pins of api_kitchen_sink lose their own properties in KiCad, not here.
# KiCad writes the texts of the others anew as it upgrades: dimension labels in the running
# computer's number style, a table of the layer stack, letter outlines.
KNOWN = {"api_kitchen_sink", "fw16_MCIO8i", "modern_metadata", "issue14549"}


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
    # A spread of the boards KiCad 6 to 10 and the builds between saved, which
    # upgrade without KiCad.
    for first, last in ((20210722, 20211014), (20211015, 20221018), (20221019, 20240108), (20240109, 20241228), (20241229, 20241229), (20241230, 20260205), (20260206, 20260206), (20260207, 99999999)):
        boards = sorted(f for f in QA.rglob("*.kicad_pcb") if f.stat().st_size < 1_000_000 and first <= version(f) <= last and f.stem not in KNOWN)
        out += [f for f in boards[::4] if f not in out]
    sheets = sorted(f for f in QA.rglob("*.kicad_sch") if f.stat().st_size < 1_000_000 and version(f) >= 20200512 and f.stem not in KNOWN)
    return out + [f for f in sheets[::4] if f not in out]


def close(a, b):
    """Same lines, but for text positions a nanometre or two apart: KiCad
    moves the texts of turned footprints that much each time it loads them."""
    a, b = sorted((collections.Counter(a) - collections.Counter(b)).elements()), sorted((collections.Counter(b) - collections.Counter(a)).elements())
    if len(a) != len(b) or not all(l.strip().startswith(b"(at ") for l in a + b): return False
    at = [[tuple(float(n) for n in l.strip()[4:-1].split()) for l in side] for side in (a, b)]
    for p in at[0]:
        near = next((q for q in at[1] if len(p) == len(q) and max(map(lambda x, y: abs(x - y), p, q)) < 4e-6), None)
        if near is None: return False
        at[1].remove(near)
    return True


def run(cli, src, folder, env):
    folder.mkdir()
    f = folder / src.name
    shutil.copy(src, f)
    kind = src.suffix[-3:]
    # Places in a schematic name the project beside it: have one every other time.
    if kind == "sch" and int(re.match(r"\d+", folder.name)[0]) % 2: f.with_suffix(".kicad_pro").write_text("{}\n")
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
    bad = [n for n, a, b in zip(("status", "stdout", "stderr", "file"), want, linked) if a != b and not (n == "file" and close(a, b))]
    untouched = alone[4] == src.read_bytes()
    if not untouched and alone[0]: bad.append("failed upgrade changed the input")
    native = alone[0] == 0
    if native and want[:3] != alone[:3] or native and want[3] != alone[3] and not close(want[3], alone[3]): bad.append("native result differs")
    if not native and alone[0] != 2: bad.append(f"status {alone[0]} without KiCad")
    return src, native, bad, native and not untouched


def check_force(args):
    """--force writes a file again that KiCad has just written: both programs from the same bytes."""
    i, src, tmp = args
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    kind = src.suffix[-3:]
    out = []
    for side in "ob":
        folder = tmp / f"{i}f{side}"
        folder.mkdir()
        out.append(folder / src.name)
    shutil.copy(src, out[0])
    if subprocess.run([ORACLE, kind, "upgrade", "--force", out[0]], env=env, capture_output=True).returncode: return src, True, [], False
    shutil.copy(out[0], out[1])
    before = out[0].read_bytes()
    said = [subprocess.run([cli, kind, "upgrade", *flags], env=env, capture_output=True, text=True)
            for cli, flags in ((ORACLE, ["--force", out[0]]), (BIN, ["--force", out[1]] if i % 2 else [out[1], "--force"]))]
    after = [f.read_bytes() for f in out]
    # KiCad changes a few of its own files every time.
    steady = after[0] == before
    bad = [] if (said[0].returncode, said[0].stdout) == (said[1].returncode, said[1].stdout) else [f"--force: {said[1].stderr.strip()}"]
    if steady and after[0] != after[1]: bad.append("--force writes another file")
    return src, True, bad, False


def main():
    if not QA.is_dir(): sys.exit(f"missing KiCad test files: {QA}")
    with tempfile.TemporaryDirectory(prefix="upgrade-", dir=os.environ.get("BP_TMP")) as t:
        work = [(i, f, Path(t)) for i, f in enumerate(cases())]
        with concurrent.futures.ThreadPoolExecutor(min(8, os.cpu_count() or 1)) as pool:
            results = list(pool.map(check, work))
            # Teardrops of these come in an order of KiCad's own.
            again = [w for w in work if w[1].stem not in KNOWN | {"issue24175", "issue25580", "teardrop_spike", "reverse_via"}][::4]
            forced = list(pool.map(check_force, again))
    for src, _, why, _ in forced:
        if why: print(f"FAIL {src}: {', '.join(why)}")
    bad = [r for r in results if r[2]]
    for src, _, why, _ in bad: print(f"FAIL {src}: {', '.join(why)}")
    native = sum(r[1] for r in results)
    migrated = sum(r[3] for r in results)
    print(f"upgrade: {len(results) - len(bad)}/{len(results)} match kicad-cli ({native} natively including {migrated} migrations, {len(results) - native} through the bridge), {sum(not r[2] for r in forced)}/{len(forced)} with --force")
    sys.exit(bool(bad) or any(r[2] for r in forced) or migrated < 15)


main()
