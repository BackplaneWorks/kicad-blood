"""Compares `sch export bom` with KiCad's: the table byte for byte, the exit code and the warnings.

    python3 bom_diff.py CLI SCHEMATIC... [-- OPTION...]

Without options every schematic is tried with each set in WAYS. REFUSED is one we leave to KiCad.
"""
import concurrent.futures, difflib, hashlib, json, os, subprocess, sys, tempfile

KICAD = os.environ.get("KICAD_CLI", os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
CACHE = os.path.join(os.environ.get("BP_TMP", tempfile.gettempdir()), "bom")
WAYS = [
    [],
    ["--group-by", "Value,Footprint,DNP", "--sort-field", "Value", "--ref-range-delimiter", ""],
    ["--fields", "*", "--sort-field", "Footprint", "--group-by", "Value", "--keep-line-breaks", "--keep-tabs"],
    ["--fields", "ITEM_NUMBER,Reference,Value,${SYMBOL_NAME},${SHEETNAME},${UNIT},${SHORT_REFERENCE},EXCLUDE_FROM_BOARD,__Datasheet", "--labels", "#,,V", "--group-by", "Reference", "--sort-field", "QUANTITY", "--exclude-dnp"],
    ["--preset", "Default Editing", "--format-preset", "Semicolons"],
    ["--preset", "Grouped By Value and Footprint", "--format-preset", "TSV"],
    ["--preset", "Attributes", "--format-preset", "CSV"],
    ["--filter", "R?*", "--include-byte-order-mark"],
    ["--filter", "/^[a-c]\\d+$/", "--filter-scope", "all", "--fields", "Reference,Value"],
    ["--filter", "10", "--filter-scope", "visible", "--field-delimiter", ";", "--string-delimiter", "'", "--ref-delimiter", " "],
]


def run(cli, schematic, options, folder, name):
    dest = os.path.join(folder, name)
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}
    try: r = subprocess.run([cli, "sch", "export", "bom", *options, "-o", dest, schematic], capture_output=True, text=True, env=env, timeout=120)
    except subprocess.TimeoutExpired: return {"code": "took too long", "said": [], "table": None}
    said = [l for l in (r.stdout + r.stderr).splitlines() if l.startswith("Warning:")]
    table = open(dest, encoding="utf-8", newline="").read() if os.path.exists(dest) else None
    why = next((l for l in r.stderr.splitlines() if l.startswith("not written natively")), "")
    return {"code": r.returncode, "said": sorted(said), "table": table, "why": why}


def check(cli, schematic, options):
    # The output depends on every sheet and on the project file.
    here = os.path.dirname(schematic)
    mark = [(f, os.path.getmtime(os.path.join(here, f))) for f in sorted(os.listdir(here)) if f.endswith((".kicad_sch", ".kicad_pro"))]
    key = hashlib.sha256(repr((options, KICAD, schematic, mark)).encode()).hexdigest()[:24]
    os.makedirs(CACHE, exist_ok=True)
    kept = os.path.join(CACHE, key + ".json")
    with tempfile.TemporaryDirectory(dir=CACHE) as folder:
        if os.path.exists(kept): a = json.load(open(kept))
        else:
            a = run(KICAD, schematic, options, folder, "k.csv")
            json.dump(a, open(os.path.join(folder, "k.json"), "w"))
            os.replace(os.path.join(folder, "k.json"), kept)
        b = run(cli, schematic, options, folder, "o.csv")
    if a["code"] != 0 and b["code"] != 0 and a["table"] == b["table"]: return "NOTHING", ""
    if b["why"]: return "REFUSED", b["why"]
    if a["table"] != b["table"]:
        if a["table"] is None or b["table"] is None: return "FAIL", f"exit {a['code']} / {b['code']}"
        d = [l for l in difflib.unified_diff(a["table"].splitlines(), b["table"].splitlines(), n=0, lineterm="") if l[:3] not in ("---", "+++") and l[:2] != "@@"]
        if sorted(a["table"].splitlines()) == sorted(b["table"].splitlines()): return "ORDER", " ".join(d[:2])[:200]
        return "FAIL", f"{len(d)} lines: " + " ".join(d[:4])[:300]
    if a["code"] != b["code"] or a["said"] != b["said"]: return "WARN", f"{a['code']} {a['said']} / {b['code']} {b['said']}"
    return "SAME", ""


def main():
    args = sys.argv[1:]
    ways = [args[args.index("--") + 1:]] if "--" in args else WAYS
    cli, *files = args[:args.index("--")] if "--" in args else args
    jobs = [(f, w) for w in ways for f in files]
    count = {}
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS", "6"))) as pool:
        for (f, w), (state, why) in zip(jobs, pool.map(lambda j: check(cli, *j), jobs)):
            count[state] = count.get(state, 0) + 1
            if state not in ("SAME", "NOTHING"): print(f"{state} {os.path.basename(f)} [{ways.index(w)}]: {why}")
    print("bom: " + ", ".join(f"{k} {v}" for k, v in sorted(count.items())))
    return 1 if set(count) & {"FAIL", "ORDER", "WARN"} else 0


if __name__ == "__main__": sys.exit(main())
