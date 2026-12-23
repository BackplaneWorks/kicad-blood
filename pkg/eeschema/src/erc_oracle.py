#!/usr/bin/env python3
"""Compare erc_probe with saved kicad-cli ERC reports.

usage: erc_oracle.py PROBE LIST [--show RULE] [--limit N]
LIST has one "schematic<TAB>kicad-cli.json" pair per line.
A finding matches on sheet, rule, severity, exclusion, message and its items (uuid, text, position).
"""
import argparse, collections, concurrent.futures, json, re, subprocess, sys

ap = argparse.ArgumentParser()
ap.add_argument("probe"); ap.add_argument("list")
ap.add_argument("--home", nargs=2, default=[], metavar=("CONFIG", "STOCK"), help="KiCad settings and data folders, for the library checks")
ap.add_argument("--show"); ap.add_argument("--limit", type=int, default=10)
a = ap.parse_args()

RANDOM = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")

def known(sch):
    """Every uuid in the schematics of a folder. kicad-cli draws random ones for items without."""
    import pathlib
    out = set()
    for f in pathlib.Path(sch).parent.rglob("*.kicad_sch"):
        out.update(re.findall(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f-]{22}", f.read_text(errors="replace")))
    return out

def rows(doc, ids):
    def name(u):
        if u.startswith("~") or (RANDOM.fullmatch(u) and u not in ids): return "?"
        return u
    def path(p): return "/".join(name(u) for u in p.split("/"))
    for s in doc["sheets"]:
        for v in s["violations"]:
            items = tuple((name(i["uuid"]), i["description"], round(i["pos"]["x"], 4), round(i["pos"]["y"], 4)) for i in v["items"])
            loose = (v["type"], tuple(sorted(i[0] for i in items)))
            yield loose, (path(s["uuid_path"]), v["type"], v["severity"], bool(v.get("excluded")), v["description"], items)

kicad, exact, loose, extra = (collections.Counter() for _ in range(4))
same = same_order = ran = shown = 0
failed = []

class Late:
    returncode, stdout, stderr = 124, "", "no answer in 20 s"

def run(sch):
    try: return subprocess.run([a.probe, sch, *a.home], capture_output=True, text=True, timeout=20)
    except subprocess.TimeoutExpired: return Late

pairs = [line.rstrip("\n").split("\t") for line in open(a.list)]
pool = concurrent.futures.ThreadPoolExecutor(4)
for (sch, ref), p in zip(pairs, pool.map(run, [x[0] for x in pairs])):
    ids = known(sch)
    want = list(rows(json.load(open(ref)), ids))
    if p.returncode:
        failed.append((sch, p.returncode, p.stderr.strip()[:160])); got = []
    else:
        got = list(rows(json.loads(p.stdout), ids)); ran += 1
    w, g = collections.Counter(r[1] for r in want), collections.Counter(r[1] for r in got)
    lw, lg = collections.Counter(r[0] for r in want), collections.Counter(r[0] for r in got)
    for k, n in w.items(): kicad[k[1]] += n
    for k, n in (w & g).items(): exact[k[1]] += n
    for k, n in (lw & lg).items(): loose[k[0]] += n
    for k, n in (lg - lw).items(): extra[k[0]] += n
    if p.returncode == 0 and w == g:
        same += 1; same_order += [r[1] for r in want] == [r[1] for r in got]
    if a.show and p.returncode == 0:
        for tag, d in (("kicad", w - g), ("blood", g - w)):
            for k in d:
                if (a.show == "all" or k[1] == a.show) and shown < a.limit:
                    shown += 1; print(tag, sch, *k, sep=" | ")
n = ran + len(failed)
print(f"{'rule':28}{'kicad':>7}{'exact':>7}{'items':>7}{'extra':>7}")
for r in sorted(set(kicad) | set(extra), key=lambda r: -kicad[r]):
    print(f"{r:28}{kicad[r]:7}{exact[r]:7}{loose[r]:7}{extra[r]:7}")
print(f"{'total':28}{sum(kicad.values()):7}{sum(exact.values()):7}{sum(loose.values()):7}{sum(extra.values()):7}")
print(f"{n} schematics, {ran} ran, {same} identical ({same_order} also in order)")
for f in failed: print("failed", *f)
sys.exit(0 if same == n else 1)
