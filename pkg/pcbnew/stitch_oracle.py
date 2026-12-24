"""Compares overlapping via stitching areas and tracks on drilled-away layers with KiCad.
stitch_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Set DUMP to keep the boards."""
import collections, concurrent.futures as cf, json, math, os, random, subprocess, sys, tempfile, uuid
from pathlib import Path
cli, probe, boards, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
KINDS = ('via_stitch_overlap', 'track_on_post_machined_layer')
CU = ['F.Cu', 'In1.Cu', 'In2.Cu', 'B.Cu']

def board(r):
    out = ['(kicad_pcb (version 20260531) (generator "stitch_oracle") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))']
    if r.random() < .6:
        d = [r.choice([.1, .2, .4, .7]) for _ in range(3)]
        out.append('(setup (stackup %s))' % ' '.join(['(layer "%s" (type "copper") (thickness 0.035))%s' % (c, ' (layer "dielectric %d" (type "core") (thickness %g) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))' % (i + 1, d[i]) if i < 3 else '') for i, c in enumerate(CU)]))
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    def machining():
        s = ''
        if r.random() < .6:
            a, z = r.choice([('F.Cu', 'In1.Cu'), ('F.Cu', 'In2.Cu'), ('B.Cu', 'In1.Cu'), ('B.Cu', 'In2.Cu'), ('F.Cu', 'F.Cu')])
            s += ' (backdrill (size %g) (layers "%s" "%s"))' % (r.choice([.4, .7, 1.4]), a, z)
        for side in ('front', 'back'):
            if r.random() < .25:
                s += ' (%s_post_machining %s (size %g) (%s))' % (side, *r.choice([('counterbore', 1.2, 'depth %g' % r.choice([.3, .8])), ('countersink', 1.4, 'angle 90'), ('countersink', .8, 'angle 60')]))
        return s
    for k in range(40):
        x, y = 12 * (k % 8), 12 * (k // 8)
        net = r.choice('ABC')
        if r.random() < .6:
            out.append('(via (at %g %g) (size 0.8) (drill 0.3)%s (layers "F.Cu" "B.Cu") (net "%s") (uuid "%s"))' % (x, y, machining(), net, ident()))
        else:
            shape, size = r.choice([('circle', '1.6 1.6'), ('rect', '1.8 1.2'), ('oval', '2 1.2')])
            out.append('(footprint "t:P" (layer "F.Cu") (uuid "%s") (at %g %g %g) (attr through_hole) (pad "1" thru_hole %s (at 0 0) (size %s) (drill 0.8)%s (layers "*.Cu" "*.Mask") (net "%s") (uuid "%s")))' % (ident(), x, y, r.choice([0, 45, 90]), shape, size, machining(), net, ident()))
        for _ in range(r.choice([1, 2, 3])):
            t = r.uniform(0, 2 * math.pi); d = r.choice([0, 0, .2, .5, 3])
            a = (x + d * math.cos(t), y + d * math.sin(t)); b = (x + 4 * math.cos(t), y + 4 * math.sin(t))
            if r.random() < .5: a, b = b, a
            if r.random() < .15: a = (x - 3 * math.cos(t), y - 3 * math.sin(t)); b = (x + 3 * math.cos(t), y + 3 * math.sin(t))
            out.append('(segment (start %.6f %.6f) (end %.6f %.6f) (width 0.2) (layer "%s") (net "%s") (uuid "%s"))' % (*a, *b, r.choice(CU), r.choice([net, net, net, 'A']), ident()))
    for _ in range(r.choice([0, 3, 8])):
        x, y, n = r.uniform(0, 90), r.uniform(80, 110), r.choice([3, 4, 6])
        t = r.uniform(0, 6); pts = [(x + 12 * math.cos(t + 6.283 * i / n), y + 9 * math.sin(t + 6.283 * i / n)) for i in range(n)]
        if r.random() < .5: pts.reverse()
        out.append('(generated (uuid "%s") (type via_stitch) (name "Via Stitching") (layer "%s") (layout 0) (mode 0) (net_name "%s") (origin (xy %g %g)) (origin_offset_x 0) (origin_offset_y 0) (outline (pts %s)) (pitch 1) (seed 0) (members))' % (ident(), r.choice(CU), r.choice(['A', 'B', 'C', 'none', '']), x, y, ' '.join('(xy %.6f %.6f)' % p for p in pts)))
    return '\n'.join(out) + ')'

def run(n):
    d = root / str(n); d.mkdir(parents=True, exist_ok=True); f = d / 'x.kicad_pcb'
    f.write_text(board(random.Random(seed * 1000 + n)))
    p = subprocess.run([cli, 'pcb', 'drc', '--format', 'json', '--severity-all', '-o', d / 'drc.json', f], capture_output=True, text=True, timeout=100)
    if not (d / 'drc.json').exists(): sys.exit(p.stderr + p.stdout)
    want = collections.Counter((v['type'], v['severity']) + tuple(sorted(i['uuid'] for i in v['items'])) for v in json.loads((d / 'drc.json').read_text())['violations'] if v['type'] in KINDS)
    text = subprocess.run([probe, f], capture_output=True, text=True, timeout=100).stdout
    got = collections.Counter(tuple(l.split()[:2]) + tuple(sorted(l.split()[7:9])) for l in text.splitlines() if l.startswith(KINDS))
    return n, want, got

with tempfile.TemporaryDirectory() as tmp:
    root = Path(os.environ.get('DUMP') or tmp)
    with cf.ThreadPoolExecutor(6) as pool: done = list(pool.map(run, range(boards)))
bad, total = 0, collections.Counter()
for n, w, g in done:
    for k, c in w.items(): total[k[0]] += c
    if w != g: bad += 1; print('board', n, 'only kicad', list(w - g)[:2], 'only ours', list(g - w)[:2])
print(boards, 'boards', dict(total), bad, 'differ')
