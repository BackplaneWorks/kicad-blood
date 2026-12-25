#!/usr/bin/env python3
"""Compares how a .kicad_dru is read with KiCad: the error it stops at, with line and offset, or what the rules find.
rule_text_oracle.py KICAD_CLI PROBE FILES SEED. PROBE is drc_probe.check. Files are random rules, most of them then
damaged in one to three places. SHOW=n limits the rows printed, SOUND=1 damages none, FILE=x compares that one file."""
import collections, json, os, random, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]); SHOW = int(os.environ.get('SHOW', 20))
ROOT = tempfile.mkdtemp()
U = lambda n: '(uuid "00000000-0000-4000-8000-%012d")' % n
FX = '(effects (font (size 1 1) (thickness 0.15)))'
PCB = f'''(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (title_block (title "0.3mm") (rev "7") (comment 1 "Track"))
(layers (0 "F.Cu" signal) (4 "In1.Cu" signal "Mid") (6 "In2.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user))
(setup) (property "STALE" "0.4mm") (net 0 "") (net 1 "A") (net 2 "B")
(gr_rect (start 0 0) (end 40 30) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") {U(1)})
(segment (start 5 5) (end 15 5) (width 0.2) (layer "F.Cu") (net "A") {U(2)})
(segment (start 5 5.5) (end 15 5.5) (width 0.3) (layer "F.Cu") (net "B") {U(3)})
(segment (start 5 9) (end 15 9) (width 0.25) (layer "B.Cu") (net "B") {U(4)})
(via (at 15 9) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "B") {U(5)})
(gr_text "note" (at 20 20) (layer "F.SilkS") {U(6)} {FX})
(footprint "lib:part" (layer "F.Cu") {U(7)} (at 25 10) (property "Reference" "R1" (at 0 -3) (layer "F.SilkS") {U(8)} {FX}) (property "Value" "0.35mm" (at 0 3) (layer "F.Fab") {U(9)} {FX}) (property "Datasheet" "" (at 0 0) (layer "F.Fab") (hide yes) {U(12)} {FX}) (property "Description" "" (at 0 0) (layer "F.Fab") (hide yes) {U(13)} {FX})
 (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "A") {U(10)}) (pad "2" thru_hole circle (at 1 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net "B") {U(11)})))'''
PRO = '{"net_settings":{"classes":[{"name":"Default","clearance":0.1,"track_width":0.2,"via_diameter":0.6,"via_drill":0.3}],"meta":{"version":5}},"text_variables":{"GAP":"0.45","KIND":"Via","OPEN":"(","BAR":"a|b","TWO":"${GAP}mm","WIDE":"0.4mm"},"meta":{"version":3}}'
KINDS = 'clearance hole_clearance edge_clearance hole_size hole_to_hole courtyard_clearance silk_clearance line_width text_height text_thickness track_width track_segment_length connection_width annular_width via_diameter thermal_relief_gap thermal_spoke_width solder_mask_expansion solder_mask_sliver solder_paste_abs_margin length net_chain_length stub_length skew diff_pair_gap diff_pair_uncoupled physical_clearance physical_hole_clearance mechanical_clearance mechanical_hole_clearance hole creepage'.split()
BARE = 'track_angle hole_aspect_ratio via_count via_dangling microvia_stack_depth solder_paste_rel_margin bridged_mask'.split()
def files(r):
    # Every other file is mild: nearly all of it is right.
    one = r.choice; mild = r.random() < .5; hit = lambda p: r.random() < p; rare = lambda p: r.random() < (p * .1 if mild else p)
    unit = lambda: one(['mm'] * 6 + ['mil', 'in']) if mild and not rare(.3) else one(['mm'] * 6 + ['mil', 'in', 'ps', 'fs', 'deg', 'um', 'MM', 'ns', ''])
    figure = lambda: one(['0', '1', '2', '0.2', '0.25', '.3', '1.', '1,5', '4k7', '0.1.2', '10', '1e3', '12', '3m3', '007'])
    def value(units=True):
        n = lambda: figure() + (one(['', '', ' ']) + unit() if units or rare(.05) else '')
        if mild and not rare(.3): return one([n, n, n, lambda: '%s %s %s' % (n(), one('+-'), n()), lambda: '-' + n(), lambda: '(%s + %s) * 2' % (n(), n())] + [lambda: one([r'${GAP}mm', r'${TITLE}', r'${WIDE}', r'${TWO}', r'${R1:VALUE}', '+1mm', 'A', 'null', '1mm == 1mm'])] * units)()
        return one([n, n, n, n, n, lambda: '%s %s %s' % (n(), one('+-*/'), n()), lambda: '-' + n(), lambda: '(%s %s %s) %s %s' % (n(), one('+-*/'), n(), one('+-*/'), figure()), lambda: '"%s"' % n(),
            lambda: one([r'${GAP}mm', r'${TITLE}', r'${WIDE}', r'${TWO}', r'${R1:VALUE}', r'${NOPE}', '${é}', '${STALE}', 'A', 'null', "'x'", 'A.Width', 'A.foo', 'foo', 'foo.bar', '1mm == 1mm', '!1mm', '(1mm)', '1mm, 2mm', 'A.isPlated()', 'A.foo()', 'f(1)', 'A.5', '1 2', '1mm > 2', '+1mm', '--1mm', '1mm && 0mm', '']) ])()
    def term():
        w = one(['A'] * 6 + ['A.Parent', 'A.parent', 'B', 'AB', 'L', 'null'][:one([2, 2, 6])]) if mild and not rare(.3) else one(['A'] * 6 + ['B', 'AB', 'L', 'a', 'A.Parent', 'B.Parent', 'A.parent', 'C', 'A.Net', 'null', 'AB.Parent', 'L.Parent'])
        q = lambda: "'%s'" % one(['Track', 'Via', 'Pad', 'A', 'B', 'F.Cu', 'R1', '*', 'T*', '', 'Mid', r'${KIND}', r'${COMMENT1}', r'${Class:x}', r"it\'s", 'Ä', 'é*', '${NOPE}'] if rare(.3) else ['Track', 'Via', 'Pad', 'A', 'B', 'F.Cu', 'R1', '*', 'T*'])
        cmp = lambda: one(['==', '==', '==', '!=', '<', '>', '<=', '>='])
        return one([lambda: "%s.Type %s %s" % (w, one(['==', '!=']), q()), lambda: "%s.NetName == %s" % (w, q()), lambda: "%s.Width %s %s" % (w, cmp(), value()), lambda: "%s.%s == %s" % (w, one(['Layer', 'layer', 'Reference', 'Net_Class', 'NetClass', 'Hole_Size_X', 'foo', 'Position_X', 'Locked', 'ComponentClass', 'Value'][:None] if not mild or rare(.3) else ['Layer', 'layer', 'Reference', 'Net_Class', 'NetClass', 'Value', 'ComponentClass']), q()),
            lambda: "%s.%s(%s)" % (w, one(['isPlated', 'existsOnLayer', 'memberOfFootprint', 'hasNetclass', 'isMicroVia', 'foo', 'ISPLATED', 'getField', 'fromTo'] if not mild or rare(.3) else ['isPlated', 'ISPLATED', 'isMicroVia']), '' if mild and not rare(.3) else one(['', '', q(), q(), '%s, %s' % (q(), q()), '1mm', w])), lambda: '%s.%s' % (w, one(['Locked', 'Width', 'Type'])), value, lambda: w, lambda: q(), lambda: 'L.Layer == %s' % q()])()
    def expression():
        e = term()
        for _ in range(one([0, 0, 0, 1, 1, 2, 3])): e = '%s%s%s' % (e, one([' && ', ' || ', ' && ', ' || ', '&&', ' == ', ' < ', ' + ']), one([term, term, lambda: '!' + term(), lambda: '(%s)' % term(), lambda: '!(%s)' % term()])())
        return e if not rare(.05) else one(['', ' ', '!', '(', 'A.', "A.Type == 'x", 'A.Type ==', 'A.Type = 1', '1 < 2 < 3', '!!A.Locked', '((A.Locked))', 'A.Locked;', 'A .Locked', '\tA.Locked', 'A.Parent.Parent.Type', '-A.Width', '(A).Type', 'A.(Type)', '0 || 1mm'])
    text = lambda e: '"%s"' % e.replace('\\', '\\\\') if not rare(.03) else e
    def constraint():
        k = one(KINDS + ['assertion', 'disallow', 'zone_connection', 'min_resolved_spokes', 'return_path'] * 3 + BARE)
        if k == 'assertion': return '(constraint assertion %s)' % text(expression())
        if k == 'disallow': return '(constraint disallow %s)' % ' '.join(one(['track', 'via', 'through_via', 'blind_via', 'buried_via', 'micro_via', 'pad', 'zone', 'text', 'graphic', 'hole', 'footprint', '"pad"'] + (['zones', '(pad)', '5'] if rare(.1) else [])) for _ in range(one([0, 1, 1, 2, 3])))
        if k == 'zone_connection': return '(constraint zone_connection %s)' % one(['solid', 'thermal_reliefs', 'none', '"solid"', 'full', ''] if rare(.3) else ['solid', 'none'])
        if k == 'min_resolved_spokes': return '(constraint min_resolved_spokes %s)' % one(['1', '2', '3.7', '-1', 'x', '+2'][:None if rare(.5) else 4])
        if k == 'return_path': return '(constraint return_path %s)' % one(['(layer "B.Cu") (net "A")', '(layer In1.Cu)', '(net 5)', '', '(layer)', '(foo bar)', 'layer B.Cu', '(net "A" "B")', '((layer x))'][:None if rare(.5) else 4])
        parts = [one(['min', 'max', 'opt', 'min', 'max'] + ['typ'] * rare(.05)) for _ in range(one([1, 1, 1, 2, 2, 3, 0]))]; parts = list(dict.fromkeys(parts)) if mild else parts
        return '(constraint %s%s%s)' % (k, ''.join(' (%s %s)' % (p, value(k not in BARE)) for p in parts), one([' (within_diff_pairs)', '']) if k == 'skew' or rare(.03) else '')
    def rule(n):
        out = []
        if hit(.6): out.append('(condition %s)' % text(expression()))
        if hit(.3): out.append('(layer %s)' % one(['"F.Cu"', 'outer', 'inner', 'B.Cu', '"*.Cu"', 'Mid', '"F.*"', '"?.Cu"', '"*"', '"F.Courtyard"', '"Front*"', '"f.cu"', 'Nope', '"outer"', '"Front*"', '"*"', '""', '5', '"F.Courtyard"'][:None if rare(.6) else 11]))
        if hit(.3): out.append('(severity %s)' % one(['error', 'warning', 'ignore', 'exclusion', 'info', '"error"', ''][:None if rare(.6) else 4]))
        out += [constraint() for _ in range(one([0, 1, 1, 1, 1, 2, 3]))]; r.shuffle(out)
        if rare(.03): out.append(one(['(layer F.Cu)', '(foo)', 'x', '()', '(assign_component_class x)', '"a"', '(description "x")']))
        name = one(['r%d' % n] * 6 + ['"r %d"' % n, r'"q\"%d"' % n, r'"${REVISION}-%d"' % n, r'"\${X}%d"' % n, '%d' % n, '"${NOPE}"', '"Größe %d"' % n, r'"t\x41\101\n%d"' % n, '""', '"${Class:C}%d"' % n, '"${BAR}%d"' % n, '"${R1:REFERENCE}%d"' % n, 'track', '"@{1+1}"'][:None if rare(.5) else 6])
        gap = one([' ', '\n  ', '\n', '\n\t', '\r\n  ', '\n# note (\n  ', '\n\n', ' # no note '][:None if rare(.7) else 4] if hit(.4) else [' ', '\n  '])
        return '(rule ' + gap.join([name] + out) + ')'
    # One rule to a file mostly, as KiCad stops at the first it does not like.
    s = one(['(version 1)'] * 12 + ['(version 2)', '(version)', '(version x)', '(version 1 2)', '', '# note\n(version 1)', '(version "1")', '(version 9.5)', 'version 1'][:None if rare(.7) else 12]) + '\n' + '\n'.join(rule(n) for n in range(one([1, 1, 1, 2, 3]))) + one(['\n', '', '\n\n', '\n# end', ' '])
    if os.environ.get('SOUND') or hit(.8 if mild else .35): return s
    for _ in range(one([1, 1, 2, 3])):
        words = re.findall(r'\s+|[()"]|[^\s()"]+', s); i = r.randrange(len(words))
        how = one(['drop', 'twice', 'swap', 'cut', 'junk', 'line', 'end'])
        if how == 'drop': del words[i]
        elif how == 'twice': words.insert(i, words[i])
        elif how == 'swap': j = r.randrange(len(words)); words[i], words[j] = words[j], words[i]
        elif how == 'cut': words[i] = words[i][1:]
        elif how == 'junk': words.insert(i, one(['(', ')', '"', '\\', '#', '$', '${', '}', '|', 'é', '@', '%', "'", ';', '&', '\t', '-', '0', 'min', '${GAP}', '${OPEN}', '\\"', '\x01', '\x00'][:-1]))
        elif how == 'line': words[i] = '\n' if words[i].isspace() else words[i] + '\n'
        else: words = words[:i] + [one(['', '', '\n', '\n\n', ' \n# end\n'])]
        s = ''.join(words)
        if not s: return ''
    return s
def compare(s):
    d = tempfile.mkdtemp(dir=ROOT); f = d + '/x.kicad_pcb'; open(f, 'w').write(PCB); open(d + '/x.kicad_pro', 'w').write(PRO); open(d + '/x.kicad_dru', 'w', newline='').write(s)
    ours = subprocess.run([P, f], capture_output=True, text=True, timeout=60).stdout.replace(d, 'D')
    try: p = subprocess.run([K, 'pcb', 'drc', '--severity-all', '--all-track-errors', '--format', 'json', '-o', d + '/d.json', f], capture_output=True, text=True, timeout=12)
    except subprocess.TimeoutExpired: shutil.rmtree(d); return 'hangs', 'KiCad hangs', ours[:200]
    out = (p.stdout + p.stderr).replace(d, 'D')
    # Asking L for more than its layer reads past the end of a list there.
    if p.returncode < 0: shutil.rmtree(d); return 'KiCad crashes', '', ours[:200]
    if not os.path.exists(d + '/d.json'):
        shutil.rmtree(d); a = out.split('design rules.\n', 1)[-1].rstrip('\n'); b = ours[7:].rstrip('\n') if ours.startswith('#fault') else 'took them: ' + ours[:300]
        return 'same error' if a == b else 'other error', a, b
    a = collections.Counter((x['type'], ' '.join(sorted(i['uuid'][-2:] for i in x['items']))) for q in ('violations', 'unconnected_items') for x in json.load(open(d + '/d.json'))[q])
    shutil.rmtree(d)
    if ours.startswith('#fault'): return 'other error', 'KiCad took them', ours[:300]
    # KiCad's report names two items at most.
    b = collections.Counter((l.split()[0], ' '.join(sorted(w[-2:] for w in l.split()[7:9]))) for l in ours.split('\n') if l and l[0] != '#')
    return ('same findings' if a == b else 'other findings'), str(sorted((a - b).items()))[:300], str(sorted((b - a).items()))[:300]
if __name__ == '__main__':
    T = [open(os.environ['FILE'], newline='').read()] if 'FILE' in os.environ else [files(random.Random(S * 100003 + k)) for k in range(N)]
    count = collections.Counter(); errors = collections.Counter(); shown = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, (s, (state, a, b)) in enumerate(zip(T, ex.map(compare, T))):
            count[state] += 1
            if state == 'same error': errors[re.sub(r"'.*'|\(.*\)", '..', a.split(' in ')[0], flags=re.S)[:60]] += 1
            if state.startswith('other') and shown < SHOW: shown += 1; print(k, state, repr(s), '\n   KiCad', repr(a), '\n   ours ', repr(b))
    print(N, 'files', dict(count)); print(len(errors), 'kinds of error:', dict(errors.most_common(60)) if SHOW else '')
    shutil.rmtree(ROOT, ignore_errors=True)
