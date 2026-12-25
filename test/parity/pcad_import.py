#!/usr/bin/env python3
"""pcb import of P-CAD boards against KiCad: test/parity/pcad_import.py BLOOD_CLI KICAD_CLI

KiCad's own test board, made ones for the things it does not have, and copies of all of them with a word changed, a line lost or a line twice.
KICAD_REF is KiCad's source, N the number of random and of changed files (60 each), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/pcad-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '60')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read().decode('latin-1') for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/pcad/*.PCB'))}
if not boards: sys.exit('no boards under ' + REF)

LAYERS = [('Top Assy', 10, 'NonSignal'), ('Top Silk', 6, 'NonSignal'), ('Top Paste', 8, 'NonSignal'), ('Top Mask', 4, 'NonSignal'), ('Top', 1, 'Signal'), ('Bottom', 2, 'Signal'), ('Bot Mask', 5, 'NonSignal'), ('Bot Paste', 9, 'NonSignal'), ('Bot Silk', 7, 'NonSignal'), ('Bot Assy', 11, 'NonSignal'), ('Board', 3, 'NonSignal')]
def layer(name, number, kind='Signal', net=''): return f'  (layerDef "{name}"\n    (layerNum {number})\n    (layerType {kind})\n    (fieldSetRef "(Default)")\n' + (f'    (netNameRef "{net}")\n' if net else '') + '  )\n'
INNER, PLANE = [('In1', 30, 'Signal'), ('In2', 31, 'Signal')], [('GND', 12, 'Plane', 'GND'), ('In2', 13, 'Signal')]
def stack(*names): return '  (layersStackup\n' + ''.join(f'    (layerStackupData (layerStackupName "{n}") (thickness 1.0mil))\n' for n in names) + '  )\n'

def shape(kind, w, h, number=None, what='pad'):
    where = f'(layerNumRef {number})' if number else '(layerType Signal)'
    return f'    ({what}Shape {where} ({what}ShapeType {kind}) (shapeWidth {w}) (shapeHeight {h}) )\n'
PADS = {'(Default)': (38, None, [('Ellipse', 60, 60, 1), ('Ellipse', 60, 60, 2), ('Ellipse', 60, 60, None)]), 'P:EX60Y20D0T': (0, None, [('Rect', 60, 20.5, 1), ('Ellipse', 0, 0, 2)]), 'Oval': (0, None, [('Oval', 40, 80, 1)]), 'Round': (0, None, [('RndRect', '1.2mm', '0.7mm', 1)]),
    'Below': (0, None, [('Rect', 50, 30, 2)]), 'Hole': (125, 'False', [('MtHole', 150, 150, 1), ('MtHole', 150, 150, 2)]), 'Bare': (40, 'False', []), 'Plain': (30, 'True', [('Rect', 60, 90, 1), ('Oval', 60, 90, 2)]), 'Odd': (0, None, [('Thing', 60, 90, 1)]), 'Silk': (0, None, [('Rect', 9, 9, 6), ('Rect', 7, 8, 77)]), 'mixED Ж': (20, None, [('ELLIPSE', 50, 50, 1), ('Oval', 44, 55, 2)])}
def pad_style(n): hole, plated, shapes = PADS[n]; return f'  (padStyleDef "{n}"\n    (holeDiam {hole})\n' + (f'    (isHolePlated {plated})\n' if plated else '') + ''.join(shape(*s) for s in shapes) + '  )\n'
POLY = '  (padStyleDef "Poly"\n    (holeDiam 0)\n    (padShape (layerNumRef 1) (padShapeType Polygon) (shapeOutline (pt -30.0 -20.0) (pt 40.0 -20.0) (pt 40.0 25.5) (pt -30.0 25.5) ) )\n  )\n'
VIA = '  (viaStyleDef "(Default)"\n    (holeDiam 18.0)\n' + shape('Ellipse', 40, 42, 1, 'via') + shape('Ellipse', 40, 40, 2, 'via') + '  )\n  (viaStyleDef "Small"\n    (holeDiam 0.3mm)\n' + shape('Ellipse', '0.6mm', '0.6mm', 2, 'via') + '  )\n  (viaStyleDef "None"\n    (holeDiam 8)\n  )\n'
def font(kind, *rest): return f'    (font\n      (fontType {kind})\n      (fontFamily Modern)\n' + ''.join(f'      ({r})\n' for r in rest) + '    )\n'
def style(name, true, *fonts): return f'  (textStyleDef "{name}"\n' + ''.join(fonts) + f'    (textStyleAllowTType {true})\n    (textStyleDisplayTType {true})\n  )\n'
STROKE = font('Stroke', 'fontHeight 100.0', 'strokeWidth 10.0')
STYLES = style('(Default)', 'False', STROKE) + style('TT', 'True', STROKE, font('TrueType', 'fontHeight 70.0', 'fontItalic True', 'fontWeight 700')) + style('Thin', 'True', font('TrueType', 'fontHeight 2.5mm', 'fontWeight 400'), STROKE) + style('Lost', 'True', STROKE) + style('Zero', 'False', font('Stroke', 'fontHeight 0', 'strokeWidth 0'))
LIB = ''.join(map(pad_style, PADS)) + POLY + VIA + STYLES

def on(number, *items): return f'  (layerContents (layerNumRef {number})\n' + ''.join('    ' + i + '\n' for i in items) + '  )\n'
def multi(*items): return '  (multiLayer \n' + ''.join('    ' + i + '\n' for i in items) + '  )\n'
def line(a, b, w=10, net=''): return f'(line (pt {a}) (pt {b}) (width {w}) ' + (f'(netNameRef "{net}") ' if net else '') + ')'
def pcad_pad(n, at, kind='(Default)', turn=None, net='', pin=''): return f'(pad (padNum {n}) (padStyleRef "{kind}") (pt {at}) ' + (f'(rotation {turn}) ' if turn is not None else '') + (f'(netNameRef "{net}") ' if net else '') + (f'(defaultPinDes "{pin}") ' if pin else '') + ')'
def via(at, kind='(Default)', net=''): return f'(via (viaStyleRef "{kind}") (pt {at}) ' + (f'(netNameRef "{net}") ' if net else '') + ')'
def text(says, at='100 100', turn=None, look='(Default)', place='', flip=False): return f'(text (pt {at}) "{says}" (textStyleRef "{look}") ' + (f'(rotation {turn}) ' if turn is not None else '') + (f'(justify {place}) ' if place else '') + ('(isFlipped True) ' if flip else '') + ')'
def attr(name, says='', at='0 0', turn=None, look='(Default)', place='', flip=False, shown=True): return f'(attr "{name}" "{says}" (pt {at}) ' + (f'(rotation {turn}) ' if turn is not None else '') + f'(isVisible {shown}) ' + (f'(justify {place}) ' if place else '') + ('(isFlipped True) ' if flip else '') + f'(textStyleRef "{look}") )'
def poly(*points): return '(pcbPoly ' + ' '.join(f'(pt {p})' for p in points) + ' )'
SQUARE = ('100 100', '400.5 100', '400.5 300.25', '100 300.25')
ITEMS = [line('0 0', '100 0'), line('0 0', '0 90', 7.5), '(arc (pt 0 0) (radius 50) (startAngle 0.0) (sweepAngle 180.0) (width 10.0) )', '(triplePointArc (pt 0 0) (pt 40 0) (pt 0 40) (width 5.0) )', poly('0 0', '50 0', '50.123 30', '0 0'), text('In a part', '20 20', 45)]
def pattern(name, pads=(), items=ITEMS, layers=((6, None),), graphics=None, original=None, new=False):
    body = lambda p: multi(*p) + ''.join(on(n, *(i or items)) for n, i in layers)
    said = f'    (originalName "{original or name}")\n'
    if not new: return f'  (patternDef "{name}"\n{said}' + body(pads) + '  )\n'
    return f'  (patternDefExtended "{name}"\n{said}    (patternGraphicsNameRef "{graphics or "Primary"}")\n' + ''.join(f'    (patternGraphicsDef\n      (patternGraphicsNameDef "{g}")\n' + body(p) + '    )\n' for g, p in pads.items()) + '  )\n'
TWO = [pcad_pad(1, '-50 0'), pcad_pad(2, '50 0', 'P:EX60Y20D0T', 90)]
MANY = [pcad_pad(i + 1, f'{i * 100} {i * 7}', k, 15 * i) for i, k in enumerate([*PADS, 'Poly'])] + [via('0 200'), via('50 200', 'Small')]
def comp(name, what, *pins): return f'  (compDef "{name}"\n    (originalName "{name}")\n    (compHeader (numPins {len(pins)}))\n    (attachedPattern\n      (patternName "{what}")\n      (padPinMap\n' + ''.join(f'        (padNum {i + 1})\n        (compPinRef "{p}")\n' for i, p in enumerate(pins)) + '      )\n    )\n  )\n'
def part(what, ref, at='1000 1000', turn=None, flip=False, attrs=(), graphics='', extra=''):
    inside = f'(patternRef "{what}") (refDesRef "{ref}") ' + (f'(patternGraphicsNameRef "{graphics}") ' if graphics else '') + f'(pt {at}) ' + (f'(rotation {turn}) ' if turn is not None else '') + ('(isFlipped True) ' if flip else '') + extra
    if graphics: return f'(pattern {inside}(patternGraphicsRef (patternGraphicsNameRef "Other") ' + attr('RefDes', ref, '1 2') + f' ) (patternGraphicsRef (patternGraphicsNameRef "{graphics}") ' + ' '.join(attrs) + ' ) )'
    return f'(pattern {inside}' + ' '.join(attrs) + ' )'
def nets(*all): return ''.join(f'  (net "{n}" ' + ' '.join(f'(node "{p}")' for p in pins) + ' )\n' for n, *pins in all)
def inst(ref, kind, value='', name=''): return f'  (compInst "{ref}"\n    (compRef "{kind}")\n    (originalName "{kind}")\n' + (f'    (compValue "{value}")\n' if value else '') + '  )\n'
def board(design='', library=LIB, netlist='', layers=LAYERS, unit='Mil', more='', stacked=''):
    return f'ACCEL_ASCII "C:\\\\x\\\\made.PCB"\n\n(asciiHeader \n  (asciiVersion 3 0)\n' + (f'  (fileUnits {unit})\n' if unit else '') + f')\n\n(library "Library_1"\n{library})\n\n' + (f'(netlist "Netlist_1"\n{netlist})\n\n' if netlist else '') + f'(pcbDesign "PcbDesign_1"\n' + ''.join(layer(*l) for l in layers) + stacked + design + ')\n' + more

EDGE = on(3, line('0 0', '5000 0'), line('5000 0', '5000 4000'), line('5000 4000', '0 4000'), line('0 4000', '0 0'), line('0 0', '5000 0'))
OUTLINE = on(3, '(boardOutlineObj (width 8.0) (enhancedPolygon (polyPoint 0 0) (polyPoint 5000 0) (polyPoint 5000 4000) (polyPoint 2500 4500) (polyPoint 0 4000) ) )')
NETS = nets(('GND', 'U1 1', 'R1 2', 'U3 A1'), ('~RST/x', 'U1 2'), ('a~b~c', 'R1 1'), ('', 'Q9 1'), ('/D 1', 'U2 2', 'U2'))
PLACES = ['LowerLeft', 'LowerCenter', 'LowerRight', 'UpperLeft', 'UpperCenter', 'UpperRight', 'Left', 'Center', 'Right', 'odd']
NAMES = [attr('RefDes', 'U1', '-20 80', 90, place='Center'), attr('Value', '74', '10 -80', look='TT', place='UpperRight'), attr('Type', 'x')]
own = {
    'lines': board(EDGE + on(1, line('100 100', '900 100', 12, 'GND'), line('1mm 2mm', '5mm 2mm', '0.25mm', '~RST/x'), line('5 5', '6 6', 0, 'nobody')) + on(6, line('0 0', '100 0')) + on(77, line('0 0', '9 9')) + on(77, line('0 0', '9 9'), line('1 1', '9 9')) + on(0, line('0 0', '9 9')), netlist=NETS),
    'arcs': board(EDGE + ''.join(on(n, *[f'(arc (pt {500 + 200 * i} 700) (radius {50 + i}.5) (startAngle {a}) (sweepAngle {s}) (width 10.0) )' for i, (a, s) in enumerate([(0, 90), (45, 360), (270, 90), (10.55, 33.3), (180, -90), (0, 0), (350, 400), (-30, 45), (90, 180), (0, -360), (0, 720)])], *[f'(triplePointArc (pt {500 + 200 * i} 1700) (pt {a}) (pt {b}) (width 5) )' for i, (a, b) in enumerate([('600 1700', '500 1800'), ('700 1900', '700 1900'), ('800 1600', '1000 1600'), ('1100 1500', '1250 1700')])]) for n in (1, 6))),
    'texts': board(EDGE + on(6, *[text(p, f'{300 * i} 500', 30 * i, l, p) for i, p in enumerate(PLACES) for l in ('(Default)', 'TT', 'Thin', 'Lost', 'Zero', 'nobody')]) + on(2, *[text('Mirror\r\nline two', f'{300 * i} 900', 45 * i, flip=True) for i in range(9)], text('a \\"b\\" {c} ~d~ ${e}'), text(''), text('Ж\\xe4 \xc6\xe6'))),
    'pads': board(EDGE + multi(*[pcad_pad(i, f'{300 + i * 200} 300', k, 30 * i, 'GND' if i % 2 else 'other', f'P{i}') for i, k in enumerate([*PADS, 'Poly', 'MIXed ж'])], via('100 100', net='GND'), via('200 100', 'small', 'nobody'), via('300 100', 'None')), netlist=NETS),
    'parts': board(EDGE + multi(*[part('SO 8', f'U{i}', f'{1000 + 300 * i} 1000', 45 * i if i else None, i % 2 == 1, [*NAMES, attr('Value', '9')]) for i in range(9)], part('R', 'R1', attrs=NAMES[:1]), part('nothing', 'X1'), part('R', '17'), part('Same', 'R1', '2000 2000', 12.34, True)),
        LIB + pattern('SO 8', MANY, layers=((6, None), (1, None), (7, [line('0 0', '5 5')]))) + pattern('R', TWO, ITEMS[:2]) + pattern('Other', TWO, layers=((6, [attr('RefDes', '', look='TT'), text('t')]),), original='Same') + comp('74HC00', 'SO 8', 'A1', '2', 'VCC') + comp('RES', 'R', '1', '2'), NETS + inst('U1', '74HC00', '74HC00D') + inst('U3', '74HC00') + inst('R1', 'RES', '10k'), stacked=''),
    'new': board(OUTLINE + multi(part('SOIC', 'U1', '900 900', 270, False, NAMES, 'Primary'), part('SOIC', 'U2', '1900 900', 180, True, [attr('RefDes U2', '', '5 5', 30, flip=True), attr('Value', '', '9 9', place='Left')], 'Second'), part('SOIC', 'U4', '10 10', graphics='None')),
        LIB + pattern('SOIC', {'Primary': TWO, 'Second': MANY, 'Third': []}, new=True) + comp('C', 'SOIC', 'x', 'y'), NETS + inst('U1', 'C', 'v 1') + inst('U2', 'C')),
    'areas': board(EDGE + on(1, poly(*SQUARE), poly(*SQUARE, SQUARE[0]).replace('(pcbPoly', '(pcbPoly (netNameRef "GND")'), '(copperPour95 (netNameRef "GND") (width 12.0) (pourSpacing 5) (thermalWidth 4) ' + poly(*SQUARE) + ' (island ' + poly(*SQUARE) + '))', '(copperPour95 (pourOutline (pt 0 0) (pt 5 0) (pt 5 5)))', '(copperPour95 (width 3))', '(copperPour95 (pcbPoly))', '(polyCutOut ' + poly(*SQUARE) + ')', '(polyCutOut)', '(planeObj (netNameRef "~RST/x") (width 9) ' + poly(*SQUARE) + ')', '(planeObj (planeOutline (pt 1 1) (pt 90 1) (pt 90 90)))', poly('1 1'), poly('1 1', '2 2')) + on(6, poly(*SQUARE)) + multi('(polyKeepOut ' + poly(*SQUARE) + ')', '(polyKeepOut)'), netlist=NETS),
    'inner': board(EDGE + on(30, line('0 0', '90 90')) + on(31, poly(*SQUARE), text('In 2')), layers=LAYERS + INNER, stacked=stack('Top', 'In2', 'In1', 'Bottom')), 'unstacked': board(EDGE + on(30, line('0 0', '90 90')) + on(31, poly(*SQUARE)), layers=LAYERS + INNER), 'short_stack': board(on(30, line('0 0', '90 90')), layers=LAYERS + INNER, stacked=stack('Top', 'In2', 'Bottom', 'Top Mask', 'lost')),
    'planes': board(EDGE + on(12, poly(*SQUARE), line('0 0', '80 80')), netlist=NETS, layers=LAYERS + PLANE), 'empty_plane': board(OUTLINE, netlist=NETS, layers=LAYERS + PLANE), 'edgeless_plane': board(multi(via('100 100')), netlist=NETS, layers=LAYERS + PLANE), 'odd_copper': board(EDGE, layers=LAYERS + PLANE[:1]),
    'metric': board(EDGE.replace('000', '0') + on(1, line('10 10', '20.5 10', '0.2')) + multi(via('3 3')), unit='mm'), 'no_unit': board(EDGE, unit=''), 'inch': board(on(1, line('1 1', '2 2')), unit='inch'), 'nothing': board(), 'bare': 'ACCEL_ASCII "x"\n(pcbDesign "a")\n', 'crlf': board(EDGE + on(6, text('one\ntwo', '5 5'))).replace('\n', '\r\n'),
    'no_library': 'ACCEL_ASCII "x"\n(pcbDesign "a"\n' + ''.join(layer(*l) for l in LAYERS) + multi(pcad_pad(1, '1 1')) + ')\n', 'no_library_via': 'ACCEL_ASCII "x"\n(pcbDesign "a"\n' + ''.join(layer(*l) for l in LAYERS) + multi(via('1 1')) + ')\n', 'lost_pad': board(on(66, line('0 0', '1 1')) + multi(pcad_pad(1, '1 1', 'Q w'))), 'lost_via': board(multi(via('1 1', 'Q'))),
    'below': board(layers=[('Q', -4, 'Signal')]), 'many': board(layers=LAYERS + [(f'L{i}', 20 + i, 'Signal') for i in range(40)]), 'full': board(on(40, line('0 0', '9 9')), layers=LAYERS + [(f'L{i}', 20 + i, 'Signal') for i in range(30)]), 'open_quote': board(EDGE, more='(x "a\n(b)\n'), 'left': board(EDGE, more='(x\n'), 'right': board(EDGE, more=')\n'), 'schematic': 'ACCEL_ASCII "x"\n(schematicDesign "a")\n(pcbDesign "b")\n',
    'comments': board(EDGE).replace('(library', '# (a "b\n   # c\n(library'), 'words': board(on(6, *[text(t) for t in ('\\x41\\x4g\\xq', '\\101\\7\\9', '\\n\\t\\\\', '#x', '\\a')]) + '  (attr 5 (a (b 2) 7) "s" "t" 9)\n'), 'offsheet': board(on(1, line('-500 -400', '-100 -100')) + multi(via('-20 -30'))),
}

r = random.Random(SEED)
def near(n): return round(r.uniform(-n, n), r.choice([0, 1, 3]))
def spot(n=3000): return f'{near(n)} {near(n)}'
def some(k):
    t = r.choice([None, 0, 90, 180, 270, 45, round(r.uniform(-400, 400), 1)])
    return [lambda: line(spot(), spot(), r.choice([0, 5, 10.5]), r.choice(['', 'GND', '/D 1'])), lambda: f'(arc (pt {spot()}) (radius {abs(near(300))}) (startAngle {abs(near(360))}) (sweepAngle {near(360)}) (width 5) )', lambda: f'(triplePointArc (pt {spot(200)}) (pt {spot(200)}) (pt {spot(200)}) (width 5) )',
        lambda: poly(*[spot() for _ in range(r.randrange(3, 7))]), lambda: text(r.choice(['a', 'Some words', '\xc6']), spot(), t, r.choice(['(Default)', 'TT', 'Thin']), r.choice(PLACES), r.random() < .4)][k]()
def made():
    items = lambda n: [some(r.randrange(5)) for _ in range(r.randrange(n))]
    styles = [*PADS, 'Poly']; pads = lambda: [pcad_pad(i + 1, spot(300), r.choice(styles), r.choice([None, 90, near(360)])) for i in range(r.randrange(1, 6))] + [via(spot(300))] * (r.random() < .3)
    lib = LIB + ''.join(pattern(f'P{i}', pads(), layers=[(n, items(5) or [text('x')]) for n in r.sample([1, 2, 3, 6, 7, 10, 30], 2)]) for i in range(3)) + pattern('N', {'Primary': pads(), 'Second': pads()}, new=True, items=items(4) or ITEMS) + comp('C', 'P0', 'A1', '2', '3')
    turn = lambda: r.choice([None, 0, 90, 180, 270, 33.3, near(360)])
    names = lambda ref: [attr(n, 'x', spot(100), turn(), r.choice(['(Default)', 'TT', 'Thin']), r.choice(PLACES), r.random() < .3, r.random() < .7) for n in ('RefDes', 'Value')]
    parts = [part(w := r.choice(['P0', 'P1', 'P2', 'N']), f'U{i}', spot(), turn(), r.random() < .5, names(i), 'Second' if w == 'N' and r.random() < .7 else '') for i in range(1, r.randrange(2, 7))]
    inner = r.choice([[], INNER, PLANE]); numbers = [1, 2, 6, 7, 4, 10] + [l[1] for l in inner]
    return board(r.choice([EDGE, OUTLINE, '']) + multi(*parts, *[pcad_pad(1, spot(), r.choice(styles), turn(), 'GND', '1')] * r.randrange(2), via(spot(), net='GND')) + ''.join(on(n, *items(6)) for n in r.sample(numbers, 4)), lib, NETS + inst('U1', 'C', '1 k') + inst('U2', 'C'), LAYERS + inner)

files = []
def put(name, s):
    if re.search(ONLY, name): open(T + name + '.PCB', 'wb').write(b''.join(c.encode('latin-1' if c < '\u0100' else 'cp1251') for c in s)); files.append(T + name + '.PCB')
if SEED == 1:
    for k, s in {**boards, **own}.items(): put(k, s)
for i in range(N): put(f'made-{SEED}-{i}', made())
base = {**{k: v for k, v in own.items() if len(v) > 9000}, **boards}
WORDS = ['0', '1', '-5', '90.0', '2.5mm', 'True', 'False', '"GND"', '"x y"', '(pt 5 5)', '6', '30', 'x', '']
for i in range(N):
    k = r.choice(sorted(base)); l = base[k].split('\n')
    for _ in range(r.choice([1, 2, 5])):
        n = r.randrange(1, len(l)); what = r.random()
        if what < .3: del l[n]
        elif what < .5: l.insert(n, l[n])
        else:
            w = re.split(r'(\s+|(?=\))|(?<=\())', l[n]); m = r.randrange(len(w)); w[m] = r.choice(WORDS); l[n] = ''.join(w)
    put(f'{k}-{SEED}-{i}', '\n'.join(l))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
