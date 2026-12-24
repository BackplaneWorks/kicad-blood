#!/usr/bin/env python3
"""Compare pcbnew.flex_drc with RunRigidFlexDrc of the fork's live api-server, on littered copies of its demo boards.
flex_drc_oracle.py PROBE FORK KICAD_CLI [BOARDS] [SEED]. Works on copies in a temporary directory."""
import collections, copy, json, os, random, re, shutil, subprocess, sys, uuid
from pathlib import Path
probe, fork, cli = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
boards = int(sys.argv[4]) if len(sys.argv) > 4 else 9
rnd = random.Random(int(sys.argv[5]) if len(sys.argv) > 5 else 1)
sys.path.insert(0, str(fork / 'scripts'))
from backplane_ipc_test_support import IpcSession
demo = fork / 'demos/backplane-structure'
NAMES = ['reinforced-flex', 'rigid-flex-bridge', 'two-bend-u-fold']
PER = 30    # constructions per board
new = lambda: str(uuid.UUID(int=rnd.getrandbits(128), version=4))


def litter(text, box, layers):
    x0, y0, x1, y1 = [v / 1e6 for v in box]
    grid = rnd.choice([.5, .25, 1])
    snap = lambda v: round(round(v / grid) * grid, 6) if rnd.random() < .7 else round(v, 6)
    px, py = lambda: snap(rnd.uniform(x0 - 1, x1 + 1)), lambda: snap(rnd.uniform(y0 - 1, y1 + 1))
    net = lambda: rnd.choice(['A', 'B'])
    lay = lambda: rnd.choice(layers)
    out, ends = [], []
    drops = lambda: rnd.choice(['', '', '(teardrops (best_length_ratio 0.5) (max_length 1) (best_width_ratio 1) (max_width 2) (curved_edges no) (filter_ratio 0.9) (enabled yes) (allow_two_segments yes) (prefer_zone_connections yes))'])
    for i in range(rnd.randrange(4, 12)):
        x, y = px(), py()
        span = rnd.choice([('F.Cu', 'B.Cu')] * 3 + [tuple(layers[:2])])
        kind = '' if span == ('F.Cu', 'B.Cu') else 'blind '
        n = net()
        out.append('(via %s(at %s %s) (size %s) (drill 0.3) (layers "%s" "%s") %s (net "%s") (uuid "%s"))' % (kind, x, y, rnd.choice([.6, .8, 1]), *span, drops(), n, new()))
        ends.append((x, y, n))
    for i in range(rnd.randrange(3, 8)):
        x, y, a = px(), py(), rnd.choice([0, 0, 90, 45, 30, 180])
        back = rnd.random() < .3
        side = 'B' if back else 'F'
        pads = []
        for k in range(rnd.randrange(1, 5)):
            shape = rnd.choice(['circle', 'oval', 'rect', 'roundrect'])
            w = rnd.choice([.5, 1, 1.6]); h = w if shape == 'circle' else rnd.choice([.6, 1, 2])
            t = rnd.choice(['smd', 'smd', 'thru_hole', 'np_thru_hole'])
            dx, dy = (k % 2) * 3, (k // 2) * 3
            ls = '"%s.Cu" "%s.Mask" "%s.Paste"' % (side, side, side) if t == 'smd' else '"*.Cu" "*.Mask"'
            n = net()
            pads.append('(pad "%s" %s %s (at %s %s %s) (size %s %s) %s (layers %s) %s %s %s (uuid "%s"))' % (
                '' if t == 'np_thru_hole' else k + 1, t, shape, dx, dy, a, w, h, '' if t == 'smd' else '(drill 0.4)', ls,
                '(roundrect_rratio 0.25)' if shape == 'roundrect' else '', '' if t == 'np_thru_hole' else '(net "%s")' % n, drops(), new()))
            if dx == dy == 0 and t != 'np_thru_hole': ends.append((x, y, n))
        yard = ''
        if rnd.random() < .8:
            m = rnd.choice([1, 1.5])
            yard = rnd.choice(['(fp_rect (start %s %s) (end %s %s) (stroke (width 0.05) (type solid)) (fill no) (layer "%s.CrtYd") (uuid "%s"))' % (-m, -m, 3 + m, 3 + m, side, new()),
                               '(fp_circle (center 1.5 1.5) (end %s 1.5) (stroke (width 0.05) (type solid)) (fill no) (layer "%s.CrtYd") (uuid "%s"))' % (3.5 + m, side, new())])
        out.append('(footprint "t:x" (layer "%s.Cu") (uuid "%s") (at %s %s %s) (property "Reference" "U%d" (at 0 0 0) (layer "%s.SilkS") (uuid "%s") (effects (font (size 1 1) (thickness 0.15)))) (attr smd) %s %s)' % (
            side, new(), x, y, a, i + 1, side, new(), yard, ' '.join(pads)))
    for i in range(rnd.randrange(10, 35)):
        l, w, n = lay(), rnd.choice([.1, .2, .5]), net()
        a, b = (px(), py()), (px(), py())
        if rnd.random() < .5: x, y, n = rnd.choice(ends); a = (x, y)
        if rnd.random() < .5: b = (a[0] + snap(rnd.choice([-6, 6, 12])), a[1] + rnd.choice([0, 0, .5, 3]))
        if a == b: continue
        if rnd.random() < .15:
            m = ((a[0] + b[0]) / 2 + (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 - (b[0] - a[0]) * .3)
            out.append('(arc (start %s %s) (mid %.6f %.6f) (end %s %s) (width %s) (layer "%s") (net "%s") (uuid "%s"))' % (*a, *m, *b, w, l, n, new()))
        else: out.append('(segment (start %s %s) (end %s %s) (width %s) (layer "%s") (net "%s") (uuid "%s"))' % (*a, *b, w, l, n, new()))
    for i in range(rnd.randrange(0, 4)):
        x, y, w, h, l = px(), py(), rnd.choice([1, 4, 10]), rnd.choice([1, 3]), lay()
        pts = '(pts (xy %s %s) (xy %s %s) (xy %s %s) (xy %s %s))' % (x, y, x + w, y, x + w, y + h, x, y + h)
        tear = '(attr (teardrop (type padvia)))' if rnd.random() < .4 else ''
        out.append('(zone (net "%s") (layer "%s") (uuid "%s") (name "z") (hatch edge 0.5) %s (connect_pads (clearance 0.2)) (min_thickness 0.1) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon %s) (filled_polygon (layer "%s") %s))' % (
            net(), l, new(), tear, pts, l, pts))
    return text.rstrip()[:-1] + '\n'.join(out) + '\n)\n'


def rect(x, y, w, h): return [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]


def vary(s, box):
    s = copy.deepcopy(s)
    x0, y0, x1, y1 = box
    w, h = x1 - x0, y1 - y0
    mm = lambda a, b: round(rnd.uniform(a, b) * 4) * 250000
    s['flex_rules'] = dict(bend_keepout_mm=rnd.choice([.5, 0, 2, .125]), transition_keepout_mm=rnd.choice([.75, 0, 3]), min_bend_crossing_angle_deg=rnd.choice([80, 90, 45.25]),
                           stiffener_bend_clearance_mm=rnd.choice([.5, 0, 2]), coverlay_opening_margin_mm=rnd.choice([.05, 0, .5]),
                           check_stacked_copper=rnd.random() < .7, require_teardrops=rnd.random() < .5)
    flex = [r['id'] for r in s['regions'] if next(k for k in s['stacks'] if k['id'] == r['stack_id'])['kind'] == 'flex']
    ids = [r['id'] for r in s['regions']]
    kind = rnd.random()
    if kind < .25:      # regions that overlap, leave gaps or stick out
        r = rnd.choice(s['regions'])['shape']
        p = rnd.choice(r['outline'])
        p[rnd.randrange(2)] += rnd.choice([-1, 1]) * 500000
    elif kind < .35:
        k = rnd.choice(s['stacks'])
        if not k['layers'] and len(k['copper_layers']) > 1: k['copper_layers'].pop()
    if rnd.random() < .6:
        for b in s['bends']:
            if rnd.random() < .5: b['angle_degrees'] = rnd.choice([90, -45, 180, 30, 0])
            if rnd.random() < .5: b['inner_radius_mm'] = rnd.choice([.05, .5, 1, 3])
            if rnd.random() < .3: b['moving_side_left'] = not b['moving_side_left']
            if rnd.random() < .4:
                d = rnd.choice([-1, 1]) * rnd.choice([500000, 2000000])
                b['start'][0] += d; b['end'][0] += d if rnd.random() < .7 else 0
    if rnd.random() < .5:
        s['stiffeners'] = [dict(id='s%d' % i, region_id=rnd.choice(flex or ids), shape=dict(outline=rect(x0 + mm(0, w / 1e6), y0 + mm(0, h / 1e6), rnd.choice([1, 5, 9]) * 1000000, rnd.choice([1, 5]) * 1000000), holes=[]),
                           material='PI', thickness_nm=100000, top=rnd.random() < .5) for i in range(rnd.randrange(4))]
    if rnd.random() < .5:
        s['coverlays'] = [dict(id='c%d' % i, region_id=rnd.choice(flex or ids), coverage=dict(outline=rect(x0, y0, w, h), holes=[]), material='PI', thickness_nm=25000, top=rnd.random() < .5,
                          openings=[dict(outline=rect(x0 + mm(0, w / 1e6), y0 + mm(0, h / 1e6), 4000000, 3000000), holes=[]) for _ in range(rnd.randrange(4))]) for i in range(rnd.randrange(3))]
    return s


cases, refused = [], 0
with IpcSession(cli) as s:
    pr, ty = s.module('common.commands.project_commands'), s.module('common.types.base_types')
    st, rf = s.module('backplane.structure'), s.module('backplane.rigid_flex')
    for n in range(boards):
        name = NAMES[n % 3]
        base = json.loads((demo / (name + '.kicad_pcb.backplane.json')).read_text())['items']['root']['board_structure']
        pts = [p for r in base['regions'] for p in r['shape']['outline']]
        box = (min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts))
        text = (demo / (name + '.kicad_pcb')).read_text()
        layers = ['F.Cu', 'In1.Cu', 'In2.Cu', 'B.Cu'] if '"In1.Cu"' in text else ['F.Cu', 'B.Cu']
        if n >= 3: text = litter(text, box, layers)
        d = s.root / ('b%d' % n)
        d.mkdir()
        for x in demo.glob(name + '.*'): shutil.copy(x, d)
        path = d / (name + '.kicad_pcb')
        path.write_text(text)
        r = s.request_raw(pr.OpenDocument(type=ty.DOCTYPE_PCB, path=str(path)))
        if r.status.status != s.envelope.AS_OK: sys.exit('board %d: %s\n%s' % (n, r.status.error_message, os.environ.get('DUMP') and text))
        o = pr.OpenDocumentResponse()
        r.message.Unpack(o)
        doc = o.document
        # Opening spreads nets over touching copper, and the litter has shorts. Use the nets KiCad holds, in file order.
        ed = s.module('common.commands.editor_commands')
        held = s.request(ed.SaveDocumentToString(document=doc), ed.SavedDocumentResponse).contents
        nets = {u: v for v, u in re.findall(r'\(net "([^"]*)"\)(?:(?!\(net ).)*?\(uuid "([^"]*)"\)', held, re.S)}
        text = re.sub(r'\(net "([^"]*)"\)((?:(?!\(net ).)*?\(uuid "([^"]*)"\))', lambda m: '(net "%s")%s' % (nets.get(m[3], m[1]), m[2]), text, flags=re.S)
        for k in range(PER):
            j = base if k == 0 else vary(base, box)
            if s.request_raw(st.SetBoardStructure(board=doc, json=json.dumps(j))).status.status != s.envelope.AS_OK: refused += 1; continue
            least = rnd.choice([None, None, 0, 1, 2.5])
            m = s.request(rf.RunRigidFlexDrc(board=doc, **({} if least is None else dict(min_radius_mm=least))), rf.RigidFlexResponse)
            cases.append((n, text, j, least, [(v.code, v.message, tuple(v.item_ids), v.layer, v.position.x_mm, v.position.y_mm) for v in m.violations]))
        s.request_raw(pr.CloseDocument(document=doc))

feed = ''.join('rigid_flex.drc\t' + json.dumps(dict(json=j, board=t, min_radius_mm=l)) + '\n' for _, t, j, l, _ in cases)
got = [json.loads(x) for x in subprocess.run([probe], input=feed, stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()]
total, missing, extra, moved, seen, shown = 0, 0, 0, 0, collections.Counter(), collections.Counter()
for (n, t, j, l, want), g in zip(cases, got):
    if g['error']: sys.exit('board %d: %s' % (n, g['error']))
    have = [(v['code'], v['message'], tuple(v['item_ids']), v['layer'], v['x_mm'], v['y_mm']) for v in g['violations']]
    a, b = collections.defaultdict(list), collections.defaultdict(list)
    for v in want: a[v[:4]].append(v[4:]); seen[v[0]] += 1
    for v in have: b[v[:4]].append(v[4:])
    total += len(want)
    for key in sorted(set(a) | set(b), key=str):
        p, q = sorted(a[key]), sorted(b[key])
        missing += max(0, len(p) - len(q)); extra += max(0, len(q) - len(p))
        off = sum(max(abs(u[0] - v[0]), abs(u[1] - v[1])) > .011 for u, v in zip(p, q))
        moved += off
        if (len(p) != len(q) or off) and shown[key[0]] < int(os.environ.get('SHOW', 3)):
            shown[key[0]] += 1
            print('board %d %s\n   fork %s\n   ours %s' % (n, key, p[:3], q[:3]))
            if os.environ.get('DUMP') and key[2]: print('   ' + '\n   '.join(x[:260] for x in t.splitlines() if any(i in x for i in key[2])))
            elif os.environ.get('DUMP'): print('   regions', [r['shape']['outline'] for r in j['regions']])
for k, v in sorted(seen.items()): print('%6d  %s' % (v, k))
print('%d runs (%d constructions refused), %d violations: %d missing, %d extra, %d placed differently' % (len(cases), refused, total, missing, extra, moved))
sys.exit(bool(missing or extra or moved) or len(got) != len(cases))
