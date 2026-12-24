#!/usr/bin/env python3
"""Compares track_angle, track_segment_length, hole_aspect_ratio and item_on_disabled_layer with KiCad's on random boards.
limits_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. DUMP=dir keeps the boards. Findings match by type, items
in order, the numbers in KiCad's message and the place to the nanometre."""
import collections, json, os, random, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
TYPES = ('track_angle', 'track_segment_length', 'hole_aspect_ratio', 'item_on_disabled_layer')
def board(r):
    one = r.choice; hit = lambda p: r.random() < p; n = [0]; out = []
    def U(): n[0] += 1; return '(uuid "00000000-0000-0000-0000-%012d")' % r.randrange(10**12)
    cu = one([2, 2, 4, 4, 6]); names = ['F.Cu'] + ['In%d.Cu' % i for i in range(1, cu - 1)] + (['B.Cu'] if cu > 1 else []); cu = len(names)
    ids = {'F.Cu': 0, 'B.Cu': 2}; lay = ''.join('(%d "%s" signal) ' % (ids.get(l, 2 + 2 * i), l) for i, l in enumerate(names))
    masks = one(['(1 "F.Mask" user) (3 "B.Mask" user)', '(1 "F.Mask" user) (3 "B.Mask" user)', '(1 "F.Mask" user)'])
    away = ['In%d.Cu' % i for i in range(1, 9) if 'In%d.Cu' % i not in names]
    setup = ''
    if hit(.6):
        rows = '(layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))'
        for i, l in enumerate(names):
            rows += '(layer "%s" (type "copper") (thickness %s))' % (l, one([.018, .035, .07, .1]))
            if i + 1 < cu: rows += '(layer "dielectric %d" (type "%s") (thickness %s) %s)' % (i + 1, one(['core', 'prepreg']), one([.1, .2, .51, 1.2]), one(['', 'addsublayer (thickness 0.15)']))
        setup = '(setup (stackup %s))' % (rows + '(layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))')
    for c in range(30):
        x, y = 12 * (c % 6), 12 * (c // 6); net = '(net "N%d")' % c; P1 = (x + r.randint(-20, 20) / 10, y + r.randint(-20, 20) / 10); l = one(names)
        g = one([1, 2, 4, 6])
        far = lambda q: (round(q[0] + r.uniform(-4, 4), g), round(q[1] + r.uniform(-4, 4), g))
        ends = [P1]
        for _ in range(r.randint(1, 5)):
            a = one(ends); b = far(a) if hit(.8) else one([(a[0] + 2, a[1]), (a[0], a[1] - 3), (a[0] + 1.5, a[1] + 1.5), a])
            if hit(.2) and len(ends) > 1: b = one(ends)
            if hit(.3): a, b = b, a
            w = one([.1, .2, .5]); ll = l if hit(.85) else one(names)
            if hit(.05) and away: ll = one(away)
            if hit(.85) or a == b: out.append('(segment (start %.6f %.6f) (end %.6f %.6f) (width %s) (layer "%s") %s %s)' % (*a, *b, w, ll, net, U()))
            else: out.append('(arc (start %.6f %.6f) (mid %.6f %.6f) (end %.6f %.6f) (width %s) (layer "%s") %s %s)' % (*a, (a[0] + b[0]) / 2 + (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 - (b[0] - a[0]) * .3, *b, w, ll, net, U()))
            ends += [a, b] + ([((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)] if hit(.3) else [])
        for _ in range(r.randint(0, 2)):
            p = one(ends) if hit(.6) else far(P1); q = r.sample(names, 2) if cu > 1 else ['F.Cu', 'B.Cu']; kind = one(['', '', 'blind', 'buried', 'micro'])
            if hit(.08) and away: q[one([0, 1])] = one(away)
            if not kind: q = ['F.Cu', 'B.Cu']
            out.append('(via %s (at %.6f %.6f) (size %s) (drill %s) (layers "%s" "%s") %s %s)' % (kind, *p, one([.4, .6]), one([.1, .15, .2, .3]), *q, net, U()))
        if hit(.6):
            p = one(ends) if hit(.7) else far(P1); t = one(['smd', 'thru_hole', 'thru_hole', 'np_thru_hole', 'connect'])
            dr = '' if t in ('smd', 'connect') else one(['(drill 0.3)', '(drill 0.15)', '(drill oval 0.5 0.2)', '(drill oval 0.2 0.6)'])
            if t in ('smd', 'connect'): ly = '"%s" "%s"' % ((one(['F.Cu', 'B.Cu']) if not (away and hit(.3)) else one(away)), one(['F.Mask', 'B.Mask', 'F.Paste']))
            else: ly = '"*.Cu" "*.Mask"'
            sh = one(['circle', 'rect', 'oval', 'roundrect'])
            out.append('(footprint "t:X" (layer "%s") %s (at %.6f %.6f %s) (attr smd) (pad "1" %s %s (at 0 0) (size 0.8 %s) %s %s (layers %s) %s %s))' % (one(['F.Cu', 'F.Cu', 'B.Cu']), U(), *p, one([0, 30, 90]), t, sh, .8 if sh == 'circle' else one([.8, 1.2]), dr, '(roundrect_rratio 0.25)' if sh == 'roundrect' else '', ly, net, U()))
        if hit(.3):
            ll = one(away) if away and hit(.7) else one(names); a, b = far(P1), far(P1)
            out.append(one(['(gr_line (start %.6f %.6f) (end %.6f %.6f)' % (*a, *b), '(gr_rect (start %.6f %.6f) (end %.6f %.6f)' % (*a, *b), '(gr_circle (center %.6f %.6f) (end %.6f %.6f)' % (*a, *b), '(gr_arc (start %.6f %.6f) (mid %.6f %.6f) (end %.6f %.6f)' % (*a, *far(a), *b)]) + ' (stroke (width 0.1) (type solid)) (layer "%s") %s)' % (ll, U()))
        if hit(.15) and away: out.append('(gr_text "ab" (at %.6f %.6f) (layer "%s") %s (effects (font (size 1 1) (thickness 0.15))))' % (*far(P1), one(away), U()))
        if hit(.1) and away: out.append('(zone (net "") (layer "%s") %s (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy %f %f) (xy %f %f) (xy %f %f))))' % (one(away), U(), x, y, x + 2, y, x, y + 2))
    lim = lambda: ' '.join(r.sample(['(min %s)' % one([.5, 1, 2.5, 3]), '(max %s)' % one([3.1, 4, 5.5])], r.randint(1, 2))); u = re.compile(r'(\d)\)')
    dru = '(version 1)'
    if hit(.9): dru += '(rule ang %s (constraint track_angle %s))' % (one(['', '', '(layer outer)', '(condition "A.Width > 0.15mm")', '(condition "A.Width == B.Width")']), one(['(min 90deg)', '(min 120)', '(max 150deg)', '(min 45deg) (max 135deg)', '(max 179)']))
    if hit(.9): dru += '(rule len %s (constraint track_segment_length %s))' % (one(['', '', '(layer "F.Cu")', '(condition "A.Type == \'Arc\'")']), u.sub(r'\1mm)', lim()))
    if hit(.9): dru += '(rule asp %s (constraint hole_aspect_ratio (max %s)))' % (one(['', '', "(condition \"A.Type == 'Via'\")", '(condition "A.Hole_Size_X < 0.25mm")']), one([.75, 1, 2.5, 5.125, 8]))
    if hit(.2): dru += '(rule loose (severity ignore) (condition "A.Width == 0.5mm") (constraint track_segment_length (min 0.1mm)) (constraint track_angle (min 10)))'
    return '(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness %s)) (paper "A2") (layers %s %s (25 "Edge.Cuts" user)) %s\n%s)' % (one([1.6, .8, 2.4]), lay, masks, setup, '\n'.join(out)), dru
def numbers(k, d):
    if k == 'item_on_disabled_layer': return d[d.rindex('(layer'):]
    if k == 'hole_aspect_ratio': return ' '.join(re.findall(r'[\d.]+', d))
    q = re.findall(r'[\d.]+(?:e[-+]\d+)?(?=°| mm)', d)
    return 'equal' if k == 'track_angle' and '%.3f' % float(q[0]) == '%.3f' % float(q[1]) else ' '.join(q)
LN = {0: 'F.Cu', 2: 'B.Cu', **{2 * i + 2: 'In%d.Cu' % i for i in range(1, 31)}}
def ours(k, a, l):
    if k == 'item_on_disabled_layer': return '(layer %s)' % LN[a]
    if k == 'hole_aspect_ratio': return '%.2f %.2f' % (a / 1e12, l / 1e12)
    if k == 'track_angle':
        t = lambda x: '%.3e' % x if x and '%.3f' % x == '0.000' else '%.3f' % x
        return 'equal' if t(a / 1e12) == t(l / 1e12) else t(l / 1e12) + ' ' + t(a / 1e12)
    return '%.4f %.4f' % (l / 1e6, a / 1e6)
at = lambda p: '%d,%d' % (round(p['x'] * 1e6), round(p['y'] * 1e6)) if p else ''
def run(k):
    d = '%s/%d' % (ROOT, k); os.makedirs(d, exist_ok=True); s, dru = board(random.Random(S * 100003 + k)); f = d + '/x.kicad_pcb'
    open(f, 'w').write(s); open(d + '/x.kicad_dru', 'w').write(dru); json.dump({'board': {'design_settings': {'rule_severities': {}}}, 'meta': {'version': 3}}, open(d + '/x.kicad_pro', 'w'))
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '--all-track-errors', '-o', d + '/drc.json', f], capture_output=True, text=True)
    if not os.path.exists(d + '/drc.json'): return k, None, (p.stdout + p.stderr)[-200:]
    J = json.load(open(d + '/drc.json'))['violations']; full = collections.Counter(v['type'] for v in J); skip = {t for t in full if full[t] >= 199}
    a = collections.Counter((v['type'], numbers(v['type'], v['description']), ' '.join(i['uuid'] for i in v['items']), at(v.get('pos'))) for v in J if v['type'] in TYPES and v['type'] not in skip)
    b = collections.Counter()
    for q in subprocess.run([P, f], capture_output=True, text=True).stdout.splitlines():
        q = q.split()
        if q and q[0] in TYPES and q[0] not in skip: b[q[0], ours(q[0], int(q[5]), int(q[6])), ' '.join(q[7:]), '%s,%s' % (q[2], q[3])] += 1
    return k, a, b
same = collections.Counter(); bad = 0
with ThreadPoolExecutor(int(os.environ.get('JOBS', 6))) as ex:
    for k, a, b in ex.map(run, range(N)):
        if a is None: print(k, 'KICAD', b); bad += 1; continue
        for x in (a & b).elements(): same[x[0]] += 1
        for side, c in (('kicad', a - b), ('ours', b - a)):
            for x in list(c.elements())[:6]: print(k, side, *x)
        bad += a != b
print(dict(same), 'boards that differ:', bad, 'of', N, ROOT)
