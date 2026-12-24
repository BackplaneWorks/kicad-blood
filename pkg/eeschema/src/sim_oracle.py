#!/usr/bin/env python3
"""Compares SPICE decks with KiCad's.

sim_oracle.py PROBE KICAD_CLI LIST [N]: PROBE is the built library_probe.spice, LIST a JSON list of root sheets.
KiCad's decks are kept in $SIM_ORACLE_CACHE (default /tmp/sim_oracle), so a second run only runs ours."""
import collections, hashlib, json, os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

probe, cli, listing = sys.argv[1:4]
only = int(sys.argv[4]) if len(sys.argv) > 4 else 0
cache = os.environ.get("SIM_ORACLE_CACHE", "/tmp/sim_oracle")
share = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(cli))), "share", "kicad")
os.makedirs(cache, exist_ok=True)
roots = json.load(open(listing))
if only: roots = roots[:only]
key = lambda r: hashlib.sha1((r + str(os.path.getmtime(r))).encode()).hexdigest()

def kicad(root):
    out = f"{cache}/{key(root)}"
    if not os.path.exists(out + ".log"):
        try:
            p = subprocess.run([cli, "sch", "export", "netlist", "--format", "spice", "-o", out + ".cir", root],
                               capture_output=True, text=True, timeout=120)
            log = p.stdout + p.stderr
        except subprocess.TimeoutExpired:
            log = "timeout"
        open(out + ".log", "w").write(log)

def ours(part):
    text = "".join(f"{r}\t{cache}/{key(r)}.ours\n" for r in part)
    p = subprocess.run([probe, share], input=text, capture_output=True, text=True, timeout=600)
    if p.returncode: print("probe failed", p.returncode, p.stderr[-300:], part[0])

for r in roots:
    for e in (".ours.cir", ".ours.log"):
        if os.path.exists(f"{cache}/{key(r)}{e}"): os.remove(f"{cache}/{key(r)}{e}")
with ThreadPoolExecutor(8) as pool:
    list(pool.map(kicad, roots))
    list(pool.map(ours, [[r] for r in roots]))
read = lambda p: open(p, errors="replace").read() if os.path.exists(p) else None
tally, bad = collections.Counter(), []
for r in roots:
    a, b = read(f"{cache}/{key(r)}.cir"), read(f"{cache}/{key(r)}.ours.cir")
    if a is None: tally["KiCad wrote nothing"] += 1; continue
    if a == b: tally["same"] += 1; continue
    sorted_same = b is not None and sorted(a.split("\n")) == sorted(b.split("\n"))
    tally["same lines, other order" if sorted_same else "different"] += 1
    bad.append((r, key(r)))
print(dict(tally))
for r, k in bad: print(k, r)
