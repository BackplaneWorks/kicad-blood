#!/usr/bin/env python3
"""Compares clearance findings around chamfered pads with KiCad's: any base shape, any corners, ratios down to nothing, turned pads, pad stacks.
chamfer_oracle.py KICAD_CLI OUR_CLI [BOARDS] [SEED]"""
import collections, json, math, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
K, O = sys.argv[1:3]; N = int(sys.argv[3]) if len(sys.argv) > 3 else 6; S = int(sys.argv[4]) if len(sys.argv) > 4 else 1
ROOT = tempfile.mkdtemp()
CORNERS = ['top_left', 'top_right', 'bottom_left', 'bottom_right']
def cut(r):
    out = r.choice(['', '(roundrect_rratio %s) ' % r.choice([0, .1, .25, .5, .333])]) + r.choice(['', '(chamfer_ratio %s) ' % r.choice([0, 0, .1, .2, .3, .5])])
    return out + r.choice(['', '(chamfer %s)' % ' '.join(r.sample(CORNERS, r.randint(1, 4)))])
def board(r):
    out = []; n = 0
    def u(k): return '(uuid "00000000-0000-0000-%04x-%012x")' % (k, n)
    for n in range(1, 181):
        x, y = 8 * (n % 15) + 5, 8 * (n // 15) + 5; a = r.choice([0, 0, 90, 180, 270, 45, 30, r.uniform(0, 360)]); w, h = r.choice([1, 1.5, 2, 1.001]), r.choice([1, 1.5, .8, 1.2345])
        shape = r.choice(['roundrect'] * 6 + ['rect', 'oval', 'circle'])
        stack = '(padstack (mode front_inner_back) (layer "B.Cu" (shape %s) (size %s %s) %s))' % (r.choice(['roundrect', 'rect', 'oval']), h, w, cut(r)) if r.random() < .2 else ''
        both = bool(stack) or r.random() < .2
        pad = '(pad "1" %s %s (at 0 0 %.4f) (size %s %s) %s (layers %s) %s (net "A") %s %s)' % ('thru_hole' if both else 'smd', shape, a, w, h, '(drill 0.3)' if both else '', '"*.Cu"' if both else '"F.Cu"', cut(r), stack, u(1))
        out.append('(footprint "t:X" (layer "F.Cu") %s (at %d %d) %s)' % (u(0), x, y, pad))
        for k in range(4):
            q = math.radians(r.choice([45, 135, 225, 315, r.uniform(0, 360)]) - a); d = r.uniform(.6, 1.35); p = x + d * math.cos(q), y + d * math.sin(q); t = math.radians(r.uniform(0, 360))
            out.append('(segment (start %.6f %.6f) (end %.6f %.6f) (width 0.02) (layer "%s") (net "B") %s)' % (*p, p[0] + .05 * math.cos(t), p[1] + .05 * math.sin(t), r.choice(['F.Cu', 'B.Cu']) if both else 'F.Cu', u(2 + k)))
    return '(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))\n' + '\n'.join(out) + ')'
def run(k):
    d = '%s/%d' % (ROOT, k); os.makedirs(d); f = d + '/x.kicad_pcb'; open(f, 'w').write(board(random.Random(S * 1000 + k))); got = []
    json.dump({'board': {'design_settings': {'rules': {'min_clearance': .3}, 'rule_severities': {t: 'ignore' for t in ('track_dangling', 'invalid_outline', 'lib_footprint_issues', 'tracks_crossing', 'track_width', 'hole_clearance', 'annular_width', 'solder_mask_bridge', 'unconnected_items', 'drill_out_of_range')}}}, 'meta': {'version': 3}}, open(d + '/x.kicad_pro', 'w'))
    for e in (K, O):
        subprocess.run([e, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', d + '/o.json', f], capture_output=True)
        got.append(collections.Counter((v['type'], v['description'], v['pos']['x'], v['pos']['y'], ' '.join(sorted(i['uuid'][19:] for i in v['items']))) for v in json.load(open(d + '/o.json'))['violations'])); os.remove(d + '/o.json')
    return k, got
same = bad = 0
with ThreadPoolExecutor(3) as ex:
    for k, (a, b) in ex.map(run, range(N)):
        same += sum((a & b).values()); bad += a != b
        for side, c in (('kicad', a - b), ('ours', b - a)):
            for q in list(c.elements())[:5]: print(k, side, *q)
print('%d boards, %d findings the same, %d boards differ' % (N, same, bad), ROOT)
