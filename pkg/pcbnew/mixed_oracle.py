#!/usr/bin/env python3
"""Compares every DRC finding with KiCad's on random boards that crowd all kinds of items together.
mixed_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. DUMP=dir keeps the boards, SHOW=n limits the rows printed.
WITHOUT=pad,track,via,zone,shape,text,cut,flip,rule leaves those things out. Findings match by type, severity, items, place to the
nanometre and distance. A type at KiCad's limit of reports is left out on that board.
IGNORE=0.3 switches that share of the checks off in every project. MASKS=1 adds rules that set the solder mask expansion.
FIELDS=1 gives the footprints fields on all kinds of layers, half of them hidden, and hides some of their text."""
import collections, json, math, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
OFF = set(os.environ.get('WITHOUT', '').split(',')); SHOW = int(os.environ.get('SHOW', 12))
LAYERS = '(0 "F.Cu" signal) (2 "B.Cu" signal) (9 "F.Adhes" user) (13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (27 "Margin" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user)'
KINDS = """annular_width clearance copper_edge_clearance copper_outside_board courtyards_overlap creepage drill_out_of_range hole_clearance hole_to_hole
holes_co_located invalid_outline items_not_allowed malformed_courtyard missing_courtyard npth_inside_courtyard padstack padstack_invalid pth_inside_courtyard shorting_items
silk_edge_clearance silk_over_copper silk_overlap solder_mask_bridge text_height text_thickness track_dangling tracks_crossing track_width unconnected_items via_dangling
starved_thermal copper_sliver connection_width isolated_copper zones_intersect via_diameter text_on_edge_cuts""".split()
def quiet(pro, r):
    share = float(os.environ.get('IGNORE', 0))
    if not share: return pro
    p = json.loads(pro); p['board']['design_settings']['rule_severities'].update({k: 'ignore' for k in KINDS if r.random() < share}); return json.dumps(p)
def masks(r, dru):
    if not os.environ.get('MASKS'): return dru
    one = r.choice; when = lambda: one(['', '', ' (condition "%s")' % one(["A.Type == 'Pad'", "A.Type == 'Via'", "A.Type == 'Footprint'", "A.NetName == 'A'", "A.Type == 'Track' || A.Type == 'Graphic'", "A.Reference == 'X*'", "A.Pad_Type == 'SMD'", "L.Layer == 'F.Mask'", "A.insideCourtyard('*')"])])
    return (dru or '(version 1)') + ''.join('(rule m%d%s%s (constraint solder_mask_expansion (%s %smm)))' % (i, one(['', '', '', ' (layer "F.Mask")', ' (layer "B.Mask")', ' (layer "F.Cu")', ' (layer "*.Mask")']), when(), one(['opt', 'opt', 'opt', 'opt', 'min']), one([-.1, -.03, 0, .05, .1, .2])) for i in range(r.randint(1, 3)))
def fields(r, side):
    if not os.environ.get('FIELDS'): return '', {}
    one = r.choice; ids = {}; out = []
    for name in ['Reference', 'Value', 'Extra', 'More'][:r.randint(1, 4)]:
        u = str(uuid.UUID(int=r.getrandbits(128), version=4)); l = one([side + '.SilkS', side + '.Cu', side + '.Mask', side + '.Mask', side + '.Fab', 'F.Mask', 'B.Cu']); hide = r.random() < .5; ids[u] = ('hidden ' if hide else '') + 'field ' + l
        a, b = round(r.uniform(.6, 1.6), 2), round(r.uniform(.6, 1.6), 2); form = '%s "%s"' % ('property', name) if hide or r.random() < .6 else 'fp_text user'
        out.append('(%s "%s" (at %.3f %.3f %s) (layer "%s"%s) %s (uuid "%s") (effects (font (size %s %s) (thickness %s))))' % (form, one(['R12', 'ab', '10k', 'I I']), r.uniform(-2.5, 2.5), r.uniform(-2.5, 2.5), one([0, 0, 90, 30, 180]), l, one(['', '', ' knockout']), '(hide yes)' if hide else '', u, a, b, one([.08, .15, .25])))
    return ''.join(out), ids
def board(r):
    ids = {}; out = []; one = r.choice; hit = lambda p: r.random() < p
    def U(k): u = str(uuid.UUID(int=r.getrandbits(128), version=4)); ids[u] = k; return '(uuid "%s")' % u
    n = lambda a, b: round(r.uniform(a, b), one([1, 2, 3, 6])); deg = lambda: one([0, 0, 0, 90, 180, 270, 45, 30, n(-180, 180)])
    net = lambda: '(net "%s")' % one(['A', 'B', 'C', '/x/D']); pen = lambda *a: '(stroke (width %s) (type %s))' % (one(a or [.05, .1, .1, .15, .3]), one(['solid', 'solid', 'default', 'dash']))
    def fx(): return '(effects (font (size %s %s) (thickness %s)%s) %s)' % (n(.6, 1.6), n(.6, 1.6), one([.08, .1, .15, .3]), one(['', '', ' (bold yes)', ' (italic yes)']), one(['', '', '(justify left)', '(justify right top)', '(justify bottom)', '(justify mirror)']))
    def shape(pre, x, y, l, extra='', cutting=False):
        p = lambda a=2.2: '%.6f %.6f' % (x + r.uniform(-a, a), y + r.uniform(-a, a)); k = one(['line', 'line', 'rect', 'round', 'circle', 'arc', 'poly', 'curve', 'bent']) if not cutting else one(['rect', 'round', 'circle', 'poly', 'bent', 'slot'])
        fill = '(fill %s)' % (one(['yes', 'no', 'no']) if not cutting else 'no'); st = pen(.05) if cutting else pen(0, .05, .1, .2) if 'yes' in fill else pen(); tail = lambda f=fill: '%s %s (layer "%s") %s %s)' % (st, f, l, extra, U(pre + k + ' ' + l)); w, h, a = n(.4, 2), n(.4, 2), r.uniform(0, 6.28)
        q = lambda t, d=1: '%.6f %.6f' % (x + w * d * math.cos(a + t), y + h * d * math.sin(a + t))
        if k == 'slot':
            e = lambda c, d: '%.6f %.6f' % (x + c, y + d); u = lambda: '(stroke (width 0.05) (type solid)) (layer "%s") %s)' % (l, U(pre + 'slot'))
            return '(%sline (start %s) (end %s) %s(%sarc (start %s) (mid %s) (end %s) %s(%sline (start %s) (end %s) %s(%sarc (start %s) (mid %s) (end %s) %s' % (pre, e(-w, -h), e(w, -h), u(), pre, e(w, -h), e(w + h, 0), e(w, h), u(), pre, e(w, h), e(-w, h), u(), pre, e(-w, h), e(-w - h, 0), e(-w, -h), u())
        if k == 'line': return '(%sline (start %s) (end %s) %s' % (pre, p(), p(), tail(''))
        if k == 'rect': return '(%srect (start %.6f %.6f) (end %.6f %.6f) %s' % (pre, x - w, y - h, x + w, y + h, tail())
        if k == 'round': return '(%srect (start %.6f %.6f) (end %.6f %.6f) (radius %s) %s' % (pre, x - w, y - h, x + w, y + h, one([.1, .3, round(min(w, h), 6), round(min(w, h) * .7, 6)]), tail())
        if k == 'circle': return '(%scircle (center %.6f %.6f) (end %.6f %.6f) %s' % (pre, x, y, x + w * math.cos(a), y + w * math.sin(a), tail())
        if k == 'arc': return '(%sarc (start %s) (mid %s) (end %s) %s' % (pre, q(0), q(1), q(one([2, 3, 5])), tail(''))
        if k == 'poly': return '(%spoly (pts %s) %s' % (pre, ''.join('(xy %s)' % q(t * 6.28 / 5, r.uniform(.5, 1)) for t in range(5)), tail())
        if k == 'bent': return '(%spoly (pts (xy %s) (arc (start %s) (mid %s) (end %s)) (xy %s)) %s' % (pre, q(0), q(1.2), q(1.9, one([.8, 1.2])), q(2.6), q(4.5), tail())
        return '(%scurve (pts %s) %s' % (pre, ''.join('(xy %s)' % p() for _ in range(4)), tail(''))
    def text(pre, x, y, l, extra=''):
        ko = ' knockout' if hit(.2) else ''
        if hit(.25): return '(%stext_box "%s" (start %.3f %.3f) (end %.3f %.3f) (margins 0.2 0.2 0.2 0.2) (angle %s) (layer "%s") %s %s (border %s) %s)' % (pre, one(['ab', 'Hi 12']), x - n(.5, 2), y - n(.5, 1), x + n(.5, 2), y + n(.5, 1), one([0, 0, 90]), l, U(pre + 'box ' + l), fx(), one(['yes', 'no']), pen())
        return '(%stext %s"%s" (at %.3f %.3f %s) (layer "%s"%s) %s %s)' % (pre, 'user ' if pre == 'fp_' else '', one(['ab', 'R12', 'I I', 'X_y', 'a-b']), x, y, deg(), l, ko, U(pre + 'text ' + l), fx())
    def pad(i, side):
        f = one(['circle', 'rect', 'oval', 'trapezoid', 'roundrect', 'chamfer', 'custom']); w, h = n(.4, 2), n(.4, 2); h = w if f == 'circle' else h; t = one(['smd', 'smd', 'thru_hole', 'np_thru_hole' if f in ('circle', 'oval') else 'thru_hole']); ex = dr = ''
        if f == 'trapezoid': ex = '(rect_delta %s 0)' % round(h * .3, 3)
        if f == 'roundrect': ex = '(roundrect_rratio %s)' % n(.05, .5)
        if f == 'chamfer': ex = '(roundrect_rratio %s) (chamfer_ratio %s) (chamfer %s)' % (one([0, .1, .25]), n(.1, .45), ' '.join(r.sample(['top_left', 'top_right', 'bottom_left', 'bottom_right'], r.randint(1, 4))))
        if f == 'custom': ex = '(options (clearance outline) (anchor %s)) (primitives (gr_poly (pts (xy 0 0) (xy %s 0) (xy 0.6 %s) (xy -0.4 0.7)) (width %s) (fill yes)))' % (one(['rect', 'circle']), n(.5, 1.5), n(.5, 1.5), one([0, .1]))
        if t != 'smd': dr = one(['(drill %s)' % round(min(w, h) * .5, 3), '(drill oval %s %s)' % (round(w * .6, 3), round(h * .4, 3))])
        if t == 'smd': l = one(['"%s.Cu" "%s.Mask"', '"%s.Cu" "%s.Mask"', '"%s.Cu" "%s.Mask" "%s.Paste"', '"%s.Cu"', '"%s.Mask"']); l = l % ((side,) * l.count('%s'))
        else: l = one(['"*.Cu" "*.Mask"', '"*.Cu" "*.Mask"', '"*.Cu"', '"*.Cu" "*.Mask" "F.SilkS"'])
        more = one(['', '', '', '(solder_mask_margin %s)' % one([-.05, .05, .1]), '(clearance 0.3)', '(solder_paste_margin -0.05)'])
        return '(pad "%s" %s %s (at %s %s %s) (size %s %s) %s %s (layers %s) %s %s %s)' % ('' if t == 'np_thru_hole' else i, t, 'roundrect' if f == 'chamfer' else f, n(-2.2, 2.2), n(-2.2, 2.2), deg(), w, h, dr, ex, l, '' if t == 'np_thru_hole' or l == '"%s.Mask"' % side else net(), more, U('pad ' + f + ' ' + t))
    L = ['F.Cu', 'B.Cu', 'F.SilkS', 'F.SilkS', 'F.SilkS', 'B.SilkS', 'F.Mask', 'F.Fab', 'F.CrtYd', 'F.Paste', 'Margin']; C = 11
    out.append('(gr_rect (start -5 -5) (end %d %d) %s (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts") %s)' % (5 * C - 5, 4 * C - 5, one(['', '(radius 3)']), U('edge')))
    for q in range(20):
        cx, cy = C * (q % 5), C * (q // 5); near = lambda d=3: (cx + r.uniform(-d, d), cy + r.uniform(-d, d)); pt = lambda d=4: '%.6f %.6f' % near(d)
        if 'cut' not in OFF and hit(.5): out.append(shape('gr_', cx, cy, 'Edge.Cuts', cutting=True))
        for _ in range(r.randint(1, 2)):
            side = 'B' if hit(.25) and 'flip' not in OFF else 'F'; x, y = near(2); body = ''
            if 'pad' not in OFF: body += ''.join(pad(i + 1, side) for i in range(r.randint(1, 3)))
            if 'shape' not in OFF: body += ''.join(shape('fp_', r.uniform(-2, 2), r.uniform(-2, 2), side + one(['.SilkS', '.SilkS', '.Cu', '.CrtYd', '.Fab', '.Mask'])) for _ in range(r.randint(0, 3)))
            if 'text' not in OFF and hit(.6): body += text('fp_', r.uniform(-2, 2), r.uniform(-2, 2), side + one(['.SilkS', '.SilkS', '.Cu', '.Fab']))
            more, named = fields(random.Random(str(x) + side), side); body = more + body; ids.update(named)
            out.append('(footprint "t:X" (layer "%s.Cu") %s (transform (translate %.3f %.3f) (rotate %s) (scale 1 1)) (attr %s) %s)' % (side, U('footprint'), x, y, deg(), one(['smd', 'through_hole', 'smd allow_soldermask_bridges', 'smd board_only allow_missing_courtyard']), body))
        for _ in range(r.randint(0, 3) if 'track' not in OFF else 0):
            a, b = near(4), near(4); m = ((a[0] + b[0]) / 2 - (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 + (b[0] - a[0]) * .3); w = one([.1, .15, .2, .25, .4])
            out.append(('(segment (start %.6f %.6f) (end %.6f %.6f)' % (*a, *b) if hit(.6) else '(arc (start %.6f %.6f) (mid %.6f %.6f) (end %.6f %.6f)' % (*a, *m, *b)) + ' (width %s) (layer "%s") %s %s)' % (w, one(['F.Cu', 'F.Cu', 'B.Cu']), net(), U('track')))
        if 'via' not in OFF and hit(.6): out.append('(via (at %s) (size %s) (drill %s) (layers "F.Cu" "B.Cu") %s %s %s)' % (pt(), one([.5, .6, .8]), one([.2, .3, .4]), one(['', '(tenting (front no) (back no))', '(tenting (front yes) (back no))']), net(), U('via')))
        for _ in range(r.randint(1, 4) if 'shape' not in OFF else 0): l = one(L); out.append(shape('gr_', *near(), l, net() if l.endswith('Cu') and hit(.6) else ''))
        if 'text' not in OFF and hit(.7): out.append(text('gr_', *near(), one(L[:-3])))
        if 'zone' not in OFF and hit(.2): out.append('(zone (layers "F.Cu" "B.Cu") %s (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout (tracks %s) (vias %s) (pads %s) (copperpour allowed) (footprints %s)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts %s)))' % (U('rule area'), *(one(['allowed', 'not_allowed']) for _ in range(4)), ''.join('(xy %.3f %.3f)' % (cx + n(.5, 3) * math.cos(t), cy + n(.5, 3) * math.sin(t)) for t in (0, 1.4, 3, 4.5))))
    rules = {'min_silk_clearance': one([0, .05, .1, .2]), 'min_clearance': one([0, .1, .2]), 'min_copper_edge_clearance': one([0, .1, .3]), 'min_hole_clearance': one([0, .2]), 'min_hole_to_hole': .25, 'min_text_height': .8, one(['min_text_thickness', 'min_silk_line_width']): one([.1, .1, 40]), 'min_track_width': .15, 'min_through_hole_diameter': .3, 'min_via_annular_width': .1, 'solder_mask_to_copper_clearance': one([0, .05])}
    setup = '(setup (pad_to_mask_clearance %s) (solder_mask_min_width %s) (allow_soldermask_bridges_in_footprints %s))' % (one([0, .05, -.03]), one([0, 0, .1, .25]), one(['yes', 'no']))
    dru = '' if 'rule' in OFF else one(['', '(rule a (constraint silk_clearance (min 0.15mm)) (condition "A.Type == \'Text\'"))', '(rule b (constraint clearance (min 0.35mm)) (condition "A.NetName == \'A\'"))', '(rule c (constraint physical_clearance (min 0.2mm)) (layer "F.Cu"))', '(rule d (constraint courtyard_clearance (min 0.5mm)))', '(rule e (constraint edge_clearance (min 0.5mm)) (condition "A.Type == \'Pad\'"))'])
    pro = {'board': {'design_settings': {'rules': rules, 'meta': {'version': one([2, 3, 4])}, 'rule_severities': {t: 'warning' for t in ('courtyards_overlap', 'missing_courtyard', 'malformed_courtyard', 'pth_inside_courtyard', 'npth_inside_courtyard', 'track_dangling', 'via_dangling')}}}, 'net_settings': {'classes': [{'name': 'Default', 'clearance': one([.1, .2]), 'track_width': .2, 'via_diameter': .6, 'via_drill': .3, 'priority': 2147483647}], 'meta': {'version': 5}}}
    return ids, '(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers %s) %s\n%s)' % (LAYERS, setup, '\n'.join(out)), json.dumps(pro), '(version 1)' + dru if dru else ''
def one(k):
    d = '%s/%d_%d' % (ROOT, S, k); os.makedirs(d, exist_ok=True); f = d + '/x.kicad_pcb'; ids, text, pro, dru = board(random.Random(S * 100003 + k)); pro = quiet(pro, random.Random(S * 7919 + k)); dru = masks(random.Random(S * 7907 + k), dru); open(f, 'w').write(text); open(d + '/x.kicad_pro', 'w').write(pro)
    if dru: open(d + '/x.kicad_dru', 'w').write(dru)
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '--all-track-errors', '-o', d + '/drc.json', f], capture_output=True, text=True)
    if not os.path.exists(d + '/drc.json'): return k, None, None, (p.stdout + p.stderr)[-300:], ids
    a = collections.Counter(); b = collections.Counter(); j = json.load(open(d + '/drc.json')); full = collections.Counter(v['type'] for v in j['violations'])
    for v in j['violations']:
        m = re.search(r'actual (-?[\d.]+(?:e[-+]?\d+)?) mm', v['description']); q = v.get('pos') or v['items'][0]['pos']
        a[v['type'], v['severity'], tuple(sorted(i['uuid'] for i in v['items'])), round(q['x'] * 1e6), round(q['y'] * 1e6), round(float(m[1]) * 1e4) if m else None] += 1
    o = subprocess.run([P, f], capture_output=True, text=True)
    if o.returncode: return k, None, None, o.stderr[-300:], ids
    know = {(q[0], q[2]): q[5] is not None for q in a}
    for l in o.stdout.split('\n'):
        q = l.split(' ')  # KiCad's report names no more than two items
        if len(q) < 7 or q[0] in ('unconnected_items', 'time') or q[1] not in ('error', 'warning', 'exclusion'): continue
        u = tuple(sorted([x for x in q[7:] if len(x) == 36][:2])); b[q[0], q[1], u, int(q[2]), int(q[3]), round(int(q[5]) / 100) if know.get((q[0], u), int(q[5]) >= 0 and int(q[6]) > 0) else None] += 1
    return k, a, b, {t for t, c in full.items() if c >= (499 if t == 'clearance' else 199)}, ids
if __name__ == '__main__':
    bad = same = 0; kinds = collections.Counter(); shown = collections.Counter(); sides = collections.Counter()
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, a, b, full, ids in ex.map(one, range(N)):
            if a is None: print(k, 'unread', full); bad += 1; continue
            # Distances are rounded to 0.1 um on both sides, and a half may go either way.
            miss = a - b; more = b - a
            for q in list(miss):
                for z in (-1, 1):
                    if q[5] is not None and more[(*q[:5], q[5] + z)]: del more[(*q[:5], q[5] + z)]; del miss[q]; break
            miss = [q for q in miss if q[0] not in full]; more = [q for q in more if q[0] not in full]; same += sum((a & b).values()); bad += bool(miss or more)
            for w, l in (('kicad', miss), ('ours', more)):
                for q in l:
                    kinds[q[0], 1] += 1; sides[q[0], w] += 1; shown[q[0]] += 1
                    if shown[q[0]] <= SHOW: print(k, w, q[0], q[1], q[3:], [ids.get(u, '?') + ' ' + u[:8] for u in q[2]])
    print(N, 'boards', same, 'findings the same;', bad, 'boards differ')
    for t, c in kinds.most_common(): print('  %-28s kicad %d ours %d' % (t[0], sides[t[0], 'kicad'], sides[t[0], 'ours'])) if t[1] else 0
