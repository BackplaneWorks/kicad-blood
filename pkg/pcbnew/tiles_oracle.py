#!/usr/bin/env python3
"""Compares with KiCad which pours' triangles are not trusted, what is searched instead, and the clearance findings against them.
tiles_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. The boards hold fills KiCad finds hard to cut up: outlines that
touch or cross themselves, holes joined to them by bridges, spikes, corners a few nanometres apart, outlines lying over each other.
DUMP=dir keeps the boards, SHOW=n limits the rows printed."""
import collections, json, math, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD = '(kicad_pcb (version 20260206) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (setup)\n'
def ring(r, cx, cy, q, k, g):
    a = r.random() * 6.28
    return [(round((cx + q * r.uniform(.45, 1) * math.cos(a + 6.28318 * i / k)) / g) * g, round((cy + q * r.uniform(.45, 1) * math.sin(a + 6.28318 * i / k)) / g) * g) for i in range(k)]
def bridged(r, out, hole):
    """The hole joined to the outline by a bridge there and back, level to the left as KiCad draws it, or to some corner."""
    h = min(range(len(hole)), key=lambda i: hole[i]); p = hole[h]; best = None
    for i in range(len(out)):
        a, b = out[i], out[(i + 1) % len(out)]
        if (a[1] - p[1]) * (b[1] - p[1]) < 0:
            x = round(a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]), 6)
            if x < p[0] and (best is None or x > best[0]): best = (x, i)
    turn = hole[h:] + hole[:h] + [p]
    if best is None or r.random() < .2:
        i = r.randrange(len(out)); return out[:i + 1] + turn + out[i:]
    return out[:best[1] + 1] + [(best[0], p[1])] + turn + [(best[0], p[1])] + out[best[1] + 1:]
def fill(r, cx, cy):
    g = r.choice([1e-6, .001, .05, .25]); k = r.choice([4, 5, 7, 12, 30]); q = r.uniform(1.5, 3); out = ring(r, cx, cy, q, k, g); more = []
    for _ in range(r.choice([0, 1, 1, 2, 3])):
        t = r.random(); i = r.randrange(len(out)); x, y = out[i]
        if t < .4: out = bridged(r, out, ring(r, cx + r.uniform(-.8, .8), cy + r.uniform(-.8, .8), r.uniform(.1, .6), r.choice([3, 4, 6, 12]), g)[::-1])
        elif t < .5: out[i:i] = [(x + r.uniform(-60, 60) * 1e-6, y + r.uniform(-60, 60) * 1e-6)]
        elif t < .6: out[i:i] = [(x, y), (x + r.uniform(-1, 1), y + r.uniform(-1, 1))]
        elif t < .7: out[i] = r.choice(out)
        elif t < .8: j = r.randrange(len(out)); out[i], out[j] = out[j], out[i]
        elif t < .9: a, b = out[i], out[(i + 1) % len(out)]; c = out[r.randrange(len(out))]; m = r.random(); out[i + 1:i + 1] = [c, (a[0] + (b[0] - a[0]) * m, a[1] + (b[1] - a[1]) * m)]
        else: more.append(ring(r, cx + r.uniform(-1, 1), cy + r.uniform(-1, 1), r.uniform(.3, 2), r.choice([3, 4, 9]), g))
    if r.random() < .3: out.reverse()
    return [out] + more
def board(r):
    out = []; n = [0]
    def U(): n[0] += 1; return '(uuid "%s")' % uuid.UUID(int=r.getrandbits(128), version=4)
    xy = lambda p: '(xy %.6f %.6f)' % p
    for c in range(16):
        cx, cy = 10 + c % 4 * 10, 10 + c // 4 * 10; box = [(cx - 4, cy - 4), (cx + 4, cy - 4), (cx + 4, cy + 4), (cx - 4, cy + 4)]
        polys = fill(r, cx, cy)
        out.append('(zone (net "G") (layer "F.Cu") %s (hatch edge 0.5) (priority %d) (connect_pads (clearance 0)) (min_thickness 0.1) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts %s))%s)' % (U(), c, ' '.join(map(xy, box)), ''.join('(filled_polygon (layer "F.Cu") (pts %s))' % ' '.join(map(xy, p)) for p in polys)))
        for _ in range(4):
            p = r.choice(polys); i = r.randrange(len(p)); a, b = p[i], p[(i + 1) % len(p)]; t = r.random(); x = a[0] + (b[0] - a[0]) * t + r.uniform(-.3, .3); y = a[1] + (b[1] - a[1]) * t + r.uniform(-.3, .3)
            q = r.random()
            if q < .45: out.append('(segment (start %.6f %.6f) (end %.6f %.6f) (width %s) (layer "F.Cu") (net "S") %s)' % (x, y, x + r.uniform(-.5, .5), y + r.uniform(-.5, .5), r.choice([.05, .1, .2]), U()))
            elif q < .65: out.append('(via (at %.6f %.6f) (size .3) (drill .15) (layers "F.Cu" "B.Cu") (net "S") %s)' % (x, y, U()))
            else: out.append('(footprint "t:X" (layer "F.Cu") %s (at %.6f %.6f %s) (pad "1" smd %s (at 0 0 %s) (size %s .2) (layers "F.Cu") (net "S") %s))' % (U(), x, y, r.choice([0, 0, 30]), r.choice(['rect', 'circle', 'oval', 'roundrect (roundrect_rratio .3)']) if 0 else r.choice(['rect', 'circle', 'oval']), r.choice([0, 45]), r.choice([.2, .4]), U()))
    return HEAD + '\n'.join(out) + ')'
def run(k):
    r = random.Random(S * 100003 + k); d = '%s/%d_%d' % (ROOT, S, k); os.makedirs(d, exist_ok=True); f = d + '/x.kicad_pcb'; open(f, 'w').write(board(r))
    json.dump({'board': {'design_settings': {'rules': {'min_clearance': 0.1}}}, 'net_settings': {'classes': [{'name': 'Default', 'clearance': .15, 'track_width': .2, 'via_diameter': .6, 'via_drill': .3}], 'meta': {'version': 4}}}, open(d + '/x.kicad_pro', 'w'))
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--all-track-errors', '--format', 'json', '-o', d + '/drc.json', f], capture_output=True, text=True)
    if not os.path.exists(d + '/drc.json'): return k, None, p.stdout + p.stderr, 0, 0
    want, have = {}, {}
    for m in re.finditer(r'of zone (\S+) \(.*?\) on (\S+) in .*against (a re-tri|the fill out)', p.stderr): want[m[1], m[2]] = 1 if m[3][0] == 'a' else 2
    for l in subprocess.run([P, f, 'tiles'], capture_output=True, text=True).stdout.splitlines(): q = l.split(); have[q[0], q[1]] = int(q[2])
    a, b = collections.Counter(), collections.Counter(); T = ('clearance', 'shorting_items', 'hole_clearance')
    for v in json.load(open(d + '/drc.json'))['violations']:
        if v['type'] in T: a[v['type'], ' '.join(i['uuid'] for i in v['items']), round(v['pos']['x'] * 1e6), round(v['pos']['y'] * 1e6), v['description']] += 1
    for l in subprocess.run([P, f], capture_output=True, text=True, env={**os.environ, 'WORDS': '1'}).stdout.splitlines():
        l, _, w = l.partition('\t'); q = l.split()
        if q and q[0] in T: b[q[0], ' '.join(q[7:9]), int(q[2]), int(q[3]), w] += 1
    return k, (want, have), (a, b), sum((a & b).values()), 0
if __name__ == '__main__':
    kinds = collections.Counter(); bad = same = off = 0; show = int(os.environ.get('SHOW', 12))
    with ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as ex:
        for k, z, f, n, _ in ex.map(run, range(N)):
            if z is None: print(k, 'KiCad said', f[-300:]); bad += 1; continue
            same += n
            for u in set(z[0]) | set(z[1]):
                w, h = z[0].get(u, 0), z[1].get(u, 0); kinds['KiCad %d ours %d' % (w, h)] += 1
                if w != h and show > 0: show -= 1; print(k, u, 'KiCad', w, 'ours', h)
            for who, m in (('KiCad', f[0] - f[1]), ('ours', f[1] - f[0])):
                for v in m:
                    off += 1
                    if show > 0: show -= 1; print(k, who, *v)
    print(N, 'boards; distrusted', dict(kinds), 'findings same', same, 'differ', off, ROOT if os.environ.get('DUMP') else '')
