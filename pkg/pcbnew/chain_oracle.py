"""Compares net chains with KiCad's: trunk length or delay, every stub and every break of the return path.

chain_oracle.py KICAD_CLI PROBE BOARDS SEED

PROBE is drc_probe.check. Every chain runs between two terminal pads through series parts, with stubs, vias, arcs, loops, gaps
and reference planes with holes and curved edges. Our trunk becomes both limits of a rule for that chain, so KiCad reports
the chains it finds different. Stubs and breaks must have the same place, items and, for stubs, length. PARTS=kinds limits what
the chains have; `ends` gives them terminal pads, which stock 10.99.0-bp.17.4 forgets when it loads a board, so that needs a KiCad
whose NETINFO_LIST::buildListOfNets() finds them again. DUMP=dir keeps the boards, SHOW=n sets how many differences to print.
"""
import collections, json, math, os, random, re, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from length_oracle import CU, LAYERS, num, project, stackup
import length_oracle
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
ROOT = Path(os.environ.get('DUMP') or tempfile.mkdtemp())
PARTS = (os.environ.get('PARTS') or 'arc,via,stub,off,loop,gap,multi,hole,bare,stack,time,plane').split(',')
length_oracle.PARTS = PARTS
CHAINS = 14
xy = lambda p: '%s %s' % (num(p[0]), num(p[1]))

def chain(r, c, x0, y0, ident):
    out = []; uid = lambda: '(uuid "%s")' % ident(); ends = []; nets = []; runs = []
    has = lambda kind, p: kind in PARTS and r.random() < p
    def net():
        nets.append('c%d_%d' % (c, len(nets))); return nets[-1]
    def part(p, pads, side, keep=()):
        turn = r.choice([0, 0, 90, 180, 33]); text = ''
        for k, (at, n, hole) in enumerate(pads):
            # The file has the place before the turn.
            a = math.radians(turn); dx, dy = at[0] - p[0], at[1] - p[1]
            local = (dx * math.cos(a) - dy * math.sin(a), dx * math.sin(a) + dy * math.cos(a))
            i = ident()
            if k in keep: ends.append(i)
            text += ' (pad "%d" %s %s (at %s %s) (size %s 0.6) %s (layers %s) (net "%s") (uuid "%s"))' % (k + 1, 'thru_hole' if hole else 'smd', r.choice(['rect', 'oval', 'circle']), xy(local), turn, r.choice(['0.6', '0.8']), '(drill 0.3)' if hole else '', '"*.Cu" "*.Mask"' if hole else '"%s"' % side, n, i)
        out.append('(footprint "x" (layer "%s") %s (at %s %s)%s)' % (side, uid(), xy(p), turn, text))
    def track(a, b, layer, n, arc=0):
        w = r.choice(['0.15', '0.2', '0.25'])
        if r.random() < .4: a, b = b, a
        if arc:
            d = math.dist(a, b); m = ((a[0] + b[0]) / 2 - arc * (b[1] - a[1]), (a[1] + b[1]) / 2 + arc * (b[0] - a[0]))
            out.append('(arc (start %s) (mid %s) (end %s) (width %s) (layer "%s") (net "%s") %s)' % (xy(a), xy(m), xy(b), w, layer, n, uid()))
        else:
            out.append('(segment (start %s) (end %s) (width %s) (layer "%s") (net "%s") %s)' % (xy(a), xy(b), w, layer, n, uid()))
            runs.append((a, b, layer, n, float(w)))
    def via(p, n, a=0, b=3):
        kind = '' if (a, b) == (0, 3) else 'blind' if a == 0 or b == 3 else 'buried'
        out.append('(via %s (at %s) (size 0.6) (drill 0.3) (layers "%s" "%s") (net "%s") %s)' % (kind, xy(p), CU[a], CU[b], n, uid()))
    snap = lambda x, y: (round(x, 6), round(y, 6))
    p = snap(x0 + r.uniform(0, 1), y0 + r.uniform(-1, 1)); layer = r.choice(['F.Cu', 'F.Cu', 'B.Cu']); n = net(); hole = has('hole', .3)
    part(p, [(p, n, hole)], layer, (0,))
    if hole: layer = r.choice(CU)
    for step in range(r.randint(1, 4)):
        for k in range(r.randint(1, 4)):
            q = snap(p[0] + r.uniform(.7, 3), p[1] + r.choice([0, 0, r.uniform(-1.2, 1.2)]))
            if has('gap', .02): p = snap(p[0] + .2, p[1])
            track(p, q, layer, n, r.choice([-1, 1]) * r.uniform(.03, .6) if has('arc', .25) else 0); p = q
            if has('via', .25):
                old = CU.index(layer); new = r.randrange(4); a, b = sorted((old, new))
                if a == b or r.random() < .5: a, b = 0, 3
                via(p, n, a, b); layer = CU[new]
        if layer not in ('F.Cu', 'B.Cu'):
            new = r.choice(['F.Cu', 'B.Cu']); via(p, n); layer = new
        if step < 3 and r.random() < .7:
            q = snap(p[0] + r.uniform(1, 2.5), p[1] + r.choice([0, r.uniform(-.8, .8)])); old, n = n, net(); hole = has('hole', .25)
            pads = [(p, old, hole), (q, n, hole)]
            if has('multi', .25): pads.append((snap((p[0] + q[0]) / 2, p[1] + 1.5), r.choice([old, n, net()]), hole))
            part(p, pads, layer); p = q
            if hole and r.random() < .5: layer = r.choice(CU)
    part(p, [(p, n, 'hole' in PARTS and layer[0] == 'I' or has('hole', .3))], layer if layer in ('F.Cu', 'B.Cu') else 'F.Cu', (0,))
    if 'stub' in PARTS:
        for k in range(r.choice([0, 1, 1, 2, 3])):
            if not runs: break
            a, b, l, m, w = r.choice(runs); t = r.choice([0, 1, r.random(), r.random()]); q = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))
            if has('off', .4):
                d = math.dist(a, b); o = r.uniform(-.55, .55) * w; q = (q[0] - o * (b[1] - a[1]) / d, q[1] + o * (b[0] - a[0]) / d)
            q = snap(*q); e = snap(q[0] + r.uniform(-1, 1), q[1] + r.choice([-1, 1]) * r.uniform(1, 3)); track(q, e, l, m)
            if has('via', .4):
                via(e, m); l = r.choice(CU); track(e, snap(e[0] + r.uniform(-1, 1), e[1] + r.uniform(-1, 1)), l, m)
            if has('loop', .1):
                z = r.choice(runs)
                if z[2] == l and z[3] == m: track(e, z[0], l, m)
            if r.random() < .3 and l in ('F.Cu', 'B.Cu'): part(e, [(e, m, False)], l)
    named = '(net_chain (name "chain%d") (members %s)%s)' % (c, ' '.join('(net "%s")' % x for x in nets), '' if 'ends' not in PARTS or has('bare', .1) else ''.join(' (terminal_pad "%s")' % i for i in ends))
    return out, nets, named

def plane(r, ident):
    """Pours on the reference layers, whose drawn outlines KiCad reads while they have no fill."""
    out = []
    for k in range(r.randint(6, 16)):
        x, y = round(r.uniform(18, 60), 3), round(r.uniform(15, 20 + 12 * CHAINS), 3); w, h = [round(r.uniform(3, 40), 3) for _ in '12']
        ring = '(xy %s) (xy %s) (xy %s) (xy %s)' % tuple(xy(p) for p in ((x, y), (x + w, y), (x + w, y + h), (x, y + h)))
        if r.random() < .4: ring = '(xy %s) (xy %s) (arc (start %s) (mid %s) (end %s)) (xy %s)' % (xy((x, y)), xy((x + w, y)), xy((x + w, y + h / 4)), xy((x + w + 2, y + h / 2)), xy((x + w, y + h * 3 / 4)), xy((x, y + h)))
        hole = ''
        if r.random() < .4: hole = '(polygon (pts %s))' % ' '.join('(xy %s)' % xy((round(x + w / 2 + w / 5 * math.cos(a), 6), round(y + h / 2 + h / 5 * math.sin(a), 6))) for a in [2 * math.pi * j / 9 for j in range(9)])
        fill = ''
        if r.random() < .3: fill = '(filled_polygon (layer "%s") (pts %s))'
        l = r.choice(['In1.Cu', 'B.Cu', 'In2.Cu'])
        if fill: fill = fill % (l, ' '.join('(xy %s)' % xy((round(x + w / 2 + w / 2 * math.cos(a), 6), round(y + h / 2 + h / 2 * math.sin(a), 6))) for a in [2 * math.pi * j / 23 for j in range(23)]))
        out.append('(zone (net "%s") (layer "%s") (uuid "%s") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts %s)) %s %s)' % (r.choice(['GND', 'GND', 'GNDA', 'VCC']), l, ident(), ring, hole, fill))
    return out

KINDS = {'length_out_of_range': 'length', 'net_chain_stub_length': 'stub', 'net_chain_stub_too_long': 'stub', 'net_chain_return_path': 'path', 'net_chain_return_path_break': 'path'}

def ours(d):
    o = subprocess.run([P, str(d / 'x.kicad_pcb'), 'rules'], capture_output=True, text=True)
    if o.returncode: raise SystemExit('ours %d %s %s' % (o.returncode, d, o.stderr[-300:]))
    rows = [l.split() for l in o.stdout.splitlines()]
    return [(KINDS[l[0]], l[-1], int(l[2]), int(l[3]), int(l[5]), l[7:-1]) for l in rows if l[0] in KINDS]

def theirs(d):
    (d / 'd.json').unlink(missing_ok=True)
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', str(d / 'd.json'), str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if not (d / 'd.json').exists(): raise SystemExit('KiCad %s %s' % (d, p.stdout + p.stderr))
    return [v for v in json.load(open(d / 'd.json'))['violations'] if v['type'] in KINDS]

def one(k):
    r = random.Random(S * 100000 + k); d = ROOT / ('%d_%d' % (S, k)); d.mkdir(parents=True, exist_ok=True)
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    parts, members, chains = [], [], ''
    for c in range(CHAINS):
        t, nets, named = chain(r, c, 20, 20 + 12 * c, ident); parts += t; members.append(nets); chains += named
    if 'plane' in PARTS: parts += plane(r, ident)
    height = r.random() < .5; timed = 'time' in PARTS and r.random() < .5
    pro = json.loads(project(r, height))
    for t in pro.get('tuning_profiles', {}).get('tuning_profiles_impedance_geometric', []): t['net_chain_bridge_prop_delay'] = r.choice([0, 4000000, 7123456])
    for p, n in zip(pro.get('net_settings', {}).get('netclass_patterns', []), ('c1*', 'c3*')): p['pattern'] = n
    # KiCad drops the delay of bridges from profiles older than version 2.
    if 'tuning_profiles' in pro: pro['tuning_profiles']['meta']['version'] = r.choice([1, 2, 2, 2])
    (d / 'x.kicad_pro').write_text(json.dumps(pro))
    (d / 'x.kicad_pcb').write_text('(kicad_pcb (version 20260531) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") %s (setup %s)\n%s\n(net_chains %s))' % (LAYERS, stackup(r), '\n'.join(parts), chains))
    unit, scale, huge = ('ps', 1e6, '(min 2100ps)') if timed else ('mm', 1e6, '(min 900mm)')
    refs = [r.choice(['', '(net "GND")', '(net "gnd*")']) for _ in range(CHAINS)]; layers = [r.choice(['In1.Cu', 'B.Cu', 'In2.Cu']) for _ in range(CHAINS)]
    rule = lambda c, a: '(rule "r%d" (condition "%s") %s)\n' % (c, ' || '.join("A.NetName == '%s'" % n for n in members[c]), a)
    (d / 'x.kicad_dru').write_text('(version 1)\n' + ''.join(rule(c, '(constraint net_chain_length %s) (constraint stub_length %s)%s' % (huge, huge, ' (constraint return_path (layer "%s") %s)' % (layers[c], refs[c]) if 'plane' in PARTS else '')) for c in range(CHAINS)))
    mine = ours(d); got = {m[1]: m[4] for m in mine if m[0] == 'length'}
    rest = [m for m in mine if m[0] != 'length']; bad = []; same = collections.Counter()
    found = theirs(d); many = collections.Counter(KINDS[v['type']] for v in found)
    # KiCad stops at 199 reports of a kind.
    rest = [m for m in rest if many[m[0]] < 199]
    for v in found:
        kind = KINDS[v['type']]
        if kind == 'length' or many[kind] >= 199: continue
        c = 'r' + re.search(r"chain 'chain(\d+)'", v['description'])[1]
        ids = [i['uuid'] for i in v['items']]; at = [round(v['pos'][a] * 1e6) for a in 'xy'] if 'pos' in v else None
        value = float(re.search(r'\(([-\d.]+)', v['description'])[1]) if kind == 'stub' else 0
        # The report names two items of a marker.
        fit = lambda m: m[:2] == (kind, c) and set(ids) <= set(m[5]) and (len(ids) >= 2 or len(set(ids)) == len(set(m[5]))) and (kind == 'path' or abs(m[4] / scale - value) < (.0051 if timed else .000051)) and (not at or abs(m[2] - at[0]) <= 1 and abs(m[3] - at[1]) <= 1)
        hit = next((m for m in rest if fit(m)), None)
        if hit: rest.remove(hit); same[kind] += 1
        else: bad.append((kind, c, 'KiCad', value, at, [i[:6] for i in ids], v['description'][:60]))
    bad += [(m[0], m[1], 'ours', m[4] / scale, m[2:4], [i[:6] for i in m[5]]) for m in rest]
    exact = lambda v: '%.6f%s' % (v / scale, unit)
    (d / 'x.kicad_dru').write_text('(version 1)\n' + ''.join(rule(int(c[1:]), '(constraint net_chain_length (min %s) (max %s))' % (exact(v), exact(v))) for c, v in got.items()))
    off = set()
    for v in theirs(d):
        c = re.search(r"rule '?(r\d+)'?.*actual ([-\d.]+)", v['description'])
        # Chains are not rounded, so KiCad finds a fraction of a nanometre over the limit.
        v = got[c[1]] / scale; places = len(c[2].partition('.')[2])
        if abs(float(c[2]) - v) < (.52e-6 if places > (2 if timed else 4) else .5000001 * 10 ** -places) and (places > (2 if timed else 4) or abs(v * 10 ** places % 1 - .5) < .02): continue
        off.add(c[1])
        bad.append(('length', c[1], 'ours', got.get(c[1], 0) / scale, 'KiCad', c[2]))
    same['length'] += len(got) - len(off); same['unmeasured'] += CHAINS - len(got)
    return k, same, sorted(bad, key=str), '%s, height %s' % (unit, height)

if __name__ == '__main__':
    tally = collections.Counter(); wrong = collections.Counter(); shown = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, same, bad, note in ex.map(one, range(N)):
            tally += same
            for b in bad:
                wrong[b[0]] += 1; shown += 1
                if shown <= int(os.environ.get('SHOW', 12)): print('board %d %s (%s)' % (k, ' '.join(map(str, b)), note))
    print('%d boards; same' % N, ', '.join('%s %d' % x for x in sorted(tally.items())), '; differ', ', '.join('%s %d' % x for x in sorted(wrong.items())) or 0)
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT, ignore_errors=True)
