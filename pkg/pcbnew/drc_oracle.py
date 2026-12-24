#!/usr/bin/env python3
"""Compares pcbnew.drc with `kicad-cli pcb drc` over a folder of boards.

usage: drc_oracle.py PROBE CORPUS [-t TYPE] [-v] [-n NAME] [--strict-ratsnest] [--strict-edges]
                     [--positions TYPE] [--default-track-errors] [--fail-on-diff]
Set KICAD_SHARE to the oracle's share/kicad directory. KICAD_FP_TABLE
optionally points to a global fp-lib-table instead of the template table.
CORPUS/<name>/ holds x.kicad_pcb (or any one board), its project and rules, and
drc.json from: kicad-cli pcb drc --format json --severity-all --all-track-errors.
With --default-track-errors, read drc-default.json captured without --all-track-errors.
Violations match on type and the set of item uuids, counted with repeats.
Anonymous missing-edge markers also match on position. --positions TYPE adds exact
nanometre coordinates to the key for that type (repeatable, or use "all").
Position matching requires exact item IDs even for edges and airwires.
The sev column counts severity or exclusion differences on matched items.
KiCad 17.4 caps clearance and unconnected_items at 499 reports each and
other types at 199. At the cap, every published item must still match.
Additional Blood findings are counted separately as beyond the cap.
"""
import argparse, collections, re, concurrent.futures as cf, glob, json, os, subprocess, time

# DRC_ENGINE::RunTests applies these limits even with --all-track-errors.
EXTENDED_CAP_TYPES = {"clearance", "unconnected_items"}
EDGE_TYPES = ("copper_edge_clearance", "silk_edge_clearance")
ap = argparse.ArgumentParser()
ap.add_argument("probe"); ap.add_argument("corpus")
ap.add_argument("-t"); ap.add_argument("-v", action="store_true"); ap.add_argument("-n")
ap.add_argument("-j", type=int, default=8)
ap.add_argument("--strict-edges", action="store_true",
                help="require the specific edge UUID as well as the affected item UUID")
ap.add_argument("--strict-ratsnest", action="store_true",
                help="compare open-connection endpoint UUIDs and severity instead of just counts")
ap.add_argument("--positions", action="append", default=[], metavar="TYPE",
                help="match marker coordinates and exact item IDs for TYPE or all (repeatable)")
ap.add_argument("--default-track-errors", action="store_true",
                help="compare the default track error selection against drc-default.json")
ap.add_argument("--fail-on-diff", action="store_true",
                help="exit nonzero on any differing or unreadable board, regardless of -t")
A = ap.parse_args()

def positional(kind):
    return "all" in A.positions or kind in A.positions

def check_position(kind, ids):
    return positional(kind) or (kind == "invalid_outline" and not ids)

def marker_key(ids, x, y):
    return (*ids, f"@{x},{y}nm")


def one(d):
    pcb = [p for p in glob.glob(d + "/*.kicad_pcb") if not p.endswith("-bak")]
    report = os.path.join(d, "drc-default.json" if A.default_track_errors else "drc.json")
    if not pcb or not os.path.exists(report): return d, None, "no board or report", 0
    t = time.time()
    command = [A.probe, os.path.realpath(pcb[0])]
    if A.default_track_errors:
        command.append("--default-track-errors")
    try: r = subprocess.run(command, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired: return d, None, "timeout", 120
    dt = time.time() - t
    if r.returncode: return d, None, f"exit {r.returncode} {(r.stdout + r.stderr)[-200:]}", dt
    # Older files use bare (tstamp UUID), modern ones quoted (uuid "UUID").
    # KiCad generates fresh UUIDs for missing identities. Normalize only these
    # unmatchable IDs on both sides, retaining cardinality and repetitions.
    source = open(pcb[0], errors="replace").read()
    known = {x.lower() for x in re.findall(
        r'\((?:uuid|tstamp)\s+"?([0-9a-fA-F-]{36})"?(?=\s|\))', source)}
    def identity(x):
        return x.lower() if x.lower() in known else ""
    excluded = False
    ours = collections.defaultdict(collections.Counter); sev = collections.defaultdict(collections.Counter); info = {}
    for line in r.stdout.splitlines():
        if line.startswith("#excluded "):
            excluded = True
            continue
        if line.startswith("#"): continue
        f = line.split(" ")
        k = tuple(identity(x) for x in f[7:9])
        if f[0] not in EDGE_TYPES: k = tuple(sorted(k))   # KiCad's JSON lists two items at most
        if check_position(f[0], k):
            k = marker_key(k, int(f[2]), int(f[3]))
        ours[f[0]][k] += 1; sev[f[0], k][f[1], excluded] += 1
        excluded = False
        info[f[0], k] = line
    ref = collections.defaultdict(collections.Counter); rsev = collections.defaultdict(collections.Counter)
    j = json.load(open(report))
    for v in j["violations"] + j["unconnected_items"]:
        k = tuple(identity(i["uuid"]) for i in v["items"][:2])
        if v["type"] not in EDGE_TYPES: k = tuple(sorted(k))
        # The board itself has no stable item ID. Keep both graphic IDs
        # for malformed contours, including a lone arc paired with itself.
        if v["type"] == "invalid_outline" and len(v["items"]) == 1 and v["items"][0]["description"] == "PCB":
            k = ()
        if check_position(v["type"], k):
            scale = {"mm": 1000000, "in": 25400000, "mils": 25400, "mil": 25400}[j["coordinate_units"]]
            # KiCad omits the position for layerless diagnostics at the origin.
            pos = v.get("pos", {"x": 0, "y": 0})
            k = marker_key(k, round(pos["x"] * scale), round(pos["y"] * scale))
        ref[v["type"]][k] += 1; rsev[v["type"], k][v["severity"], v.get("excluded", False)] += 1
        info.setdefault((v["type"], k), v["description"] + " " + str([i.get("pos") for i in v["items"]]))

    return d, (ours, ref, sev, rsev, info), "", dt

dirs = sorted(x for x in glob.glob(A.corpus + "/*") if os.path.isdir(x) and (not A.n or os.path.basename(x) == A.n))
T = collections.defaultdict(collections.Counter); ex = collections.defaultdict(list)
clean = 0; slow = []; failures = 0
with cf.ThreadPoolExecutor(A.j) as pool:
    for d, res, err, dt in pool.map(one, dirs):
        name = os.path.basename(d); slow.append((dt, name))
        if res is None: failures += 1; print("FAILED", name, err); continue
        ours, ref, sev, rsev, info = res; good = True
        for t in set(ours) | set(ref):
            o, r = ours.get(t, collections.Counter()), ref.get(t, collections.Counter())
            if t == "unconnected_items" and not A.strict_ratsnest and not positional(t):   # pairs depend on the ratsnest's choice: compare counts
                o, r = collections.Counter({(): sum(o.values())}), collections.Counter({(): sum(r.values())})
            both, miss, extra = o & r, r - o, o - r
            if t in EDGE_TYPES and not A.strict_edges and not positional(t) and miss and extra:
                # Both reports list the edge first. A shared edge never
                # substitutes for a different affected pad, track or text.
                remaining = {x: sev[t, x] - rsev[t, x] for x in extra}
                for k in miss:
                    if len(k) != 2 or not k[1]: continue
                    need = rsev[t, k] - sev[t, k]
                    for x in extra:
                        if len(x) != 2 or x[1] != k[1]: continue
                        matched = need & remaining[x]
                        n = min(miss[k], extra[x], sum(matched.values()))
                        if not n: continue
                        miss[k] -= n
                        extra[x] -= n
                        both[k] += n
                        T[t]["other_edge"] += n
                        need -= matched
                        remaining[x] -= matched
                miss, extra = +miss, +extra
            capped = sum(r.values()) >= (499 if t in EXTENDED_CAP_TYPES else 199)
            c = T[t]; c["kicad"] += sum(r.values()); c["same"] += sum(both.values()); c["miss"] += sum(miss.values())
            if capped: c["capped"] += 1; c["beyond"] += sum(extra.values())
            else: c["extra"] += sum(extra.values())
            severity_diff = sum(min(o[k], r[k]) - sum((sev[t, k] & rsev[t, k]).values())
                                for k in both if (t != "unconnected_items" or A.strict_ratsnest or positional(t)) and o[k])
            c["sev"] += severity_diff
            if severity_diff or miss or (extra and not capped): c["boards"] += 1; good = False
            if A.t in (None, t):
                ex[t] += [("-", name, k, info.get((t, k), "")) for k in miss]
                if not capped: ex[t] += [("+", name, k, info.get((t, k), "")) for k in extra]
        clean += good
print(f"{'type':34}{'kicad':>7}{'same':>7}{'miss':>7}{'extra':>7}{'boards':>7}{'capped':>7}{'sev':>5}  (other edge)")
for t, c in sorted(T.items(), key=lambda x: -x[1]["kicad"]):
    if A.t in (None, t): print(f"{t:34}{c['kicad']:7}{c['same']:7}{c['miss']:7}{c['extra']:7}{c['boards']:7}{c['capped']:7}{c['sev']:5}  {c['other_edge'] or ''}")
if A.v:
    for t, c in sorted(T.items()):
        if c["beyond"] and A.t in (None, t):
            print("beyond cap", t, c["beyond"])
print("boards", len(dirs) - failures, "failed", failures, "identical", clean, "slowest", [(round(a, 2), b) for a, b in sorted(slow)[-3:][::-1]])
if A.v:
    for t in ex:
        for e in ex[t][:40]: print(t, *e)
if A.fail_on_diff and (not dirs or clean != len(dirs)):
    raise SystemExit(1)
