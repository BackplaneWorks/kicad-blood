#!/usr/bin/env python3
"""Compares the words of every finding with those in KiCad's own reports.
drc_words_oracle.py PROBE GLOB...   PROBE is drc_probe.check, GLOB finds drc.json files with a board beside them.
Only findings both sides report equally often for the same items are compared; drc_oracle.py looks after the rest. SHOW=n examples."""
import collections, glob, json, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
P = sys.argv[1]; J = [f for g in sys.argv[2:] for f in glob.glob(g)]
def run(f):
    d = os.path.dirname(f); boards = glob.glob(d + '/*.kicad_pcb'); r = json.load(open(f))
    if not boards: return f, 0, []
    b = [x for x in boards if os.path.basename(x) == r.get('source')] or boards
    want, have = collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter)
    n = collections.Counter(v['type'] for v in r['violations'])
    for v in r['violations']:
        if n[v['type']] < 199: want[(v['type'], *sorted(i['uuid'] for i in v['items'][:2]))][v['description']] += 1
    try: out = subprocess.run([P, b[0]], capture_output=True, text=True, env={**os.environ, 'WORDS': '1'}, timeout=120).stdout
    except subprocess.TimeoutExpired: return f, 0, [('TIMEOUT', '', '')]
    for l in out.splitlines():
        l, _, w = l.partition('\t'); q = l.split()
        if len(q) > 3 and w: have[(q[0], *sorted(q[7:9]))][w] += 1
    same, bad = 0, []
    for k, a in want.items():
        o = have.get(k, collections.Counter())
        if sum(o.values()) != sum(a.values()): continue
        same += sum((a & o).values())
        for x, y in zip(sorted((a - o).elements()), sorted((o - a).elements())): bad.append((k[0], x, y))
    return f, same, bad
T = 0; kinds = collections.Counter(); show = {}
with ThreadPoolExecutor(int(os.environ.get('JOBS', 3))) as ex:
    for f, same, bad in ex.map(run, J):
        T += same
        for k, x, y in bad:
            z = k, re.sub(r"'[^']*'|[0-9.]+(e-[0-9]+)?", '#', x), re.sub(r"'[^']*'|[0-9.]+(e-[0-9]+)?", '#', y); kinds[z] += 1; show.setdefault(z, (f, x, y))
for z, n in kinds.most_common(int(os.environ.get('SHOW', 40))): print(n, *show[z], sep='\n    ')
print('reports', len(J), 'same words', T, 'other words', sum(kinds.values()))
