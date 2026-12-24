#!/usr/bin/env python3
"""Compare Blood's DRC with live `kicad-cli pcb drc` on random drawings next to copper, silk, text and board edges.
drawing_drc_oracle.py PROBE KICAD_CLI [BOARDS] [SEED] [KIND...]. PROBE is drc_probe.check. Boards lie in a temporary directory.
Each board holds a grid of patches: one drawing with a few neighbours. Findings are matched by type, items, severity, distance
and, to the nanometre, the place of the marker."""
import collections, concurrent.futures as cf, json, os, random, re, subprocess, sys, tempfile, uuid
from pathlib import Path
probe, cli = sys.argv[1:3]
boards = int(sys.argv[3]) if len(sys.argv) > 3 else 40
seed = int(sys.argv[4]) if len(sys.argv) > 4 else 1
KINDS = ['ellipse', 'ellipse_arc', 'fp_ellipse', 'fp_ellipse_arc', 'aligned', 'orthogonal', 'radial', 'leader', 'center', 'text_box', 'fp_text_box', 'table', 'barcode', 'fp_barcode']
kinds = sys.argv[5:] or KINDS[:-2]  # barcodes only when asked for
W, N, M = 24, 5, 5


class Board:
    def __init__(self, n):
        self.r = random.Random(seed * 100003 + n); self.kind = {}; self.out = []
        r = self.r
        self.out.append('(gr_rect (start -20 -20) (end %d %d) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "%s"))' % (N * W, M * W, self.id('edge')))
        for i in range(N * M): self.patch(i % N * W, i // N * W, r.choice(kinds))

    def id(self, what):
        u = str(uuid.UUID(int=self.r.getrandbits(128), version=4)); self.kind[u] = what
        return u
    def c(self, r=5): return round(self.r.uniform(-r, r), self.r.choice([1, 3, 6]))
    def deg(self): return self.r.choice([0, 0, 90, 180, 270, 30, 45, round(self.r.uniform(-180, 180), 2)])
    def fx(self, extra=''):
        r = self.r; s = r.choice([1, 1, .7, 1.5])
        j = r.choice(['', '', '(justify left)', '(justify right)', '(justify left top)', '(justify bottom)', '(justify mirror)'])
        return '(effects (font (size %s %s) (thickness %s)%s)%s%s)' % (s, r.choice([s, s, 1]), r.choice([.1, .15, .2]), r.choice(['', '', ' (bold yes)', ' (italic yes)']), j, extra)

    def patch(self, x, y, kind):
        r = self.r
        p = lambda dx, dy: '%.6f %.6f' % (x + dx, y + dy)
        layer = r.choice(['F.Cu', 'F.Cu', 'F.Cu', 'B.Cu', 'F.SilkS', 'F.SilkS', 'F.SilkS', 'F.Mask', 'F.Fab', 'F.CrtYd'])
        net = '(net "%s")' % r.choice('ABC') if layer.endswith('Cu') and chance(r, .6) else ''
        u = self.id(kind)
        pen = r.choice([0, .05, .1, .1, .2, .4])
        tail = '(stroke (width %s) (type %s))' % (pen, r.choice(['solid', 'default', 'dash']))
        words = r.choice(['ab', 'Hello World', 'x', 'two words\\nmore', '12.5'])
        if 'ellipse' in kind:
            a = round(r.uniform(.5, 5), 3); b = round(r.uniform(.2, a), 3)
            f = kind.startswith('fp')
            at = '%s %s' % (self.c(1), self.c(1)) if f else p(self.c(1), self.c(1))
            t = '(%s_%s (center %s) (major_radius %s) (minor_radius %s) (rotation_angle %s)' % ('fp' if f else 'gr', kind.replace('fp_', ''), at, a, b, self.deg())
            if 'arc' in kind: s = r.uniform(-180, 180); t += ' (start_angle %.4f) (end_angle %.4f)' % (s, s + r.uniform(10, 350))
            t += tail + ('' if 'arc' in kind else '(fill %s)' % r.choice(['yes', 'no'])) + '(layer "%s") %s (uuid "%s"))' % (layer, '' if f else net, u)
        elif 'text_box' in kind:
            f = kind.startswith('fp'); w, h = round(r.uniform(4, 9), 3), round(r.uniform(2, 6), 3)
            q = (lambda dx, dy: '%.6f %.6f' % (dx, dy)) if f else p
            t = '(%s "%s" (start %s) (end %s) (margins %s %s %s %s) (angle %s) (layer "%s") (uuid "%s") %s (border %s) %s)' % (
                'fp_text_box' if f else 'gr_text_box', words, q(-w / 2, -h / 2), q(w / 2, h / 2), *[r.choice([.5, 1, .2]) for _ in range(4)], r.choice([0, 0, 90, 180, 270]), layer, u, self.fx(), r.choice(['yes', 'no']), tail)
        elif kind == 'table':
            cols, rows = r.choice([(1, 1), (2, 2), (3, 2)])
            cw, rh = r.choice([2, 3]), r.choice([1.5, 2])
            yn = lambda: r.choice(['yes', 'yes', 'no'])
            t = '(table (column_count %d) (uuid "%s") (layer "%s") (border (external %s) (header %s) (stroke (width %s) (type solid))) (separators (rows %s) (cols %s) (stroke (width %s) (type solid))) (column_widths %s) (row_heights %s) (cells ' % (
                cols, u, layer, yn(), yn(), r.choice([.1, .3]), yn(), yn(), r.choice([.1, .3]), ' '.join([str(cw)] * cols), ' '.join([str(rh)] * rows))
            for j in range(rows):
                for i in range(cols):
                    t += '(table_cell "%s" (start %s) (end %s) (margins 0.2 0.2 0.2 0.2) (span 1 1) (layer "%s") (uuid "%s") %s)' % (r.choice(['c1', 'x', '']), p(i * cw - 3, j * rh - 2), p(i * cw - 3 + cw, j * rh - 2 + rh), layer, self.id('table_cell'), self.fx())
            t += '))'
        elif kind.endswith('barcode'):
            t = '(barcode (at %s %s) (layer "%s") (size %s %s) (text "%s") (text_height 1) (type %s) (ecc_level L) (hide %s) (knockout %s) (margins 0 0) (uuid "%s"))' % (p(0, 0), self.deg(), layer, *(r.choice([(5, 5), (8, 3)])), r.choice(['AB12', 'A${LAYER}', '7']), r.choice(['qr', 'code39', 'code128', 'datamatrix', 'microqr']), r.choice(['yes', 'no']), r.choice(['yes', 'no', 'no']), u)
        else:
            a, b = (self.c(3), self.c(3)), (self.c(4), self.c(4))
            t = '(dimension (type %s) (layer "%s") (uuid "%s") (pts (xy %s) (xy %s))' % (kind, layer, u, p(*a), p(*b))
            if kind in ('aligned', 'orthogonal'): t += '(height %s)' % self.c(4)
            if kind == 'orthogonal': t += '(orientation %d)' % r.choice([0, 1])
            if kind == 'radial': t += '(leader_length %s)' % r.choice([1, 2.5])
            if kind != 'center':
                t += '(format (prefix "") (suffix "") (units %d) (units_format %d) (precision %d)%s)' % (r.choice([0, 1, 2, 3]), r.choice([0, 1, 2]), r.choice([0, 2, 4]), r.choice(['', ' (override_value "7.7")', ' (suppress_zeroes yes)']))
            t += '(style (thickness %s) (arrow_length %s) (text_position_mode %d)' % (r.choice([.1, .2]), r.choice([1.27, .6]), r.choice([0, 1, 2]))
            if kind in ('aligned', 'orthogonal'): t += '(arrow_direction %s) (extension_height 0.58642)' % r.choice(['inward', 'outward'])
            if kind == 'leader': t += '(text_frame %d)' % r.choice([0, 1, 2])
            t += '(extension_offset %s)%s)' % (r.choice([0, .5]), r.choice(['', ' (keep_text_aligned yes)']) if kind != 'center' else '')
            if kind != 'center': t += '(gr_text "%s" (at %s %s) (layer "%s") (uuid "%s") %s)' % (words, p(self.c(4), self.c(4)), self.deg(), layer, u, self.fx())
            t += ')'
        if kind.startswith('fp_'):
            t = '(footprint "t:X" (layer "F.Cu") (uuid "%s") (at %s %s) (attr board_only exclude_from_pos_files exclude_from_bom) %s)' % (self.id('footprint'), p(0, 0), self.deg(), t)
        self.out.append(t)
        cu = layer if layer.endswith('Cu') else r.choice(['F.Cu', 'B.Cu'])
        for _ in range(r.choice([1, 2, 3, 4])):
            k = r.choice(['segment', 'via', 'pad', 'npth', 'line', 'text', 'cut', 'arc', 'poly'])
            v = self.id(k); a, b = p(self.c(6), self.c(6)), p(self.c(6), self.c(6)); n = r.choice('ABC')
            any_ = r.choice([layer, 'F.SilkS', 'F.Cu'])
            if k == 'segment': s = '(segment (start %s) (end %s) (width 0.2) (layer "%s") (net "%s") (uuid "%s"))' % (a, b, cu, n, v)
            elif k == 'arc': s = '(gr_arc (start %s) (mid %s) (end %s) (stroke (width 0.15) (type solid)) (layer "%s") (uuid "%s"))' % (a, p(self.c(6), self.c(6)), b, any_, v)
            elif k == 'via': s = '(via (at %s) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "%s") (uuid "%s"))' % (a, n, v)
            elif k in ('pad', 'npth'):
                form = '"1" smd rect (at 0 0 30) (size 1.2 0.8) (layers "F.Cu" "F.Mask" "F.Paste") (net "%s")' % n if k == 'pad' else '"" np_thru_hole circle (at 0 0) (size 1 1) (drill 1) (layers "*.Cu" "*.Mask")'
                s = '(footprint "t:P" (layer "F.Cu") (uuid "%s") (at %s) (attr board_only exclude_from_pos_files exclude_from_bom) (pad %s (uuid "%s")))' % (self.id('footprint'), a, form, v)
            elif k == 'line': s = '(gr_line (start %s) (end %s) (stroke (width 0.12) (type solid)) (layer "%s") (uuid "%s"))' % (a, b, any_, v)
            elif k == 'text': s = '(gr_text "%s" (at %s %s) (layer "%s") (uuid "%s") %s)' % (r.choice(['ab', 'silk']), a, self.deg(), any_, v, self.fx())
            elif k == 'cut': s = '(gr_circle (center %s) (end %s) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "%s"))' % (p(*(q := (self.c(6), self.c(6)))), p(q[0] + .6, q[1]), v)
            else: s = '(gr_poly (pts (xy %s) (xy %s) (xy %s)) (stroke (width 0.1) (type solid)) (fill yes) (layer "%s") (uuid "%s"))' % (a, b, p(self.c(6), self.c(6)), any_, v)
            self.out.append(s)

    def text(self):
        return '(kicad_pcb (version 20260513) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (27 "Margin" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user)) (setup (pad_to_mask_clearance 0)) (net 0 "") %s\n)' % '\n'.join(self.out)


def chance(r, p): return r.random() < p
RULES = '(version 1)\n(rule phys (constraint physical_clearance (min 0.15mm)) (condition "A.Layer == \'F.Fab\' || A.Layer == \'F.CrtYd\'"))\n(rule texts (constraint text_height (min 0.8mm)) (constraint text_thickness (min 0.12mm)))\n(rule lines (constraint disallow graphic) (condition "A.Layer == \'B.Cu\'"))\n'
PRO = '{"meta":{"filename":"x.kicad_pro","version":3},"board":{"design_settings":{"rules":{"min_silk_clearance":0.1,"min_copper_edge_clearance":0.3},"rule_severities":{"silk_edge_clearance":"warning","text_height":"warning","text_thickness":"warning"}}},"net_settings":{"classes":[{"name":"Default","clearance":0.2,"track_width":0.2,"via_diameter":0.8,"via_drill":0.4}]}}'
SKIP = ('unconnected_items', 'lib_footprint_issues', 'lib_footprint_mismatch', 'track_dangling', 'via_dangling', 'invalid_outline')


def run(n):
    b = Board(n); d = root / str(n); d.mkdir()
    (d / 'x.kicad_pcb').write_text(b.text()); (d / 'x.kicad_pro').write_text(PRO); (d / 'x.kicad_dru').write_text(RULES)
    # Saved once by KiCad, which works out the texts of dimensions; both sides read that file.
    r = subprocess.run([cli, 'pcb', 'upgrade', '--force', str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    r = subprocess.run([cli, 'pcb', 'drc', '--format', 'json', '--severity-all', '--all-track-errors', '-o', str(d / 'drc.json'), str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if not (d / 'drc.json').exists(): return b, None, (r.stdout + r.stderr)[-300:]
    want, got = collections.defaultdict(list), collections.defaultdict(list)
    num = lambda s: round(float(s), 4)
    for v in json.load(open(d / 'drc.json'))['violations']:
        if v['type'] in SKIP: continue
        m = re.search(r'actual (-?[\d.]+) mm', v['description'])
        want[v['type'], tuple(sorted(i['uuid'] for i in v['items'])), v['severity']].append((num(m[1]) if m else None, v['description'], (round(v['pos']['x'] * 1e6), round(v['pos']['y'] * 1e6)) if 'pos' in v else None))
    q = subprocess.run([probe, str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if q.returncode: return b, None, 'ours: ' + (q.stdout + q.stderr)[-300:]
    for l in q.stdout.splitlines():
        if l[0] == '#': continue
        f = l.split(' ')
        if f[0] in SKIP: continue
        got[f[0], tuple(sorted(x for x in f[7:9] if x)), f[1]].append((num(int(f[5]) / 1e6), l, (int(f[2]), int(f[3]))))
    return b, want, got


with tempfile.TemporaryDirectory(dir=os.environ.get('KEEP')) as tmp:
    root = Path(os.environ.get('DUMP') or tmp)
    with cf.ThreadPoolExecutor(8) as pool: done = list(pool.map(run, range(boards)))
bad, tally, shown = 0, collections.defaultdict(collections.Counter), 0
for n, (b, want, got) in enumerate(done):
    if want is None: print('board %d: %s' % (n, got)); bad += 1; continue
    differs = False
    count = collections.Counter(k[0] for k in want)
    for key in sorted(set(want) | set(got)):
        w, g = want.get(key, []), got.get(key, [])
        name = lambda u: b.kind.get(u, '?')
        what = next((name(u) for u in key[1] if name(u) in KINDS + ['table_cell']), '-')
        c = tally[what, key[0]]
        c['kicad'] += len(w); c['same'] += min(len(w), len(g))
        why = 'missing' if len(w) > len(g) else 'extra' if len(g) > len(w) else ''
        if not why and any(x[0] is not None and abs(x[0] - y[0]) > .001 and not (key[0] in ('silk_overlap', 'silk_over_copper') and y[0] < x[0]) for x, y in zip(sorted(w, key=str), sorted(g, key=str))): why = 'distance'
        if why == 'extra' and count[key[0]] >= 199: why = ''
        if not why and len(w) == len(g) and all(x[2] for x in w) and sorted(x[2] for x in w) != sorted(x[2] for x in g): why = 'place'
        if not why: continue
        c[why] += 1; differs = True
        if re.search(os.environ.get("ONLY", "."), "%s %s %s" % (why, key[0], [name(u) for u in key[1]])) and shown < int(os.environ.get('SHOW', 6)): shown += 1; print('board %d %s %s %s\n   kicad %s\n   ours  %s' % (n, why, key[0], [(name(u), u) for u in key[1]], w, [x[1] for x in g]))
    bad += differs
print('%-16s %-26s %6s %6s %7s %6s %8s %6s' % ('drawing', 'finding', 'kicad', 'same', 'missing', 'extra', 'distance', 'place'))
for (k, t), c in sorted(tally.items()): print('%-16s %-26s %6d %6d %7d %6d %8d %6d' % (k, t, *(c[x] for x in ('kicad', 'same', 'missing', 'extra', 'distance', 'place'))))
print('%d boards, %d differ' % (boards, bad))
