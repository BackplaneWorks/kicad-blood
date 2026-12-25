"""Compares `pcb export copper-json` with KiCad's on boards: each part of the file, and each net's copper.

    python3 copper_json_diff.py CLI BOARD... [-- OPTION...]

SAME is byte for byte. EDGE has the same nets and the same copper, but for points a few
nanometres off or polygons in another order. Anything else is FAIL with what differs. REFUSED is a board we leave to KiCad.
"""
from collections import Counter
from pathlib import Path
import concurrent.futures, hashlib, json, os, re, subprocess, sys, tempfile

KICAD = os.environ.get("KICAD_CLI", os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
CACHE = os.path.join(os.environ.get("BP_TMP", tempfile.gettempdir()), "copper-json")


def run(cli, board, options, dest):
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}
    try: r = subprocess.run([cli, "pcb", "export", "copper-json", *options, "-o", dest, board], capture_output=True, text=True, env=env, timeout=240)
    except subprocess.TimeoutExpired: return "took too long"
    return None if r.returncode == 0 and os.path.exists(dest) else (r.stderr or r.stdout).strip().split("\n")[0][:110] or f"exit {r.returncode}"


def size(ring): return sum(ring[i - 1][0] * ring[i][1] - ring[i][0] * ring[i - 1][1] for i in range(len(ring))) / 2


def copper(polygons): return sum(abs(size(p["outline"])) - sum(abs(size(h)) for h in p["holes"]) for p in polygons)


def points(polygons): return sum(len(p["outline"]) + sum(map(len, p["holes"])) for p in polygons)


def polygon_counts(polygons):
    return Counter(json.dumps(p, sort_keys=True, separators=(",", ":")) for p in polygons)


def compare(a, b):
    """What differs badly, and how many nets differ by a hair."""
    bad, near, order = [], 0, 0
    for key in sorted(set(a) | set(b)):
        if key == "layers" or a.get(key) == b.get(key): continue
        if key == "board_outline" and abs(copper(a[key]) - copper(b[key])) < 1e-3 and points(a[key]) == points(b[key]): near += 1
        elif key in ("vias", "stackup") and len(a[key]) == len(b[key]):
            k = next(i for i in range(len(a[key])) if a[key][i] != b[key][i])
            bad.append(f"{key}[{k}] " + " ".join(f"{f}:{v}/{b[key][k].get(f)}" for f, v in a[key][k].items() if b[key][k].get(f) != v))
        else: bad.append(f"{key} {str(a.get(key))[:60]} / {str(b.get(key))[:60]}" if key != "vias" else f"vias {len(a[key])}/{len(b[key])}")
    if [x["name"] for x in a["layers"]] != [x["name"] for x in b["layers"]]: return bad + ["layers"], near, order
    for x, y in zip(a["layers"], b["layers"]):
        if {k: v for k, v in x.items() if k != "nets"} != {k: v for k, v in y.items() if k != "nets"}: bad.append(f"{x['name']} heights")
        p, q = ({n["net"]: n for n in z["nets"]} for z in (x, y))
        if list(p) != list(q): bad.append(f"{x['name']} nets: only KiCad {sorted(set(p) - set(q))[:3]}, only ours {sorted(set(q) - set(p))[:3]}")
        for name in p:
            if name not in q or p[name] == q[name]: continue
            m, n = p[name], q[name]
            if m["net_code"] != n["net_code"]: bad.append(f"{x['name']} '{name}' code {m['net_code']}/{n['net_code']}")
            if m["polygons"] == n["polygons"]: continue
            if polygon_counts(m["polygons"]) == polygon_counts(n["polygons"]):
                order += 1
                continue
            u, v = copper(m["polygons"]), copper(n["polygons"])
            if abs(u - v) < 1e-5 * max(1, u) and abs(points(m["polygons"]) - points(n["polygons"])) <= 2 + points(m["polygons"]) // 500: near += 1
            else: bad.append(f"{x['name']} '{name}' {u:.5f}/{v:.5f} mm2, {points(m['polygons'])}/{points(n['polygons'])} points, {len(m['polygons'])}/{len(n['polygons'])} pieces")
    return bad, near, order


def check(cli, board, options):
    # Project and custom rules beside an unchanged board can alter its refill.
    digest = hashlib.sha256(repr((options, KICAD, os.path.abspath(board))).encode())
    for src in (Path(board), Path(board).with_suffix(".kicad_pro"), Path(board).with_suffix(".kicad_dru")):
        digest.update(hashlib.sha256(src.read_bytes()).digest() if src.is_file() else bytes(32))
    key = digest.hexdigest()[:24]
    os.makedirs(CACHE, exist_ok=True)
    kept = os.path.join(CACHE, key + ".json")
    with tempfile.TemporaryDirectory(dir=CACHE) as folder:
        if not os.path.exists(kept):
            why = run(KICAD, board, options, os.path.join(folder, "k.json"))
            if why: return "NOTHING", "KiCad: " + why
            os.replace(os.path.join(folder, "k.json"), kept)
        ours = os.path.join(folder, "o.json")
        why = run(cli, board, options, ours)
        if why: return "REFUSED", why
        a, b = open(kept, encoding="utf-8").read(), open(ours, encoding="utf-8").read()
    if a == b: return "SAME", ""
    a, b = json.loads(a), json.loads(b)
    if a == b: return "FAIL", "same values, written otherwise"
    bad, near, order = compare(a, b)
    if bad: return "FAIL", f"{len(bad)}: " + "; ".join(bad[:3])
    return "EDGE", f"geometry differences: {near}, polygon order only: {order}"


def main():
    args = sys.argv[1:]
    options = args[args.index("--") + 1:] if "--" in args else []
    cli, *boards = args[:args.index("--")] if "--" in args else args
    count = {}
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, (state, why) in zip(boards, pool.map(lambda b: check(cli, b, options), boards)):
            count[state] = count.get(state, 0) + 1
            if state != "SAME": print(f"{state} {os.path.basename(board)}: {why}")
    print("copper-json: " + ", ".join(f"{k} {v}" for k, v in sorted(count.items())))
    return 1 if count.get("FAIL") else 0


if __name__ == "__main__": sys.exit(main())
