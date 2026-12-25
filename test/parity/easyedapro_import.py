#!/usr/bin/env python3
"""Imports boards of EasyEDA's professional edition, second and third version, with ours and with KiCad, and compares what they write and say.

easyedapro_import.py CLI KICAD_CLI [BOARD.epro|BOARD.zip|BOARD.epro2 ...]

Without boards it makes small ones for the things few real boards have: arcs, outlines of all kinds, pours with their fills, regions,
pictures, texts, pads of all shapes, turned parts on both sides, bodies, rules, several documents with one name, and broken files.
Compared are the board, its library, the design rules, the report and the messages.
"""
import json, os, re, subprocess, sys, tempfile, zipfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
CLI, KICAD, GIVEN = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), [os.path.abspath(p) for p in sys.argv[3:]]
ROOT = tempfile.mkdtemp(prefix='easyedapro-import-', dir=os.environ.get('BP_TMP'))
D = ROOT + '/in/'
os.makedirs(D)

def z(name, *members):
    with zipfile.ZipFile(D + name, 'w', zipfile.ZIP_DEFLATED) as a:
        for n, d in members: a.writestr(n, d)
def lines(rows): return '\n'.join('' if r is None else r if isinstance(r, str) else json.dumps(r, ensure_ascii=False) for r in rows)

# Layers, spacing and outlines both versions share.
LAYERS = [(1, 'Top Layer', 3), (2, 'Bottom Layer', 3), (3, 'Top Silkscreen', 3), (4, 'Bottom Silkscreen', 3), (5, 'Top Solder', 3), (6, 'Bottom Solder', 3), (7, 'Top Paste', 3), (8, 'Bottom Paste', 3), (9, 'Top Assembly', 3), (10, 'Bottom Assembly', 3), (11, 'Outline', 3), (12, 'Multi', 3), (13, 'Document', 3), (14, 'Mechanical', 3), (15, 'Inner1', 0), (16, 'Inner2', 0), (53, 'Stiff', 3)]
SPACES = [[6.1], [5, 6], [7, 8, 4], [6, 6, 6, 3], [8, 8, 8, 8, 8], [5, 5, 5, 5, 5, 5], [6, 6, 6, 6, 6, 6, 6], [11, 9, 9, 9, 9, 9, 9, 9]]
FULL = [[6] * (i + 1) for i in range(15)]; FULL[7][0] = 12.5
BOX = [0, 0, 'L', 2000, 0, 2000, -1500, 0, -1500, 0, 0]
def sq(x, y, w, h=None): h = h or w; return [x, y, 'L', x + w, y, x + w, y - h, x, y - h, x, y]
WAYS = {
    'line': sq(100, -100, 200), 'arc': [500, -100, 'L', 700, -100, 'ARC', 90, 750, -150, 'L', 750, -300, 500, -300, 500, -100], 'back': [900, -100, 'L', 1100, -100, 'ARC', -90, 1150, -150, 'L', 1150, -300, 900, -300, 900, -100],
    'carc': [1300, -100, 'CARC', 180, 1300, -300, 'CARC', 180, 1300, -100], 'curve': [100, -600, 'C', 150, -500, 250, -500, 300, -600, 'L', 300, -700, 100, -700, 100, -600], 'circle': ['CIRCLE', 600, -650, 80], 'box': ['R', 900, -600, 200, 100, 0, 0],
    'soft': ['R', 1300, -600, 200, 100, 0, 20], 'turned': ['R', 100, -900, 200, 100, 30, 0], 'softturned': ['R', 600, -900, 200, 100, 30, 20], 'flat': [900, -900, 'ARC', 0.5, 1100, -900, 'L', 1100, -1000, 900, -1000, 900, -900]}
HOLED = [sq(100, -100, 400), sq(200, -200, 100), sq(350, -200, 50)]

# ---------------------------------------------------------------- second version
TITLES = {'fa': 'PART A', 'fb': 'b:c/d', 'fc': 'PART A', 'unused': 'NOT USED'}
DEVICES = {'da': {'Footprint': 'fa', '3D Model': 'm1', '3D Model Title': 'Body/One ', '3D Model Transform': '39.3701,19.685,0,90,0,0,5,-10,2'}, 'db': {'Footprint': 'fb'}, 'dc': {'Footprint': 'fc', '3D Model': 'm3'}, 'dd': {}}
def pad2(name, x, y, a, shape, layer=1, hole=None, net='', turn=0, plated=1): return ['PAD', f'p{name}', 0, net, layer, name, x, y, a, hole, shape, [], 0, 0, turn, plated, 0, 2, 2, 0, 0, 0]
SHAPES = [(['RECT', 40, 60, 0], 1, None, 0), (['RECT', 40, 60, 50], 1, None, 0), (['ELLIPSE', 50, 50], 12, ['ROUND', 20, 20], 0), (['OVAL', 40, 80], 12, ['SLOT', 20, 50], 0), (['OVAL', 80, 40], 12, ['SLOT', 20, 50], 90), (['RECT', 60, 60, 20], 2, None, 0),
          (['POLY', [0, 0, 'L', 60, 0, 60, -40, 30, -60, 0, -40, 0, 0]], 1, None, 0), (['ELLIPSE', 0, 0], 12, ['ROUND', 30, 30], 0), (['OVAL', 0, 0], 12, ['SLOT', 30, 60], 45)]
def pads2(net=''): return [pad2(str(i + 1), 100 * i, 0 if i % 2 else 50, a, s, l, h, net, t, 0 if s[1:] == [0, 0] else 1) for i, (s, l, h, t) in enumerate(SHAPES) for a in [30 * (i % 3)]]
def attr2(i, parent, key, value, layer=3, x=0, y=0, kv=0, vv=1, font='default', h=45, pen=6, origin=3, rot=0, inv=0): return ['ATTR', i, 0, parent, layer, x, y, key, value, kv, vv, font, h, pen, 0, 0, origin, rot, inv, 0, 0, 0]
FOOTS = {
    'fa': [['DOCTYPE', 'FOOTPRINT', '1.4'], ['CANVAS', 10, 20, 'mm']] + pads2() + [['POLY', 'e1', 0, '', 3, 6, w, 0] for w in [[-50, 100, 'L', 850, 100, 850, -100], ['CIRCLE', -80, 0, 10], ['R', 0, 200, 100, 50, 0, 10], [0, 250, 'ARC', 120, 100, 250], [150, 250, 'C', 160, 300, 240, 300, 250, 250]]]
        + [['FILL', 'e2', 0, '', 9, 0, 0, HOLED, 0], ['FILL', 'e3', 0, '', 5, 0, 0, [sq(900, 0, 50)], 0], ['REGION', 'e4', 0, 1, 0, [5, 7], [sq(400, 300, 80)], 0], attr2('e5', '', 'Designator', 'U?', x=0, y=150), ['STRING', 'e6', 0, 3, 1, 1, 'x', 'default', 45, 6, 0, 0, 3, 0, 0, 0, 0, 0]],
    'fb': [['DOCTYPE', 'FOOTPRINT', '1.4'], pad2('1', -40, 0, 0, ['RECT', 40, 40, 0]), pad2('2', 40, 0, 0, ['RECT', 40, 40, 0]), pad2('2', 40, 60, 0, ['ELLIPSE', 40, 40])],
    'fc': [['DOCTYPE', 'FOOTPRINT', '1.4'], pad2('1', 0, 0, 0, ['OVAL', 40, 60])], 'unused': [['DOCTYPE', 'FOOTPRINT', '1.4'], pad2('1', 0, 0, 0, ['OVAL', 40, 60])]}
def project(**more): return dict({'pcbs': {'b1': 'PCB1'}, 'footprints': {k: {'title': t} for k, t in TITLES.items()}, 'devices': {k: {'title': k, 'attributes': a} for k, a in DEVICES.items()}, 'symbols': {}, 'boards': {}, 'config': {}}, **more)
def head2(inner=0): return [['DOCTYPE', 'PCB', '1.7'], ['HEAD', {'editorVersion': '2'}]] + [['LAYER', n, 'X', name, 3 if n - 14 <= inner and n in (15, 16) else on, '#ff0000', 1, '#ff0000', 1] for n, name, on in LAYERS] + [['NET', 'GND', '', '', 1, None, 1], ['NET', 'VCC', '', '', 1, None, 1]]
EDGE2 = [['POLY', 'edge', 0, '', 11, 10, BOX, 0]]
def rule2(name='copperThickness1oz', table=SPACES, on=1): return ['RULE', '1', name, on, ['mil', table]]
def e(name, rows, inner=0, edge=True, ending='epro', extra=(), **more):
    z(f'{name}.{ending}', ('project.json', json.dumps(project(**more))), ('PCB/b1.epcb', lines(head2(inner) + (EDGE2 if edge else []) + rows)), *[(f'FOOTPRINT/{k}.efoo', lines(r)) for k, r in FOOTS.items()], *extra)
def comp2(i, px, py, a, side=1, device='da', ref='U1', own=None, foot='', nets=(), **label):
    return [['COMPONENT', i, 0, side, px, py, a, own or {}, 0], attr2(i + 'd', i, 'Device', device, vv=0)] + ([attr2(i + 'f', i, 'Footprint', foot, vv=0)] if foot else []) + [attr2(i + 'r', i, 'Designator', ref, **dict({'x': px + 5, 'y': py + 70, 'layer': 3 if side == 1 else 4}, **label))] + [['PAD_NET', i, n, net] for n, net in nets]

e('tracks', [rule2(), ['VIA', 'v1', 0, 'GND', '', 100, -100, 12, 24, 0, None, None, 0], ['VIA', 'v2', 0, '', '', 150.33, -100, 12.2, 24.7, 0, None, None, 0], ['VIA', 'v3', 0, 'NEW', '', 200, -100, 10, 20, 0]]
  + [['LINE', f'l{i}', 0, n, l, 100, -200 - 20 * i, 400.5, -200 - 21 * i, w, 0] for i, (n, l, w) in enumerate([('GND', 1, 10), ('VCC', 2, 6.3), ('', 1, 8), ('NEW', 15, 10), ('', 3, 5), ('', 14, 5), ('', 77, 5)])]
  + [['ARC', f'a{i}', 0, 'GND', 1 + i % 2, 100 + 200 * i, -600, 200 + 200 * i, -700, a, 10, 0] for i, a in enumerate([90, -90, 180, -200, 270.5, 5])], inner=2)
for k, w in WAYS.items(): e('way_' + k, [['FILL', 'f1', 0, 'GND', 1, 0, 0, [w], 0], ['POLY', 'p1', 0, '', 3, 6, w, 0], ['POUR', 'q1', 0, 'VCC', 2, 'n', 'x', 1, [w], ['SOLID', 8], 0, 0], ['REGION', 'r1', 0, 1, 0, [2, 5, 6, 7, 8], [w], 0]])
e('fills', [rule2(), ['FILL', 'f1', 0, 'GND', 1, 0, 0, HOLED, 0], ['FILL', 'f2', 0, '', 3, 0, 0, [sq(700, -100, 100), sq(900, -100, 100)], 0], ['FILL', 'f3', 0, '', 11, 0, 0, [sq(700, -300, 100)], 0], ['FILL', 'f4', 0, '', 12, 0, 0, [sq(700, -500, 100)], 0], ['FILL', 'f5', 0, 'VCC', 2, 0, 0, sq(700, -700, 100), 0]])
def poured(i, parent, area, ways): return ['POURED', i, parent, 0, area, ways]
e('pours', [rule2(), rule2('wide', FULL, 0), rule2('off', [[9]] * 8, 2), ['RULE_SELECTOR', ['POUR', 'q2'], 0, {'1': 'wide'}]] + [['POUR', f'q{i}', 0, n, l, f'n{i}', 'x', o, [w], ['SOLID', 8], 0, 0] for i, (n, l, o, w) in enumerate([('GND', 1, 1, sq(100, -100, 500)), ('VCC', 2, 3, sq(100, -100, 500)), ('GND', 1, 2, sq(700, -100, 500)), ('', 1, 9, sq(1300, -100, 300))])]
  + [poured('o1', 'q0', True, [sq(110, -110, 480), sq(200, -200, 100)]), poured('o2', 'q0', True, [sq(620, -110, 20)]), poured('o3', 'q0', False, [[150, -150, 'L', 250, -250, 300, -250]]), poured('o4', 'q2', True, [WAYS['soft']]), ['TEARDROP', 't1', 'GND', 1, [100, -700, 'L', 150, -720, 150, -680, 100, -700]], ['TEARDROP', 't2', '', 2, WAYS['curve']]])
e('regions', [['REGION', f'r{i}', 0, l, 0, k, [w], 0] for i, (l, k, w) in enumerate([(1, [5], sq(100, -100, 100)), (2, [2], sq(300, -100, 100)), (12, [6, 7], sq(500, -100, 100)), (1, [8], sq(700, -100, 100)), (1, [], WAYS['circle'])])])
e('pads', pads2('GND') + [pad2('9', 300, -300, 200, ['RECT', 40, 60, 0], net='NEW')])
e('pictures', [['IMAGE', f'i{i}', 0, l, 100 + 300 * i, -100 - 50 * i, 200, 150, a, m, HOLED + ([WAYS['curve']] if i % 2 else []), 0] for i, (l, a, m) in enumerate([(3, 0, 0), (3, 30, 1), (4, 0, 0), (4, 90, 1), (1, 45, 0)])])
e('texts', [['STRING', f's{i}', 0, l, 100 + 300 * (i % 5), -100 - 200 * (i // 5), t, face, h, w, 0, 0, o, a, inv, 0, m, 0] for i, (l, t, face, h, w, o, a, inv, m) in enumerate([(3, 'Plain', 'default', 45, 6, 3, 0, 0, 0)] + [(3, f'at {o}', 'default', 40, 6, o, 30, 0, 0) for o in range(0, 11)]
  + [(4, 'Back', 'default', 45, 6, 1, 90, 0, 0), (4, 'Back turned', 'default', 45, 6, 1, 90, 0, 1), (3, 'Mirrored', 'default', 45, 6, 5, 45, 0, 1), (3, 'Inverted', 'default', 45, 6, 5, 0, 1, 0), (1, 'Cu', 'default', 45, 6, 5, 400, 0, 0), (3, '${VAR} ~{a} 数字', 'default', 0.01, 0, 5, 0, 0, 0), (13, 'two\nlines', 'default', 45, 6, 5, 0, 0, 0), (3, 'Face', 'No Such Font', 45, 6, 5, 0, 0, 0), (3, 'Empty', '', 45, 6, 5, 0, 0, 0)])])
e('nullface', [['STRING', 's1', 0, 3, 100, -100, 'x', None, 45, 6, 0, 0, 5, 0, 0, 0, 0, 0]])
for back in (1, 2):
    for i, a in enumerate([0, 90, 30, 211.7, -45, 360]): e(f'part{back}_{i}', comp2('c1', 500, -500, a, back, rot=a, nets=[('1', 'GND'), ('2', 'NEW'), ('9', 'VCC')]))
e('labels', sum([comp2(f'c{i}', 200 + 300 * (i % 5), -200 - 400 * (i // 5), 0, 1 + i % 2, 'db', f'R{i}', nets=[('2', 'GND')], **k) for i, k in enumerate([dict(kv=1, vv=1), dict(kv=1, vv=0), dict(kv=0, vv=0), dict(font=''), dict(font='No Such Font'), dict(font=None), dict(x=None, y=None), dict(inv=1, origin=5), dict(origin=None, rot=None, h=None, pen=None), dict(layer=9)])], []))
e('bodies', comp2('c1', 300, -300, 0) + comp2('c2', 1300, -300, 90, 2, ref='U2', own={'3D Model': 'other', '3D Model Title': ' Mine ', '3D Model Transform': '1,2,3,10,20,30,4,5,6'}) + comp2('c3', 300, -900, 0, 1, 'dc', 'U3') + comp2('c4', 600, -900, 0, 1, 'db', 'U4', {'3D Model': 'q'}) + comp2('c5', 900, -900, 0, 1, 'da', 'U5', foot='fb'))
e('same', sum([comp2(f'c{i}', 200 + 150 * i, -200, a, 1 + (i > 3), d, f'R{i}') for i, (a, d) in enumerate([(0, 'db'), (0, 'db'), (90, 'db'), (0, 'dc'), (0, 'dc'), (180, 'db')])], []))
e('nodevice', [['COMPONENT', 'c1', 0, 1, 100, -100, 0, {}, 0], attr2('a', 'c1', 'Designator', 'U1')] + comp2('c2', 300, -300, 0, device='zz')[:0]); e('lostdevice', comp2('c1', 300, -300, 0, device='zz')); e('lostfoot', comp2('c1', 300, -300, 0, foot='zz')); e('nofoot', comp2('c1', 300, -300, 0, device='dd')); e('atzero', comp2('c1', 0, 0, 0, device='db'))
e('rules', [rule2('a', SPACES, 0), rule2('b', FULL, 1), rule2('c', SPACES, 1), ['POUR', 'q1', 0, 'GND', 1, 'n', 'x', 1, [sq(100, -100, 300)], 0, 0]]); e('norules', [['POUR', 'q1', 0, 'GND', 1, 'n', 'x', 1, [sq(100, -100, 300)], 0, 0]]); e('smallrule', [rule2('a', [[4]], 1), ['POUR', 'q1', 0, 'GND', 1, 'n', 'x', 1, [sq(100, -100, 300)], 0, 0]])
e('noedge', [], edge=False); e('six', [], inner=2, extra=()); e('odd', [], inner=1); e('zipped', comp2('c1', 300, -300, 0), ending='zip'); e('twoboards', [], pcbs={'b1': 'x', 'a0': 'y'}); e('noboards', [], pcbs={}); e('lostboard', [], pcbs={'zz': 'y'})
z('picked.epro', ('project.json', json.dumps(project(pcbs={'b1': 'x', 'a0': 'y'}))), ('PCB/b1.epcb', lines(head2())), ('PCB/a0.epcb', lines(head2() + EDGE2)))
z('blocks.epro', ('project.json', json.dumps(project(footprints={}))), ('PCB/b1.epcb', lines([['DOCTYPE', 'FOOTPRINT', '1.4'], ['HEAD', {'uuid': 'fb', 'title': 'IN BOARD'}]] + FOOTS['fb'][1:] + [None] + head2() + EDGE2 + comp2('c1', 300, -300, 0, device='db'))))
e('badline', ['not json', '["LINE"', ['LINE', 'l1', 0, 'GND', 1, 100, -100, 200, -100, 10, 0]]); e('short', [['LINE', 'l1']]); e('badnumber', [['LINE', 'l1', 0, 'GND', 1, 'x', -100, 200, -100, 10, 0]]); e('unknown', [['WHAT', 1], ['PRIMITIVE', 'x', 1]])
z('noindex.epro', ('PCB/b1.epcb', lines(head2()))); z('badindex.epro', ('project.json', '{"pcbs":')); z('hollow.epro'); open(D + 'notzip.epro', 'w').write('hello')

# ---------------------------------------------------------------- third version
def rows3(items): return '\n'.join(json.dumps(dict({'type': t, 'id': i, 'ticket': k}), ensure_ascii=False) + '||' + ('' if b is None else json.dumps(b, ensure_ascii=False)) + '|' for k, (t, i, b) in enumerate(items, 1))
def doc3(kind, uuid, items): return json.dumps({'type': 'DOCHEAD'}) + '||' + json.dumps({'docType': kind, 'uuid': uuid, 'client': 'x'}) + '|\n' + rows3(items) + '\n'
def pad3(name, x, y, a, shape, layer=1, hole=None, turn=0, **more):
    k = shape[0]; d = {'padType': k}
    if k in ('POLY', 'POLYGON'): d['path'] = shape[1]
    else: d.update(width=shape[1], height=shape[2]); d.update({'radius': shape[3]} if len(shape) > 3 else {})
    return ('PAD', f'p{name}', dict({'num': name, 'layerId': layer, 'centerX': x, 'centerY': y, 'padAngle': a, 'hole': hole and {'holeType': hole[0], 'width': hole[1], 'height': hole[2]}, 'defaultPad': d, 'relativeAngle': turn}, **more))
def pads3(net=None): return [pad3(str(i + 1), 100 * i, 0 if i % 2 else 50, 30 * (i % 3), s, l, h, t, **({} if s[1:] != [0, 0] else {'plated': False}), **({'netName': net} if net else {})) for i, (s, l, h, t) in enumerate(SHAPES)]
def attr3(i, parent, key, value, **k): return ('ATTR', i, dict({'parentId': parent, 'key': key, 'value': value, 'layerId': 3, 'x': None, 'y': None, 'keyVisible': False, 'valueVisible': key == 'Designator'}, **k))
FOOTS3 = {
    'fa': ('PART A', [('CANVAS', 'CANVAS', {'originX': 10, 'originY': 20})] + pads3() + [('POLY', f'e{i}', {'layerId': 3, 'width': 6, 'path': w}) for i, w in enumerate([[-50, 100, 'L', 850, 100, 850, -100], ['CIRCLE', -80, 0, 10], ['R', 0, 200, 100, 50, 0, 10], [0, 250, 'ARC', 120, 100, 250]])]
        + [('FILL', 'f1', {'layerId': 9, 'path': HOLED}), ('REGION', 'r1', {'layerId': 1, 'prohibitType': ['TRACK', 'VIA'], 'path': [sq(400, 300, 80)]}), attr3('d', '', 'Designator', 'U?')]),
    'fb': ('b:c/d', [pad3('1', -40, 0, 0, ['RECT', 40, 40, 0]), pad3('2', 40, 0, 0, ['ELLIPSE', 40, 60]), ('IMAGE', 'i1', {'layerId': 3, 'startX': 0, 'startY': 100, 'width': 50, 'height': 40, 'path': HOLED})]), 'fc': ('PART A', [pad3('1', 0, 0, 0, ['OVAL', 40, 60])]),
    'fd': ('LETTERS', [pad3('1', 0, 0, 0, ['OVAL', 40, 60]), ('STRING', 's1', {'layerId': 3, 'x': 5, 'y': 5, 'text': 'A1'})])}
WORDS = {'da': {'Footprint': 'fa', 'Value': '={Resistance}/{Lost}', 'Resistance': '10k', 'Datasheet': 'http://x', 'Manufacturer': 'M', 'Manufacturer Part': 'M-1', 'Supplier Part': 'C1', 'LCSC Part Name': '25℃', '3D Model': 'm1', '3D Model Title': 'Body/One ', '3D Model Transform': '39.3701,19.685,0,90,0,0,5,-10,2'}, 'db': {'Footprint': 'fb', 'Name': 'Named', 'Description': 'Told'}, 'dc': {'Footprint': 'fc'}, 'dd': {'Footprint': 'fd'}}
def table(t): return {'safeSpacing': [{'content': t}]}
def layers3(inner=0): return [('LAYER', json.dumps(['LAYER', n]), {'layerId': n, 'layerName': name, 'use': bool(on) or 15 <= n <= 14 + inner}) for n, name, on in LAYERS] + [('NET', json.dumps(['NET', n]), {}) for n in ('GND', 'VCC')]
EDGE3 = [('POLY', 'edge', {'layerId': 11, 'width': 10, 'path': BOX})]
RULE3 = [('RULE', json.dumps(['RULE', 'SAFE', 'a']), {'ruleState': 'DEFAULT', 'ruleContext': table(SPACES)})]
def lib3(): return ''.join(doc3('FOOTPRINT', k, [('META', 'META', {'title': t})] + r) for k, (t, r) in FOOTS3.items()) + ''.join(doc3('DEVICE', k, [('META', 'META', {'title': k, 'attributes': a, 'description': 'About ={x}' if k == 'dc' else ''})]) for k, a in WORDS.items())
def g(name, rows, inner=0, edge=EDGE3, after='', ending='epro2', index='project2.json'): z(f'v3_{name}.{ending}', (index, '{}'), ('x.epru', lib3() + doc3('PCB', 'b1', layers3(inner) + edge + rows) + after))
def comp3(i, px, py, a, side=1, device='da', ref='U1', foot='', nets=(), **label):
    return [('COMPONENT', i, {'layerId': side, 'x': px, 'y': py, 'angle': a}), attr3(i + 'v', i, 'Device', device)] + ([attr3(i + 'f', i, 'Footprint', foot)] if foot else []) + [attr3(i + 'r', i, 'Designator', ref, **dict({'x': px + 5, 'y': py + 70, 'layerId': 3 if side == 1 else 4}, **label))] + [('PAD_NET', json.dumps(['PAD_NET', i, n]), {'padNet': net}) for n, net in nets]

g('tracks', RULE3 + [('VIA', 'v1', {'netName': 'GND', 'centerX': 100, 'centerY': -100, 'holeDiameter': 12, 'viaDiameter': 24}), ('VIA', 'v2', {'netName': 'LOST', 'centerX': '150.33', 'centerY': -100, 'holeDiameter': 12.2, 'viaDiameter': 24.7})]
  + [('LINE', f'l{i}', {'netName': n, 'layerId': l, 'startX': 100, 'startY': -200 - 20 * i, 'endX': 400.5, 'endY': -200 - 21 * i, 'width': w}) for i, (n, l, w) in enumerate([('GND', 1, 10), ('VCC', 2, 6.3), ('', 1, 8), ('GND', 15, 10), ('', 3, 5)])]
  + [('ARC', f'a{i}', {'netName': 'GND', 'layerId': 1, 'startX': 100 + 200 * i, 'startY': -600, 'endX': 200 + 200 * i, 'endY': -700, 'angle': a, 'width': 10}) for i, a in enumerate([90, -90, 180, -200])], inner=2)
for k, w in WAYS.items(): g('way_' + k, [('FILL', 'f1', {'netName': 'GND', 'layerId': 1, 'path': [w]}), ('POLY', 'p1', {'layerId': 3, 'width': 6, 'path': w}), ('POUR', '["POUR","q"]', {'netName': 'VCC', 'layerId': 2, 'order': 1, 'path': [w]}), ('REGION', 'r1', {'layerId': 1, 'prohibitType': ['COMPONENT', 'TRACK', 'COPPER', 'VIA', 'FILL', 'PLANE'], 'path': [w]})])
g('fills', RULE3 + [('FILL', 'f1', {'netName': 'GND', 'layerId': 1, 'path': HOLED}), ('FILL', 'f2', {'layerId': 3, 'path': [sq(700, -100, 100), sq(900, -100, 100)]}), ('FILL', 'f3', {'layerId': 11, 'path': [sq(700, -300, 100)]}), ('FILL', 'f4', {'layerId': 1, 'path': []})])
g('pours', RULE3 + [('POUR', f'q{i}', {'netName': n, 'layerId': l, 'order': o, 'path': [w]}) for i, (n, l, o, w) in enumerate([('GND', 1, 1, sq(100, -100, 500)), ('VCC', 2, 3, sq(100, -100, 500)), ('GND', 1, 2, sq(700, -100, 500))])]
  + [('POURED', json.dumps(['POURED', 'q0']), {'pourFill': [{'id': 'a', 'fill': True, 'strokeWidth': 0, 'path': [sq(110, -110, 480), sq(200, -200, 100)]}, {'id': 'b', 'fill': False, 'strokeWidth': 8, 'path': [[150, -150, 'L', 250, -250, 300, -250]]}]}), ('POURED', json.dumps(['POURED', 'q2']), {'pourFill': [{'fill': True, 'path': [WAYS['soft']]}]}), ('TEARDROP', 't1', {'netName': 'GND', 'layerId': 1, 'path': [100, -700, 'L', 150, -720, 150, -680, 100, -700]})])
g('regions', [('REGION', f'r{i}', {'layerId': l, 'prohibitType': k, 'path': [w]}) for i, (l, k, w) in enumerate([(1, ['TRACK'], sq(100, -100, 100)), (2, ['COMPONENT'], sq(300, -100, 100)), (12, ['COPPER', 'VIA'], sq(500, -100, 100)), (1, ['PLANE'], sq(700, -100, 100)), (1, [], sq(900, -100, 100))])])
g('pads', pads3('GND') + [('PAD', 'bare', {'num': '1', 'layerId': 1, 'centerX': 300, 'centerY': -300}), pad3('5', 500, -300, 10, ['ELLIPSE', 40, 60]), pad3('6', 700, -300, 10, ['RECT', 40, 60, 400], 12, ['RECT', 20, 30])])
g('pictures', [('IMAGE', f'i{i}', {'layerId': l, 'startX': 100 + 300 * i, 'startY': -100, 'width': 200, 'height': 150, 'angle': a, 'mirror': m, 'path': HOLED}) for i, (l, a, m) in enumerate([(3, 0, False), (3, 30, True), (4, 0, False), (4, 90, True)])] + [('IMAGE', 'none', {'layerId': 3, 'path': []})])
g('texts', [('STRING', f's{i}', dict({'layerId': l, 'x': 100 + 300 * (i % 5), 'y': -100 - 200 * (i // 5), 'text': t}, **k)) for i, (l, t, k) in enumerate([(3, 'Plain', {})] + [(3, o, {'origin': o, 'angle': 30}) for o in ('LEFT_TOP', 'LEFT_MIDDLE', 'LEFT_BOTTOM', 'CENTER_TOP', 'CENTER_MIDDLE', 'CENTER_BOTTOM', 'RIGHT_TOP', 'RIGHT_MIDDLE', 'RIGHT_BOTTOM', 'ELSE')]
  + [(4, 'Back', {'angle': 90}), (4, 'Back turned', {'angle': 90, 'mirror': True}), (3, 'Mirrored', {'mirror': True}), (3, 'Inverted', {'reverse': True}), (1, 'Cu', {'fontSize': 60, 'strokeWidth': '8'}), (3, 'Face', {'fontFamily': 'No Such Font'}), (3, 12.5, {}), (3, 'Empty', {'fontFamily': ''}), (3, 'Null', {'fontFamily': None, 'fontSize': None, 'origin': None})])])
for back in (1, 2):
    for i, a in enumerate([0, 90, 30, 211.7]): g(f'part{back}_{i}', comp3('c1', 500, -500, a, back, angle=a, nets=[('1', 'GND'), ('2', 'LOST')]))
g('labels', sum([comp3(f'c{i}', 200 + 300 * (i % 5), -200 - 400 * (i // 5), 0, 1 + i % 2, 'db', f'R{i}', nets=[('2', 'GND')], **k) for i, k in enumerate([dict(keyVisible=True), dict(keyVisible=True, valueVisible=False), dict(valueVisible=False), dict(fontFamily=''), dict(fontFamily='No Such Font'), dict(x=None, y=None), dict(reverse=True, origin='CENTER_CENTER'), dict(fontSize=None), dict(layerId=9)])], []))
g('devices', comp3('c1', 200, -200, 0) + comp3('c2', 1300, -200, 90, 2, 'db', 'U2') + comp3('c3', 200, -700, 0, 1, 'dc', 'U3') + comp3('c4', 500, -700, 0, 1, 'zz', 'U4', foot='fb') + comp3('c5', 800, -700, 0, 1, 'zz', 'U5') + comp3('c6', 1100, -700, 0, 1, 'da', 'U6', foot='fb')); g('letters', comp3('c1', 200, -200, 0, device='dd'))
g('rules', [('RULE', json.dumps(['RULE', 'SAFE', 'b']), {'ruleState': 'OTHER', 'ruleContext': table(SPACES)}), ('RULE', json.dumps(['RULE', 'SAFE', 'c']), {'ruleState': 'DEFAULT', 'ruleContext': table(FULL)}), ('POUR', 'q1', {'netName': 'GND', 'layerId': 1, 'order': 1, 'path': [sq(100, -100, 300)]})]); g('norules', [('POUR', 'q1', {'netName': 'GND', 'layerId': 1, 'order': 1, 'path': [sq(100, -100, 300)]})])
g('deleted', [('LINE', 'l1', {'layerId': 1, 'startX': 0, 'endX': 9, 'width': 5}), ('LINE', 'l1', None), ('LINE', 'l2', {'layerId': 1, 'endX': 90, 'width': 5}), ('LINE', 'l2', {'layerId': 2, 'endX': 190, 'width': 5})]); g('twice', [], after=doc3('PCB', 'b1', layers3() + EDGE3)); g('first', [], after=doc3('PCB', 'a0', layers3())); g('zipped', [], ending='zip'); g('nested', [], index='a/project2.json'); g('noindex', [], index='other.json'); g('noedge', [], edge=[]); g('odd', [], inner=1)
z('v3_noboard.epro2', ('project2.json', '{}'), ('x.epru', lib3())); z('v3_nothing.epro2', ('project2.json', '{}')); z('v3_badjson.epro2', ('project2.json', '{}'), ('x.epru', doc3('PCB', 'b1', layers3()) + '{"type":"LINE"}||{"a|\n')); z('v3_nohead.epro2', ('project2.json', '{}'), ('x.epru', rows3(layers3())))


def load(cli, file, side):
    n = os.path.basename(file).rsplit('.', 1)[0]; d = f'{ROOT}/{side}/{n}'; os.makedirs(d, exist_ok=True)
    r = subprocess.run([cli, 'pcb', 'import', file, '-o', f'{side}/{n}/{n}.kicad_pcb', '--report-format', 'json', '--report-file', f'{side}/{n}/r.json'], cwd=ROOT, env=dict(os.environ, BLOOD_KICAD_BRIDGE='/nonexistent'), capture_output=True, text=True, timeout=300)
    said = re.sub(r'(?m)^\d\d:\d\d:\d\d [AP]M: ', '', (r.stdout + r.stderr).replace(f"'{side}/", "'"))
    text = lambda p: open(p).read() if os.path.exists(p) else None
    return r.returncode, said, text(d + '/r.json'), text(f'{d}/{n}.kicad_dru'), f'{d}/{n}.kicad_pcb'

def one(file):
    n = os.path.basename(file)
    ours, theirs = load(CLI, file, 'ours'), load(KICAD, file, 'kicad')
    if ours[0] in (127, 254): return n, f'left to KiCad ({theirs[0]}) {theirs[1].splitlines()[-1][:400] if theirs[1].strip() else ""}'
    if ours[:2] != theirs[:2]: return n, f'DIFFERS: {ours[0]} {ours[1]!r}\n  KiCad: {theirs[0]} {theirs[1]!r}'
    if ours[2:4] != theirs[2:4]: return n, 'DIFFERS: ' + ('the report' if ours[2] != theirs[2] else 'the design rules')
    if ours[0]: return n, 'same'
    out = subprocess.run([sys.executable, HERE + '/import_diff.py', ours[4], theirs[4]], capture_output=True, text=True).stdout.strip()
    return n, 'same' if out == 'same' else 'DIFFERS\n' + out[:1500]

ONLY = os.environ.get('ONLY', '')
files = GIVEN or [D + f for f in sorted(os.listdir(D)) if re.search(ONLY, f)]
with ThreadPoolExecutor(int(os.environ.get('P', '3'))) as pool: rows = list(pool.map(one, files))
for n, r in rows: print(f'{n}: {r}')
same = sum(r == 'same' for _, r in rows); left = sum(r.startswith('left') for _, r in rows)
print(f'{same} of {len(rows)} the same, {left} left to KiCad')
sys.exit(same + left != len(rows))
