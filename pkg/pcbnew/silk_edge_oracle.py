"""Compares silkscreen to board edge findings with KiCad where texts and drawings straddle round and straight edges.
silk_edge_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Set DUMP to keep the boards."""
import collections, concurrent.futures as cf, json, os, random, subprocess, sys, tempfile, uuid
from pathlib import Path
cli, probe, boards, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])

def board(r):
    out = ['(kicad_pcb (version 20250926) (generator "silk_edge_oracle") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user))']
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    edge = lambda s: out.append('(%s (stroke (width 0.05) (type default)) %s(layer "Edge.Cuts") (uuid "%s"))' % (s, '' if 'arc' in s or 'line' in s else '(fill no) ', ident()))
    edge('gr_rect (start -10 -10) (end 160 110)')
    for k in range(40):
        x, y = 20 * (k % 8) + r.uniform(-1, 1), 20 * (k // 8) + r.uniform(-1, 1)
        s, form = r.uniform(.4, 4), r.choice(['circle', 'circle', 'rect', 'poly', 'slot'])
        if form == 'circle': edge('gr_circle (center %.6f %.6f) (end %.6f %.6f)' % (x, y, x + s, y))
        if form == 'rect': edge('gr_rect (start %.6f %.6f) (end %.6f %.6f)' % (x - s, y - s, x + s, y + s / 2))
        if form == 'poly': edge('gr_poly (pts (xy %.6f %.6f) (xy %.6f %.6f) (xy %.6f %.6f))' % (x - s, y - s, x + s, y, x, y + s))
        if form == 'slot':
            a = [x - s, y - s / 2, x + s, y + s / 2]
            edge('gr_line (start %.6f %.6f) (end %.6f %.6f)' % (a[0], a[1], a[2], a[1]))
            edge('gr_line (start %.6f %.6f) (end %.6f %.6f)' % (a[0], a[3], a[2], a[3]))
            edge('gr_arc (start %.6f %.6f) (mid %.6f %.6f) (end %.6f %.6f)' % (a[2], a[1], a[2] + s / 2, y, a[2], a[3]))
            edge('gr_arc (start %.6f %.6f) (mid %.6f %.6f) (end %.6f %.6f)' % (a[0], a[3], a[0] - s / 2, y, a[0], a[1]))
        layer = r.choice(['F.SilkS', 'B.SilkS'])
        size = r.choice([.6, 1, 1.5, 3])
        effects = '(effects (font (size %g %g) (thickness 0.1)%s)%s)' % (size, size, r.choice(['', ' (italic yes)']), r.choice(['', ' (justify left)', ' (justify right top)', ' (justify mirror)']))
        word = r.choice(['I I', '. .', 'i l i', 'a:b', '12.5', 'I  I\\nI  I', '- -'])
        tx, ty = x + r.uniform(-s, s) * 1.3, y + r.uniform(-s, s) * 1.3
        angle = r.choice([0, 0, 90, 45, 180, 20])
        if r.random() < .3:
            out.append('(gr_text_box "%s" (start %.6f %.6f) (end %.6f %.6f) (margins 0.5 0.5 0.5 0.5) (layer "%s") (uuid "%s") %s (border no) (stroke (width 0.1) (type solid)))' % (word, tx, ty, tx + 5, ty + 3, layer, ident(), effects))
        else: out.append('(gr_text "%s" (at %.6f %.6f %g) (layer "%s") (uuid "%s") %s)' % (word, tx, ty, angle, layer, ident(), effects))
    return '\n'.join(out) + ')'

def run(n):
    d = root / str(n); d.mkdir(parents=True, exist_ok=True); f = d / 'x.kicad_pcb'
    f.write_text(board(random.Random(seed * 1000 + n)))
    (d / 'x.kicad_pro').write_text('{"board":{"design_settings":{"rules":{"min_silk_clearance":%g}}}}' % (n % 3 * .05))
    subprocess.run([cli, 'pcb', 'drc', '--format', 'json', '--severity-all', '-o', d / 'drc.json', f], capture_output=True, timeout=100)
    want = collections.Counter(tuple(sorted(i['uuid'] for i in v['items'])) for v in json.loads((d / 'drc.json').read_text())['violations'] if v['type'] == 'silk_edge_clearance')
    text = subprocess.run([probe, f], capture_output=True, text=True, timeout=100).stdout
    got = collections.Counter(tuple(sorted(l.split()[7:9])) for l in text.splitlines() if l.startswith('silk_edge_clearance'))
    return n, want, got

with tempfile.TemporaryDirectory() as tmp:
    root = Path(os.environ.get('DUMP') or tmp)
    with cf.ThreadPoolExecutor(6) as pool: done = list(pool.map(run, range(boards)))
bad = 0
for n, w, g in done:
    if w != g: bad += 1; print('board', n, 'only kicad', list(w - g)[:2], 'only ours', list(g - w)[:2])
print(boards, 'boards', sum(sum(w.values()) for _, w, _ in done), 'findings', bad, 'differ')
