"""Compares the gaps and uncoupled lengths of differential pairs with KiCad's.

pair_oracle.py KICAD_CLI PROBE BOARDS SEED

PROBE is drc_probe.check. Pairs run side by side as straight tracks and arcs that are not quite parallel or concentric, cut in
different places and drawn either way round, with vias, pads and foreign copper between them. Every coupled piece breaks a gap
limit, so both must report the same pieces with the same gap to the nanometre, and the same uncoupled length for every pair.
PARTS=kinds limits what the pairs have, DUMP=dir keeps the boards, SHOW=n sets how many differences to print.
"""
import collections, json, math, os, random, re, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
ROOT = Path(os.environ.get('DUMP') or tempfile.mkdtemp())
PARTS = os.environ.get('PARTS', 'line,arc,skew,via,pad,between,layer,rules,tuned').split(',')
CU = ['F.Cu', 'B.Cu']; PAIRS = 24; RUNS = 12; HEAP = {**os.environ, 'GLIBC_TUNABLES': 'glibc.malloc.tcache_count=0:glibc.malloc.mxfast=0', 'MALLOC_ARENA_MAX': '1'}
LAYERS = '(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))'
num = lambda v: ('%.6f' % v).rstrip('0').rstrip('.')
xy = lambda p: '%s %s' % (num(p[0]), num(p[1]))

def pair(r, k, x0, y0, ident):
    out = []; uid = lambda: '(uuid "%s")' % ident(); nets = 'D%d_P' % k, 'D%d_N' % k; has = lambda kind, p: kind in PARTS and r.random() < p
    layer = r.choice(CU); w = r.choice([.1, .15, .2, .25])
    def track(a, b, net, m=None, layer=layer):
        if r.random() < .5: a, b = b, a
        kind = '(arc (start %s) (mid %s) (end %s)' % (xy(a), xy(m), xy(b)) if m else '(segment (start %s) (end %s)' % (xy(a), xy(b))
        out.append('%s (width %s) (layer "%s") (net "%s") %s)' % (kind, num(w if not has('skew', .2) else w + .05), layer, net, uid()))
    def cuts(n): return [0] + sorted(r.uniform(.1, .9) for _ in range(n)) + [1]
    p = (x0, y0); a = r.choice([0, 45, 90, 30, r.uniform(0, 360)])
    for step in range(r.randint(1, 4)):
        gap = r.uniform(.05, .6) + w; u = (math.cos(math.radians(a)), math.sin(math.radians(a))); n = (-u[1], u[0])
        if has('arc', .5) or 'line' not in PARTS:
            radius = r.uniform(.6, 5); turn = r.choice([-1, 1]) * r.uniform(15, 200); side = 1 if turn > 0 else -1
            c = (p[0] + n[0] * radius * side, p[1] + n[1] * radius * side); at = math.degrees(math.atan2(p[1] - c[1], p[0] - c[0]))
            for j, net in enumerate(nets):
                q = radius + (gap * r.choice([-1, 1]) if j else 0)
                if q < .2: q = radius + gap
                m = c
                if j and has('skew', .4): m = (c[0] + r.uniform(-.12, .12), c[1] + r.uniform(-.12, .12)); q += r.uniform(-.02, .02)
                on = lambda t: (m[0] + q * math.cos(math.radians(t)), m[1] + q * math.sin(math.radians(t)))
                f = at + (r.uniform(-20, 20) if has('skew', .5) else 0); z = turn * (r.uniform(.6, 1.1) if has('skew', .5) else 1); ts = cuts(r.choice([0, 0, 1, 2]))
                for s, e in zip(ts, ts[1:]): track(on(f + z * s), on(f + z * e), net, on(f + z * (s + e) / 2))
            p = (c[0] + radius * math.cos(math.radians(at + turn)), c[1] + radius * math.sin(math.radians(at + turn))); a += turn
        else:
            d = r.uniform(.3, 6)
            for j, net in enumerate(nets):
                o = gap * j; s0, s1 = (r.uniform(-.5, .5), d + r.uniform(-.5, .5)) if j else (0, d)
                on = lambda t: (p[0] + u[0] * (s0 + t * (s1 - s0)) + n[0] * o, p[1] + u[1] * (s0 + t * (s1 - s0)) + n[1] * o); ts = cuts(r.choice([0, 0, 1, 2]))
                pts = [on(t) for t in ts]
                if j and has('skew', .4): pts[-1] = (pts[-1][0] + r.choice([1e-6, 2e-6, 1e-5, .01]) * r.choice([-1, 1]), pts[-1][1])
                for s, e in zip(pts, pts[1:]): track(s, e, net)
            if has('via', .3): out.append('(via (at %s) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "%s") %s)' % (xy((p[0] + u[0] * d, p[1] + u[1] * d)), nets[0], uid()))
            if has('pad', .3):
                q = (p[0] + u[0] * d + n[0] * gap * .5, p[1] + u[1] * d + n[1] * gap * .5)
                out.append('(footprint "x" (layer "%s") %s (at %s) (pad "1" smd %s (at 0 0 %s) (size %s %s) (layers "%s") (net "%s") %s))' % (layer, uid(), xy(q), r.choice(['rect', 'oval', 'circle']), r.choice([0, 45]), num(r.uniform(.3, 1)), num(r.uniform(.3, 1)), layer, r.choice(nets), uid()))
            if has('between', .3):
                t = r.uniform(.1, .9) * d; q = (p[0] + u[0] * t + n[0] * gap / 2, p[1] + u[1] * t + n[1] * gap / 2); e = (q[0] + r.uniform(-.5, .5), q[1] + r.uniform(-.5, .5))
                track(q, e, 'Z', layer=r.choice(CU) if has('layer', .5) else layer)
            p = (p[0] + u[0] * d, p[1] + u[1] * d); a += r.choice([0, 45, -45, r.uniform(-90, 90)])
    return out

KINDS = {'diff_pair_gap_out_of_range': 'gap', 'diff_pair_uncoupled_length_too_long': 'uncoupled'}

def one(k):
    r = random.Random(S * 100000 + k); d = ROOT / ('%d_%d' % (S, k)); d.mkdir(parents=True, exist_ok=True)
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4)); parts = []
    for n in range(PAIRS): parts += pair(r, n, 30 + 40 * (n % 6), 30 + 40 * (n // 6), ident)
    if 'tuned' in PARTS and k % 4 == 2:
        # A pattern takes its members to its own layer.
        for layer in CU:
            ids = [m for p in parts if p[0] == '(' and p[1] in 'sa' and '"%s"' % layer in p for m in re.findall(r'\(net "D\d+_[PN]"\) \(uuid "([^"]+)', p) if r.random() < .15]
            if ids: parts.append('(generated (uuid "%s") (type tuning_pattern) (name "t") (layer "%s") (members %s))' % (ident(), layer, ' '.join('"%s"' % i for i in ids)))
    (d / 'x.kicad_pcb').write_text('(kicad_pcb (version 20260513) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") %s (setup)\n%s)' % (LAYERS, '\n'.join(parts)))
    (d / 'x.kicad_pro').write_text('{}')
    # Half of the boards join the pieces that are too far apart, half those that are too near.
    limit = r.choice(['(min 5mm)', '(max 0.001mm)', '(min 0.2mm) (max 0.4mm)'])
    if 'rules' in PARTS and k % 3 == 1:
        # Rules that split a pair, by width, layer or kind, in names whose order differs from that of the rules.
        wide = lambda: r.choice(['A.Width > 0.15mm', "A.Layer == 'F.Cu'", "A.Type == 'Track (arc)'", "A.inDiffPair('/D1*') || A.inDiffPair('D2')"])
        each = ''.join('(rule "%s" (condition "%s") (constraint diff_pair_gap %s))\n' % (n, wide(), r.choice(['(min 5mm)', '(max 0.001mm)', '(min 0.3mm)'])) for n in r.sample('pqr', 2))
        each += ''.join('(rule "%s" (condition "%s") (constraint diff_pair_uncoupled (max %s)))\n' % (n, wide(), r.choice(['0mm', '3mm'])) for n in r.sample('uvw', 2))
        (d / 'x.kicad_dru').write_text('(version 1)\n' + each); limit = each.replace('\n', ' ')
    else: (d / 'x.kicad_dru').write_text('(version 1)\n(rule "g" (condition "A.inDiffPair(\'*\')") (constraint diff_pair_gap %s) (constraint diff_pair_uncoupled (max 0mm)))\n' % limit)
    o = subprocess.run([P, str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if o.returncode: raise SystemExit('ours %d %s %s' % (o.returncode, d, o.stderr[-300:]))
    mine = [(KINDS[l[0]], tuple(l[7:9]), int(l[5]), int(l[2]), int(l[3])) for l in map(str.split, o.stdout.splitlines()) if l[0] in KINDS]
    drawn = dict(reversed(m) for m in re.findall(r'\(net "([^"]+)"\) \(uuid "([^"]+)', '\n'.join(parts)))
    same, bad = compare(mine, kicad(d))
    # Whether two arcs touch can depend on the one KiCad starts from. It starts from the earlier one always, and from the later
    # one if that lies higher in memory, so its answer follows the heap, and copper moves to another net with it. HEAP hands out
    # memory in rising order. Threads can still race; only a pair on which KiCad's own runs disagree, one of them with ours, is
    # set apart.
    whose = lambda b: drawn.get(b[5], '').split('_')[0]; left = {whose(b) for b in bad}; varies = set()
    for _ in range(RUNS):
        if not left - varies: break
        varies |= left - {whose(b) for b in compare(mine, kicad(d))[1]}
    return k, same, [(('varies ' if whose(b) in varies else '') + b[0], *b[1:]) for b in bad], limit

def kicad(d):
    (d / 'd.json').unlink(missing_ok=True)
    subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', str(d / 'd.json'), str(d / 'x.kicad_pcb')], capture_output=True, text=True, env=HEAP)
    out = []
    for v in json.load(open(d / 'd.json'))['violations']:
        if v['type'] not in KINDS: continue
        value = float(re.search(r'actual (-?[\d.]+(?:e[-+]\d+)?)', v['description'])[1])
        out.append((KINDS[v['type']], tuple(i['uuid'] for i in v['items'][:2]), value, *[round(v['pos'][a] * 1e6) for a in 'xy']))
    return out

def compare(mine, theirs):
    full = {t for t in KINDS.values() if sum(q[0] == t for q in theirs) >= 199}
    same = collections.Counter(); bad = []; rest = [m for m in mine if m[0] not in full]
    for t in theirs:
        if t[0] in full: continue
        near = [m for m in rest if m[:2] == t[:2] and abs(m[2] / 1e6 - t[2]) < .00005001]
        hit = next((m for m in near if max(abs(m[3] - t[3]), abs(m[4] - t[4])) <= 1), None) or next(iter(near), None)
        if hit: rest.remove(hit)
        if hit and max(abs(hit[3] - t[3]), abs(hit[4] - t[4])) <= 1: same[t[0]] += 1
        else: bad.append(('place' if hit else 'KiCad', t[0], t[2], t[3:], [i[:6] for i in t[1]], t[1][0]))
    return same, bad + [('ours', m[0], m[2] / 1e6, m[3:], [i[:6] for i in m[1]], m[1][0]) for m in rest]

if __name__ == '__main__':
    tally = collections.Counter(); wrong = collections.Counter(); shown = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, same, bad, note in ex.map(one, map(int, os.environ["ONLY"].split(",")) if "ONLY" in os.environ else range(N)):
            tally += same
            for b in sorted(bad, key=lambda b: (b[4], b[0])):
                wrong[b[1] + ' ' + b[0]] += 1; shown += not b[0].startswith('varies')
                if not b[0].startswith('varies') and shown <= int(os.environ.get('SHOW', 12)): print('board %d %s %s' % (k, ' '.join(map(str, b[:5])), note))
    print('%d boards; same' % N, ', '.join('%s %d' % x for x in sorted(tally.items())), '; differ', ', '.join('%s %d' % x for x in sorted(wrong.items())) or 0)
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT, ignore_errors=True)
