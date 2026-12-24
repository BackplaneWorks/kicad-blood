"""Compares `sch export netlist --format allegro` with KiCad's: the netlist without its date, every device file, the
exit code and the warnings about references.

    python3 allegro_diff.py CLI SCHEMATIC...
"""
import concurrent.futures, difflib, hashlib, json, os, subprocess, sys, tempfile

KICAD = os.environ.get("KICAD_CLI", os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
CACHE = os.path.join(os.environ.get("BP_TMP", tempfile.gettempdir()), "allegro")


def run(cli, schematic, folder):
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}
    os.makedirs(folder)
    try: r = subprocess.run([cli, "sch", "export", "netlist", "--format", "allegro", "-o", os.path.join(folder, "n.txt"), schematic], capture_output=True, text=True, env=env, timeout=120)
    except subprocess.TimeoutExpired: return {"code": "took too long", "said": [], "files": {}}
    files = {}
    for top, _, names in os.walk(folder):
        for n in names:
            text = open(os.path.join(top, n), encoding="utf-8", errors="surrogateescape", newline="").read()
            files[os.path.relpath(os.path.join(top, n), folder)] = "\n".join("(Date)" if l.startswith("(Date: ") else l for l in text.split("\n"))
    return {"code": r.returncode, "said": sorted(l for l in (r.stdout + r.stderr).splitlines() if l.startswith("Reference ")), "files": files}


def check(cli, schematic):
    # The output depends on every sheet, the project file and the library tables.
    here = os.path.dirname(schematic)
    mark = [(f, os.path.getmtime(os.path.join(here, f))) for f in sorted(os.listdir(here)) if f.endswith((".kicad_sch", ".kicad_pro", "-lib-table"))]
    kept = os.path.join(CACHE, hashlib.sha256(repr((KICAD, schematic, mark)).encode()).hexdigest()[:24] + ".json")
    os.makedirs(CACHE, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE) as folder:
        if os.path.exists(kept): a = json.load(open(kept))
        else:
            a = run(KICAD, schematic, os.path.join(folder, "k"))
            json.dump(a, open(os.path.join(folder, "k.json"), "w"))
            os.replace(os.path.join(folder, "k.json"), kept)
        b = run(cli, schematic, os.path.join(folder, "o"))
    if a["code"] != 0 and b["code"] != 0: return "NOTHING", ""
    if a["code"] != b["code"]: return "FAIL", f"exit {a['code']} / {b['code']}"
    bad = [n for n in sorted({*a["files"], *b["files"]}) if a["files"].get(n) != b["files"].get(n)]
    if bad:
        x, y = (f["files"].get(bad[0], "") for f in (a, b))
        d = [l for l in difflib.unified_diff(x.splitlines(), y.splitlines(), n=0, lineterm="") if l[:3] not in ("---", "+++") and l[:2] != "@@"]
        return "FAIL", f"{len(bad)} files, {bad[0]}, {len(d)} lines: " + " ".join(d[:6])[:300]
    if a["said"] != b["said"]: return "WARN", f"{a['said'][:2]} / {b['said'][:2]}"
    return "SAME", ""


def main():
    cli, *files = sys.argv[1:]
    count = {}
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS", "6"))) as pool:
        for f, (state, why) in zip(files, pool.map(lambda f: check(cli, f), files)):
            count[state] = count.get(state, 0) + 1
            if state not in ("SAME", "NOTHING"): print(f"{state} {f}: {why}")
    print("allegro: " + ", ".join(f"{k} {v}" for k, v in sorted(count.items())))
    sys.exit(any(k not in ("SAME", "NOTHING") for k in count))


main()
