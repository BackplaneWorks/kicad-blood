"""Compares which placed footprints differ from their library with KiCad.
library_oracle.py KICAD_CLI PROBE BOARDS SEED [stock|made]. PROBE is drc_probe.check. Each board places 30 footprints, from KiCad's own
libraries (KICAD_SHARE) and made up here, turned and flipped, and changes one thing in most of them. DUMP=dir keeps the boards.
SINGLE=1 gives made up footprints one part each. NEW=1 writes the format of footprints with a scale, with padstacks and scaled copies. STRAIGHT=1 leaves the sides of polygons straight."""
import collections, copy, json, math, os, random, re, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); ONLY = sys.argv[5] if len(sys.argv) > 5 else ''
SHARE = Path(os.environ['KICAD_SHARE'])
ROOT = Path(os.environ.get('DUMP') or tempfile.mkdtemp())
ARCS = 'STRAIGHT' not in os.environ; NEW = 'NEW' in os.environ; VERSION = 20261031 if NEW else 20260513
STOCK = sorted(SHARE.glob('footprints/*.pretty/*.kicad_mod'))

def read(text):
    stack = [[]]
    for t in re.findall(r'"(?:\\.|[^"\\])*"|[()]|[^\s()"]+', text):
        if t == '(': stack.append([])
        elif t == ')': x = stack.pop(); stack[-1].append(x)
        else: stack[-1].append(t)
    return stack[0][0]
def show(x): return '(' + ' '.join(show(y) if isinstance(y, list) else y for y in x) + ')'
def kids(x, name): return [y for y in x if isinstance(y, list) and y and y[0] == name]
def walk(x, path=()):
    yield x, path
    for y in x:
        if isinstance(y, list): yield from walk(y, path + (x[0],))
num = lambda v: ('%.6f' % v).rstrip('0').rstrip('.') if round(v, 6) else '0'
POINTS = {'start', 'mid', 'end', 'center', 'xy'}
def swap(l):
    s = l.strip('"')
    return '"%s"' % ({'F': 'B', 'B': 'F'}[s[0]] + s[1:] if s[:2] in ('F.', 'B.') else s)

def place(tree, x, y, deg, back, scale=('1', '1')):
    """The same footprint on a board, as KiCad writes it: children relative and mirrored, pad angles and zones absolute."""
    t = copy.deepcopy(tree); c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    for item in [i for i in t[2:] if isinstance(i, list)]:
        zone = item[0] == 'zone'; pad = item[0] == 'pad'
        for n, path in list(walk(item)):
            if n[0] in POINTS and len(n) > 2:
                a, b = float(n[1]), float(n[2])
                if back: b = -b
                if zone and not NEW: a, b = x + a * c + b * s, y - a * s + b * c
                n[1:3] = [num(a), num(b)]
            if n[0] == 'at' and item[0] == 'point': n[2] = num(-float(n[2]) if back else float(n[2])); continue
            if n[0] == 'at' and len(path) == 1:
                a = float(n[3]) if len(n) > 3 else 0.
                n[1:] = [n[1], num(-float(n[2]) if back else float(n[2])), num((-a if back else a) + deg)]
                if item[0] == 'barcode': a, b = float(n[1]), float(n[2]); n[1:3] = [num(x + a * c + b * s), num(y - a * s + b * c)]
            if back and n[0] in ('offset', 'rect_delta') and pad: n[2] = num(-float(n[2]))
            if back and n[0] == 'chamfer': n[1:] = [w.replace('top', '#').replace('bottom', 'top').replace('#', 'bottom') for w in n[1:]]
            if back and n[0] == 'hatch_orientation': n[1] = num(-float(n[1]) % 360)
            if back and n[0] == 'rotation_angle': n[1] = num(-float(n[1]))
            if back and n[0] in ('layer', 'layers') and 'options' not in path: n[1:] = [swap(w) if isinstance(w, str) and '*' not in w and '&' not in w else w for w in n[1:]]
    if back: kids(t, 'layer')[0][1] = '"B.Cu"'
    for old in kids(t, 'transform'): t.remove(old)
    t.insert(3, ['transform', ['translate', num(x), num(y)], ['rotate', num(deg)], ['scale', *scale]] if NEW else ['at', num(x), num(y), num(deg)])
    return t

def stack(r, v, same):
    """What a pad has on its other layers. `same` repeats the front."""
    def face():
        if r.random() < .4: return same
        f = r.choice(['rect', 'oval', 'circle', 'roundrect', 'trapezoid', 'chamfer', 'custom']); w = v(1, 2)
        t = '(shape %s) (size %s %s)' % ('roundrect' if f == 'chamfer' else f, w, w if f == 'circle' else v(1, 2))
        if r.random() < .3: t += '(offset %s %s)' % (v(-.2, .2), v(-.2, .2))
        if f == 'trapezoid': t += '(rect_delta 0 %s)' % v(.1, .4)
        if f in ('roundrect', 'chamfer'): t += '(roundrect_rratio %s)' % v(.05, .5)
        if f == 'chamfer': t += '(chamfer_ratio %s) (chamfer top_left)' % v(.1, .4)
        if f == 'custom': t += '(options (anchor rect)) (primitives (gr_line (start 0 0) (end %s %s) (width 0.2)))' % (v(-1, 1), v(-1, 1))
        return t
    if r.random() < .5: return '(padstack (mode front_inner_back) (layer "Inner" %s) (layer "B.Cu" %s))' % (face(), face())
    return '(padstack (mode custom) %s)' % ' '.join('(layer "%s" %s)' % (q, face()) for q in ['In1.Cu', 'In2.Cu', 'B.Cu'] if r.random() < .8)

def outline(r, reach, corners):
    """The points of a polygon, some of its sides bent into arcs."""
    p = [(round(r.uniform(-reach, reach), 3), round(r.uniform(-reach, reach), 3)) for _ in range(corners)]; out = []; k = 0
    while k < corners:
        a, b = p[k], p[(k + 1) % corners]
        if ARCS and k + 1 < corners and a != b and r.random() < .5:
            bow = r.choice([.02, .2, .5, .8]) * r.choice([-1, 1]); m = ((a[0] + b[0]) / 2 - (b[1] - a[1]) * bow, (a[1] + b[1]) / 2 + (b[0] - a[0]) * bow)
            out.append('(arc (start %s %s) (mid %s %s) (end %s %s))' % tuple(num(q) for q in (*a, *m, *b))); k += r.choice([1, 2])
        else: out.append('(xy %s %s)' % (num(a[0]), num(a[1]))); k += 1
    return ' '.join(out)

def made(r, name):
    """A footprint with the parts that KiCad's own libraries rarely have."""
    v = lambda a, b: num(round(r.uniform(a, b), 3)); one = r.choice; out = []
    pt = lambda: '%s %s' % (v(-4, 4), v(-4, 4)); lay = lambda: one(['F.SilkS', 'F.Fab', 'F.Cu', 'B.Cu', 'F.CrtYd', 'Dwgs.User'])
    pen = lambda: '(stroke (width %s) (type %s))' % (v(.05, .3), one(['solid', 'solid', 'dash']))
    for k in range(r.randint(1, 4)):
        f = one(['line', 'arc', 'circle', 'rect', 'round', 'poly', 'curve', 'ellipse', 'ellipse_arc'])
        e = '(layer "%s"))' % lay()
        if f == 'line': out.append('(fp_line (start %s) (end %s) %s %s' % (pt(), pt(), pen(), e))
        if f == 'arc':
            q, a, b, cx, cy = r.uniform(.8, 3), r.uniform(0, 360), r.uniform(30, 300), r.uniform(-2, 2), r.uniform(-2, 2)
            out.append('(fp_arc %s %s %s' % (' '.join('(%s %.4f %.4f)' % (z, cx + q * math.cos(math.radians(a + b * w)), cy + q * math.sin(math.radians(a + b * w))) for z, w in (('start', 0), ('mid', .5), ('end', 1))), pen(), e))
        if f == 'circle': out.append('(fp_circle (center %s) (end %s) %s (fill %s) %s' % (pt(), pt(), pen(), one(['yes', 'no']), e))
        if f in ('rect', 'round'): out.append('(fp_rect (start -%s -%s) (end %s %s) %s %s (fill %s) %s' % (v(1, 3), v(1, 3), v(1, 3), v(1, 3), '(radius %s)' % v(.1, .5) if f == 'round' else '', pen(), one(['yes', 'no']), e))
        if f == 'poly': out.append('(fp_poly (pts %s) %s (fill %s) %s' % (outline(r, 4, r.randint(3, 5)), pen(), one(['yes', 'no']), e))
        if f == 'curve': out.append('(fp_curve (pts %s) %s %s' % (' '.join('(xy %s)' % pt() for _ in range(4)), pen(), e))
        if f.startswith('ellipse'): out.append('(fp_%s (center %s) (major_radius %s) (minor_radius %s) (rotation_angle %s) %s %s %s %s' % (f, pt(), v(2, 3), v(.5, 1.5), one(['0', v(0, 180)]), '(start_angle %s) (end_angle %s)' % (v(0, 90), v(120, 300)) if f == 'ellipse_arc' else '', pen(), '(fill no)' if f == 'ellipse' else '', e))
    for k in range(r.randint(1, 4)):
        f = one(['rect', 'oval', 'circle', 'roundrect', 'trapezoid', 'custom', 'chamfer']); hole = r.random() < .4; w, h = v(1, 2), v(1, 2)
        t = '(pad "%s" %s %s (at %s %s) (size %s %s)' % (one(['1', '2', 'A1']), 'thru_hole' if hole else 'smd', 'roundrect' if f == 'chamfer' else f, pt(), one(['0', '90', '30', '45']), w, w if f == 'circle' else h)
        if f == 'trapezoid': t += '(rect_delta %s)' % one([v(.1, .4) + ' 0', '0 ' + v(.1, .4)])
        if hole: t += '(drill %s%s)' % (one(['0.5', 'oval 0.5 0.8']), ' (offset %s %s)' % (v(-.2, .2), v(-.2, .2)) if r.random() < .4 else '')
        t += '(property %s)' % one(['pad_prop_bga', 'pad_prop_testpoint', 'pad_prop_heatsink']) if r.random() < .3 else ''
        t += '(layers %s)' % ('"*.Cu" "*.Mask"' if hole else '"F.Cu" "F.Mask" "F.Paste"')
        if hole and r.random() < .6: t += '(remove_unused_layers yes) (keep_end_layers %s)' % one(['yes', 'no'])
        if f in ('roundrect', 'chamfer'): t += '(roundrect_rratio %s)' % v(0 if f == 'chamfer' else .05, .5)
        if f == 'chamfer': t += '(chamfer_ratio %s) (chamfer %s)' % (v(.1, .4), ' '.join(r.sample(['top_left', 'top_right', 'bottom_left', 'bottom_right'], r.randint(1, 4))))
        if r.random() < .3: t += '(die_length %s)' % v(.1, 3)
        if r.random() < .3: t += '(solder_mask_margin %s)' % v(.01, .2)
        if r.random() < .3: t += '(clearance %s)' % v(.1, .3)
        if r.random() < .3: t += '(zone_connect %s) (thermal_bridge_angle 45)' % one('012')
        if f == 'custom':
            t += '(options (clearance %s) (anchor %s)) (primitives' % (one(['outline', 'convexhull']), one(['circle', 'rect']))
            for _ in range(r.randint(1, 3)):
                p2 = lambda: '%s %s' % (v(-1.5, 1.5), v(-1.5, 1.5)); g = one(['poly', 'line', 'circle', 'rect', 'arc', 'curve'])
                if g == 'poly': t += '(gr_poly (pts %s) (width %s) (fill yes))' % (outline(r, 1.5, 3), one(['0', '0.1']))
                if g == 'line': t += '(gr_line (start %s) (end %s) (width 0.2))' % (p2(), p2())
                if g == 'circle': t += '(gr_circle (center %s) (end %s) (width 0.1) (fill %s))' % (p2(), p2(), one(['yes', 'no']))
                if g == 'rect': t += '(gr_rect (start %s) (end %s) (width 0.1) (fill %s))' % (p2(), p2(), one(['yes', 'no']))
                if g == 'arc': t += '(gr_arc (start 0 0) (mid 0.5 0.3) (end 1 0) (width 0.2))'
                if g == 'curve': t += '(gr_curve (pts %s) (width 0.1))' % ' '.join('(xy %s)' % p2() for _ in range(4))
            t += ')'
        if NEW and hole and r.random() < .6: t += stack(r, v, '(shape %s) (size %s %s)' % (f if f not in ('chamfer', 'custom') else 'rect', w, w if f == 'circle' else h))
        out.append(t + ')')
    for k in range(one([0, 0, 1, 1, 2])):
        rule = r.random() < .5
        t = '(zone (layers %s) %s (hatch edge 0.5) %s (connect_pads %s (clearance %s)) (min_thickness %s)' % (one(['"F.Cu"', '"*.Cu"', '"F.Cu" "B.Cu"', '"F.Cu" "In1.Cu"']), one(['', '(name "z")']), one(['', '(priority 2)']), one(['', 'yes', 'no', 'thru_hole_only']), v(.1, .5), v(.1, .3))
        if rule: t += '(keepout %s)' % ' '.join('(%s %s)' % (q, one(['allowed', 'not_allowed'])) for q in ('tracks', 'vias', 'pads', 'copperpour', 'footprints'))
        t += '(fill %s (thermal_gap %s) (thermal_bridge_width %s)' % (one(['', '(mode hatch)']) if not rule else '', v(.2, .5), v(.3, .6))
        if not rule:
            t += one(['', '(smoothing chamfer) (radius 0.3)', '(smoothing fillet) (radius 0.2)']) + one(['', '(island_removal_mode 1)', '(island_removal_mode 2) (island_area_min 3)'])
            if '(mode hatch)' in t: t += '(hatch_thickness %s) (hatch_gap %s) (hatch_orientation %s) %s (hatch_border_algorithm hatch_thickness) (hatch_min_hole_area %s)' % (v(.3, 1), v(.5, 1.5), one(['0', '45']), one(['', '(hatch_smoothing_level 2) (hatch_smoothing_value 0.3)']), v(.1, .9))
        t += ') (polygon (pts %s))' % (outline(r, 4, 4) if ARCS and r.random() < .7 else ' '.join('(xy %s)' % q for q in ('-%s -%s' % (v(1, 4), v(1, 4)), '%s -%s' % (v(1, 4), v(1, 4)), '%s %s' % (v(1, 4), v(1, 4)), '-%s %s' % (v(1, 4), v(1, 4)))))
        out.append(t + ')')
    if r.random() < .3:
        out.append('(barcode (at %s %s) (layer "%s") (size 5 5) (text "%s") (text_height 1) (type %s) (ecc_level %s) (hide yes) (knockout no))' % (pt(), one(['0', '90']), one(['F.SilkS', 'F.Fab']), one(['AB', 'X1']), one(['qr', 'code39']), one('LM')))
    r.shuffle(out)
    if 'SINGLE' in os.environ: out = out[:1]
    return read('(footprint "%s" (version %d) (generator "o") (layer "F.Cu") (attr %s) %s %s)' % (name, VERSION, one(['smd', 'through_hole']) + one(['', ' allow_soldermask_bridges', ' exclude_from_bom']), one(['', '(clearance 0.2)']), ' '.join(out)))

TOGGLE = [('yes', 'no'), ('allowed', 'not_allowed'), ('rect', 'oval'), ('solid', 'dash'), ('smd', 'thru_hole'), ('circle', 'rect'), ('outline', 'convexhull'), ('chamfer', 'fillet'), ('top_left', 'top_right'), ('pad_prop_bga', 'pad_prop_testpoint'), ('"F.Cu"', '"B.Cu"'), ('"F.SilkS"', '"F.Fab"'), ('"F.Mask"', '"B.Mask"'), ('"1"', '"2"'), ('"AB"', '"X1"'), ('qr', 'code39')]
SWAP = {**{a: b for a, b in TOGGLE}, **{b: a for a, b in reversed(TOGGLE)}}
TEXTS = {'property', 'fp_text', 'descr', 'tags', 'model', 'at#', 'version', 'embedded_fonts', 'uuid', 'effects', 'generator'}
def change(r, t):
    """One change to a placed footprint. Returns what it was."""
    parts = [(n, path) for n, path in walk(t) if len(path) and not (set(path) | {n[0]}) & TEXTS and not (n[0] == 'at' and len(path) == 1)]
    for _ in range(50):
        n, path = r.choice(parts); way = r.random()
        if way < .6:
            at = [k for k, w in enumerate(n[1:], 1) if isinstance(w, str) and re.fullmatch(r'-?[\d.]+', w)]
            if not at or n[0] in ('version', 'priority', 'zone_connect', 'island_removal_mode', 'hatch_smoothing_level'): continue
            k = r.choice(at); d = r.choice([.000004, .000009, .000011, .00003, .0004, .0006, .05]) * r.choice([-1, 1])
            v = float(n[k]) + d
            if v <= 0 and float(n[k]) > 0: continue
            n[k] = num(v); return '%s %s%+.6f' % ('/'.join(path[1:] + (n[0],)), '', d)
        if way < .85:
            at = [k for k, w in enumerate(n[1:], 1) if isinstance(w, str) and w in SWAP]
            if not at or n[0] in ('layer', 'layers') and 'zone' in path and 0: continue
            k = r.choice(at); old = n[k]; n[k] = SWAP[old]; return '%s %s to %s' % ('/'.join(path[1:] + (n[0],)), old, n[k])
        if way < .95:
            if n[0] in ('pts', 'xy', 'start', 'end', 'mid', 'center', 'layer', 'layers', 'at', 'size', 'polygon', 'stroke', 'width', 'drill', 'fill', 'options', 'connect_pads', 'keepout', 'type', 'text', 'major_radius', 'minor_radius', 'rotation_angle', 'start_angle', 'end_angle') or 'keepout' in path or 'transform' in path: continue
            for m, _ in walk(t):
                for k, w in enumerate(m):
                    if w is n: del m[k]; return 'without %s' % '/'.join(path[1:] + (n[0],))
        else:
            top = [k for k, w in enumerate(t) if isinstance(w, list) and (w[0].startswith('fp_') or w[0] in ('pad', 'zone')) and w[0] != 'fp_text']
            if len(top) < 2: continue
            a, b = r.sample(top, 2); t[a], t[b] = t[b], t[a]; return 'order'
    return ''

def mark(t, ident):
    for n, path in walk(t):
        if len(path) == 1 and (n[0] in ('pad', 'zone', 'property', 'barcode', 'point') or n[0].startswith('fp_')):
            for u in kids(n, 'uuid'): n.remove(u)
            n.append(['uuid', ident()])

def one(k):
    r = random.Random(S * 100000 + k); d = ROOT / ('%d_%d' % (S, k)); (d / 'L.pretty').mkdir(parents=True, exist_ok=True)
    ident = lambda: '"%s"' % uuid.UUID(int=r.getrandbits(128), version=4)
    out, said, spare = [], {}, []
    inner = r.random() < .5
    for q in range(30):
        stock = ONLY == 'stock' or ONLY != 'made' and r.random() < .5
        name = 'F%d' % q
        if stock:
            f = r.choice(STOCK)
            if f.stat().st_size > 60000: f = r.choice([x for x in r.sample(STOCK, 20) if x.stat().st_size < 60000])
            tree = read(f.read_text()); tree[1] = '"%s"' % name
        else: tree = made(r, name)
        size = r.choice([('1', '1'), ('1', '1'), ('1.5', '1.5'), ('1.2', '0.8'), ('0.5', '2')]) if NEW else ('1', '1')
        if NEW and r.random() < .5: tree.insert(3, ['transform', ['translate', '0', '0'], ['rotate', '0'], ['scale', *size]])
        (d / 'L.pretty' / (name + '.kicad_mod')).write_text(show(tree))
        back = r.random() < .4
        t = place(tree, 40 + 60 * (q % 6), 40 + 60 * (q // 6), r.choice([0, 90, 180, 270, 45, 30.5, 123.4]), back, size)
        t[1] = '"L:%s"' % name; t = [x for x in t if not (isinstance(x, list) and x[0] in ('version', 'generator', 'generator_version'))]
        plain = copy.deepcopy(t); what = change(r, t) if r.random() < .75 else 'same'
        mark(t, ident); mark(plain, ident)
        u = ident(); t.insert(2, ['uuid', u]); plain.insert(2, ['uuid', u]); out.append(show(t)); spare.append(show(plain)); said[u.strip('"')] = ('back ' if back else 'front ') + ('stock ' if stock else 'made ') + what
    layers = '(layers (0 "F.Cu" signal) %s (2 "B.Cu" signal) (9 "F.Adhes" user) (11 "B.Adhes" user) (13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (17 "Dwgs.User" user) (19 "Cmts.User" user) (21 "Eco1.User" user) (23 "Eco2.User" user) (25 "Edge.Cuts" user) (27 "Margin" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user))' % ('(4 "In1.Cu" signal) (6 "In2.Cu" signal)' if inner else '')
    (d / 'x.kicad_pro').write_text('{}'); (d / 'fp-lib-table').write_text('(fp_lib_table (version 7) (lib (name "L")(type "KiCad")(uri "${KIPRJMOD}/L.pretty")(options "")(descr "")))')
    for _ in range(31):
        (d / 'd.json').unlink(missing_ok=True)
        (d / 'x.kicad_pcb').write_text('(kicad_pcb (version %d) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") %s (setup)\n%s)' % (VERSION, layers, '\n'.join(out)))
        p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', str(d / 'd.json'), str(d / 'x.kicad_pcb')], capture_output=True, text=True)
        # A change that KiCad cannot read is taken back.
        at = re.search(r'line:? (\d+)', p.stdout + p.stderr)
        if (d / 'd.json').exists() or not at: break
        q = int(at[1]) - 2
        if not 0 <= q < len(out) or out[q] == spare[q]: break
        out[q] = spare[q]; u = list(said)[q]; said[u] = ' '.join(said[u].split()[:2]) + ' same'
    if not (d / 'd.json').exists(): return k, None, p.stdout + p.stderr, said, inner
    want = {i['uuid'] for v in json.load(open(d / 'd.json'))['violations'] if v['type'].startswith('lib_footprint') for i in v['items']}
    o = subprocess.run([P, str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if o.returncode: return k, None, 'ours %d %s' % (o.returncode, o.stderr[-200:]), said, inner
    got = {w for l in o.stdout.splitlines() if l.startswith('lib_footprint') for w in l.split() if w in said}
    return k, want, got, said, inner

if __name__ == '__main__':
    tally = collections.Counter(); wrong = collections.defaultdict(list); unread = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, want, got, said, inner in ex.map(one, range(N)):
            if want is None:
                unread += 1
                if unread < 6: print(k, got.strip()[:300])
                continue
            for u, what in said.items():
                tally[(u in want, u in got)] += 1
                if what.endswith(' same') and u in want: tally['unchanged but reported by KiCad'] += 1
                if (u in want) != (u in got): wrong['%s %s' % ('missing' if u in want else 'extra', re.sub(r'[+-][\d.]+$', '', what))].append((k, u, what))
    for w, l in sorted(wrong.items(), key=lambda x: -len(x[1])): print(len(l), w, *l[0])
    print('%d boards, %d unread; %s' % (N, unread, ', '.join('%s %d' % ({(True, True): 'both report', (False, False): 'neither', (True, False): 'missing', (False, True): 'extra'}.get(a, a), n) for a, n in tally.items())))
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT, ignore_errors=True)
