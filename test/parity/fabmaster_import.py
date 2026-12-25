#!/usr/bin/env python3
"""pcb import of Fabmaster boards against KiCad: test/parity/fabmaster_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, made ones for the things they do not have, and copies of the smaller ones with a word changed, a line lost or a line twice.
KICAD_REF is KiCad's source, N the number of random and of changed files (60 each), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, math, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/fabmaster-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '60')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read().decode('latin-1') for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/fabmaster/*.txt'))}
if not boards: sys.exit('no boards under ' + REF)

def table(columns, rows, unit='mils'):
    return 'A!' + columns + '!\n' + f'J!made.brd!Mon Feb 3 10:00:00 2026!-100.0!-100.0!9000.0!9000.0!0.001!{unit}!!10.0 mil!2!UP TO DATE!\n' + ''.join('S!' + '!'.join(str(c) for c in r) + '!\n' for r in rows)
DATA = 'GRAPHIC_DATA_NAME!GRAPHIC_DATA_NUMBER!RECORD_TAG!' + '!'.join(f'GRAPHIC_DATA_{i}' for i in range(1, 10))
def parts(rows, **k): return table('REFDES!COMP_CLASS!COMP_PART_NUMBER!COMP_HEIGHT!COMP_DEVICE_LABEL!COMP_INSERTION_CODE!SYM_TYPE!SYM_NAME!SYM_MIRROR!SYM_ROTATE!SYM_X!SYM_Y!COMP_VALUE!COMP_TOL!COMP_VOLTAGE', [(ref, 'IC', '', '', '', '', 'PACKAGE', name, flip, turn, x, y, value, '', '') for ref, name, flip, turn, x, y, value in rows], **k)
def nets(rows, **k): return table('NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_GROUND!PIN_POWER', [(n, r, p, p, '', '') for n, r, p in rows], **k)
def layers(rows, **k): return table('CLASS!SUBCLASS', rows, **k)
def pins(rows, **k): return table('SYM_NAME!SYM_MIRROR!PIN_NAME!PIN_NUMBER!PIN_X!PIN_Y!PAD_STACK_NAME!REFDES!PIN_ROTATION!TEST_POINT', [(sym, flip, 'n' + str(num), num, x, y, stack, ref, turn, '') for sym, flip, num, x, y, stack, ref, turn in rows], **k)
def vias(rows, **k): return table('VIA_X!VIA_Y!PAD_STACK_NAME!NET_NAME!TEST_POINT!VIA_MIRROR', [(x, y, s, n, '', 'NO') for x, y, s, n in rows], **k)
def geometry(rows, **k): return table(DATA + '!SUBCLASS!SYM_NAME!REFDES', [g(tag) + [sub, sym, ref] for g, tag, sub, sym, ref in rows], **k)
def traces(rows, **k): return table('CLASS!SUBCLASS!' + DATA + '!NET_NAME', [[c, s] + g(tag) + [net] for c, s, g, tag, net in rows], **k)
def shapes(rows, **k): return table('SUBCLASS!PAD_SHAPE_NAME!' + DATA + '!PAD_STACK_NAME!REFDES!PIN_NUMBER', [[s, 'FIG_SHAPE ' + name] + g(tag) + [stack, ref, pin] for s, name, g, tag, stack, ref, pin in rows], **k)

def item(name, number, *data): return lambda tag: [name, number, tag] + (list(data) + [''] * 9)[:9]
def line(a, b, c, d, w=0.0): return item('LINE', 257, a, b, c, d, w)
def arc(a, b, c, d, x, y, r, w=0.0, way='CLOCKWISE'): return item('ARC', 256, a, b, c, d, x, y, r, w, way)
def circle(x, y, d, w=0.0, e=None): return item('CIRCLE', 1, x, y, d, d if e is None else e, w)
def box(a, b, c, d, fill=0): return item('RECTANGLE', 259, a, b, c, d, fill)
def figure(kind, x, y, w, h, pen=0.0): return item(kind, 9, x, y, w, h, pen)
def text(says, x, y, turn=0.0, flip='NO', place='LEFT', look='18 0 50.0 40.0 0.000 6.0 31.0 6.0'): return item('TEXT', 260, x, y, turn, flip, place, look, says)
def tagged(items, first=1): return [(g, f'{first} {i + 1}') for i, g in enumerate(items)]
def loop(*points, w=0.0): return [line(*points[i], *points[(i + 1) % len(points)], w) for i in range(len(points))]
SQUARE = [(100, 100), (900, 100), (900, 700), (100, 700)]
HOLE = [(300, 300), (500, 300), (500, 450), (300, 450)]
ROUND = [line(0, 0, 400, 0), arc(400, 0, 400, 300, 400, 150, 150, way='COUNTERCLOCKWISE'), line(400, 300, 0, 300), line(0, 300, 0, 0)]

STACK = 'PAD_NAME!REC_NUMBER!LAYER!FIXFLAG!VIAFLAG!PADSHAPE1!PADWIDTH!PADHGHT!PADXOFF!PADYOFF!PADFLASH!PADSHAPENAME!TRELSHAPE1!TRELWIDTH!TRELHGHT!TRELXOFF!TRELYOFF!TRELFLASH!TRELSHAPENAME!APADSHAPE1!APADWIDTH!APADHGHT!APADXOFF!APADYOFF!APADFLASH!APADSHAPENAME'
def stack(name, rings, hole=None, plated='P', copper=('TOP', 'BOTTOM'), via=''):
    out, n = [], 1
    def put(layer, shape='', w=0, h=0, x=0, y=0, borrowed=''):
        nonlocal n
        out.append([name, f'{n:05}', layer, 'o', via, shape, w, h, x, y, '', borrowed] + [''] * 14); n += 1
    for i, l in enumerate(copper):
        put(l, *rings.get(l, ()))
        if i == 0: put('internal_pad_def')
    for l in ('~TSM', '~BSM', '~TPM', '~BPM'): put(l, *rings.get(l, ()))
    a, b = hole or (0, 0)
    out.append([name, f'{n:05}', '~DRILL', 'o', via, a, a, b, 0, 0, 'CIRCLE' if hole else '', plated, 'h', 'n', '', '', '', '', '', 'CIRCLE_DRILL', '', 0.1, 0.05, '', '', ''])
    return out
def stacks(*all, **k): return table(STACK, [r for s in all for r in s], **k)
C = lambda d, *at: ('CIRCLE', d, d, *at)
R = lambda w, h, *at: ('RECTANGLE', w, h, *at)
KINDS = ['CIRCLE', 'RECTANGLE', 'ROUNDED_RECT', 'SQUARE', 'OBLONG', 'OBLONG_X', 'OBLONG_Y', 'OCTAGON', 'ODD']
def pads(copper=('TOP', 'BOTTOM')):
    both = lambda s: {l: s for l in copper}
    front, back = copper[0], copper[-1]
    all = {'TH': stack('TH', both(C(60)), (35, 35), copper=copper), 'SLOT': stack('SLOT', both(('OBLONG_X', 90, 50)), (60, 30), copper=copper), 'NP': stack('NP', both(C(60)), (60, 60), 'N', copper), 'BARE': stack('BARE', {}, (60, 60), 'N', copper), 'FRONT': stack('FRONT', {front: R(60, 30)}, copper=copper), 'BACK': stack('BACK', {back: R(60, 30)}, copper=copper),
        'OFF': stack('OFF', {front: R(60, 30, 10, 5)}, copper=copper), 'OFFTH': stack('OFFTH', both(R(60, 90, -10, 15)), (30, 30), copper=copper), 'MIX': stack('MIX', {front: R(60, 40, 5, 6), back: C(70)}, (30, 30), copper=copper), 'MIXO': stack('MIXO', {l: (('OBLONG_X', 60, 40, 5, 6) if i == 0 else ('ROUNDED_RECT', 80 - 5 * i, 50, -3, 2)) for i, l in enumerate(copper)}, (30, 20), copper=copper),
        'FLAT': stack('FLAT', {front: ('RECTANGLE', 60, 0)}, copper=copper), 'NONE': stack('NONE', {}, copper=copper), 'SHAPED': stack('SHAPED', {front: ('SHAPE', 70, 50, 0, 0, 'FIG_SHAPE S')}, copper=copper), 'SHAPEB': stack('SHAPEB', {back: ('SHAPE', 70, 50, 0, 0, 'FIG_SHAPE S')}, copper=copper), 'SHAPEX': stack('SHAPEX', {front: ('SHAPE', 70, 50, 0, 0, 'FIG_SHAPE S'), back: C(20)}, (10, 10), copper=copper),
        'VIA': stack('VIA', both(C(24)), (12, 12), copper=copper, via='v')}
    for k in KINDS: all['K' + k] = stack('K' + k, {front: (k, 40, 70)}, copper=copper)
    if len(copper) > 2: all['BLIND'] = stack('BLIND', {l: C(20) for l in copper[:2]}, (8, 8), copper=copper); all['BURIED'] = stack('BURIED', {l: C(20) for l in copper[1:-1]}, (8, 8), copper=copper); all['LOW'] = stack('LOW', {l: C(22) for l in copper[1:]}, (8, 8), copper=copper); all['ONE'] = stack('ONE', {copper[1]: C(20)}, (8, 8), copper=copper)
    return all
PADS = pads()
FOUR = pads(('TOP', 'GND', 'VCC', 'BOTTOM'))
ETCH = [('ETCH', 'TOP'), ('ETCH', 'BOTTOM')]
USED = ['SILKSCREEN_TOP', 'SILKSCREEN_BOTTOM', 'ASSEMBLY_TOP', 'ASSEMBLY_BOTTOM', 'PLACE_BOUND_TOP', 'PLACE_BOUND_BOTTOM', 'DISPLAY_TOP', 'SOLDERMASK_TOP', 'PASTEMASK_BOTTOM', 'NCLEGEND-1-2', 'NOTES', 'AUTOSILK_TOP', 'OUTLINE', 'TOP', 'BOTTOM', 'nowhere']
LAYERS = layers(ETCH + [('X', l) for l in USED[:-1]])
HEAD = LAYERS + stacks(*PADS.values())
HEAD4 = layers([('ETCH', l) for l in ('TOP', 'GND', 'VCC', 'BOTTOM')] + [('X', l) for l in USED[:-1]]) + stacks(*FOUR.values())
EDGE = [('BOARD GEOMETRY', 'OUTLINE', g, t, '') for g, t in tagged(loop((0, 0), (4000, 0), (4000, 3000), (0, 3000), w=5.0), 900)]

SHAPE = [line(-35, -25, 35, -25), arc(35, -25, 35, 25, 35, 0, 25, way='COUNTERCLOCKWISE'), line(35, 25, -35, 25), line(-35, 25, -35, -25)]
def moved(items, x, y):
    def one(g):
        def f(tag):
            v = g(tag)
            for i in ([3, 5, 7] if v[0] == 'ARC' else [3, 5]): v[i] += x; v[i + 1] += y
            return v
        return f
    return [one(g) for g in items]
def some_items(x, y): return [line(x, y, x + 50, y + 20, 6.0), line(x, y, x, y + 40), arc(x, y, x + 40, y + 40, x + 40, y, 40, 5.0), arc(x, y, x, y, x + 30, y, 30, 5.0, 'COUNTERCLOCKWISE'), circle(x + 5, y + 5, 40, 4.0), circle(x + 5, y + 5, 30), box(x, y, x + 30, y + 60, 1), figure('FIG_RECTANGLE', x, y, 40, 20), figure('SQUARE', x, y, 40, 40), figure('OBLONG_X', x, y, 60, 20, 3.0), figure('OBLONG_Y', x, y, 20, 60), figure('CROSS', x, y, 40, 30, 2.0),
    *[figure(k, x, y, 40, 40, 2.0) for k in ('TRIANGLE_1', 'DIAMOND', 'HEXAGON_X', 'HEXAGON_Y', 'OCTAGON')], figure('DIAMOND', x, y, 40, 20), text('words', x, y, 90.0), text('more', x + 9, y, 200.0, 'YES', 'RIGHT'), text('mid', x + 9, y, 33.0, 'NO', 'CENTER')]
TURNS = [0.0, 90.0, 180.0, 270.0, 45.0, 33.3]
def placed(kind=TURNS, names=PADS, seed=0):
    p, q, g, t, n, s = [], [], [], [], [], []
    for i, turn in enumerate([(a, f) for f in ('NO', 'YES') for a in kind]):
        ref, x, y = f'U{i + 1}', 500 + 400 * (i % 6), 700 + 900 * (i // 6)
        p.append((ref, 'SO 8/x', turn[1], turn[0], x, y, '10k'))
        for j, k in enumerate(names):
            u, v = x + 37.5 * (j % 5), y + 81.25 * (j // 5); q.append(('SO 8/x', turn[1], j + 1, u, v, k, ref, [turn[0], 0.0, 45.0][j % 3])); n.append((f'N{j % 4}', ref, j + 1))
            if k.startswith('SHAPE') and i % 4: s += [(l, 'S', a, f'{100 * i + j} {m + 1} 0', k, ref, j + 1) for l in ('BOTTOM' if turn[1] == 'YES' else 'TOP', 'SOLDERMASK_TOP') for m, a in enumerate(moved(SHAPE, u, v))]
        for j, l in enumerate(USED): g += [(a, b, l, 'SO 8/x', ref) for a, b in tagged(some_items(x, y), 1000 * i + j)]
        t += [('REF DES', l, text(ref, x - 20, y + 50, [0.0, 90.0, 180.0, 270.0][i % 4], turn[1], ['LEFT', 'CENTER', 'RIGHT'][i % 3]), f'{5000 + 10 * i + j} 1', '') for j, l in enumerate(['ASSEMBLY_TOP', *(['SILKSCREEN_BOTTOM' if turn[1] == 'YES' else 'SILKSCREEN_TOP'] if i % 5 else []), 'nowhere', 'DISPLAY_TOP'][: 2 + i % 3])]
    return parts(p), nets(n), geometry(g), pins(q), t, shapes(s)
def whole(head, p=(), v=(), t=(), more=''):
    a, n, g, q, r, s = p or ('', '', '', '', [], '')
    return a + n + head + g + q + (vias(v) if v else '') + traces(EDGE + list(t) + r) + s + more
def zone(kind, layer, items, net='', first=1, sub=0): return [(kind, layer, g, f'{first} {i + 1 + 100 * sub} {sub}', net) for i, g in enumerate(items)]
FILL = loop(*SQUARE)
own = {
    'parts': whole(HEAD, placed()), 'parts4': whole(HEAD4, placed(TURNS[:4], FOUR)), 'turned': whole(HEAD, placed([-90.0, 359.9, 720.0, 0.001], ['TH', 'MIX', 'SHAPED', 'OFF'])),
    'twins': whole(HEAD, (parts([('R1', 'R', 'NO', 0.0, 100, 100, ''), ('R1', 'R', 'YES', 90.0, 500, 100, '1k'), ('1A', 'C:"d', 'NO', 0.0, 900, 100, ''), ('', 'Q', 'NO', 0.0, 900, 500, ''), ('L1', 'L', 'NO', '', 9, 9, ''), ('L2', 'L', 'NO', 0.0, '', 9, '')]), nets([('GND', 'R1', 1), ('', 'R1', 2), ('A B', '', 3)]), '', pins([('R', 'NO', 1, 100, 100, 'TH', 'R1', 0.0), ('R', 'NO', 1, 120, 100, 'TH', 'R1', 0.0), ('R', 'NO', 2, 150, 100, 'lost', 'R1', 0.0), ('C:"d', 'NO', 3, 900, 100, 'TH', '', 30.0), ('Q', 'YES', 3, 950, 100, 'FRONT', '', 30.0), ('Q', 'YES', 1, 990, 180, 'BACK', '', 30.0)]), [], '')),
    'lone_pins': whole(HEAD, ('', nets([('GND', 'X9', 1)]), '', pins([('S', f, i, 100 * i, 50 * i * i, k, r, 15.0 * i) for r, f in (('X9', 'NO'), ('X8', 'YES'), ('', 'NO')) for i, k in enumerate(['TH', 'FRONT', 'BACK', 'MIX', 'OFF'])]), [], '')),
    'graphics': whole(HEAD, ('', '', geometry([(a, b, l, '', '') for i, l in enumerate([*USED, 'PIN_NUMBER']) for a, b in tagged(some_items(300 + 100 * i, 400), 10 + i)] + [(a, b, l, '', '') for i, l in enumerate(USED) for k, s in enumerate([loop(*SQUARE), ROUND, ROUND[:3], [circle(9, 9, 100)], [arc(0, 0, 0, 0, 50, 0, 50)]]) for a, b in tagged(s, 100 + 10 * i + k)]), '', [], '')),
    'traces': whole(HEAD, t=[('ETCH', l, g, t, n) for i, (l, n) in enumerate([('TOP', 'GND'), ('BOTTOM', ''), ('NOTES', 'A'), ('nowhere', '')]) for g, t in tagged([line(0, 0, 100, 50, 5.0), line(100, 50, 200, 50, 7.5), arc(200, 50, 300, 150, 200, 150, 100, 5.0, 'COUNTERCLOCKWISE'), arc(0, 0, 0, 0, 50, 0, 50, 5.0), text('copper', 50, 60), box(5, 5, 50, 50), circle(9, 9, 50, 3.0)], 50 + i)]),
    'classes': whole(HEAD, t=[(c, l, g, t, '') for i, c in enumerate(['BOARD GEOMETRY', 'DRAWING FORMAT', 'PACKAGE GEOMETRY', 'MANUFACTURING']) for j, l in enumerate(['OUTLINE', 'DESIGN_OUTLINE', 'DIMENSION', 'SILKSCREEN_TOP', 'NOTES', 'nowhere']) for k, w in enumerate([5.0, 0.0]) for g, t in tagged(loop(*SQUARE, w=w) + [text('t', 5, 5)] * k, 100 * i + 10 * j + k)]),
    'open': whole(HEAD, t=[('MANUFACTURING', l, g, f'{10 * i + j} {k + 1} {s}', '') for i, l in enumerate(['NOTES', 'SILKSCREEN_TOP', 'ASSEMBLY_BOTTOM']) for j, w in enumerate([0.0, 4.0]) for m, all in enumerate([loop(*SQUARE, w=w)[:3], ROUND, ROUND[1:], [circle(9, 9, 99, w)]]) for k, g in enumerate(all) for s in [0]]),
    'holes': whole(HEAD, t=[('MANUFACTURING', l, g, f'{70 + i} {k + 1} {s}', '') for i, l in enumerate(['NOTES', 'SILKSCREEN_TOP']) for k, (g, s) in enumerate([(g, 0) for g in loop(*SQUARE)] + [(circle(600, 500, 90), 1), (arc(400, 300, 400, 300, 350, 300, 50), 2)])]),
    'zones': whole(HEAD, v=[(200, 200, 'VIA', 'GND'), (250, 200, 'VIA', 'GND'), (800, 600, 'VIA', 'VCC')], t=zone('ETCH', 'TOP', FILL, 'GND', 1) + zone('ETCH', 'TOP', loop(*HOLE), 'VCC', 2) + zone('BOUNDARY', 'TOP', FILL, '', 3) + zone('BOUNDARY', 'BOTTOM', FILL, '', 4) + zone('ETCH', 'BOTTOM', ROUND, 'GND', 5) + zone('ETCH', 'BOTTOM', loop((50, 50), (300, 50), (300, 200)), 'VCC', 6) + zone('ETCH', 'TOP', ROUND[:2], 'VCC', 7)),
    'crossing': whole(HEAD, t=zone('BOUNDARY', 'TOP', FILL + loop(*HOLE), '', 3) + zone('ETCH', 'TOP', loop(*HOLE), 'VCC', 4)),
    'zone_holes': whole(HEAD, t=zone('ETCH', 'TOP', FILL, 'GND', 1) + zone('ETCH', 'TOP', loop(*HOLE), 'GND', 1, 1) + zone('ETCH', 'TOP', ROUND, 'GND', 1, 2) + zone('ETCH', 'TOP', [line(5, 5, 9, 9)], 'GND', 1, 3) + zone('BOUNDARY', 'BOTTOM', FILL, '', 4) + zone('BOUNDARY', 'BOTTOM', loop(*HOLE), '', 4, 1) + zone('ETCH', 'BOTTOM', [circle(500, 500, 300), circle(500, 500, 300), circle(500, 500, 400)], '', 5) + zone('ETCH', 'BOTTOM', [line(0, 0, 9, 9), line(50, 9, 90, 90), box(1, 1, 5, 5), text('q', 1, 1), line(90, 90, 0, 80)], '', 6)),
    'rules': whole(HEAD4, t=[r for i, c in enumerate(['ROUTE KEEPOUT', 'VIA KEEPOUT', 'PACKAGE KEEPOUT', 'ROUTE KEEPIN', 'PACKAGE KEEPIN', 'CONSTRAINT REGION', 'ETCH', 'BOUNDARY']) for j, l in enumerate(['ALL', 'TOP', 'GND', 'OUTER_LAYERS', 'INNER_PLANE_LAYERS', 'INNER_SIGNAL_LAYERS', 'nowhere', 'NOTES']) for r in zone(c, l, FILL, ['', 'GND'][j % 2], 10 * i + j)]),
    'stacked': whole(HEAD, v=[(150 + 40 * i, 150 + 30 * i, 'VIA', ['A', 'B', 'C'][i % 3]) for i in range(20)], t=[r for i in range(20) for r in zone('ETCH', ['TOP', 'BOTTOM'][i // 14], loop((100 * (i % 5), 90 * (i % 4)), (900 + 30 * i, 90 * (i % 4)), (900 + 30 * i, 700 - 20 * i), (100 * (i % 5), 700 - 20 * i)), ['A', 'B', 'C', 'D'][i % 4], i + 1)]),
    'vias': whole(HEAD4, v=[(100 * i, 50 * i, s, n) for i, (s, n) in enumerate([('VIA', 'GND'), ('BLIND', 'GND'), ('BURIED', ''), ('LOW', 'x'), ('ONE', ''), ('lost', ''), ('TH', 'y'), ('SLOT', ''), ('MIX', ''), ('NONE', '')])]),
    'texts': whole(HEAD, ('', '', geometry([(text(w, 300 * i, 200 * j, a, f, p, k), f'{100 * i + j} 1', 'SILKSCREEN_TOP', '', '') for i, a in enumerate([0.0, 89.0, 90.0, 91.0, 180.0, 270.4, -30.0, 400.0]) for j, (w, f, p, k) in enumerate([('a', 'NO', 'LEFT', '1 0 50.0 40.0 0.000 6.0 31.0 6.0'), ('b"c', 'YES', 'RIGHT', '1 0 50.0 40.0 10.000 0 31.0 6.0'), ('', 'NO', 'CENTER', '1 0 0 0 0 0 0 0'), ('"q!r"', 'NO', 'ODD', '1 0 50'), ('Ж\u00e9', 'YES', '', '1 0 9000 4000 0 90 1 1')])]), '', [], '')),
    'units': whole(HEAD).replace('!mils!', '!millimeters!').replace('000!', '00!'), 'microns': whole(HEAD).replace('!mils!', '!microns!').replace('000!', '!').replace('90.0', '9.0'), 'inches': whole(LAYERS, t=zone('ETCH', 'TOP', loop((1, 1), (5, 1), (5, 2.5)))).replace('!mils!', '!inches!').replace('000!', '!'), 'odd_unit': whole(HEAD).replace('!mils!', '!yards!'), 'short_unit': whole(HEAD).replace('!mils!!10.0 mil!2!UP TO DATE!', '!mils!'),
    'no_layers': traces(EDGE), 'one_layer': layers([('ETCH', 'TOP')]) + stacks(stack('A', {'TOP': C(9)}, copper=('TOP',))) + traces(EDGE), 'many_layers': layers([('X', f'L{i:02}') for i in range(12)]) + stacks(*PADS.values()) + traces(EDGE), 'no_edge': HEAD, 'crlf': whole(HEAD, placed([0.0], ['TH'])).replace('\n', '\r\n'), 'lower': whole(HEAD, placed([0.0], ['TH'])).lower(),
    'odd_table': whole(HEAD) + 'A!SOMETHING!ELSE!\nJ!x!\nS!1!2!\nA!NET_NAME!ODD!\nS!a!b!\n', 'lost_column': whole(HEAD).replace('GRAPHIC_DATA_7!', ''), 'short_rows': whole(HEAD, placed([0.0], ['TH'])).replace('!10k!!!\n', '!10k!\n'), 'bad_tag': whole(HEAD).replace('!900 2!', '!x!').replace('!900 3!', '!900!'), 'late_net': whole(HEAD, t=zone('ETCH', 'TOP', FILL, 'NEW', 1)),
    'twice': whole(HEAD, placed([0.0], ['TH'])) * 2, 'long': table('LAYER_SORT!LAYER_SUBCLASS!LAYER_ARTWORK!LAYER_USE!LAYER_CONDUCTOR!LAYER_DIELECTRIC_CONSTANT!LAYER_ELECTRICAL_CONDUCTIVITY!LAYER_MATERIAL!LAYER_SHIELD_LAYER!LAYER_THERMAL_CONDUCTIVITY!LAYER_THICKNESS', [(1, 'TOP', 'POSITIVE', '', 'YES', 1, 1, 'COPPER', 'NO', 1, 1.2), (2, '', 'POSITIVE', '', 'NO', 1, 1, 'FR-4', 'NO', 1, 60), (3, 'BOTTOM', 'POSITIVE', '', 'YES', 1, 1, 'COPPER', 'NO', 1, 1.2)]) + whole(HEAD),
}

r = random.Random(SEED)
def near(n): return round(r.uniform(-n, n), r.choice([0, 1, 3]))
def made():
    four = r.random() < .4
    head, names, copper = (HEAD4, list(FOUR), ['TOP', 'GND', 'VCC', 'BOTTOM']) if four else (HEAD, list(PADS), ['TOP', 'BOTTOM'])
    k = r.sample(names, r.randrange(1, 6))
    net = lambda: r.choice(['', 'N0', 'N1', 'N2', 'other'])
    spot = lambda: (abs(near(3000)), abs(near(3000)))
    def around():
        all = [spot() for _ in range(r.randrange(3, 7))]
        x, y = sum(p[0] for p in all) / len(all), sum(p[1] for p in all) / len(all)
        # KiCad's own order of zones that cross themselves is not worked out, so most do not.
        return all if r.random() < .05 else sorted(all, key=lambda p: math.atan2(p[1] - y, p[0] - x))
    v = [(*spot(), r.choice(names), net()) for _ in range(r.randrange(12))]
    t = []
    for i in range(r.randrange(8)):
        l = r.choice(copper)
        if r.random() < .5: t += zone('ETCH', l, loop(*around()), net(), i + 1)
        else:
            (x, y), (w, h) = spot(), spot(); at = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            for n, c in ((net(), 'ETCH'), ('', 'BOUNDARY'))[:r.randrange(1, 3)]: t += zone(c, l, loop(*at), n, 20 * (i + 1) + len(t))
    for i in range(r.randrange(5)): t += [('ETCH', r.choice(copper), g, a, net()) for g, a in tagged([line(*spot(), *spot(), r.choice([5.0, 8.2])) for _ in range(3)], 5000 + i)]
    p = placed([r.choice([0.0, 90.0, 180.0, 270.0, 45.0, round(r.uniform(-360, 360), r.choice([0, 1, 3]))]) for _ in range(r.randrange(1, 5))], k)
    return whole(head, p, v, t)

files = []
def put(name, s):
    if re.search(ONLY, name): open(T + name + '.txt', 'wb').write(s.encode('utf-8') if any(ord(c) > 255 for c in s) else s.encode('latin-1')); files.append(T + name + '.txt')
if SEED == 1:
    for k, s in {**boards, **own}.items(): put(k, s)
for i in range(N): put(f'made-{SEED}-{i}', made())
base = {**{k: v for k, v in own.items() if 9000 < len(v) < 200000}, **{k: v for k, v in boards.items() if len(v) < 1000000}}
WORDS = ['0', '1', '-5', '90.0', '2.5', 'YES', 'NO', 'GND', 'x y', 'TOP', 'LINE', 'ARC', '5 5 1', 'BOTTOM', 'U1', '']
for i in range(N):
    k = r.choice(sorted(base)); l = base[k].split('\n')
    for _ in range(r.choice([1, 2, 5])):
        n = r.randrange(len(l)); what = r.random()
        if what < .25: del l[n]
        elif what < .4: l.insert(n, l[n])
        else: w = l[n].split('!'); w[r.randrange(len(w))] = r.choice(WORDS); l[n] = '!'.join(w)
    put(f'{k}-{SEED}-{i}', '\n'.join(l))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
