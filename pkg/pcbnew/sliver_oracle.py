"""Compares copper slivers where tracks cross at a shallow angle with KiCad.
sliver_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Set DUMP to keep the boards."""
import collections, concurrent.futures as cf, json, math, os, random, subprocess, sys, tempfile, uuid
from pathlib import Path
cli, probe, boards, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])

def board(r):
    out = ['(kicad_pcb (version 20250926) (generator "sliver_oracle") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))']
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    for k in range(80):
        cx, cy = 20 * (k % 10), 20 * (k // 10)
        base, layer = r.uniform(0, 360), r.choice(['F.Cu', 'B.Cu'])
        for _ in range(r.choice([2, 2, 2, 3])):
            t = math.radians(base + r.uniform(-14, 14) + r.choice([0, 0, 180]))
            x, y = cx + r.uniform(-.4, .4), cy + r.uniform(-.4, .4)
            p, q, w = r.uniform(.3, 7), r.uniform(.3, 7), r.choice([.1, .15, .2, .25, .5, 1])
            ends = x - p * math.cos(t), y - p * math.sin(t), x + q * math.cos(t), y + q * math.sin(t)
            out.append('(segment (start %.6f %.6f) (end %.6f %.6f) (width %g) (layer "%s") (uuid "%s"))' % (*ends, w, layer, ident()))
            if r.random() < .15:
                out.append('(via (at %.6f %.6f) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (uuid "%s"))' % (*r.choice([ends[:2], ends[2:]]), ident()))
    return '\n'.join(out) + ')'

def run(n):
    d = root / str(n); d.mkdir(parents=True, exist_ok=True); f = d / 'x.kicad_pcb'
    f.write_text(board(random.Random(seed * 1000 + n)))
    subprocess.run([cli, 'pcb', 'drc', '--format', 'json', '--severity-all', '-o', d / 'drc.json', f], capture_output=True, timeout=100)
    names = [v['description'] for v in json.loads((d / 'drc.json').read_text())['violations'] if v['type'] == 'copper_sliver']
    want = collections.Counter('F.Cu' if 'F.Cu' in x else 'B.Cu' for x in names)
    text = subprocess.run([probe, f], capture_output=True, text=True, timeout=100).stdout
    ours = [l.split() for l in text.splitlines() if l.startswith('copper_sliver')]
    got = collections.Counter('B.Cu' if x[4] == '2' else 'F.Cu' for x in ours)
    return n, want, got

with tempfile.TemporaryDirectory() as tmp:
    root = Path(os.environ.get('DUMP') or tmp)
    with cf.ThreadPoolExecutor(6) as pool: done = list(pool.map(run, range(boards)))
bad = 0
for n, w, g in done:
    if w != g: bad += 1; print('board', n, 'kicad', dict(w), 'ours', dict(g))
print(boards, 'boards', sum(sum(w.values()) for _, w, _ in done), 'slivers', bad, 'differ')
