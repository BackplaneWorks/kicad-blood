#!/usr/bin/env python3
"""Compares what is wrong with footprints on their own (pad stacks, type, net ties) with KiCad's on random boards.
footprint_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. DUMP=dir keeps the boards. Findings match by text, items and place."""
import collections, json, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
TYPES = ('padstack', 'padstack_invalid', 'footprint', 'footprint_type_mismatch', 'through_hole_pad_without_hole', 'shorting_items')
def board(r):
    one = r.choice; hit = lambda p: r.random() < p; n = lambda a, b: round(r.uniform(a, b), one([1, 2, 6])); out = []
    U = lambda: '(uuid "00000000-0000-0000-0000-%012x")' % r.randrange(16**12)
    st = lambda w: '(stroke (width %s) (type solid))' % w
    def pad(num, tie):
        t = one(['smd'] * 4 + ['thru_hole'] * 2 + ['np_thru_hole', 'connect', 'non_component', 'non_component']); sh = one(['circle', 'rect', 'oval', 'trapezoid', 'roundrect', 'custom'])
        w, h = n(.4, 1.5), n(.4, 1.5); h = w if sh == 'circle' else h; ex = ''
        if sh == 'trapezoid': ex = '(rect_delta %s %s)' % (one([(.2, 0), (0, .3), (2, 0), (0, -2)]))
        if sh == 'roundrect': ex = '(roundrect_rratio %s)' % one([.1, .25, .5]) + one(['', '', ' (chamfer_ratio .2) (chamfer top_left)'])
        if sh == 'custom':
            q = one(['(gr_poly (pts (xy 0 0) (xy 1 0) (xy .6 .8)) (width %s) (fill yes))' % one([0, .1]), '(gr_line (start 0 0) (end 1.2 .4) (width .2))', '(gr_circle (center .3 0) (end .8 0) (width .1) (fill yes))', '(gr_rect (start 1.5 1.5) (end 2 2) (width 0) (fill yes))', '(gr_arc (start 0 0) (mid .5 .3) (end 1 0) (width .15))'])
            ex = '(options (clearance outline) (anchor %s)) (primitives %s)' % (one(['rect', 'circle']), q + (one(['', '(gr_line (start 0 0) (end 0 .7) (width .1))'])))
        dr = ''
        if t in ('thru_hole', 'np_thru_hole') and hit(.9): dr = one(['(drill %s)' % one([.3, .5, 3, .000003]), '(drill oval .5 .3)', '(drill .3 (offset %s 0))' % one([.1, 2]), '(drill oval .000002 .3)'])
        side = one(['F', 'F', 'B'])
        if t in ('thru_hole', 'np_thru_hole'): l = one(['"*.Cu" "*.Mask"', '"*.Cu" "*.Mask"', '"In1.Cu" "F.Mask"', '"*.Mask"', '"F.Cu" "F.Mask"'])
        else: l = one(['"%s.Cu" "%s.Mask" "%s.Paste"' % ((side,) * 3), '"%s.Cu" "%s.Mask"' % (side, side), '"F.Cu" "B.Mask"', '"B.Cu" "F.Paste"', '"F.Cu" "B.Cu"', '"In1.Cu"', '"In1.Cu" "F.Mask"', '"In2.Cu"', '"F.Mask"', '"F.Paste"', '"F.Cu" "In1.Cu"', '"F.Cu" "B.Mask" "B.Paste"'])
        more = ''.join(q for q in ('(solder_mask_margin %s)' % one([.05, -.05, -.3, -.7, -2]), '(solder_paste_margin %s)' % one([-.1, -.6, -2]), '(solder_paste_margin_ratio %s)' % one([-.2, -.5, -1.5]), '(clearance %s)' % one([.1, -.1]), '(property %s)' % one(['pad_prop_bga', 'pad_prop_fiducial_glob', 'pad_prop_fiducial_loc', 'pad_prop_testpoint', 'pad_prop_heatsink', 'pad_prop_castellated', 'pad_prop_mechanical', 'pad_prop_pressfit'])) if hit(.15))
        if tie: t, l, dr, more = one([('smd', '"F.Cu" "F.Mask"', '', ''), ('smd', '"F.Cu"', '', ''), ('thru_hole', '"*.Cu" "*.Mask"', '(drill .3)', ''), ('non_component', '"F.Cu"', '', ''), ('non_component', '"In1.Cu"', '', '')])
        return '(pad "%s" %s %s (at %s %s %s) (size %s %s) %s %s (layers %s) %s (net "%s") %s)' % (num, t, sh, n(-2.5, 2.5), n(-2.5, 2.5), one([0, 0, 90, 30]), w, h, dr, ex, l, more, one('ABC'), U())
    for c in range(36):
        x, y = 12 * (c % 6) + n(0, 2), 12 * (c // 6) + n(0, 2); tie = hit(.5); body = ''; nums = ['1', '2', '3', 'A', '4 4']
        for i in range(r.randint(1, 5)): body += pad(one(nums) if hit(.2) else nums[i], tie)
        if tie:
            for _ in range(r.randint(1, 5)):
                l = one(['F.Cu', 'F.Cu', 'F.Cu', 'In1.Cu', 'B.Cu']); p = lambda: '%s %s' % (n(-2.5, 2.5), n(-2.5, 2.5))
                body += one(['(fp_line (start %s) (end %s) %s (layer "%s") %s)' % (p(), p(), st(one([.1, .3, .5])), l, U()), '(fp_circle (center %s) (end %s) %s (fill %s) (layer "%s") %s)' % (p(), p(), st(.2), one(['yes', 'no']), l, U()),
                    '(fp_poly (pts (xy %s) (xy %s) (xy %s)) %s (fill yes) (layer "%s") %s)' % (p(), p(), p(), st(one([0, .1])), l, U()), '(fp_arc (start %s) (mid %s) (end %s) %s (layer "%s") %s)' % (p(), p(), p(), st(.25), l, U()),
                    '(fp_rect (start %s) (end %s) %s (fill %s) (layer "%s") %s)' % (p(), p(), st(.15), one(['yes', 'no']), l, U()), '(fp_text user "ab" (at %s 0) (layer "%s") %s (effects (font (size 1 1) (thickness .2))))' % (p(), l, U())])
            body += '(net_tie_pad_groups %s)' % ' '.join('"%s"' % one(['1,2', '1, 2', '2,3', '1,2,3', '3,A', 'A,1', '9', '', '1,1', '4 4,2', '1,,2', '7\\\\,8']) for _ in range(r.randint(1, 3)))
        if hit(.2): body += '(stackup (layer "F.Cu") (layer "In1.Cu") (layer "In2.Cu") (layer "B.Cu"))'
        out.append('(footprint "t:X" (layer "%s.Cu") %s (at %s %s %s) (attr %s) %s)' % (one('FFB'), U(), x, y, one([0, 0, 90, 45]), one(['smd', 'through_hole', 'exclude_from_bom']), body))
    return '(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (13 "F.Paste" user) (15 "B.Paste" user) (25 "Edge.Cuts" user))\n%s)' % '\n'.join(out)
def run(k):
    d = '%s/%d' % (ROOT, k); os.makedirs(d, exist_ok=True); f = d + '/x.kicad_pcb'; open(f, 'w').write(board(random.Random(S * 100003 + k)))
    json.dump({'board': {'design_settings': {'rule_severities': {}}}, 'meta': {'version': 3}}, open(d + '/x.kicad_pro', 'w'))
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', d + '/drc.json', f], capture_output=True, text=True)
    if not os.path.exists(d + '/drc.json'): return k, None, (p.stdout + p.stderr)[-300:]
    J = json.load(open(d + '/drc.json'))['violations']; full = collections.Counter(v['type'] for v in J); skip = {t for t in full if full[t] >= 199}
    # Items that short by their nets are for mixed_oracle.py.
    a = collections.Counter((v['type'], v['description'], ' '.join(i['uuid'] for i in v['items']), '%d,%d' % (round(v['pos']['x'] * 1e6), round(v['pos']['y'] * 1e6))) for v in J if v['type'] in TYPES and v['type'] not in skip and '(nets' not in v['description'])
    b = collections.Counter()
    for l in subprocess.run([P, f], capture_output=True, text=True, env={**os.environ, 'WORDS': '1'}).stdout.splitlines():
        l, _, w = l.partition('\t'); q = l.split()
        if q and q[0] in TYPES and q[0] not in skip and not (q[0] == 'shorting_items' and not w): b[q[0], w or 'Through hole pad has no hole', ' '.join(q[7:9]), '%s,%s' % (q[2], q[3])] += 1
    return k, a, b
same = collections.Counter(); bad = 0
with ThreadPoolExecutor(int(os.environ.get('JOBS', 6))) as ex:
    for k, a, b in ex.map(run, range(N)):
        if a is None: print(k, 'KICAD', b); bad += 1; continue
        for x in (a & b).elements(): same[x[0]] += 1
        for side, c in (('kicad', a - b), ('ours', b - a)):
            for x in list(c.elements())[:8]: print(k, side, *x)
        bad += a != b
print(dict(same), 'boards that differ:', bad, 'of', N, ROOT)
