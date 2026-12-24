"""Compares refilled pours with KiCad's on random boards whose zones, rule areas and copper polygons have arcs among their sides.
pour_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is zone_probe.rebuilt. Needs shapely. DUMP=dir keeps the boards.
WITHOUT=arcs,hatch,smooth,keepout,poly,wide,inner,custom,fp,thermal leaves those things out.
A pour differs when more than 0.0005 mm2 of it is in one program's copper only."""
import json, math, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from shapely.geometry import Polygon
from shapely.ops import unary_union
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD = '(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user)) (setup)\n'
CELL = 16; OFF = set(os.environ.get('WITHOUT', '').split(','))
def board(r):
    ids = {}; out = ['(gr_rect (start -9 -9) (end %d %d) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "%s"))' % (4 * CELL - 7, 3 * CELL - 7, uuid.UUID(int=r.getrandbits(128), version=4))]
    n = lambda a, b: round(r.uniform(a, b), 3); one = r.choice; ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4)); net = lambda: '(net "%s")' % one('ABC')
    def ring(cx, cy, lo, hi):
        k = one([3, 4, 5, 6, 8]); a0 = r.random() * 6.28; p = [(round(cx + hi * r.uniform(lo / hi, 1) * math.cos(a0 + math.tau * i / k), 3), round(cy + hi * r.uniform(lo / hi, 1) * math.sin(a0 + math.tau * i / k), 3)) for i in range(k)]
        s = ''; i = 0
        while i < k:
            a, b = p[i], p[(i + 1) % k]
            if r.random() < .5 and 'arcs' not in OFF:
                w = one([.05, .2, .4]) * one([-1, 1])
                s += '(arc (start %g %g) (mid %.6f %.6f) (end %g %g))' % (*a, (a[0] + b[0]) / 2 - (b[1] - a[1]) * w, (a[1] + b[1]) / 2 + (b[0] - a[0]) * w, *b); i += one([1, 2])
            else: s += '(xy %g %g)' % a; i += 1
        return '(polygon (pts %s))' % s
    def zone(cx, cy, lo, hi, order):
        u = ident(); ids[u] = 1; mode = one(['', '', '', ' (hatch_thickness 0.6) (hatch_gap 0.9) (hatch_orientation %s)' % one(['0', '30'])]) if 'hatch' not in OFF else ''
        out.append('(zone %s (layers %s) (uuid "%s") (hatch edge 0.5) (priority %d) (connect_pads%s (clearance %s)) (min_thickness %s) (fill yes%s (thermal_gap 0.3) (thermal_bridge_width 0.4)%s%s%s) %s)' % (net(), one(['"F.Cu"', '"F.Cu" "B.Cu"']), u, order, ' yes' if 'thermal' in OFF else one(['', '', ' yes', ' no']), n(.1, .4), one(['0.1', '0.2', '0.25']), ' (mode hatch)' if mode else '', '' if 'smooth' in OFF else one(['', '', ' (smoothing chamfer) (radius 0.7)', ' (smoothing fillet) (radius 0.6)']), ' (island_removal_mode 1)' if r.random() < .5 else '', mode, ring(cx, cy, lo, hi)))
    for q in range(12):
        cx, cy = CELL * (q % 4), CELL * (q // 4); near = lambda d=5: (cx + n(-d, d), cy + n(-d, d))
        zone(cx, cy, *((7.4, 7.5) if 'wide' in OFF else (5, 7.5)), 1 + q)
        if r.random() < .6 and 'inner' not in OFF: zone(*near(4), 1.5, 3, 20 + q)
        if r.random() < .5 and 'keepout' not in OFF: out.append('(zone (layers "F.Cu") (uuid "%s") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) %s)' % (ident(), ring(*near(), 1, 2.5)))
        for _ in range(0 if 'poly' in OFF else r.randint(0, 2)): out.append('(gr_poly %s (stroke (width %s) (type solid)) (fill %s) (layer "F.Cu") %s (uuid "%s"))' % (ring(*near(), .8, 2)[9:-1], one(['0', '0.2']), one(['yes', 'yes', 'no']), net(), ident()))
        for _ in range(r.randint(1, 3)):
            a, b = near(), near(); m = ((a[0] + b[0]) / 2 - (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 + (b[0] - a[0]) * .3)
            out.append(('(segment (start %g %g) (end %g %g)' % (*a, *b) if r.random() < .5 else '(arc (start %g %g) (mid %.6f %.6f) (end %g %g)' % (*a, *m, *b)) + ' (width %s) (layer "%s") %s (uuid "%s"))' % (n(.15, .5), one(['F.Cu', 'B.Cu']), net(), ident()))
        for _ in range(r.randint(0, 2)): out.append('(via (at %g %g) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") %s (uuid "%s"))' % (*near(), net(), ident()))
        pads = ''
        for k in range(r.randint(1, 3)):
            f = one(['circle', 'rect', 'oval', 'roundrect', 'rect' if 'custom' in OFF else 'custom']); w = n(.8, 2); extra = '(roundrect_rratio 0.25)' if f == 'roundrect' else '(options (clearance outline) (anchor circle)) (primitives (gr_poly %s (width 0) (fill yes)))' % ring(0, 0, 1, 2)[9:-1] if f == 'custom' else ''
            pads += '(pad "%d" smd %s (at %g %g %s) (size %g %g) (layers "F.Cu") %s %s (uuid "%s"))' % (k, f, *(n(-4, 4), n(-4, 4)), one(['0', '45', '90', '20']), w, w if f == 'circle' else n(.6, 2), extra, net(), ident())
        deg = one([0, 90, 45, 200])
        if r.random() < .5 and 'fp' not in OFF: pads += '(fp_poly %s (stroke (width 0.1) (type solid)) (fill yes) (layer "F.Cu") (uuid "%s"))' % (ring(n(-4, 4), n(-4, 4), .8, 2)[9:-1], ident())
        out.append('(footprint "t:X" (layer "F.Cu") (uuid "%s") (transform (translate %g %g) (rotate %d) (scale 1 1)) %s)' % (ident(), cx, cy, deg, pads))
    return HEAD + '\n'.join(out) + ')', ids
def pour(polys): return unary_union([Polygon(p).buffer(0) for p in polys if len(p) > 2])
def one(k):
    d = '%s/%d_%d' % (ROOT, S, k); os.makedirs(d, exist_ok=True); f = d + '/x.kicad_pcb'; text, ids = board(random.Random(S * 100000 + k))
    open(f, 'w').write(text); open(d + '/x.kicad_pro', 'w').write('{}')
    o = subprocess.run([P, f], capture_output=True, text=True); got = {}
    for l in o.stdout.splitlines():
        v = json.loads(l)
        if v[0] == 'zone' and v[1] in ids: got[v[1], v[2]] = [[(q['x'], q['y']) if isinstance(q, dict) else tuple(q) for q in p['points']] for p in v[3]]
    bad = {}; seen = {}
    # KiCad's own answer can change from run to run. A pour that is one of its answers is right.
    for turn in range(6):
        want = refilled(d, text, ids)
        if want is None or o.returncode: return k, None, 'no refill, ours %d %s' % (o.returncode, o.stderr[-200:]), 0
        for q in want.keys() | got.keys() if not turn else list(bad):
            a, b = pour(want.get(q, [])), pour(got.get(q, [])); x = a.symmetric_difference(b).area / 1e12
            if x > .0005:
                if not turn or x < bad[q][0]: bad[q] = (round(x, 5), round(a.area / 1e12, 3), round(b.area / 1e12, 3), q[1], q[0], [round(c / 1e6, 3) for c in a.symmetric_difference(b).bounds])
            elif turn: del bad[q]; seen[q] = 1
        if not turn: total = len(want)
        if not bad: break
    return k, total, sorted(bad.values(), reverse=True), len(seen)
def refilled(d, text, ids):
    g = d + '/k.kicad_pcb'; open(g, 'w').write(text); open(d + '/k.kicad_pro', 'w').write('{}'); want = {}
    if subprocess.run([K, 'pcb', 'drc', '--refill-zones', '--save-board', '--format', 'json', '-o', d + '/d.json', g], capture_output=True).returncode or not os.path.exists(d + '/d.json'): return None
    for z in re.split(r'\n\t(?=\()', open(g).read()):
        u = re.search(r'\(uuid "([^"]+)"\)', z)
        if not z.startswith('(zone') or not u or u[1] not in ids: continue
        for l, p in re.findall(r'\(filled_polygon\s+\(layer "([^"]+)"\)(.*?\)\s*\)\s*\))', z, re.S): want.setdefault((u[1], l), []).append([(round(float(a) * 1e6), round(float(b) * 1e6)) for a, b in re.findall(r'\(xy (\S+) (\S+?)\)', p)])
    return want
if __name__ == '__main__':
    pours = differ = varies = 0
    with ThreadPoolExecutor(4) as ex:
        for k, n, bad, two in ex.map(one, range(N)):
            if n is None: print(k, 'no answer', bad); continue
            pours += n; differ += len(bad); varies += two
            for b in bad[:3]: print(k, *b)
    print(N, 'boards', pours, 'pours', differ, 'differ', varies, 'vary in KiCad itself')
