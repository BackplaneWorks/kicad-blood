"""Compares copper slivers where tracks cross at a shallow angle with KiCad.
sliver_oracle.py KICAD_CLI PROBE BOARDS SEED [KIND...]. With kinds (or `all`) two or three drawings, tracks or pads of these kinds overlap instead. PROBE is drc_probe.check. Set DUMP to keep the boards."""
import collections, concurrent.futures as cf, json, math, os, random, subprocess, sys, tempfile, uuid
from pathlib import Path
cli, probe, boards, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
KINDS = ['segment', 'track_arc', 'pad_rect', 'pad_round', 'pad_circle', 'line', 'arc', 'circle', 'disc', 'rect', 'plate', 'rounded', 'round_plate', 'poly', 'polyline', 'curve', 'ellipse', 'oval', 'ellipse_arc', 'barcode']
kinds = KINDS if sys.argv[5:] == ['all'] else sys.argv[5:]

def drawn(r, k, cx, cy, layer, ident):
    n = lambda a, b: round(r.uniform(a, b), 4)
    pt = lambda a=3: '%.4f %.4f' % (cx + n(-a, a), cy + n(-a, a))
    w = r.choice([.1, .15, .2, .5]); pen = '(stroke (width %g) (type solid))' % w; tail = '(layer "%s") (uuid "%s"))' % (layer, ident())
    def bent(): # start, middle and end of an arc
        q, a, b, x, y = n(.8, 5), n(0, 360), r.uniform(30, 300), cx + n(-3, 3), cy + n(-3, 3)
        return ' '.join('(%s %.4f %.4f)' % (z, x + q * math.cos(math.radians(a + b * t)), y + q * math.sin(math.radians(a + b * t))) for z, t in (('start', 0), ('mid', .5), ('end', 1)))
    if k == 'segment': return '(segment (start %s) (end %s) (width %g) %s' % (pt(), pt(), w, tail)
    if k == 'track_arc': return '(arc %s (width %g) %s' % (bent(), w, tail)
    if k.startswith('pad_'):
        x, y = n(.8, 4), n(.8, 4); f = {'pad_rect': 'rect', 'pad_round': 'roundrect', 'pad_circle': 'circle'}[k]
        return '(footprint "t:X" (layer "%s") (uuid "%s") (at %s) (attr board_only allow_missing_courtyard) (pad "1" smd %s (at 0 0 %g) (size %g %g) %s (layers "%s") (uuid "%s")))' % (layer, ident(), pt(1.5), f, n(0, 360), x, x if f == 'circle' else y, '(roundrect_rratio %g)' % n(.05, .5) if f == 'roundrect' else '', layer, ident())
    if k == 'line': return '(gr_line (start %s) (end %s) %s %s' % (pt(), pt(), pen, tail)
    if k == 'arc': return '(gr_arc %s %s %s' % (bent(), pen, tail)
    if k in ('circle', 'disc'):
        x, y = cx + n(-2, 2), cy + n(-2, 2)
        return '(gr_circle (center %.4f %.4f) (end %.4f %.4f) %s (fill %s) %s' % (x, y, x + n(.4, 3), y, pen, 'yes' if k == 'disc' else 'no', tail)
    if k in ('rect', 'plate', 'rounded', 'round_plate'):
        x, y = cx + n(-3, 0), cy + n(-3, 0); a, b = n(1.5, 4), n(1.5, 4)
        return '(gr_rect (start %.4f %.4f) (end %.4f %.4f) %s %s (fill %s) %s' % (x, y, x + a, y + b, '(radius %g)' % n(.1, .7) if 'round' in k else '', pen, 'yes' if 'plate' in k else 'no', tail)
    if k in ('poly', 'polyline'): return '(gr_poly (pts %s) (stroke (width %g) (type solid)) (fill %s) %s' % (' '.join('(xy %s)' % pt() for _ in range(r.choice([3, 3, 4]))), r.choice([0, .1, .3]) if k == 'poly' else w, 'yes' if k == 'poly' else 'no', tail)
    if k == 'curve': return '(gr_curve (pts %s) %s %s' % (' '.join('(xy %s)' % pt() for _ in range(4)), pen, tail)
    if k == 'barcode':
        return '(barcode (at %s %g) (layer "%s") (size %g %g) (text "%s") (text_height %g) (type %s) (ecc_level L) (hide %s) (knockout %s) (margins 0 0) (uuid "%s"))' % (pt(1), r.choice([0, 0, 90, n(0, 360)]), layer, n(3, 8), n(3, 8), r.choice(['AB12', 'x7']), r.choice([.8, 1, 1.5]), r.choice(['qr', 'code39', 'code128', 'datamatrix']), r.choice(['yes', 'no']), r.choice(['yes', 'no', 'no']), ident())
    major = n(1.5, 4); s = '(center %s) (major_radius %g) (minor_radius %g) (rotation_angle %g)' % (pt(2), major, n(.4, 1) * major, n(0, 180))
    if k == 'ellipse_arc': a = n(0, 360); return '(gr_ellipse_arc %s (start_angle %g) (end_angle %g) %s %s' % (s, a, a + n(40, 320), pen, tail)
    return '(gr_ellipse %s %s (fill %s) %s' % (s, pen, 'yes' if k == 'oval' else 'no', tail)

def board(r):
    out = ['(kicad_pcb (version %d) (generator "sliver_oracle") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))' % (20261031 if kinds else 20250926)]
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    for k in range(80):
        cx, cy = 20 * (k % 10), 20 * (k // 10)
        if kinds:
            layer = r.choice(['F.Cu', 'B.Cu'])
            for _ in range(r.choice([2, 2, 3])): out.append(drawn(r, r.choice(kinds), cx, cy, layer, ident))
            continue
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
    subprocess.run([cli, 'pcb', 'drc', '--format', 'json', '--severity-all', '--all-track-errors', '-o', d / 'drc.json', f], capture_output=True, timeout=100)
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
print(sum(sum((w - g).values()) for _, w, g in done), 'missing', sum(sum((g - w).values()) for _, w, g in done), 'extra')
print(boards, 'boards', sum(sum(w.values()) for _, w, _ in done), 'slivers', bad, 'differ')
