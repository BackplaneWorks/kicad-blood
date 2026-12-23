#!/usr/bin/env python3
"""Compares pcbnew.drc with `kicad-cli pcb drc` over a folder of boards.

usage: drc_oracle.py PROBE CORPUS [-t TYPE] [-v] [-n NAME]
CORPUS/<name>/ holds x.kicad_pcb (or any one board), its project and rules, and
drc.json from: kicad-cli pcb drc --format json --severity-all --all-track-errors.
Violations match on type and the set of item uuids, counted with repeats.
KiCad stops at 199 errors of a type; such a type is only checked for reported
items that this engine misses and is listed as `capped`.
"""
import argparse, collections, re, concurrent.futures as cf, glob, json, os, subprocess, time

CAP = 199
ap = argparse.ArgumentParser()
ap.add_argument("probe"); ap.add_argument("corpus")
ap.add_argument("-t"); ap.add_argument("-v", action="store_true"); ap.add_argument("-n")
ap.add_argument("-j", type=int, default=8)
A = ap.parse_args()

def one(d):
    pcb = [p for p in glob.glob(d + "/*.kicad_pcb") if not p.endswith("-bak")]
    if not pcb or not os.path.exists(d + "/drc.json"): return d, None, "no board or report", 0
    t = time.time()
    try: r = subprocess.run([A.probe, pcb[0]], capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired: return d, None, "timeout", 120
    dt = time.time() - t
    if r.returncode: return d, None, f"exit {r.returncode} {(r.stdout + r.stderr)[-200:]}", dt
    ours = collections.defaultdict(collections.Counter); sev = {}; info = {}
    for line in r.stdout.splitlines():
        if line.startswith("#"): continue
        f = line.split(" ")
        k = tuple(sorted(x.lower() for x in f[7:9]))   # KiCad's JSON lists two items at most
        ours[f[0]][k] += 1; sev[f[0], k] = f[1]; info[f[0], k] = line
    ref = collections.defaultdict(collections.Counter); rsev = {}
    j = json.load(open(d + "/drc.json"))
    # Items without a uuid in the file get a made-up one from KiCad; both sides show them as ''.
    known = set(re.findall(r'"([0-9a-fA-F-]{36})"', open(pcb[0], errors="replace").read()))
    known = {x.lower() for x in known}
    for v in j["violations"] + j["unconnected_items"]:
        k = tuple(sorted(i["uuid"].lower() if i["uuid"].lower() in known else "" for i in v["items"][:2]))
        if v["type"] == "invalid_outline": k = ()
        ref[v["type"]][k] += 1; rsev[v["type"], k] = v["severity"]
        info.setdefault((v["type"], k), v["description"] + " " + str([i.get("pos") for i in v["items"]]))
        if v["type"] == "unconnected_items": pass
    return d, (ours, ref, sev, rsev, info), "", dt

dirs = sorted(x for x in glob.glob(A.corpus + "/*") if os.path.isdir(x) and (not A.n or os.path.basename(x) == A.n))
T = collections.defaultdict(collections.Counter); ex = collections.defaultdict(list)
clean = 0; slow = []
with cf.ThreadPoolExecutor(A.j) as pool:
    for d, res, err, dt in pool.map(one, dirs):
        name = os.path.basename(d); slow.append((dt, name))
        if res is None: print("FAILED", name, err); continue
        ours, ref, sev, rsev, info = res; good = True
        for t in set(ours) | set(ref):
            o, r = ours.get(t, collections.Counter()), ref.get(t, collections.Counter())
            if t == "unconnected_items":   # pairs depend on the ratsnest's choice: compare counts
                o, r = collections.Counter({(): sum(o.values())}), collections.Counter({(): sum(r.values())})
            both, miss, extra = o & r, r - o, o - r
            if t in ("copper_edge_clearance", "silk_edge_clearance") and miss and extra:
                # KiCad reports whichever edge its search meets first; accept another edge of the same item.
                for k in list(miss):
                    for x in list(extra):
                        if miss[k] and extra[x] and set(k) & set(x):
                            n = min(miss[k], extra[x]); miss[k] -= n; extra[x] -= n; both[k] += n; T[t]["other_edge"] += n
                miss, extra = +miss, +extra
            capped = sum(ref.get(t, collections.Counter()).values()) >= CAP
            c = T[t]; c["kicad"] += sum(r.values()); c["same"] += sum(both.values()); c["miss"] += sum(miss.values())
            if capped: c["capped"] += 1; c["beyond"] += sum(extra.values())
            else: c["extra"] += sum(extra.values())
            c["sev"] += sum(1 for k in both if t != "unconnected_items" and sev.get((t, k), rsev[t, k]) != rsev[t, k])
            if miss or (extra and not capped): c["boards"] += 1; good = False
            if A.t in (None, t):
                ex[t] += [("-", name, k, info.get((t, k), "")) for k in miss]
                if not capped: ex[t] += [("+", name, k, info.get((t, k), "")) for k in extra]
        clean += good
print(f"{'type':34}{'kicad':>7}{'same':>7}{'miss':>7}{'extra':>7}{'boards':>7}{'capped':>7}{'sev':>5}  (other edge)")
for t, c in sorted(T.items(), key=lambda x: -x[1]["kicad"]):
    if A.t in (None, t): print(f"{t:34}{c['kicad']:7}{c['same']:7}{c['miss']:7}{c['extra']:7}{c['boards']:7}{c['capped']:7}{c['sev']:5}  {c['other_edge'] or ''}")
print("boards", len(dirs), "identical", clean, "slowest", [(round(a, 2), b) for a, b in sorted(slow)[-3:][::-1]])
if A.v:
    for t in ex:
        for e in ex[t][:40]: print(t, *e)
