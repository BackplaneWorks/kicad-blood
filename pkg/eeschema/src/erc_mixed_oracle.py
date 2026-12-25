#!/usr/bin/env python3
"""Random crowded schematics: every ERC finding of our engine against kicad-cli sch erc.

usage: erc_mixed_oracle.py KICAD_CLI PROBE BOARDS SEED      env: DUMP=folder keeps the files, SHOW=findings shown per rule,
OVERLAP=1 also draws collinear wires over each other or end to end. KiCad joins those on load and the joined wire keeps the id
that its R-tree lists first, which hangs on the box of every item; its editor joins them too, so a saved file has none.
A root sheet with symbols of every pin type, parts of several units, power symbols, wires, buses, entries, junctions,
labels of every kind and no-connects on one coarse grid, and a sub-sheet that is used once or twice.
"""
import collections, hashlib, json, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
HOME = [os.environ['KICAD_CONFIG_HOME'], os.environ['KICAD_SHARE']] if 'KICAD_SHARE' in os.environ else []
RUNS = int(os.environ.get('RUNS', 2)); SHOW = int(os.environ.get('SHOW', 3)); ROOT = os.environ.get('DUMP') or tempfile.mkdtemp()
G = 2.54
TYPES = ['input', 'output', 'bidirectional', 'tri_state', 'passive', 'free', 'unspecified', 'power_in', 'power_out', 'open_collector', 'open_emitter', 'no_connect']
NAMES = ['A', 'B', 'a', 'NET1', 'VCC', 'GND', 'D0', 'D1', 'D[0..3]', 'BUS{X Y}', 'BUS.X', 'Q', '~{RST}', 'A ', '${FOO}', '/A', 'D2']
FONT = '(effects (font (size 1.27 1.27)))'

OVERLAP = os.environ.get('OVERLAP') == '1'

def f(v): return ('%.4f' % v).rstrip('0').rstrip('.')

def library(r):
    """name -> (text, pins by unit); a pin is (x, y, angle, type, number, name, hidden)"""
    out = {}
    def add(name, units, power=None, ref='U', extra=''):
        t = f'(symbol "t:{name}" {"(power " + power + ")" if power else ""} (pin_names (offset 1)) (exclude_from_sim no) (in_bom yes) (on_board yes) (property "Reference" "{ref}" (at 0 0 0) {FONT}) (property "Value" "{name}" (at 0 2 0) {FONT}) (property "Footprint" "" (at 0 0 0) {FONT}) (property "Datasheet" "" (at 0 0 0) {FONT}) (property "Description" "" (at 0 0 0) {FONT}) {extra}'
        for u, pins in units.items():
            t += f'(symbol "{name}_{u}_1" ' + ('(rectangle (start -2.54 -5.08) (end 2.54 5.08) (stroke (width 0) (type default)) (fill (type none)))' if not power else '')
            for x, y, a, ty, num, nm, hid in pins:
                t += f'(pin {ty} line (at {f(x)} {f(y)} {a}) (length 2.54) {"(hide yes)" if hid else ""} (name "{nm}" {FONT}) (number "{num}" {FONT}))'
            t += ')'
        out[name] = (t + ')', units)
    add('R', {0: [(0, 3 * G / 2 + G / 2, 270, 'passive', '1', '~', False), (0, -2 * G, 90, 'passive', '2', '~', False)]}, ref='R')
    for k in range(3):
        side = [(-2 * G, G, 0), (-2 * G, 0, 0), (-2 * G, -G, 0), (2 * G, G, 180), (2 * G, 0, 180), (2 * G, -G, 180)]
        pins = [(x, y, a, r.choice(TYPES), str(n + 1), r.choice(['A', 'B', 'GND', 'VCC', 'EN', '~']), r.random() < .08) for n, (x, y, a) in enumerate(side)]
        if r.random() < .4:  # a stacked pin
            x, y, a, ty, _, nm, _ = r.choice(pins); pins.append((x, y, a, r.choice([ty, 'passive', 'input']), r.choice(['7', '1']), r.choice([nm, 'Z']), r.random() < .5))
        add(f'IC{k}', {1: pins})
    gate = lambda n: [(-2 * G, G, 0, r.choice(['input', 'bidirectional', 'passive']), str(n), 'A', False), (2 * G, 0, 180, r.choice(['output', 'tri_state']), str(n + 1), 'Y', False)]
    add('GATE', {1: gate(1), 2: gate(3), 3: [(0, 2 * G, 270, 'power_in', '8', 'VCC', False), (0, -2 * G, 90, 'power_in', '4', 'GND', False)]})
    for n in ('VCC', 'GND', '+5V'): add(n, {0: [], 1: [(0, 0, 90, 'power_in', '1', '~', False)]}, power=r.choice(['global', 'global', 'local']), ref='#PWR')
    add('PWR_FLAG', {0: [(0, 0, 90, 'power_out', '1', '~', False)]}, power='global', ref='#FLG')
    return out

def place(x, y, a, mir, p):
    """where a pin of a symbol lands; library y runs up"""
    px, py = p[0], -p[1]
    if mir == 'x': py = -py
    if mir == 'y': px = -px
    for _ in range(a // 90 % 4): px, py = py, -px
    return x + px, y + py

def joins(p, q):
    """two segments of one direction that touch"""
    (a, b), (c, d) = p, q; cross = lambda o, u, v: round((u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]), 6)
    if cross(a, b, c) or cross(a, b, d): return False
    k = 0 if abs(a[0] - b[0]) > 1e-6 else 1; u, v = sorted((a[k], b[k])), sorted((c[k], d[k]))
    return u[0] <= v[1] + 1e-6 and v[0] <= u[1] + 1e-6

class Lines(list):
    def free(self, kind, a, b):
        if not OVERLAP and any(k == kind and joins(s, (a, b)) for k, s in self): return False
        self.append((kind, (a, b))); return True

def sheet(r, U, lib, inst, hier, child):
    drawn = Lines(); o = []; spots = []; W = 16; at = lambda: (r.randint(4, 4 + W) * G, r.randint(4, 4 + W) * G)
    ref = collections.Counter()
    def symbol():
        n = r.choice(['R', 'R', 'IC0', 'IC1', 'IC2', 'GATE', 'GATE', 'VCC', 'GND', '+5V', 'PWR_FLAG']); units = lib[n][1]; x, y = at(); a = r.choice([0, 0, 90, 180, 270]); mir = r.choice([None, None, None, 'x', 'y'])
        real = [u for u in units if u]; u = r.choice(real) if real else 1
        if r.random() < .06: x += 0.5
        base = {'R': 'R', 'VCC': '#PWR', 'GND': '#PWR', '+5V': '#PWR', 'PWR_FLAG': '#FLG'}.get(n, 'U'); ref[base] += 1
        number = '?' if r.random() < .05 else str(ref[base] if r.random() < .8 else r.randint(1, 4)); num = base + (number if number == '?' else ('C' if child else '') and '1' + number or number)
        value = n if r.random() < .85 else r.choice(['VCC', 'GND', 'X', '3V3', '']); i = U()
        t = f'(symbol (lib_id "t:{n}") (at {f(x)} {f(y)} {a}) {"(mirror " + mir + ")" if mir else ""} (unit {u}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp {r.choice(["no", "no", "no", "yes"])}) (uuid "{i}") (property "Reference" "{num}" (at {f(x)} {f(y)} 0) {FONT}) (property "Value" "{value}" (at {f(x)} {f(y + 1)} 0) {FONT}) (property "Footprint" "{r.choice(["", "", "a:b"])}" (at {f(x)} {f(y)} 0) {FONT}) (property "Datasheet" "" (at {f(x)} {f(y)} 0) {FONT}) (property "Description" "" (at {f(x)} {f(y)} 0) {FONT}) '
        if r.random() < .05: t += f'(property "Odd " "v" (at {f(x)} {f(y)} 0) {FONT}) '
        pins = units.get(0, []) + units.get(u, [])
        for p in sorted(q[4] for us in units.values() for q in us): t += f'(pin "{p}" (uuid "{U()}")) '
        t += '(instances (project "x" ' + ''.join(f'(path "{q}" (reference "{num if k == 0 or r.random() < .3 else num + "9"}") (unit {u}))' for k, q in enumerate(inst)) + '))'
        o.append(t + ')'); spots.extend(place(x, y, a, mir, p) for p in pins)
    for _ in range(r.randint(8, 16)): symbol()
    def spot(): return r.choice(spots) if spots and r.random() < .75 else at()
    def line(kind):
        x, y = spot(); n = r.choice([1, 2, 2, 3, 5, 8]) * G * r.choice([-1, 1]); q = (x + n, y) if r.random() < .5 else (x, y + n)
        if r.random() < .04: q = (x + n, y + n)
        if r.random() < .3:
            s = spot(); q = (s[0], y) if r.random() < .5 else (x, s[1])
        if q == (x, y) or not drawn.free(kind, (x, y), q): return
        o.append(f'({kind} (pts (xy {f(x)} {f(y)}) (xy {f(q[0])} {f(q[1])})) (stroke (width 0) (type default)) (uuid "{U()}"))'); spots.extend([q, ((x + q[0]) / 2 // G * G, (y + q[1]) / 2 // G * G)] if q[0] == x or q[1] == y else [q])
    for _ in range(r.randint(10, 24)): line('wire')
    for _ in range(r.randint(0, 4)): line('bus')
    for _ in range(r.randint(0, 4)):
        x, y = spot(); d, e = r.choice([-1, 1]) * G, r.choice([-1, 1]) * G; o.append(f'(bus_entry (at {f(x)} {f(y)}) (size {f(d)} {f(e)}) (stroke (width 0) (type default)) (uuid "{U()}"))'); spots.append((x + d, y + e))
    dots = set()  # one junction and one no-connect to a point, for the same reason
    def once(k, p): new = (k, p) not in dots; dots.add((k, p)); return new or OVERLAP
    for _ in range(r.randint(0, 5)):
        x, y = spot()
        if once('j', (f(x), f(y))): o.append(f'(junction (at {f(x)} {f(y)}) (diameter 0) (color 0 0 0 0) (uuid "{U()}"))')
    for _ in range(r.randint(0, 5)):
        x, y = spot()
        if once('n', (f(x), f(y))): o.append(f'(no_connect (at {f(x)} {f(y)}) (uuid "{U()}"))')
    for _ in range(r.randint(4, 12)):
        x, y = spot(); k = r.choice(['label', 'label', 'label', 'global_label', 'global_label', 'hierarchical_label']); nm = r.choice(NAMES)
        if k == 'hierarchical_label' and child and r.random() < .7: nm = r.choice(hier)
        shape = f'(shape {r.choice(["input", "output", "bidirectional", "tri_state", "passive"])})' if k != 'label' else ''
        ref_ = f'(property "Intersheetrefs" "${{INTERSHEET_REFS}}" (at 0 0 0) (hide yes) {FONT})' if k == 'global_label' else ''
        o.append(f'({k} "{nm}" {shape} (at {f(x)} {f(y)} {r.choice([0, 90, 180, 270])}) (effects (font (size 1.27 1.27)) (justify left)) (uuid "{U()}") {ref_})')
    if r.random() < .4:
        x, y = spot(); o.append(f'(netclass_flag "" (length 2.54) (shape round) (at {f(x)} {f(y)} 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "{U()}") (property "Netclass" "{r.choice(["Default", "Fast", "HV"])}" (at {f(x)} {f(y)} 0) {FONT}))')
    if r.random() < .3: x, y = at(); o.append(f'(text "{r.choice(["${NOPE}", "hi", "${TITLE}"])}" (exclude_from_sim no) (at {f(x)} {f(y)} 0) {FONT} (uuid "{U()}"))')
    return o, spots, drawn

def design(r):
    U = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4)); lib = library(r); root, sub = U(), U(); hier = ['A', 'B', 'IN', 'D[0..3]', 'OUT']
    boxes = [U() for _ in range(r.choice([0, 1, 1, 2]))]
    head = lambda i: f'(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") (uuid "{i}") (paper "A3") (lib_symbols ' + ' '.join(t for t, _ in lib.values()) + ')\n'
    o, spots, drawn = sheet(r, U, lib, [f'/{root}'], hier, False)
    alias = '(bus_alias "BUS" (members "X" "Y"))' if r.random() < .5 else ''
    for k, i in enumerate(boxes):
        x, y = r.randint(22, 26) * G, (4 + 9 * k) * G; pins = ''
        for n, h in enumerate(r.sample(hier, r.randint(0, 4))):
            pins += f'(pin "{h}" {r.choice(["input", "output", "bidirectional", "passive"])} (at {f(x)} {f(y + (n + 1) * G)} 180) (uuid "{U()}") (effects (font (size 1.27 1.27)) (justify left)))'
            a = (x - r.randint(1, 6) * G, y + (n + 1) * G); kind = 'bus' if '[' in h and r.random() < .7 else 'wire'
            if r.random() < .6 and drawn.free(kind, (x, a[1]), a):
                o.append(f'({kind} (pts (xy {f(x)} {f(a[1])}) (xy {f(a[0])} {f(a[1])})) (stroke (width 0) (type default)) (uuid "{U()}"))')
                if r.random() < .5: o.append(f'(label "{r.choice(NAMES)}" (at {f(a[0])} {f(a[1])} 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "{U()}"))')
        o.append(f'(sheet (at {f(x)} {f(y)}) (size 20.32 20.32) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "{i}") (property "Sheetname" "{r.choice(["S" + str(k), "S0"])}" (at {f(x)} {f(y)} 0) {FONT}) (property "Sheetfile" "sub.kicad_sch" (at {f(x)} {f(y + 21)} 0) {FONT}) {pins} (instances (project "x" (path "/{root}" (page "{k + 2}")))))')
    files = {'x.kicad_sch': head(root) + alias + '\n'.join(o) + f'\n(sheet_instances (path "/" (page "1"))) (embedded_fonts no))'}
    if boxes: files['sub.kicad_sch'] = head(sub) + '\n'.join(sheet(r, U, lib, [f'/{root}/{i}' for i in boxes], hier, True)[0]) + '\n(embedded_fonts no))'
    files['x.kicad_pro'] = json.dumps({'erc': {'meta': {'version': 0}, 'rule_severities': {}}, 'net_settings': {'classes': [{'name': 'Default', 'priority': 2147483647}, {'name': 'Fast', 'priority': 0}], 'meta': {'version': 4}}, 'meta': {'filename': 'x.kicad_pro', 'version': 3}})
    return files

def rows(doc, ids):
    """The findings. An id that no file holds was made up while loading and counts for nothing."""
    name = lambda u: u if u in ids else '?'
    for s in doc['sheets']:
        for v in s['violations']:
            items = [(name(i['uuid']), i['description'], round(i['pos']['x'], 4), round(i['pos']['y'], 4)) for i in v['items']]
            if v['type'] == 'duplicate_sheet_names': items.sort()  # which of the two comes first is R-tree order as well
            yield s['uuid_path'], v['type'], v['severity'], v['description'], tuple(items)

def order(doc, ids):
    """The report as a list, without what KiCad itself places by a made-up id or by the R-tree."""
    return [x for x in rows(doc, ids) if x[1] != 'duplicate_sheet_names' and all(i[0] != '?' for i in x[4])]

def one(k):
    d = f'{ROOT}/{S}_{k}'; os.makedirs(d, exist_ok=True); files = design(random.Random(S * 100003 + k)); ids = set(re.findall(r'[0-9a-f]{8}-[0-9a-f-]{27}', ''.join(files.values()))); runs = []
    for n, t in files.items(): open(f'{d}/{n}', 'w').write(t)
    tag = hashlib.sha1(repr(sorted(files.items())).encode()).hexdigest()[:10]  # a kept report counts only for the same files
    for m in range(RUNS):
        rep = f'{d}/erc-{tag}-{m}.json'
        if not os.path.exists(rep):
            p = subprocess.run([K, 'sch', 'erc', '--severity-all', '--format', 'json', '-o', rep, d + '/x.kicad_sch'], capture_output=True, text=True)
            if not os.path.exists(rep): return k, None, (p.stdout + p.stderr)[-300:], 0
        runs.append(collections.Counter(rows(json.load(open(rep)), ids)))
    q = subprocess.run([P, d + '/x.kicad_sch', *HOME], capture_output=True, text=True)
    if q.returncode: return k, None, 'ours: ' + q.stderr[-300:], 0
    ours = collections.Counter(rows(json.loads(q.stdout), ids)); best = max(runs, key=lambda a: sum((a & ours).values()))
    turned = best == ours and order(json.load(open(rep)), ids) != order(json.loads(q.stdout), ids)
    # What KiCad does not repeat itself proves nothing: a finding that one of its runs has, or that not all have, is let go.
    miss = collections.Counter({q: n for q, n in (best - ours).items() if all(a[q] == best[q] for a in runs)})
    more = collections.Counter({q: n for q, n in (ours - best).items() if all(a[q] == best[q] for a in runs)}); loose = 0
    if any(a != best for a in runs):
        for q in list(more):  # the partner of a finding that moves about
            if any(z[1] == q[1] and best[z] != a[z] for a in runs for z in a | best): loose += more.pop(q)
    return k, best, miss, more, sum((best & ours).values()), loose, turned

if __name__ == '__main__':
    same = bad = moving = turned = 0; kinds = collections.Counter(); all_ = collections.Counter()
    with ThreadPoolExecutor(4) as ex:
        for k, a, *rest in ex.map(one, range(N)):
            if a is None: print(k, 'unread', rest[0]); bad += 1; continue
            miss, more, n, loose, t = rest; same += n; turned += t; bad += bool(miss or more); moving += loose
            for q, n in a.items(): all_[q[1]] += n
            for w, l in (('kicad', miss), ('ours', more)):
                for q in l:
                    kinds[q[1], w] += 1
                    if kinds[q[1], w] <= SHOW: print(k, w, *q[1:], sep=' | ')
    print(N, 'schematics', same, 'findings the same;', bad, 'differ;', moving, 'where KiCad does not repeat itself;', turned, 'in another order')
    for t in sorted(all_ | collections.Counter({x[0]: 0 for x in kinds}), key=lambda t: -all_[t]): print('  %-26s all %d only kicad %d only ours %d' % (t, all_[t], kinds[t, 'kicad'], kinds[t, 'ours']))
