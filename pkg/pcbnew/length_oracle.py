"""Compares measured track lengths, delays, skews and via counts with KiCad's, lengths to the nanometre and delays to the attosecond.

length_oracle.py KICAD_CLI PROBE BOARDS SEED

PROBE is drc_probe.check. Every net gets a random route. Our length becomes both limits of a rule for that net, so KiCad reports
the nets whose length it finds different. Then rules over many nets limit length, skew and via count at once, and both must
report the same connections with the same values. PARTS=kinds limits what the routes have, DUMP=dir keeps the boards, SHOW=n
sets how many differences to print.
"""
import collections, json, math, os, random, re, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
ROOT = Path(os.environ.get('DUMP') or tempfile.mkdtemp())
PARTS = os.environ.get('PARTS', 'arc,via,pad,branch,off,turn,blind,stack,time').split(',')
CU = ['F.Cu', 'In1.Cu', 'In2.Cu', 'B.Cu']
num = lambda v: ('%.6f' % v).rstrip('0').rstrip('.')
LAYERS = '(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))'

def route(r, net, x0, y0, ident):
    out = []; uid = lambda: '(uuid "%s")' % ident(); xy = lambda p: '%s %s' % (num(p[0]), num(p[1]))
    def pad(p, layer, end=''):
        f = r.choice(['rect', 'oval', 'circle', 'roundrect', 'trapezoid', 'custom']); w, h = [round(r.uniform(.6, 2), 3) for _ in '12']
        hole = r.random() < .3; turn = r.choice([0, 90, 45, 30, 17.5]); extra = ''
        if f == 'roundrect': extra = '(roundrect_rratio %s)' % r.choice(['0.25', '0.1', '0.5'])
        if f == 'trapezoid': extra = '(rect_delta 0 0.2)'
        if f == 'custom': extra = '(options (clearance outline) (anchor rect)) (primitives (gr_poly (pts (xy 0 0) (xy 1 0.4) (xy 0.9 -0.5)) (width 0.1) (fill yes)))'
        off = '(offset 0.1 0.15)' if r.random() < .2 else ''
        die = '(die_length %s)' % num(r.uniform(0, 2)) if r.random() < .3 else ''
        if 'time' in PARTS and r.random() < .4: die += ' (die_delay %s)' % num(r.uniform(0, 5))
        side = 'B.Cu' if layer == 'B.Cu' and not hole else 'F.Cu'
        layers = '"*.Cu" "*.Mask"' if hole else '"%s"' % layer
        body = 0
        if 'turn' in PARTS:
            body = r.choice([0, 0, 90, 180, 33, 211.7])
            if f == 'roundrect' and r.random() < .5: extra += ' (chamfer_ratio %s) (chamfer %s)' % (r.choice(['0.2', '0.35', '0.5']), ' '.join(r.sample(['top_left', 'top_right', 'bottom_left', 'bottom_right'], r.randint(1, 4))))
            if f == 'custom' and r.random() < .5: extra = '(options (clearance outline) (anchor circle)) (primitives (gr_circle (center 0.4 0.2) (end 0.8 0.3) (width 0.1) (fill yes)) (gr_line (start 0 0) (end -0.9 0.33) (width 0.25)))'
            if hole and f != 'custom' and r.random() < .3:
                extra += ' (padstack (mode front_inner_back) (layer "Inner" (shape %s) (size %s %s)) (layer "B.Cu" (shape rect) (size %s 0.9)))' % (r.choice(['circle', 'oval', 'rect']), num(w * .8), num(w * .8), num(h))
        out.append('(footprint "x" (layer "%s") %s (at %s %s) (pad "1" %s %s (at 0 0 %s) (size %s %s) %s (layers %s) %s %s (net "%s") %s))' % (side, uid(), xy(p), body, 'thru_hole' if hole else 'smd', f, num((turn + body) % 360), num(w), num(w if f == 'circle' else h), '(drill 0.3 %s)' % off if hole else '(drill %s)' % off if off else '', layers, die, extra, net, uid()))
    layer = r.choice(CU[:1] + CU[3:]); p = (x0 + r.uniform(0, 2), y0 + r.uniform(0, 8)); a = r.uniform(-60, 60)
    grid = r.choice([0, 0, .1])
    snap = lambda q: (round(q[0], 6 if not grid else 1), round(q[1], 6 if not grid else 1))
    p = snap(p); tips = []
    if 'pad' in PARTS: pad(p, layer)
    if 'off' in PARTS and r.random() < .2: p = snap((p[0] + r.uniform(-.4, .4), p[1] + r.uniform(-.4, .4)))
    for k in range(r.randint(1, 7)):
        d = r.choice([.2, .5, 1, 2, 3]) * r.uniform(.7, 1.3); a = r.choice([0, 45, -45, 30, a, r.uniform(-90, 90)])
        q = snap((p[0] + d * math.cos(math.radians(a)), p[1] + d * math.sin(math.radians(a))))
        if q == p: continue
        s, e = (p, q) if r.random() < .6 else (q, p)
        if 'arc' in PARTS and r.random() < .3:
            b = r.choice([-1, 1]) * r.uniform(.05, .9) * d / 2; mx, my = (p[0] + q[0]) / 2, (p[1] + q[1]) / 2
            m = (mx - b * math.sin(math.radians(a)), my + b * math.cos(math.radians(a)))
            out.append('(arc (start %s) (mid %s) (end %s) (width 0.15) (layer "%s") (net "%s") %s)' % (xy(s), xy(m), xy(e), layer, net, uid()))
        else: out.append('(segment (start %s) (end %s) (width 0.15) (layer "%s") (net "%s") %s)' % (xy(s), xy(e), layer, net, uid()))
        p = q
        if 'branch' in PARTS and r.random() < .15:
            t = snap((p[0] + r.uniform(-2, 2), p[1] + r.uniform(1, 2)))
            out.append('(segment (start %s) (end %s) (width 0.15) (layer "%s") (net "%s") %s)' % (xy(p), xy(t), layer, net, uid()))
        if 'via' in PARTS and r.random() < .3:
            v = snap((p[0] + r.uniform(-.15, .15), p[1] + r.uniform(-.15, .15))) if 'off' in PARTS and r.random() < .3 else p
            old, layer = layer, r.choice(CU); ends = (0, 3); kind = ''
            if 'blind' in PARTS and r.random() < .5:
                ends = sorted((CU.index(old), CU.index(layer)))
                if ends[0] == ends[1]: ends = (0, 3)
                if tuple(ends) != (0, 3): kind = 'blind' if ends[0] == 0 or ends[1] == 3 else 'buried'
            stack = '(padstack (mode front_inner_back) (layer "Inner" (size 0.5)) (layer "B.Cu" (size 0.9)))' if 'turn' in PARTS and not kind and r.random() < .2 else ''
            out.append('(via %s (at %s) (size %s) (drill 0.3) (layers "%s" "%s") %s (net "%s") %s)' % (kind, xy(v), r.choice(['0.6', '0.8', '1.1']), CU[ends[0]], CU[ends[1]], stack, net, uid()))
        if 'pad' in PARTS and r.random() < .1: pad(p, layer if layer in ('F.Cu', 'B.Cu') else 'F.Cu')
    if 'off' in PARTS and r.random() < .2: p = snap((p[0] + r.uniform(-.4, .4), p[1] + r.uniform(-.4, .4)))
    if 'pad' in PARTS and r.random() < .8: pad(p, layer if layer in ('F.Cu', 'B.Cu') else 'F.Cu')
    return out

def stackup(r):
    if 'stack' not in PARTS or r.random() < .3: return ''
    t = lambda a, b: num(round(r.uniform(a, b), 4)); out = '(layer "F.Mask" (type "Top Solder Mask") (thickness 0.02))'
    for k, c in enumerate(CU):
        out += '(layer "%s" (type "copper") (thickness %s))' % (c, r.choice(['0.035', '0.0175', '0.07']))
        if k < 3: out += '(layer "dielectric %d" (type "%s") (thickness %s) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02)%s)' % (k + 1, r.choice(['core', 'prepreg']), t(.05, .7), ' addsublayer (thickness %s) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02)' % t(.05, .3) if r.random() < .4 else '')
    return '(stackup %s)' % out

def project(r, height):
    out = {'board': {'design_settings': {'rules': {'use_height_for_length_calcs': height}}}}
    if 'time' in PARTS:
        layer = lambda c: {'signal_layer': c, 'top_reference_layer': 'F.Cu', 'bottom_reference_layer': 'B.Cu', 'width': 0, 'diff_pair_gap': 0, 'delay': r.randint(5000000, 7500000), 'enable_time_domain_tuning': True}
        override = lambda: dict(zip(('signal_layer_from', 'signal_layer_to', 'via_layer_from', 'via_layer_to', 'delay'), [CU[k] for k in sorted(r.sample(range(4), 2))] + ['F.Cu', 'B.Cu', r.randint(1000000, 9000000)]))
        profile = lambda n: {'profile_name': n, 'type': 0, 'target_impedance': 50.0, 'frequency': 1e9, 'model_solder_mask': False, 'enable_time_domain_tuning': r.random() < .8, 'via_prop_delay': r.randint(5000000, 9000000), 'net_chain_bridge_prop_delay': 0,
            'layer_entries': [layer(c) for c in CU if r.random() < .9], 'via_overrides': [override() for _ in range(r.randint(0, 6))]}
        # Classes made in the project window have every value.
        cls = lambda n, p: {'name': n, 'priority': 2147483647 if n == 'Default' else 0, 'tuning_profile': p, 'clearance': .2, 'track_width': .2, 'via_diameter': .6, 'via_drill': .3, 'microvia_diameter': .3, 'microvia_drill': .1, 'diff_pair_gap': .25, 'diff_pair_width': .2, 'diff_pair_via_gap': .25, 'wire_width': 6, 'bus_width': 12, 'line_style': 0, 'pcb_color': 'rgba(0, 0, 0, 0.000)', 'schematic_color': 'rgba(0, 0, 0, 0.000)'}
        out['tuning_profiles'] = {'meta': {'version': 0}, 'tuning_profiles_impedance_geometric': [profile('P'), profile('Q')]}
        out['net_settings'] = {'meta': {'version': 5}, 'classes': [cls('Default', 'P'), cls('Fast', 'Q'), cls('Plain', '')],
            'netclass_patterns': [{'netclass': 'Fast', 'pattern': 'n1*'}, {'netclass': 'Plain', 'pattern': 'n3*'}]}
    return json.dumps(out)

KINDS = {'length_out_of_range': 'length', 'skew_out_of_range': 'skew', 'too_many_vias': 'vias', 'via_count_out_of_range': 'vias'}

def ours(d):
    o = subprocess.run([P, str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if o.returncode: raise SystemExit('ours %d %s' % (o.returncode, o.stderr[-300:]))
    return [l.split() for l in o.stdout.splitlines() if l.split()[0] in KINDS]

def theirs(d):
    (d / 'd.json').unlink(missing_ok=True)
    p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--format', 'json', '-o', str(d / 'd.json'), str(d / 'x.kicad_pcb')], capture_output=True, text=True)
    if not (d / 'd.json').exists(): raise SystemExit('KiCad %s %s' % (d, p.stdout + p.stderr))
    return [v for v in json.load(open(d / 'd.json'))['violations'] if v['type'] in KINDS]

def one(k):
    r = random.Random(S * 100000 + k); d = ROOT / ('%d_%d' % (S, k)); d.mkdir(parents=True, exist_ok=True)
    ident = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    parts, owner = [], {}
    for n in range(40):
        for t in route(r, 'n%d' % n, 20 + 30 * (n % 5), 20 + 20 * (n // 5), ident):
            parts.append(t)
            for u in re.findall(r'uuid "([^"]+)"', t): owner[u] = 'n%d' % n
    height = r.random() < .5; timed = 'time' in PARTS and r.random() < .6
    unit, scale, huge = ('ps', 1e6, '(min 2100ps)') if timed else ('mm', 1e6, '(min 900mm)')
    (d / 'x.kicad_pro').write_text(project(r, height))
    (d / 'x.kicad_pcb').write_text('(kicad_pcb (version 20260513) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") %s (setup %s)\n%s)' % (LAYERS, stackup(r), '\n'.join(parts)))
    rule = lambda n, a: '(rule "%s" (condition "A.NetName == \'%s\'") (constraint length %s))\n' % (n, n, a)
    # Nothing is this long, so every net shows its length.
    (d / 'x.kicad_dru').write_text('(version 1)\n' + ''.join(rule('n%d' % n, huge) for n in range(40)))
    got = {owner[l[7]]: int(l[5]) for l in ours(d) if len(l) > 7}
    exact = lambda v: '%.6f%s' % (v / scale, unit)
    (d / 'x.kicad_dru').write_text('(version 1)\n' + ''.join(rule(n, '(min %s) (max %s)' % (exact(v), exact(v))) for n, v in got.items()))
    note = '%s, height %s' % (unit, height); bad = {}
    for v in theirs(d):
        m = re.search(r"rule '?(n\d+)'?.*actual ([\d.]+)", v['description'])
        bad[m[1]] = 'ours %.6f KiCad %s' % (got.get(m[1], 0) / scale, m[2])
    # Limits on whole groups at once: every part reads its own limit, but KiCad gathers what any of them covers.
    text = ''
    for g in range(4):
        pick = r.sample(range(40), 12); a, b, c = r.uniform(2, 20), r.uniform(0, 8), r.randint(0, 3)
        lims = ['(constraint length (min %.3fmm) (max %.3fmm))' % (a, a + 3), '(constraint skew (max %.3fmm))' % b, '(constraint via_count (max %d))' % c]
        if timed: lims[:2] = ['(constraint length (min %.3fps) (max %.3fps))' % (a * 6, a * 6 + 20), '(constraint skew (max %.3fps))' % (b * 6)]
        text += '(rule "g%d" (condition "%s") %s)\n' % (g, ' || '.join("A.NetName == 'n%d'" % n for n in pick), ' '.join(r.sample(lims, r.randint(1, 3))))
    (d / 'x.kicad_dru').write_text('(version 1)\n' + text)
    mine = sorted((KINDS[l[0]], owner[l[7]], abs(int(l[5])) / (1 if KINDS[l[0]] == 'vias' else scale)) for l in ours(d))
    kicad = []
    for v in theirs(d):
        # A skew names its target's length after its own.
        value = re.search(r'actual -?([\d.]+(?:e[-+]\d+)?)', v['description'])[1]
        kicad.append((KINDS[v['type']], owner[v['items'][0]['uuid']], float(value)))
    kicad.sort()
    near = lambda x, y: x[:2] == y[:2] and abs(x[2] - y[2]) < (.0051 if timed else .000051)
    groups = [] if len(mine) == len(kicad) and all(near(x, y) for x, y in zip(mine, kicad)) else [
        'ours %s' % [x for x in mine if not any(near(x, y) for y in kicad)][:4], 'KiCad %s' % [y for y in kicad if not any(near(x, y) for x in mine)][:4]]
    return k, got, bad, note, len(kicad), groups

if __name__ == '__main__':
    tally = collections.Counter(); shown = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, got, bad, note, count, groups in ex.map(one, range(N)):
            tally['same'] += len(got) - len(bad); tally['differ'] += len(bad); tally['unmeasured'] += 40 - len(got)
            tally['group findings'] += count; tally['boards with other group findings'] += bool(groups)
            for line in ['%s: %s' % x for x in sorted(bad.items())] + groups:
                shown += 1
                if shown <= int(os.environ.get('SHOW', 12)): print('board %d %s (%s)' % (k, line, note))
    print('%d boards;' % N, ', '.join('%s %d' % x for x in sorted(tally.items())))
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT, ignore_errors=True)
