#!/usr/bin/env python3
"""Compare pcbnew.replicate with ReplicateLayout of the fork's live api-server on random multichannel boards.
replicate_oracle.py PROBE FORK KICAD_CLI [BOARDS] [SEED]. Works on copies in a temporary directory.
Both sides start from the text KiCad saves after opening the board; the saved boards are compared list by list."""
import collections, json, os, random, re, subprocess, sys, uuid
from pathlib import Path
probe, fork, cli = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
boards = int(sys.argv[4]) if len(sys.argv) > 4 else 100
seed = int(sys.argv[5]) if len(sys.argv) > 5 else 1
rnd = random.Random(seed)
sys.path.insert(0, str(fork / 'scripts'))
from backplane_ipc_test_support import IpcSession
new = lambda: str(uuid.UUID(int=rnd.getrandbits(128), version=4))
chance = lambda p: rnd.random() < p
KINDS = [('t:R', 'R', [('1', -1, 0, 'smd', 'rect', 1, .8), ('2', 1, 0, 'smd', 'roundrect', 1, .8)]),
         ('t:C', 'C', [('1', -.8, 0, 'smd', 'oval', .8, 1), ('2', .8, 0, 'smd', 'oval', .8, 1)]),
         ('t:Q', 'Q', [('G', -1.5, -1, 'smd', 'rect', 1, .6), ('S', -1.5, 1, 'smd', 'rect', 1, .6), ('D', 1.5, 0, 'smd', 'rect', 1.4, 2)]),
         ('t:J', 'J', [('1', 0, 0, 'thru_hole', 'circle', 1.6, 1.6), ('2', 2.54, 0, 'thru_hole', 'oval', 1.6, 2), ('', 5, 0, 'np_thru_hole', 'circle', 1.2, 1.2)])]
SIZES = '(effects (font (size %s %s) (thickness %s))%s)'


def fx():
    j = rnd.choice(['', '', '(justify left)', '(justify right top)', '(justify bottom)'])
    return SIZES % (*rnd.choice([(1, 1), (.8, .8), (1.2, .9)]), rnd.choice([.1, .15]), j)


def footprint(kind, ref, sheet, path, at, nets, back, classes, locked):
    lib, _, pads = KINDS[kind]
    s, x, y, a = 'B' if back else 'F', *at
    f = lambda v: -v if back else v
    t = '(footprint "%s" (layer "%s.Cu") %s (uuid "%s") (at %s %s %s) (descr "d")' % (lib, s, '(locked yes)' if locked else '', new(), x, y, a)
    mir = lambda e: e if not back else (e[:-1] + '(justify mirror))' if 'justify' not in e else e[:-2] + ' mirror))')
    for name, v, dy, lay in [('Reference', ref, -2, 'SilkS'), ('Value', 'v', 2, 'Fab')] + ([('Extra', 'e' + ref, 3, 'Fab')] if chance(.3) else []):
        t += '(property "%s" "%s" (at %s %s %s) (layer "%s.%s") %s (uuid "%s") %s)' % (
            name, v, rnd.choice([0, 0, 1]), f(dy + rnd.choice([0, 0, .5])), (a + rnd.choice([0, 0, 90])) % 360, s, lay, rnd.choice(['', '', '(hide yes)']) if name != 'Reference' else '', new(), mir(fx()))
    if classes: t += '(component_classes %s)' % ' '.join('(class "%s")' % c for c in classes)
    t += '(path "%s") (sheetname "%s") (sheetfile "ch.kicad_sch") (attr smd)' % (path, sheet)
    w = max(abs(p[1]) + p[5] / 2 for p in pads) + .3
    t += '(fp_line (start %s %s) (end %s %s) (stroke (width 0.12) (type solid)) (layer "%s.SilkS") (uuid "%s"))' % (-w, f(-1.5), w, f(-1.5), s, new())
    t += '(fp_rect (start %s %s) (end %s %s) (stroke (width 0.05) (type solid)) (fill no) (layer "%s.CrtYd") (uuid "%s"))' % (-w, -1.7, w, 1.7, s, new())
    if chance(.4): t += '(fp_arc (start 0 %s) (mid 0.5 %s) (end 1 %s) (stroke (width 0.1) (type solid)) (layer "%s.Fab") (uuid "%s"))' % (f(1), f(1.4), f(1), s, new())
    if chance(.3): t += '(fp_poly (pts (xy 0 0) (xy 0.5 0) (xy 0.5 %s)) (stroke (width 0) (type solid)) (fill yes) (layer "%s.SilkS") (uuid "%s"))' % (f(.4), s, new())
    for v, lay in [('${REFERENCE}', 'Fab'), ('note', 'SilkS')]:
        t += '(fp_text user "%s" (at 0 %s %s) (layer "%s.%s") (uuid "%s") %s)' % (v, rnd.choice([0, f(.7)]), (a + rnd.choice([0, 0, 90, 180])) % 360, s, lay, new(), mir(fx()))
    for (n, px, py, typ, shape, sx, sy), net in zip(pads, nets):
        ls = '"%s.Cu" "%s.Mask" "%s.Paste"' % (s, s, s) if typ == 'smd' else '"*.Cu" "*.Mask"'
        t += '(pad "%s" %s %s (at %s %s %s) (size %s %s) %s (layers %s) %s %s %s (uuid "%s"))' % (
            n, typ, shape, px, f(py), a, sx, sy, '' if typ == 'smd' else '(drill 0.9)', ls, '(roundrect_rratio %s)' % rnd.choice([.2, .25]) if shape == 'roundrect' else '',
            '(net "%s")' % net if net and n else '', rnd.choice(['', '', '(clearance 0.3)', '(solder_mask_margin 0.05)', '(zone_connect 2)', '(thermal_gap 0.4)']), new())
    if chance(.3): t += '(model "%s.step" (offset (xyz 0 0 %s)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90)))' % (lib[2:], rnd.choice([0, 1]))
    return t + ')'


def board():
    """Channels side by side on a grid: the same parts wired alike, each with its own routing, copper and drawings."""
    n = rnd.choice([2, 2, 3, 4])
    m = rnd.choice([1, 2, 3, 4, 6, 12])
    kinds = [rnd.randrange(len(KINDS)) for _ in range(m)]
    # Nets of a channel by number; negative ones are shared by all.
    wires = [[rnd.choice([1, 2, 3, 4, -1, -2]) for _ in KINDS[k][2]] for k in kinds]
    style = rnd.choice(['sheet'] * 5 + ['deep', 'class', 'group'])
    deep = '/Top' if style == 'deep' or chance(.15) else ''
    symbols = [new() for _ in kinds]
    out, groups, info = [], [], dict(n=n, style=style, refs=[], ids=[], areas=[], sheets=[], area_ids=[])
    step = rnd.choice([20, 25, 14])
    gen = rnd.choice([0, 0, 0, 1])
    for c in range(n):
        x0, y0 = 20 + step * c * rnd.choice([1, 1, 1.5]), 20 + rnd.choice([0, 0, 0, 30 * c])
        sheet = '%s/Ch%d/' % (deep, c + 1) if style != 'group' or chance(.5) else '/'
        info['sheets'].append(sheet)
        net = lambda k: ['GND', 'VCC'][-k - 1] if k < 0 else '%s/Ch%d/N%d' % (deep, c + 1, k)
        ids, refs, spots, sheetid = [], [], [], new()
        for i, (k, w) in enumerate(zip(kinds, wires)):
            if c and chance(.02): k = rnd.randrange(len(KINDS)); w = [1] * len(KINDS[k][2])
            if c and chance(.02): w = [rnd.choice([1, 2, 3, -1]) for _ in w]
            ref = '%s%d' % (KINDS[k][1], (c + 1) * 100 + i) if chance(.9) else '%s%d' % (KINDS[k][1], i + 1 + c * m)
            at = (round(x0 + (i % 3) * 6 + rnd.choice([0, 0, .37]), 6), round(y0 + (i // 3) * 5 + rnd.choice([0, 0, .21]), 6), rnd.choice([0, 0, 90, 180, 270, 45, 30]))
            t = footprint(k, ref, sheet, '/%s/%s' % (sheetid, symbols[i]), at, [net(v) for v in w], chance(.15), ['CC%d' % (c + 1)] if style == 'class' or chance(.1) else [], chance(.04))
            out.append(t); refs.append(ref); spots.append((at, [net(v) for v in w]))
            ids.append(re.search(r'\(uuid "([^"]*)"\)', t)[1])
        info['refs'].append(refs); info['ids'].append(ids)
        items = []
        full = c == 0 or chance(.5)
        X = lambda: round(x0 + rnd.uniform(-1, 15), rnd.choice([1, 2, 6]))
        Y = lambda: round(y0 + rnd.uniform(-1, 5 + 5 * (m // 3)), rnd.choice([1, 2, 6]))
        lk = lambda: '(locked yes)' if chance(.05) else ''
        for _ in range(rnd.randrange(0, 9) if full else 0):
            nn = rnd.choice([net(rnd.choice([1, 2, 3, -1])), rnd.choice(rnd.choice(spots)[1])])
            a = rnd.choice([(X(), Y()), rnd.choice(spots)[0][:2]])
            b = (X(), Y()) if chance(.9) else (X() + step, Y())
            l = rnd.choice(['F.Cu', 'F.Cu', 'B.Cu', 'In1.Cu'])
            z = rnd.random()
            if a == b: continue
            if z < .6: items.append('(segment (start %s %s) (end %s %s) (width %s) %s (layer "%s") (net "%s") (uuid "%s"))' % (*a, *b, rnd.choice([.2, .25, .5]), lk(), l, nn, new()))
            elif z < .75:
                q = ((a[0] + b[0]) / 2 + (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 - (b[0] - a[0]) * .3)
                items.append('(arc (start %s %s) (mid %.6f %.6f) (end %s %s) (width 0.2) %s (layer "%s") (net "%s") (uuid "%s"))' % (*a, *q, *b, lk(), l, nn, new()))
            else: items.append('(via (at %s %s) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") %s (net "%s") (uuid "%s"))' % (*a, lk(), nn, new()))
            if chance(.4) and z < .6: items.append('(segment (start %s %s) (end %s %s) (width 0.2) (layer "%s") (net "%s") (uuid "%s"))' % (*b, X(), Y(), l, nn, new()))
        for _ in range(rnd.randrange(0, 3) if full else 0):
            x, y, w, h = X(), Y(), rnd.choice([1, 3, 6]), rnd.choice([1, 2, 4])
            p = '(pts (xy %s %s) (xy %s %s) (xy %s %s) (xy %s %s))' % (x, y, x + w, y, x + w, y + h, x, y + h)
            ls = rnd.choice(['(layer "F.Cu")', '(layers "F.Cu" "B.Cu")'])
            if chance(.25): items.append('(zone %s %s (uuid "%s") (name "k") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon %s))' % (lk(), ls, new(), p))
            else: items.append('(zone (net "%s") %s %s (uuid "%s") (name "z") (hatch edge 0.5) (priority %d) (connect_pads (clearance 0.2)) (min_thickness 0.1) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon %s) (filled_polygon (layer "F.Cu") %s))' % (net(rnd.choice([1, 2, -1])), lk(), ls, new(), rnd.randrange(1, 9), p, p))
        for _ in range(rnd.randrange(0, 6) if full else 0):
            a, b = (X(), Y()), (X(), Y())
            if a == b: continue
            st, l = '(stroke (width %s) (type %s))' % (rnd.choice([.1, .15, 0]), rnd.choice(['solid', 'default', 'dash'])), rnd.choice(['F.SilkS', 'B.SilkS', 'Dwgs.User', 'F.Fab', 'F.Cu'])
            e = '%s %s (layer "%s") %s (uuid "%s"))' % (st, lk(), l, '(net "%s")' % net(1) if l == 'F.Cu' else '', new())
            k = rnd.choice(['line', 'arc', 'circle', 'rect', 'poly', 'curve', 'text', 'text', 'box', 'round', 'dim', 'table', 'ellipse'])
            if k == 'line': items.append('(gr_line (start %s %s) (end %s %s) ' % (*a, *b) + e)
            if k == 'arc': items.append('(gr_arc (start %s %s) (mid %.6f %.6f) (end %s %s) ' % (*a, (a[0] + b[0]) / 2 + (b[1] - a[1]) * .3, (a[1] + b[1]) / 2 - (b[0] - a[0]) * .3, *b) + e)
            if k == 'circle': items.append('(gr_circle (center %s %s) (end %s %s) (fill no) ' % (*a, round(a[0] + 1.5, 6), a[1]) + e)
            if k in ('rect', 'round'): items.append('(gr_rect (start %s %s) (end %s %s) %s (fill %s) ' % (*a, round(a[0] + 2, 6), round(a[1] + 1.4, 6), '(radius 0.3)' if k == 'round' else '', rnd.choice(['yes', 'no'])) + e)
            if k == 'poly': items.append('(gr_poly (pts (xy %s %s) (xy %s %s) (xy %s %s)) (fill %s) ' % (*a, *b, a[0], b[1], rnd.choice(['yes', 'no'])) + e if a[0] != b[0] and a[1] != b[1] else '')
            if k == 'curve': items.append('(gr_curve (pts (xy %s %s) (xy %s %s) (xy %s %s) (xy %s %s)) ' % (*a, X(), Y(), X(), Y(), *b) + e)
            if k == 'ellipse': items.append('(gr_ellipse (center %s %s) (major_radius 1.5) (minor_radius 0.7) (rotation_angle %s) (fill no) ' % (*a, rnd.choice([0, 30, 90])) + e.replace('(net', '(xnet') if l != 'F.Cu' else '')
            if l == 'F.Cu': l = 'F.SilkS'
            if k == 'text': items.append('(gr_text "%s" %s (at %s %s %s) (layer "%s") (uuid "%s") %s)' % (rnd.choice(['CH', 'Channel one', 'two\\nlines', '~{RST}']), lk(), *a, rnd.choice([0, 0, 90, 45]), l, new(), fx()))
            if k == 'box': items.append('(gr_text_box "boxed text" (start %s %s) (end %s %s) (margins 0.5 0.5 0.5 0.5) (angle %s) (layer "%s") (uuid "%s") %s (border %s) (stroke (width 0.1) (type solid)))' % (*a, round(a[0] + 5, 6), round(a[1] + 3, 6), rnd.choice([0, 0, 90]), l, new(), SIZES % (.8, .8, .1, ''), rnd.choice(['yes', 'no'])))
            if k == 'dim' and a[0] != b[0] and a[1] != b[1]: items.append('(dimension (type %s) (layer "%s") (uuid "%s") (pts (xy %s %s) (xy %s %s)) (height %s) %s (gr_text "" (at %s %s 0) (layer "%s") (uuid "%s") %s) (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0.5) (keep_text_aligned yes)))' % (
                *rnd.choice([('aligned', l, new(), *a, *b, rnd.choice([1, -2]), ''), ('orthogonal', l, new(), *a, *b, rnd.choice([1, -2]), '(orientation %d)' % rnd.randrange(2))]), *a, l, new(), SIZES % (1, 1, .15, '')))
            if k == 'table':
                cells = ''.join('(table_cell "c%d" (start %s %s) (end %s %s) (margins 0.2 0.2 0.2 0.2) (span 1 1) (layer "%s") (uuid "%s") %s)' % (i, round(a[0] + 3 * (i % 2), 6), round(a[1] + 1.5 * (i // 2), 6), round(a[0] + 3 * (i % 2) + 3, 6), round(a[1] + 1.5 * (i // 2) + 1.5, 6), l, new(), SIZES % (.5, .5, .08, '')) for i in range(4))
                items.append('(table (column_count 2) (uuid "%s") (layer "%s") (border (external yes) (header yes) (stroke (width 0.1) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0.1) (type solid))) (column_widths 3 3) (row_heights 1.5 1.5) (cells %s))' % (new(), l, cells))
        items = [i for i in items if i]
        out += items
        got = [re.findall(r'\(uuid "([^"]*)"\)', i)[0] for i in items]
        area = None
        if chance(.35) or (c and info['area_ids'] and chance(.9)):
            u = new()
            src = '(component_class "CC%d")' % (c + 1) if style == 'class' else '(group "G%d")' % (c + 1) if style == 'group' else '(sheetname "%s")' % sheet
            p = [(x0 - 3, y0 - 3), (x0 + 15 + rnd.choice([0, 4]), y0 - 3), (x0 + 15, y0 + 5 * ((m - 1) // 3) + 3), (x0 - 3, y0 + 5 * ((m - 1) // 3) + 3)]
            out.append('(zone (layers %s) (uuid "%s") (name "area%d") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (placement (enabled yes) %s) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts %s)))' % (
                rnd.choice(['"F.Cu" "In1.Cu" "In2.Cu" "B.Cu"', '"F.Cu" "In1.Cu" "In2.Cu" "B.Cu" "F.SilkS" "B.SilkS" "F.Fab"', '"F.Cu"']), u, c + 1, src, ' '.join('(xy %s %s)' % q for q in p)))
            info['area_ids'].append(u); area = u
        # Groups: the whole channel, or some of its items.
        if style == 'group' or chance(.15):
            own = (ids if chance(.9) or style == 'group' else ids[:1]) + rnd.sample(got, rnd.randrange(len(got) + 1))
            if len(own) > 1 or style == 'group': groups.append(('G%d' % (c + 1), own, chance(.05)))
        elif len(got) > 1 and chance(.4): groups.append((rnd.choice(['', 'part']), rnd.sample(got, rnd.randrange(2, len(got) + 1)) + (ids[:1] if chance(.2) else []), chance(.05)))
    if chance(.2): out.append(footprint(0, 'R999', '/', '/' + new(), (22, 60, 0), ['GND', deep + '/Ch1/N1'], False, [], False))
    for name, own, lock in groups:
        out.append('(group "%s" (uuid "%s") %s (members %s))' % (name, new(), '(locked yes)' if lock else '', ' '.join('"%s"' % u for u in own)))
    head = '(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0") (general (thickness 1.6)) (paper "A3") (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (9 "F.Adhes" user) (11 "B.Adhes" user) (13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (17 "Dwgs.User" user) (19 "Cmts.User" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user))'
    return head + '\n' + '\n'.join(out) + '\n)\n', info


def asked(info):
    n, style = info['n'], info['style']
    r = {}
    def name(c):
        s = info['sheets'][c]
        may = [(s, 2), (s.strip('/').split('/')[-1], 2)]
        if style == 'class': may = [('CC%d' % (c + 1), 4)]
        if style == 'group': may = [('G%d' % (c + 1), 3)]
        if len(info['area_ids']) == n and chance(.7): may = [('area%d' % (c + 1), 1), (info['area_ids'][c], 1)]
        if chance(.03): may = [(rnd.choice(['/', 'nope', '', 'Top', 'GND']), rnd.randrange(5))]
        v, k = rnd.choice(may)
        return v, rnd.choice([0, k])
    r['source'], r['source_kind'] = name(0)
    if chance(.6):
        r['targets'] = []
        for c in rnd.sample(range(1, n), rnd.randrange(1, n)) + ([rnd.randrange(n)] if chance(.05) else []):
            v, k = name(c)
            t = dict(name=v, kind=k)
            if chance(.25): t['offset'] = dict(x_nm=rnd.choice([20000000, 25000000, 1234567]), y_nm=rnd.choice([0, -5000000]))
            if chance(.2): t['rotation'] = rnd.choice([90, 180, -90, 45, 30])
            r['targets'].append(t)
    for k in ('copy_placement', 'copy_tracks', 'copy_zones', 'copy_drawings', 'include_locked'):
        if chance(.15): r[k] = chance(.3)
    for k, p in (('connected_routing_only', .3), ('group_items', .3), ('link_areas', .2), ('create_rule_areas', .3), ('dry_run', .08)):
        if chance(p): r[k] = True
    if chance(.35): r['anchor_reference'] = rnd.choice(info['refs'][0] + (['R999'] if chance(.1) else []))
    elif chance(.1): r['anchor_id'] = rnd.choice(info['ids'][0])
    return r


def sexpr(text):
    stack = [[]]
    for m in re.finditer(r'"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+', text):
        t = m[0]
        if t == '(': stack.append([])
        elif t == ')': x = stack.pop(); stack[-1].append(x)
        else: stack[-1].append(t)
    return stack[0][0]


def saved(text, known, first):
    """The lists of a board, ids that are not in `known` blanked, members of groups by what they are.
    KiCad gives copied drawings the id of their source (and then loses either from its groups); `first`
    has the source lists, so such a copy counts as new and drawings are left out of groups."""
    tree = sexpr(text)
    keep = [x for x in tree[1:] if isinstance(x, list) and x[0] not in ('version', 'generator', 'generator_version', 'net', 'setup', 'layers', 'general', 'paper', 'embedded_fonts')]
    def blank(x):
        if not isinstance(x, list): return x
        if len(x) == 2 and x[0] == 'uuid': return ['uuid', x[1] if x[1].strip('"') in known else 'new']
        if x[0] == 'link': return ['link', 'set'] + [blank(y) for y in x[2:]]
        return [blank(y) for y in x]
    for x in keep:
        if x[0] in DRAWN and ident(x).strip('"') in first and not same(netless(x), netless(first[ident(x).strip('"')])):
            for y in x:
                if isinstance(y, list) and y[0] == 'uuid': y[1] = 'copy'
    # A copy with the id of its source can take the source's place in a locked group, and be saved as locked.
    if any(x[0] == 'group' and ['locked', 'yes'] in x for x in keep):
        bare = lambda x: [bare(y) for y in x if y != ['locked', 'yes']] if isinstance(x, list) else x
        keep = [bare(x) if x[0] in DRAWN and ident(x).strip('"') not in known else x for x in keep]
    ids = {}
    for x in keep:
        for y in x:
            if isinstance(y, list) and y[0] == 'uuid': ids[y[1]] = x
    out = []
    for x in keep:
        y = blank(x)
        if x[0] in ('group', 'generated'):
            for z in y:
                if isinstance(z, list) and z[0] == 'members':
                    z[1:] = sorted(m if m.strip('"') in known else '%s' % (ids[m][0] if m in ids else 'lost') for m in z[1:] if not (m.strip('"') in first or m in ids and ids[m][0] in DRAWN))
        out.append(y)
    return out


DRAWN = ('gr_line', 'gr_arc', 'gr_circle', 'gr_rect', 'gr_poly', 'gr_curve', 'gr_ellipse', 'gr_text', 'gr_text_box', 'dimension', 'table')
NUM = re.compile(r'-?\d+(\.\d+)?$')


def flat(x, nums, inside=''):
    if not isinstance(x, list):
        if NUM.match(x): nums.append((float(x), inside)); return '#'
        return x
    if x[0] == 'at' and len(x) == 3: x = x + ['0']
    return '(' + ' '.join([x[0]] + [flat(y, nums, x[0]) for y in x[1:]]) + ')'


def close(a, b):
    for (u, k), (v, _) in zip(a, b):
        d = abs(u - v)
        if k in ('at', 'rotate', 'angle', 'rotation_angle'): d = min(d, abs(d - 360))
        # Each side rounds several times on the way; KiCad itself ends up to 3 nm off, ours 1 nm.
        if d > 4.1e-6: return False
    return True


def same(x, y):
    """Equal up to rounding and the order of named children."""
    if not isinstance(x, list) or not isinstance(y, list): return x == y
    if x[0] == y[0] == 'layers': return sorted(x) == sorted(y)
    n, m = [], []
    if flat(x, n) == flat(y, m) and close(n, m): return True
    if x[0] == y[0] == 'pts' and len(x) == len(y):  # an outline may start at any of its corners
        return any(all(same(a, b) for a, b in zip(x[1 + k:] + x[1:1 + k], y[1:])) for k in range(1, len(x) - 1))
    if x[0] != y[0] or len(x) != len(y) or x[0] in ('pts', 'cells'): return False
    if [v for v in x if not isinstance(v, list)] != [v for v in y if not isinstance(v, list)]: return False
    return not any(differ([v for v in x if isinstance(v, list)], [v for v in y if isinstance(v, list)]))


def differ(a, b):
    """Lists of `a` without a partner in `b`, and the other way round."""
    pool, left = collections.defaultdict(list), []
    for y in b: pool[y[0]].append(y)
    for x in a:
        for i, y in enumerate(pool[x[0]]):
            if same(x, y): del pool[x[0]][i]; break
        else: left.append(x)
    return left, [y for v in pool.values() for y in v]


def ident(x): return next((y[1] for y in x if isinstance(y, list) and y[0] == 'uuid'), '')


def pairs(miss, extra):
    """For lists both sides have under one id only what differs, else the whole."""
    out = []
    for x in miss:
        y = next((y for y in extra if ident(y) == ident(x) != 'new'), None)
        if y is None: out.append(('fork', x)); continue
        p, q = differ([v for v in x if isinstance(v, list)], [v for v in y if isinstance(v, list)])
        out += [('fork %s %s' % (x[0], ident(x)), v) for v in p] + [('ours %s %s' % (x[0], ident(x)), v) for v in q]
    return out + [('ours', y) for y in extra if not any(ident(y) == ident(x) != 'new' for x in miss)]


def brief(r):
    out = []
    for x in r['results']:
        d, a = x.get('displacement'), x.get('rotation')
        out.append((x['target'], x['resolved_kind'], x['ok'], x['error_message'], tuple(x['mismatch_reasons']), d and (d['x_nm'], d['y_nm']), a,
                    tuple((m['source_reference'], m['source_id'], m['target_reference'], m['target_id']) for m in x['matched_components']),
                    x['footprints_moved'], x['tracks_created'], x['zones_created'], x['drawings_created'], x['items_removed'], len(x['created_ids']), tuple(sorted(x['modified_ids'])), tuple(sorted(x['removed_ids']))))
    return (r['error'], r['resolved_source_kind'], r['all_succeeded'], r['succeeded_count'], r['failed_count']), out


def netless(x): return [v for v in x if not (isinstance(v, list) and v[0] == 'net')]
def net(x): return next((v[1] for v in x if isinstance(v, list) and v[0] == 'net'), '')
def text(x): return '(' + ' '.join(map(text, x)) + ')' if isinstance(x, list) else x


def choices(before, want):
    """Nets a source net can become, where parts give it more than one."""
    pads = {}
    for f in sexpr(before)[1:]:
        if isinstance(f, list) and f[0] == 'footprint': pads[ident(f).strip('"')] = [(p[1], net(p)) for p in f if isinstance(p, list) and p[0] == 'pad']
    for t in want['results']:
        to = collections.defaultdict(set)
        for m in t['matched_components']:
            for num, nn in pads[m['source_id']]:
                if nn: to[nn].update([z for k, z in pads[m['target_id']] if k == num][:1])
        yield from (c for c in to.values() if len(c) > 1)


def pick(x):
    return dict(target=x.target, resolved_kind=x.resolved_kind, ok=x.ok, error_message=x.error_message, mismatch_reasons=list(x.mismatch_reasons),
                displacement=dict(x_nm=x.displacement.x_nm, y_nm=x.displacement.y_nm) if x.HasField('displacement') else None, rotation=x.rotation.value_degrees if x.HasField('rotation') else None,
                matched_components=[dict(source_reference=p.source_reference, source_id=p.source_id.value, target_reference=p.target_reference, target_id=p.target_id.value) for p in x.matched_components],
                **{k: getattr(x, k) for k in ('footprints_moved', 'tracks_created', 'zones_created', 'drawings_created', 'items_removed')},
                **{k: [i.value for i in getattr(x, k)] for k in ('created_ids', 'modified_ids', 'removed_ids')})


cases = []
with IpcSession(cli) as s:
    pr, ty, ed = s.module('common.commands.project_commands'), s.module('common.types.base_types'), s.module('common.commands.editor_commands')
    rl = s.module('backplane.replicate_layout')
    path = s.root / 'b.kicad_pcb'
    (s.root / 'b.kicad_pro').write_text('{"meta":{"filename":"b.kicad_pro","version":3},"board":{"design_settings":{}},"net_settings":{"classes":[]}}')

    class Opened:
        def __init__(self, text):
            path.write_text(text)
            r = s.request_raw(pr.OpenDocument(type=ty.DOCTYPE_PCB, path=str(path)))
            self.error = '' if r.status.status == s.envelope.AS_OK else r.status.error_message
            if not self.error: o = pr.OpenDocumentResponse(); r.message.Unpack(o); self.doc = o.document
        def text(self): return s.request(ed.SaveDocumentToString(document=self.doc), ed.SavedDocumentResponse).contents
        def close(self): s.request_raw(pr.CloseDocument(document=self.doc))

    def opened(text):
        d = Opened(text)
        if d.error: return '(kicad_pcb (refused "%s"))' % d.error.replace('"', "'")
        out = d.text(); d.close()
        return out

    def play(text, q):
        d = Opened(text)
        c = rl.ReplicateLayout(board=d.doc, source=q['source'], source_kind=q['source_kind'], anchor_reference=q.get('anchor_reference', ''))
        for t in q.get('targets', []):
            x = c.targets.add(name=t['name'], kind=t['kind'])
            if 'offset' in t: x.offset.x_nm, x.offset.y_nm = t['offset']['x_nm'], t['offset']['y_nm']
            if 'rotation' in t: x.rotation.value_degrees = t['rotation']
        if 'anchor_id' in q: c.anchor_id.value = q['anchor_id']
        for k, v in q.items():
            if isinstance(v, bool): setattr(c, k, v)
        r = s.request_raw(c)
        if r.status.status != s.envelope.AS_OK:
            want = dict(error=r.status.error_message, resolved_source_kind=0, all_succeeded=False, succeeded_count=0, failed_count=0, results=[])
        else:
            m = rl.ReplicateLayoutResponse(); r.message.Unpack(m)
            want = dict(error='', resolved_source_kind=m.resolved_source_kind, all_succeeded=m.all_succeeded, succeeded_count=m.succeeded_count, failed_count=m.failed_count, results=[pick(x) for x in m.results])
        after = d.text(); d.close()
        return want, after

    def shuffled(board):
        """The same board with its lists in other orders."""
        head, body = [], []
        for v in sexpr(board)[1:]: (body if isinstance(v, list) and v[0] in ('footprint', 'segment', 'via', 'arc', 'zone') + DRAWN else head).append(v)
        for k in range(16):
            random.Random(k).shuffle(body); yield text(['kicad_pcb'] + head + body)

    def judge(before, want, after, g):
        """What differs between KiCad's answer and ours, and how often a known exception applied."""
        notes, tally = [], collections.Counter()
        (ha, ra), (hb, rb) = brief(want), brief(g)
        if ha != hb: notes += ['reply', '  fork %s' % (ha,), '  ours %s' % (hb,)]
        copies = 0
        for a, b in zip(ra, rb):
            # A copied drawing with an id KiCad has used for an earlier target is missing from its counts.
            lost = b[13] - a[13]
            if 0 < lost <= copies: a = a[:11] + (max(b[11], a[11]),) + a[12:13] + (b[13],) + a[14:]; tally['drawings KiCad did not count'] += lost
            copies = max(copies, b[13] - b[9] - b[10])
            # Two box centres may round differently.
            if a[5] and b[5] and a[5] != b[5] and max(abs(u - v) for u, v in zip(a[5], b[5])) == 1: a = a[:5] + (b[5],) + a[6:]; tally['moves 1 nm apart'] += 1
            for i, (u, v) in enumerate(zip(a, b)):
                if u != v and not (i == 6 and u is not None and v is not None and abs(u - v) < 1e-9): notes += ['field %d of %s' % (i, a[0]), '  fork %s' % (u,), '  ours %s' % (v,)]
        known = set(re.findall(r'\(uuid "([^"]*)"\)', before))
        first = {ident(x).strip('"'): x for x in sexpr(before)[1:] if isinstance(x, list) and x[0] in DRAWN}
        was = {ident(x).strip('"'): net(x) for x in sexpr(before)[1:] if isinstance(x, list) and net(x)}
        view = lambda t: saved(t, known, first)
        # Both files are opened once more, which also spreads the nets of touching copper in ours.
        miss, extra = differ(view(opened(after)), view(opened(g['board']))) if g['board'] else differ(view(after), view(before))
        twin = lambda x: next((y for y in extra if same(netless(x), netless(y))), None)
        if any(twin(x) for x in miss):
            # Touching copper without a pad gets the net of whatever item KiCad meets first: such an item has
            # KiCad's net once the lists of our file are put in another order.
            for v in map(lambda t: view(opened(t)), shuffled(g['board'])):
                for x in list(miss):
                    y = twin(x)
                    if y is not None and any(net(z) == net(x) and same(z, x) for z in v if z[0] == x[0]): miss.remove(x); extra.remove(y); tally['items without a pad, KiCad picks the net by order'] += 1
                if not extra: break
            # Old copper without a pad comes before new copper in KiCad's memory, so it keeps its net and hands it on.
            for x in [x for x in miss if ident(x).strip('"') in was]:
                y = twin(x)
                if y is None or net(x) != was[ident(x).strip('"')]: continue
                for u in list(miss):
                    v = twin(u)
                    if v is not None and (net(u), net(v)) == (net(x), net(y)): miss.remove(u); extra.remove(v); tally['items that got the net of old copper'] += 1
            # A net of the source can lie on parts whose copies have different nets. KiCad then takes the part
            # that comes first in memory, so any of the nets will do.
            for x in list(miss):
                y = twin(x)
                if y is not None and any({net(x), net(y)} <= c for c in choices(before, want)): miss.remove(x); extra.remove(y); tally['items with a net from either of two parts'] += 1
        show = lambda x: json.dumps(x).replace('"', '').replace('\\', '').replace(', ', ' ').replace('[', '(').replace(']', ')')
        if miss or extra: notes += ['board, %d lists only in the fork, %d only in ours' % (len(miss), len(extra))] + ['  %s %s' % (k, show(x)[:int(os.environ.get('WIDE', 400))]) for k, x in pairs(miss, extra)[:12]]
        return notes, tally

    for n in range(boards):
        rnd.seed(seed * 100003 + n)
        t, info = board()
        d = Opened(t)
        if d.error: sys.exit('board %d: %s' % (n, d.error))
        # Both sides start from KiCad's own saved text, so they see the items in one order.
        t = d.text(); d.close()
        before = opened(t)
        q = asked(info)
        cases.append((n, before, q, *play(before, q)))

    feed = ''.join('board.replicate_layout\t' + json.dumps(dict(q, board=b, seed=str(n))) + '\n' for n, b, q, _, _ in cases)
    got = [json.loads(x) for x in subprocess.run([probe], input=feed, stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()]
    bad, shown, tally = 0, 0, collections.Counter()
    for (n, before, q, want, after), g in zip(cases, got):
        tally['refused' if want['error'] else 'targets matched'] += 1 if want['error'] else want['succeeded_count']
        tally['targets not matched'] += want['failed_count']
        for x in want['results']:
            for k in ('footprints_moved', 'tracks_created', 'zones_created', 'drawings_created', 'items_removed'): tally[k] += x[k]
        notes, more = judge(before, want, after, g)
        if notes:
            # KiCad walks sets of pointers, so its answer depends on where its items lie in memory. Ours has to be
            # one it gives when it reads the same board in another order.
            for t in [before] * 4 + list(shuffled(before)):
                again, other = judge(before, *play(t, q), g)
                if not again: notes, more = [], other + collections.Counter(['cases KiCad answers in more than one way']); break
        tally += more
        if not notes: continue
        bad += 1
        if shown < int(os.environ.get('SHOW', 3)):
            shown += 1
            print('case %d %s' % (n, json.dumps(q))); print('  ' + '\n  '.join(notes))
            if os.environ.get('DUMP'):
                for tag, x in (('', before), ('.fork', after), ('.ours', g['board'] or before)): Path(os.environ['DUMP'] + '/%d%s.kicad_pcb' % (n, tag)).write_text(x)
for k, v in sorted(tally.items()): print('%7d  %s' % (v, k))
print('%d runs, %d differ' % (len(cases), bad))
sys.exit(bool(bad) or len(got) != len(cases))
