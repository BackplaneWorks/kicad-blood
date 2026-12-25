#!/usr/bin/env python3
"""pcb/sch upgrade against kicad-cli: same exit status, output and file, and
no change at all when KiCad's writer is needed but not available."""
import concurrent.futures, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

BIN = os.path.abspath(sys.argv[1])
HOME = Path.home()
ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(HOME / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
ROOT = Path(__file__).resolve().parents[2]
QA = Path(os.environ.get("KICAD_QA", ROOT / ".ref/Backplane_KiCad/qa/data"))
WORK = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/kicad-boards")
REAL = ["Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
        "usb-test-board/usb-test-board", "MVAVE_FM1/boards/fm1_main/fm1_main"]

# Exercise these writers even when the corpus sampling positions change.
TARGETS = {QA / name for name in ("pcbnew/issue24175/issue24175.kicad_pcb", "pcbnew/issue24649.kicad_pcb",
           "pcbnew/api_kitchen_sink.kicad_pcb", "pcbnew/issue24772/fw16_MCIO8i.kicad_pcb",
           "downgrade/golden/current/modern_metadata.kicad_pcb", "pcbnew/issue14549.kicad_pcb")}
# The native writer keeps two pin properties discarded by KiCad on this sheet.
PRESERVED = QA / "eeschema/api_kitchen_sink.kicad_sch"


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
        boards = sorted(f for f in QA.rglob("*.kicad_pcb") if f.stat().st_size < 1_000_000 and first <= version(f) <= last)
        out += [f for f in boards[::4] if f not in out]
    sheets = sorted(f for f in QA.rglob("*.kicad_sch") if f.stat().st_size < 1_000_000 and version(f) >= 20200512)
    out += sheets[::4]
    out += sorted(f for f in TARGETS if f.exists())
    return [f for f in dict.fromkeys(out) if f != PRESERVED]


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
    text = re.sub(rb"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", b"UUID", f.read_bytes()).split(b"\n")
    if src not in TARGETS: text.sort()
    err = re.sub(r"(?m)^\d\d:\d\d:\d\d( [AP]M)?: ", "", r.stderr)
    return r.returncode, r.stdout, err, text, f.read_bytes()


def check(args):
    i, src, tmp = args
    base = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    want = run(ORACLE, src, tmp / f"{i}o", base)
    linked = run(BIN, src, tmp / f"{i}b", base | {"BLOOD_KICAD_BRIDGE": ORACLE})
    alone = run(BIN, src, tmp / f"{i}n", base | {"BLOOD_KICAD_NO_BRIDGE": "1"})
    bad = [n for n, a, b in zip(("status", "stdout", "stderr", "file"), want, linked) if a != b]
    untouched = alone[4] == src.read_bytes()
    if not untouched and alone[0]: bad.append("failed upgrade changed the input")
    native = alone[0] == 0
    if native and want[:3] != alone[:3] or native and want[3] != alone[3]: bad.append("native result differs")
    if not native and src in TARGETS: bad.append("requires bridge")
    if not native and alone[0] != 2: bad.append(f"status {alone[0]} without KiCad")
    return src, native, bad, native and not untouched


def check_force(args):
    """--force writes a file again that KiCad has just written: both programs from the same bytes."""
    i, src, tmp = args
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    env["BLOOD_KICAD_NO_BRIDGE"] = "1"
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
    # Even when other parts of the file change on each save, teardrops
    # have no random IDs and must follow KiCad's outline order.
    if not steady and b"(teardrop\n" in before:
        def drops(data):
            return [z for z in re.findall(rb"(?ms)^\t\(zone\n.*?^\t\)$", data) if b"(teardrop\n" in z]
        if drops(after[0]) != drops(after[1]): bad.append("--force teardrops differ")
    return src, True, bad, False


def check_preserved(tmp):
    """Account for every extra line and require both pin properties to survive."""
    env = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
    want = run(ORACLE, PRESERVED, tmp / "0pins-o", env)
    got = run(BIN, PRESERVED, tmp / "0pins-n", env)
    pins = [b'\t\t\t(custom_property "AnotherPinProp" "4")',
            b'\t\t\t(custom_property "MyPinProp" "APinVal")']
    if got[0] or got[:3] != want[:3] or got[3] != sorted(want[3] + pins):
        sys.exit("Unexpected schematic pin property difference")
    print("Schematic preserves two custom pin properties KiCad drops. Other lines match.")


def main():
    if not QA.is_dir(): sys.exit(f"missing KiCad test files: {QA}")
    with tempfile.TemporaryDirectory(prefix="upgrade-", dir=os.environ.get("BP_TMP")) as t:
        if PRESERVED.exists(): check_preserved(Path(t))
        work = [(i, f, Path(t)) for i, f in enumerate(cases())]
        with concurrent.futures.ThreadPoolExecutor(min(8, os.cpu_count() or 1)) as pool:
            results = list(pool.map(check, work))
            again = work[::4]
            again += [w for w in work if w not in again and (w[1] in TARGETS
                      or w[1].suffix == ".kicad_pcb" and b"(teardrop\n" in w[1].read_bytes())]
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
