#!/usr/bin/env python3
"""pcb import of CADSTAR archives against KiCad: test/parity/cadstar_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, made ones for the things they do not have, and copies of all of them with a number or a word changed, a list lost or a list twice.
KICAD_REF is KiCad's source, N the number of random and of changed files (60 each), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, math, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/cadstar-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '60')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read().decode('latin-1') for f in sorted(glob.glob(REF + '/qa/data/**/*.cpa', recursive=True))}
if not boards: sys.exit('no boards under ' + REF)

# Places are in micrometres here, in hundredths of them in the files.
def u(n): return str(int(round(n * 100)))
def pt(x, y): return f'(PT {u(x)} {u(y)})'
def points(ps): return ''.join(p if isinstance(p, str) else pt(*p) for p in ps)
def arc(way, x, y, *c): return f'({way}ARC {pt(*c)}{pt(x, y)})' if c else f'({way}SEMI {pt(x, y)})'
def outline(kind, ps, *holes, close=True): return f'({kind} ' + points(list(ps) + ([ps[0]] if close else [])) + ''.join('(CUTOUT ' + points(list(h) + [h[0]]) + ')' for h in holes) + ')'
def box(x, y, w, h): return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
def disc(x, y, r, way='ACW'): return [(x + r, y), arc(way, x - r, y), arc(way, x + r, y)][0:3]
def round_shape(kind, x, y, r, *holes): return f'({kind} {pt(x + r, y)}{arc("ACW", x - r, y)}{arc("ACW", x + r, y)}' + ''.join('(CUTOUT ' + points(list(h) + [h[0]]) + ')' for h in holes) + ')'

ALL = ['(LAYER L0 "(All)"(ALLLAYER))', '(LAYER LE "(Elec)"(ALLELEC))', '(LAYER LD "(Doc)"(ALLDOC))', '(LAYER LN "(None)"(NOLAYER))', '(LAYER LA "(Comp)"(ASSCOMPCOPP))', '(LAYER LJ "(Jump)"(JUMPERLAYER))']
def side(id, name, at, sort=''): return f'(LAYER {id} "{name}"(NONELEC {at})' + (f'(LASUBTYP LAYERSUBTYPE_{sort})' if sort else '') + ')'
def stack(copper=2, planes=(), thick=160000, embeds='', between='CONSTRUCTION'):
    top, low = [], []
    for name, sort in (('Silk', 'SILKSCREEN'), ('Place', 'PLACEMENT'), ('Assy', 'ASSEMBLY'), ('Glue', ''), ('Resist', 'SOLDERRESIST'), ('Paste', 'PASTE'), ('Rout', 'ROUT'), ('Free', '')):
        top.append((f'T{name}', side(f'T{name}', 'Top ' + name, 1, sort))); low.append((f'B{name}', side(f'B{name}', 'Bottom ' + name, copper, sort)))
    mid = []
    for i in range(1, copper + 1):
        if i > 1: mid.append((f'X{i}', f'(LAYER X{i} "Core {i}"({between}(MAKE M1 {thick // max(copper - 1, 1)})))'))
        mid.append((f'C{i}', f'(LAYER C{i} "{"Plane" if i in planes else "Cu"} {i}"({"POWER" if i in planes else "ELEC"} {i}(MAKE M0 {1750 + 100 * i}{embeds})))'))
    order = top + mid + low[::-1] + [(f'D{i}', f'(LAYER D{i} "Notes {i}"(DOC))') for i in range(3)]
    return '(LAYERDEFS(LAYERSTACK ' + ' '.join(k for k, _ in order) + ')(MATERIAL M0 "Copper" ELECTRICAL(RELPERMIT(E 1 0))(LOSSTANGENT(E 0 0))(RESISTIVITY(E 175 -2)))(MATERIAL M1 "FR4" CONSTRUCTION(RELPERMIT(E 45 -1))(LOSSTANGENT(E 2 -2))(RESISTIVITY(E 0 0)))' + ''.join(ALL) + ''.join(v for _, v in order) + ')'

def pad(id, shape, *more): return f'(PADCODE {id} "pad {id}"{shape}{"".join(more)})'
def drill(d, *more): return f'(DRILL {u(d)}{"".join(more)})'
def on(layer, shape): return f'(PADREASSIGN {layer} {shape})'
R = lambda d: f'(ROUND {u(d)})'
SHAPES = {'ann': f'(ANNULUS {u(1500)} {u(700)})', 'bul': f'(BULLET {u(1000)} {u(400)} {u(900)})', 'dia': f'(DIAMOND {u(1200)})', 'fin': f'(FINGER {u(900)} {u(300)} {u(800)})', 'oct': f'(OCTAGON {u(1400)})', 'rec': f'(RECTANGLE {u(800)} {u(500)} {u(200)})', 'sof': f'(ROUNDED {u(1000)} {u(300)} {u(400)} {u(200)})', 'squ': f'(SQUARE {u(1300)})', 'rnd': R(1100)}
PADS = {k: pad(k, s) for k, s in SHAPES.items()}
PADS |= {'t' + k: pad('t' + k, s, drill(600)) for k, s in SHAPES.items()}
PADS |= {'r' + k: pad('r' + k, s.replace(')', '(ORIENT 30000))'), f'(CLEARANCE {u(200)})(RELIEFWIDTH {u(300)})') for k, s in SHAPES.items() if k not in ('rnd', 'ann')}
PADS |= {
    'mask': pad('mask', R(1000), drill(500), on('TResist', R(1300)), on('BResist', R(1200)), on('TPaste', R(0)), on('BPaste', R(0))),
    'paste': pad('paste', SHAPES['rec'], on('TPaste', f'(RECTANGLE {u(700)} {u(500)} {u(200)})'), on('TResist', f'(SQUARE {u(850)})')),
    'inner': pad('inner', R(1500), drill(700), on('C1', SHAPES['fin']), on('C2', SHAPES['squ']), on('C3', SHAPES['rec'])),
    'bare': pad('bare', R(2000), drill(1800, '(NONPLATED)')), 'nothing': pad('nothing', R(0)), 'hole': pad('hole', R(0), drill(900, '(NONPLATED)')),
    'slot': pad('slot', f'(FINGER {u(1500)} {u(700)} {u(700)})', drill(700), f'(DRILLLENGTH {u(1200)})'), 'off': pad('off', SHAPES['rec'], drill(400), f'(DRILLXOFFSET {u(300)})(DRILLYOFFSET {u(-100)})'),
    'slotted': pad('slotted', f'(RECTANGLE {u(1500)} {u(700)} {u(500)})', drill(500), f'(DRILLLENGTH {u(600)})(DRILLORIENTATION 45000)'), 'lost': pad('lost', R(800), drill(300), f'(DRILLXOFFSET {u(900)})(DRILLORIENTATION 90000)'),
}
def via(id, shape, *more): return f'(VIACODE {id} "via {id}"{shape}{"".join(more)})'
VIAS = via('V0', R(600), drill(300)) + via('V1', R(500), drill(250), f'(VIAREASSIGN C2 {R(800)})(VIAREASSIGN C1 {R(700)})') + via('V2', R(400)) + via('V3', R(900), drill(400), f'(VIAREASSIGN C3 {R(0)})(VIAREASSIGN TResist {R(1000)})')
def codes(gap=300, extra=''):
    lines = ''.join(f'(LINECODE LC{i} "line {i}" {u(w)}(STYLE {s}))' for i, (w, s) in enumerate([(100, 'SOLID'), (200, 'DASH'), (150, 'DOT'), (250, 'DASHDOT'), (127, 'DASHDOTDOT'), (0, 'SOLID')]))
    hatch = lambda i, *all: f'(HATCHCODE HC{i} "hatch {i}"' + ''.join(f'(HATCH {u(s)}(ORIENT {a}){u(w)})' for s, a, w in all) + ')'
    texts = ''.join(f'(TEXTCODE TC{i} "text {i}" {u(w)} {u(h)} {u(b)}{f})' for i, (w, h, b, f) in enumerate([(100, 1000, 800, ''), (254, 2540, 1800, '(FONT "CADSTAR" 400 0)'), (200, 1500, 0, '(FONT "CADSTAR" 700 0)'), (150, 1200, 1000, '(FONT "CADSTAR" 400 0(ITALIC))'), (0, 0, 0, '')]))
    routes = ''.join(f'(ROUTECODE W{i} "route {i}" {u(w)}(NECKWIDTH {u(w / 2)})(MINWIDTH {u(w / 2)})(MAXWIDTH {u(w * 3)}))' for i, w in enumerate([200, 400, 127]))
    coppers = ''.join(f'(COPPERCODE CC{i} "copper {i}" {u(w)})' for i, w in enumerate([200, 100, 508, 0]))
    room = ''.join(f'(SPACINGCODE {k} {u(gap + 10 * i)})' for i, k in enumerate('A_A T_T T_P T_V T_C T_B P_P P_V P_C P_B V_V V_C V_B C_C C_B H_H OT_T OT_V OT_P L_B L_L L_O'.split()))
    return '(CODEDEFS' + lines + hatch(0, (1270, 0, 300), (1270, 90000, 300)) + hatch(1, (1000, 45000, 200), (1000, 315000, 200)) + hatch(2, (800, 135000, 100)) + hatch(3, (1270, 0, 300), (1000, 90000, 200)) + hatch(4, (900, 30000, 100), (900, 75000, 100)) + hatch(5) + texts + routes + coppers + room + ''.join(PADS.values()) + VIAS + '(LAYERPAIR LP0 "(Through Hole)" 1 {copper})(LAYERPAIR LP1 "top" 1 2)(LAYERPAIR LP2 "low" {copper} 2)(LAYERPAIR LP3 "in" 2 3)' + ''.join(f'(ATTRNAME AT{i} "attr {i}"(ATTROWNER COMPONENT))' for i in range(4)) + '(NETCLASS NC0 "fast")(SPCCLASSNAME SC0 "110V")' + extra + ')'
def figure(i, shape, line='LC0', layer='TSilk', more=''): return f'(FIGURE FIG{i} {line} {layer} {shape}{more})'
def text(i, says, x, y, code='TC0', layer='TSilk', turn=None, flip=False, align=None, more=''): return f'(TEXT T{i} "{says}" {code} {layer} {pt(x, y)}' + (f'(ORIENT {turn})' if turn is not None else '') + ('(MIRROR)' if flip else '') + (f'(ALIGN {align})' if align else '') + more + ')'
def spot(i, x, y, code, side='THRU', turn=0, name=None, more=''): return f'(PAD {i} {pt(x, y)} {code} {side}' + (f'(ORIENT {turn})' if turn else '') + (f'(PADIDENTIFIER "{name}")' if name else '') + more + ')'
def symbol(id, name, other, inside, x=0, y=0): return f'(SYMDEF {id} "{name}" "{other}" {pt(x, y)}(VERSION 1){inside})'
def part(id, name, pins=()): return f'(PART {id} "{name}"(PARTDEFINITION "{name}"(GATEDEFINITION "A" "S" "" 2)' + ''.join(f'(PARTDEFINITIONPIN {i}(PINNAME "{n}")(PINIDENTIFIER "{i}"))' for i, n in pins) + ')' + ''.join(f'(PARTPIN {i}(PINNAME "{n}")(PINIDENTIFIER "{i}"))' for i, n in pins) + ')'
def comp(i, ref, sym, x, y, turn=0, flip=False, kind='PAR0', more=''): return f'(COMP CMP{i} "{ref}" {kind} {sym} {pt(x, y)}' + (f'(ORIENT {turn})' if turn else '') + ('(MIRROR)' if flip else '') + more + ')'
def said(word, x, y, code='TC0', layer='TSilk', turn=None, flip=False, align=None): return f'(TEXTLOC {word} {code} {layer} {pt(x, y)}' + (f'(ORIENT {turn})' if turn is not None else '') + ('(MIRROR)' if flip else '') + (f'(ALIGN {align})' if align else '') + ')'
def net(i, inside, name=None, code='W0', more=''): return f'(NET N{i}(NETCODE {code})(SIGNUM {i})' + (f'(SIGNAME "{name}")' if name else '') + inside + more + ')'
def way(layer, start, *steps): return f'(ROUTE {layer} {pt(*start)}' + ''.join((f'(ROUTEWIDTH {u(s[1])})' if s[1] else '') + (s[0] if isinstance(s[0], str) else pt(*s[0])) + (s[2] if len(s) > 2 else '') for s in steps) + ')'
def conn(a, b, inside='', code='W0'): return f'(CONN {a} {b} {code}{inside})'
def dim(i, kind, sort, inside, says='<@DISTANCE@>', layer='D0', digits=3, units='MM', code='TC0', over=500, off=300, ext=((20000, 20000), (30000, 20000)), line=((20000, 23000), (30000, 23000)), style='INTERNAL', lead=(30000, 3000, 2000), align=None):
    name = {'LINEARDIM': 'LINEARLINE', 'LEADERDIM': 'LEADERLINE', 'ANGLEDIM': 'ANGULARLINE'}[kind]
    more = f' 0 0 0 0 {u(lead[1])} {u(lead[2])}' if kind == 'LEADERDIM' else ''
    return (f'({kind} DIM{i} {layer} DIMENSION_{sort} {digits}(DIMREF DR{i})({"ANGUNITS DEGREES" if kind == "ANGLEDIM" else "UNITS " + units})(DIMARROW LC0 0 0 {u(500)}(ARROWSTYLE DIMENSION_ARROWOPEN)(ARROWANGLEA 30000)(ARROWANGLEB 30000))(DIMTEXT TC0 {u(100)} {u(200)}(TXTSTYLE DIMENSION_INTERNAL))'
        + f'(EXTLINE LC0 0 0 {u(over)} {u(off)}{points(ext)})({name} LC1{more}{points(line + ((15000, 15000),) * (kind == "ANGLEDIM"))}(DIMLINETYPE DIMENSION_{style})' + (f'(LEADERANG {lead[0]})' if more else '') + ')' + text(i, says, 25000, 24000, code, layer, align=align) + inside + ')')
def pour(i, shape, layer='C1', n='', look='CC0', relief='CC2', width=300, sliver=0, room=200, a=0, b=0, alone='NONE', apart='NONE', more=''): return f'(TEMPLATE TMP{i} LC0 "pour {i}" "{n}" {layer}(POURING {look} {relief} {u(width)} {u(sliver)} {u(room)} {a} {b} {alone} {apart}{more}){shape})'
def copper(i, shape, layer='C1', code='CC1', more=''): return f'(COPPER COP{i} {code} {layer}{more}{shape})'
def area(i, shape, layer, *uses): return f'(AREA AR{i} LC0 "area {i}" "" {layer}(USAGE {" ".join(uses)}){shape})'
def file(inside='', symbols='', parts=part('PAR0', 'PART'), layers=None, count=2, gap=300, units='MM', extra='', board=True, version=21, tech=''):
    return ('(CADSTARPCB(HEADER(FORMAT LAYOUT 2 %d)(JOBFILE "job")(JOBTITLE "title")(GENERATOR "made")(RESOLUTION(METRIC HUNDREDTH MICRON))(TIMESTAMP 2026 2 3 10 0 0))(ASSIGNMENTS' % version + (layers or stack(count)) + codes(gap, extra).replace('{copper}', str(count))
        + f'(TECHNOLOGY(UNITS {units})(UNITSPRECISION 3)(INTERLINEGAP 50)(BARLINEGAP 50)(ANGULARPRECISION 1)(MINROUTEWIDTH 12700)(MINNECKED 63500)(MINUNNECKED 63500)(MINMITER 63500)(MAXMITER 1270000)(MAXPHYSLAYER {count})(TRACKGRID 2540)(VIAGRID 2540)(DESIGNORIGIN(PT 0 0))(DESIGNAREA(PT 0 0)(PT 100000000 100000000))(DESIGNREF(PT 0 0))(DESIGNLIMIT(PT 100000000 100000000)){tech}))'
        + f'(LIBRARY{symbols})(PARTS{parts})(LAYOUT' + ('(BOARD BD0 LC0 ' + outline('OUTLINE', box(10000, 10000, 60000, 40000)) + ')' if board else '') + inside + '))\n')

SQ = box(12000, 12000, 20000, 10000)
BODY = figure(0, outline('OUTLINE', box(-3000, -2000, 6000, 4000)), 'LC1', 'TSilk') + figure(1, outline('SOLID', box(-500, -500, 1000, 1000)), 'LC0', 'TAssy') + figure(2, outline('OPENSHAPE', [(-3000, 0), arc('CW', -1000, 0), arc('ACW', 0, 1000, 0, 0)], close=False), 'LC2', 'TPlace')
def symbols(kinds, **k): return ''.join(symbol(f'S{i}', f'SYM{i}', ['', 'alt'][i % 2], BODY + ''.join(spot(j + 1, 2500 * (j % 3), 2500 * (j // 3), c, ['THRU', 'TOP', 'BOTTOM'][(i + j) % 3] if not c.startswith('t') else 'THRU', [0, 90000, 33000][j % 3], [None, f'A{j}'][j % 2]) for j, c in enumerate(kinds[6 * i:6 * i + 6])), 100 * i, 50 * i) for i in range((len(kinds) + 5) // 6))
def placed(kinds, turns=(0, 90000, 180000, 270000, 45000, 12300)): return ''.join(comp(i, f'U{i}', f'S{i % ((len(kinds) + 5) // 6)}', 15000 + 9000 * (i % 6), 15000 + 9000 * (i // 6), turns[i % len(turns)], i % 4 == 3, more=said('COMP_NAME', 15000 + 9000 * (i % 6), 13000, align=['TOPLEFT', 'CENTERCENTER', 'BOTTOMRIGHT', None][i % 4], turn=[None, 90000][i % 2]) + said('PART_NAME', 15000, 13000, 'TC1', 'TAssy') * (i % 2) + f'(ATTR AT1 "ten k"(ATTRLOC TC0 TSilk {pt(20000, 20000)}))') for i in range(2 * ((len(kinds) + 5) // 6) + 2))
def pads_of(kinds, **k): return file(placed(kinds), symbols(kinds), part('PAR0', 'PART', [(1, 'IN'), (2, 'OUT')]), **k)
SMALL = symbol('S0', 'TWO', '', figure(0, outline('OUTLINE', box(-1500, -700, 3000, 1400))) + spot(1, -1000, 0, 'rec', 'TOP') + spot(2, 1000, 0, 'tsqu') + spot(3, 0, 1000, 'rnd', 'TOP', more='(PCBONLYPAD)'))
TWO = comp(0, 'R1', 'S0', 20000, 20000) + comp(1, 'R2', 'S0', 40000, 20000, 90000) + comp(2, 'R3', 'S0', 40000, 35000, 0, True)
PINS = '(PIN P0 CMP0 2)(PIN P1 CMP1 1)(PIN P2 CMP2 2)'
def routed(*steps, code='W0', start=(21000, 20000)): return file(TWO + net(1, PINS + conn('P0', 'P1', way('C1', start, *steps), code), 'SIG'), SMALL)
FLAG = [(12000, 12000), (32000, 12000), (32000, 18000), (24000, 18000), (24000, 24000), (12000, 24000)]
TILE = lambda i: box(12000 + 3000 * i, 12000 + 2000 * i, 12000, 8000)

own = {
    'plain': file(), 'empty': file(board=False), 'crlf': file(TWO, SMALL).replace(')(', ')\r\n(' ), 'spaced': re.sub(r'\)\(', ') \t (', file(TWO, SMALL)), 'version_19': file(TWO, SMALL, version=19), 'quotes': file(text(0, r'a\"b\\c ${X} é', 15000, 15000)),
    'layers4': file(count=4), 'layers6': file(layers=stack(6, (2, 5)), count=6), 'planes': file(TWO + net(1, PINS, 'Plane 2') + net(2, '', 'Plane 3'), SMALL, layers=stack(4, (2, 3)), count=4), 'one': file(layers=stack(1), count=1), 'three': file(layers=stack(3), count=3),
    'embedded': file(layers=stack(4, embeds='(EMBEDS UPWARDS)'), count=4), 'embedded_down': file(layers=stack(2, embeds='(EMBEDS DOWNWARDS)')), 'thin': file(layers=stack(2, thick=300)), 'many': file(layers=stack(12), count=12), 'no_core': file(layers=stack(2, between='DOC').replace('(DOC(MAKE M1 160000))', '(DOC)')),
    'pads': pads_of(list(SHAPES)), 'pads_through': pads_of(['t' + k for k in SHAPES]), 'pads_turned': pads_of([k for k in PADS if k[0] == 'r' and len(k) == 4]), 'pads_special': pads_of(['mask', 'paste', 'inner', 'bare', 'nothing', 'hole']), 'pads_slots': pads_of(['slot', 'off']), 'pads_slotted': pads_of(['slotted']), 'pads_lost': pads_of(['lost']), 'pads_four': pads_of(['inner', 'mask', 'trnd'], count=4),
    'figures': file(''.join(figure(i, s, f'LC{i % 6}', l) for i, (s, l) in enumerate([(outline(k, SQ, *h), l) for k in ['OUTLINE', 'SOLID', 'HATCHED HC0', 'HATCHED HC1', 'HATCHED HC2'] for h in [[], [box(14000, 14000, 2000, 2000)]] for l in ['TSilk', 'C1', 'D0', 'TResist']])) + figure(90, round_shape('SOLID', 40000, 30000, 4000)) + figure(91, round_shape('OUTLINE', 50000, 30000, 4000, box(49000, 29000, 1000, 1000)), 'LC3')),
    'arcs': file(''.join(figure(i, outline('OPENSHAPE', [(20000 + 100 * i, 20000), arc(w, *e, 25000, 25000)], close=False)) for i, (w, e) in enumerate((w, e) for w in ['CW', 'ACW'] for e in [(30000, 30000), (30000, 20000), (20000, 30000), (25000, 32071), (20000, 20000)]))),
    'everywhere': file(figure(0, outline('OUTLINE', SQ), layer='L0') + figure(1, outline('SOLID', SQ), layer='LE') + figure(2, outline('OPENSHAPE', SQ, close=False), layer='LD') + text(0, 'all', 15000, 15000, layer='L0')), 'nowhere': file(figure(0, outline('OUTLINE', SQ), layer='LN')),
    'texts': file(''.join(text(i, ['One', 'Two\\nlines', 'Æon', 'a b'][i % 4], 12000 + 700 * i, 12000 + 500 * i, f'TC{i % 5}', ['TSilk', 'BSilk', 'C1', 'D1'][i % 4], [None, 90000, 180000, 45000, 359900][i % 5], i % 3 == 1, [None, 'TOPLEFT', 'TOPCENTER', 'TOPRIGHT', 'CENTERLEFT', 'CENTERCENTER', 'CENTERRIGHT', 'BOTTOMLEFT', 'BOTTOMCENTER', 'BOTTOMRIGHT'][i % 10]) for i in range(40))),
    'fields': file(''.join(text(i, s, 15000, 12000 + 900 * i) for i, s in enumerate(['<@DATE@>', 'x <@JOB_TITLE@> y', '<@UNKNOWN@>', '<@TIME', '<@COMPANY_NAME@><@PAGE_NUMBER@>', '<@UNITS FULLmm@>', 'a@>b'])) ),
    'symbols': file(''.join(f'(DOCSYMBOL DS{i} S0 {l} {pt(15000 + 8000 * i, 20000)}' + (f'(ORIENT {a})' if a else '') + ('(MIRROR)' if m else '') + (f'(SCALE {s[0]} {s[1]})' if s else '') + ')' for i, (l, a, m, s) in enumerate([('TSilk', 0, 0, None), ('D0', 90000, 0, None), ('BSilk', 0, 1, None), ('D1', 45000, 1, (2, 1)), ('D2', 0, 0, (1, 3)), ('LD', 30000, 0, (3, 2))])), symbol('S0', 'NOTE', 'x', BODY.replace('TSilk', 'LN').replace('TAssy', 'LN').replace('TPlace', 'LN') + text(0, 'note', 500, 700, 'TC1', 'LN') + text(1, 'more\\nof it', -500, 700, 'TC2', 'LN', 90000, align='TOPRIGHT'), 500, 500)),
    'groups': file('(GROUP G0 "outer")(GROUP G1 "inner"(GROUPREF G0))(GROUP G2 "fixed"(FIX))(GROUP G3 "empty")' + figure(0, outline('OUTLINE', SQ), more='(GROUPREF G0)') + figure(1, outline('SOLID', SQ), more='(GROUPREF G1)') + figure(2, outline('OUTLINE', SQ), more='(GROUPREF G2)') + comp(0, 'R1', 'S0', 20000, 20000, more='(GROUPREF G1)') + comp(1, 'R2', 'S0', 40000, 20000, more='(GROUPREF G2)'), SMALL),
    'fixed': file(comp(0, 'R1', 'S0', 20000, 20000, more='(FIX)') + net(1, '(PIN P0 CMP0 2)' + conn('P0', 'P0', way('C1', (21000, 20000), ((30000, 20000), 0, '(FIX)'), ((30000, 25000), 0))) + f'(VIA V9 V0 LP0 {pt(30000, 25000)}(FIX))'), SMALL),
    'areas': file(''.join(area(i, outline(k, FLAG, *h), l, *use) for i, (k, h, l, use) in enumerate([('OUTLINE', [], 'C1', ['NO_TRACKS']), ('SOLID', [], 'C2', ['NO_VIAS']), ('HATCHED HC0', [], 'LE', ['NO_VIAS', 'NO_TRACKS']), ('OUTLINE', [box(14000, 14000, 2000, 2000)], 'C1', ['KEEPOUT']), ('OUTLINE', [], 'L0', ['PLACEMENT', 'KEEPOUT']), ('OUTLINE', [], 'C1', ['PLACEMENT']), ('OUTLINE', [], 'C2', ['ROUTING'])]))),
    'part_areas': file(comp(0, 'U1', 'S0', 20000, 20000, 30000) + comp(1, 'U2', 'S0', 40000, 20000, 0, True), symbol('S0', 'KEEP', '', spot(1, 0, 0, 'tsqu') + ''.join(f'(COMPAREA CA{i} LC0 "" {l}(USAGE {use}){outline(k, box(-2000, -1000 - 300 * i, 3000, 2000))})' for i, (l, use, k) in enumerate([('C1', 'NO_TRACKS', 'OUTLINE'), ('LE', 'NO_VIAS', 'SOLID'), ('C1', 'PLACEMENT', 'OUTLINE')])))),
    'part_copper': file(comp(0, 'U1', 'S0', 20000, 20000, 30000) + comp(1, 'U2', 'S0', 40000, 20000, 0, True) + net(1, '(PIN P0 CMP0 2)(PIN P1 CMP1 1)', 'X'), symbol('S0', 'TAB', '', spot(1, 0, 0, 'tsqu') + spot(2, 3000, 0, 'rec', 'TOP', name='EP') + spot(3, 5000, 0, 'rnd', 'TOP') + f'(COMPCOPPER CC1 C1 {outline("SOLID", box(-1000, -1000, 2000, 2000))}(ASSOCPIN 1))(COMPCOPPER CC1 C1 {outline("SOLID", box(2000, -1000, 2000, 3000), box(2500, 500, 700, 700))}(ASSOCPIN 2 3))(COMPCOPPER CC0 C2 {outline("OUTLINE", box(0, 0, 1500, 1500))})(COMPCOPPER CC0 LE {outline("OPENSHAPE", [(0, 0), (0, 4000), arc("CW", 2000, 4000)], close=False)}(ASSOCPIN 1))', 100, 100)),
    'exceptions': file(comp(0, 'U1', 'S0', 20000, 20000, 0, more='(PADEXCEPTION 1(PADCODEREF trec))(PADEXCEPTION 2(ORIENT 45000)(SIDE TOP))') + comp(1, 'U2', 'S0', 30000, 20000), SMALL), 'star': file(TWO, SMALL.replace('"TWO" ""', '"TWO" "STARPOINTNF"')), 'star2': file(TWO, SMALL.replace('"TWO"', '"STARPOINTNF1"').replace('"STARPOINTNF1" ""', '"STARPOINTNF1" "STARPOINTNF"')),
    'pin_labels': file(comp(0, 'U1', 'S0', 20000, 20000, more='(COMPPINLABEL 1 "K")(COMPPINLABEL 2 "A")') + comp(1, 'U2', 'S0', 30000, 20000, kind='PAR1'), SMALL, part('PAR0', 'P') + part('PAR1', 'Q', [(1, 'a'), (2, 'b'), (3, 'a')])), 'odd_names': file(comp(0, 'U 1/b', 'S0', 20000, 20000), SMALL.replace('"TWO" ""', '"a:b/c d" "<e>"'), part('PAR0', 'P "x"'.replace('"', "'"))),
    'lost_symbol': file(comp(0, 'U1', 'S7', 20000, 20000), SMALL), 'lost_note': file(f'(DOCSYMBOL DS0 S9 TSilk {pt(1, 1)})'), 'variants': file('(VCOMPMASTER CMP0 "V")' + comp(0, 'U1', 'S0', 20000, 20000, more='(VCOMPMASTER CMP0 VAR1)') + comp(1, 'U1', 'S0', 20000, 20000, more='(VCOMPMASTER CMP0 VAR1)'), SMALL, extra='(VARIANT VAR0 "base" "" "none")(VARIANT VAR1 "one" "VAR0" "first")'),
    'attributes': file(comp(0, 'U1', 'S0', 20000, 20000, more=''.join(f'(ATTR AT{i} "value {i}"' + (f'(ATTRLOC TC{i} {["TSilk", "BSilk", "C1", "D0"][i]} {pt(20000 + 500 * i, 21000)}(ORIENT {i * 90000}))' if i != 2 else '') + ')' for i in range(4)) + said('(ATTRREF AT2)', 21000, 21000) + said('COMP_NAME2', 1000, 1000, flip=True) + said('SYMBOL_NAME', 100, 100, 'TC2', 'BSilk')), SMALL),
    'nets': file(TWO + net(1, PINS, 'SIG', more='(NETCLASSREF NC0)(SPACINGCLASS SC0)') + net(2, '(PIN P0 CMP0 1)(PIN P1 CMP1 2)') + net(3, '(PIN P0 CMP9 1)(PIN P1 CMP1 9)(PIN P2 CMP1 0)', 'odd') + net(4, '(PIN P0 CMP2 1)', 'SIG', code='W9') + net(5, ''), SMALL),
    'route': routed(((30000, 20000), 0), ((35000, 25000), 400), ((40000, 19000), 150)), 'route_wide': routed(((30000, 20000), 2000), ((40000, 19000), 2000)), 'route_steps': routed(*[((21000 + 1000 * i, 20000 + 300 * (i % 2)), w) for i, w in enumerate([100, 300, 200, 200, 1200, 100, 3000, 100], 1)]), 'route_short': routed(((21100, 20000), 900), ((21150, 20000), 100), ((21150, 20050), 900), ((21150, 20050), 200)),
    'route_arcs': routed((arc('CW', 25000, 24000, 25000, 20000), 200), (arc('ACW', 29000, 24000), 600), (arc('CW', 33000, 20000, 29000, 20000), 100), ((40000, 19000), 300)), 'route_lost_code': routed(((40000, 19000), 0), code='W9'), 'route_drops': routed(((30000, 20000), 0, '(TDROPATSTART 100)'), ((40000, 19000), 0, '(FIX)(TDROPATEND 5)')),
    'junctions': file(TWO + net(1, PINS + f'(JPT J0 "" {pt(30000, 20000)})' .replace(' ""', ' J') + f'(VIA V0 V0 LP0 {pt(35000, 20000)})(VIA V1 V1 LP0 {pt(36000, 25000)})' + conn('P0', 'J0', way('C1', (21000, 20000), ((30000, 20000), 800))) + conn('J0', 'V0', way('C1', (30000, 20000), ((35000, 20000), 300)), 'W1') + conn('V0', 'V1', way('C2', (35000, 20000), ((36000, 25000), 0)), 'W2') + conn('V1', 'P1', '(UNROUTE LJ)') + conn('J0', 'P2'), 'SIG'), SMALL),
    'vias': file(net(1, ''.join(f'(VIA V{i}{j} V{j} LP{i} {pt(15000 + 1500 * i, 15000 + 1500 * j)})' for i in range(4) for j in range(4)), 'A'), layers=stack(4), count=4), 'square_via': file(net(1, f'(VIA V0 VX LP0 {pt(15000, 15000)})'), extra=via('VX', SHAPES['squ'], drill(300))),
    'copper': file(net(1, '', 'A') + ''.join(copper(i, s, ['C1', 'C2'][i % 2], f'CC{i % 4}', ['', '(NETREF N1)'][i // 2 % 2]) for i, s in enumerate([outline(k, FLAG, *h) for k in ['SOLID', 'OUTLINE', 'HATCHED HC0', 'HATCHED HC1', 'HATCHED HC2'] for h in [[], [box(14000, 14000, 2000, 2000)]] * 2] + [outline('OPENSHAPE', FLAG, close=False), round_shape('SOLID', 40000, 30000, 4000), round_shape('OUTLINE', 40000, 30000, 4000)]))),
    'pours': file(net(1, '', 'A') + ''.join(pour(i, outline(k, FLAG, *h), ['C1', 'C2'][i % 2], ['', 'N1', 'NONE'][i % 3], **o) for i, (k, h, o) in enumerate([('OUTLINE', [], {}), ('OUTLINE', [box(14000, 14000, 2000, 2000)], {'width': 0}), ('SOLID', [], {'more': '(FILLED)', 'apart': '50000', 'alone': '50000'}), ('OUTLINE', [], {'more': '(HATCHCODEREF HC0)', 'relief': 'CC0'}), ('HATCHED HC1', [], {'more': '(HATCHCODEREF HC1)'}), ('OUTLINE', [], {'more': '(NOPINRELIEF)(NOVIARELIEF)', 'look': 'CC3'}), ('OUTLINE', [], {'more': '(NOVIARELIEF)(IGNORETRN)(BOXPINS)(REGENERATE)', 'sliver': 5, 'a': 45000, 'apart': '7'})]))),
    'thin_relief': file(pour(0, outline('OUTLINE', FLAG), look='CC2', relief='CC1')), 'poured': file(net(1, '', 'A') + pour(0, outline('OUTLINE', FLAG), n='N1') + ''.join(copper(i, s, 'C1', 'CC0', '(POURED TMP0)(NETREF N1)') for i, s in enumerate([outline('SOLID', box(12000, 12000, 5000, 5000)), outline('SOLID', box(16000, 12500, 5000, 3000), box(18000, 13000, 1000, 1000)), outline('SOLID', box(25000, 13000, 2000, 2000)), outline('OPENSHAPE', [(20000, 14000), (26000, 14000), arc('CW', 28000, 14000)], close=False)]))),
    'ranks': file(net(1, '', 'A') + net(2, '', 'B') + ''.join(pour(i, outline('OUTLINE', TILE(i)), n=f'N{1 + i % 2}') for i in range(4)) + copper(0, outline('SOLID', box(12200, 12200, 2600, 7600)), 'C1', 'CC0', '(POURED TMP0)') + copper(1, outline('SOLID', box(15200, 14200, 11600, 7600)), 'C1', 'CC0', '(POURED TMP1)') + copper(2, outline('SOLID', box(27200, 16200, 2600, 7600)), 'C1', 'CC0', '(POURED TMP2)')),
    'ranks_empty': file(''.join(pour(i, outline('OUTLINE', box(12000 + 100 * i, 12000, 3000 + 2000 * (i * 3 % 7), 4000 + 1000 * (i * 5 % 7)))) for i in range(7))), 'ranks_round': file(''.join(pour(i, outline('OUTLINE', box(12000 + a, 12000 + b, w, h))) + copper(i, outline('SOLID', box(12000 + a + 200, 12000 + b + 200, w - 400, h - 400)), 'C1', 'CC0', f'(POURED TMP{i})') for i, (a, b, w, h) in enumerate([(0, 0, 10000, 3000), (8000, 0, 3000, 10000), (0, 8000, 10000, 3000), (0, 0, 3000, 10000)]))),
    'dimensions': file('(DIMENSIONS' + ''.join(dim(i, 'LINEARDIM', k, '', **o) for i, (k, o) in enumerate([('ORTHOGONAL', {}), ('ORTHOGONAL', {'ext': ((20000, 20000), (24000, 31000)), 'line': ((18000, 20000), (18000, 31000)), 'units': 'INCH', 'says': 'a <@DISTANCE@> b'}), ('DIRECT', {'ext': ((20000, 20000), (24000, 31000)), 'line': ((22000, 19000), (26000, 30000)), 'says': 'w<@DISTANCE@>mm x', 'code': 'TC1'}), ('ANGLED', {'units': 'THOU', 'digits': 0, 'code': 'TC2'}), ('DIRECT', {'style': 'EXTERNAL', 'units': 'DESIGN', 'line': ((20000, 15000), (30000, 15000))}), ('DIRECT', {'units': 'MICROMETRE', 'says': 'none', 'ext': ((30000, 30000), (10000, 30000)), 'line': ((30000, 33000), (10000, 33000))}), ('RADIUS', {}), ('ORTHOGONAL', {'over': 0, 'off': -100, 'units': 'METER', 'align': 'TOPRIGHT', 'digits': 7})])) + ')'),
    'leaders': file('(DIMENSIONS' + ''.join(dim(i, 'LEADERDIM', ['DIAMETER', 'RADIUS'][i % 2], '', line=l, style=y, says=t, lead=a, units='MM') for i, (l, y, t, a) in enumerate((l, y, t, a) for l in [((20000, 20000), (30000, 25000)), ((30000, 20000), (20000, 25000)), ((30000, 25000), (20000, 20000)), ((20000, 25000), (30000, 20000))] for y, t, a in [('INTERNAL', '<@DISTANCE@>mm', (0, 0, 0)), ('EXTERNAL', 'R<@DISTANCE@>mm', (30000, 3000, 2000)), ('EXTERNAL', 'as is', (75300, 1234, 777))])) + ')'),
    'angles': file('(DIMENSIONS' + dim(0, 'ANGLEDIM', 'ANGULAR', '') + dim(1, 'LINEARDIM', 'DIAMETER', '') + ')'), 'inch_design': file('(DIMENSIONS' + dim(0, 'LINEARDIM', 'DIRECT', '', units='DESIGN') + ')', units='INCH'),
    'trunks': file('(TRUNK TR0 "t")(REUSEBLOCK RB0 "block" "file")(DRILLTABLE DT0 "x")'), 'boards2': file('(BOARD BD1 LC1 ' + round_shape('SOLID', 30000, 30000, 5000, box(29000, 29000, 1000, 1000)) + ')'),
    'library': file(symbols=SMALL).replace('FORMAT LAYOUT', 'FORMAT LIBRARY'), 'cut': file(TWO, SMALL)[:-40], 'extra_end': file() + ')', 'no_header': file().replace('(HEADER', '(HEADED'), 'inches': file(TWO, SMALL, units='INCH'), 'other_resolution': file().replace('HUNDREDTH MICRON', 'TENTH MICRON'),
}
own['version_7'] = file(TWO.replace('90000', '900'), SMALL, version=7)

r = random.Random(SEED)
def made():
    n = r.choice([2, 2, 4])
    k = [r.choice([p for p in PADS if p not in ('lost', 'slotted')]) for _ in range(r.randrange(1, 13))]
    at = lambda: (r.randrange(12000, 60000, r.choice([1, 100])), r.randrange(12000, 45000, r.choice([1, 100])))
    cu = lambda: f'C{r.randrange(1, n + 1)}'
    def shape(open_too=True):
        kind = r.choice(['OUTLINE', 'SOLID', 'HATCHED HC0', 'HATCHED HC2'] + ['OPENSHAPE'] * open_too)
        (x, y), w, h = at(), r.randrange(3000, 15000), r.randrange(3000, 15000)
        if r.random() < .3 and kind != 'OPENSHAPE': return round_shape(kind, x, y, w // 2, *[box(x - 500, y - 500, 900, 900)][:r.randrange(2)])
        return outline(kind, box(x, y, w, h), *[box(x + 500, y + 500, 1000, 1000)][:0 if kind == 'OPENSHAPE' else r.randrange(2)], close=kind != 'OPENSHAPE')
    out = placed(k, [r.choice([0, 90000, 180000, 270000, 45000, r.randrange(360000), r.randrange(-3600, 3600) * 100]) for _ in range(6)])
    count = 2 * ((len(k) + 5) // 6) + 2
    for i in range(1, r.randrange(2, 5)):
        ends = [f'P{j}' for j in range(r.randrange(2, 4))] + ['V0', 'J0']
        inside = ''.join(f'(PIN P{j} CMP{r.randrange(count)} {r.randrange(1, 7)})' for j in range(len(ends) - 2)) + f'(VIA V0 V{r.choice([0, 1, 3])} LP{r.randrange(4) if n == 4 else 0} {pt(*at())})(JPT J0 J {pt(*at())})'
        for _ in range(r.randrange(4)):
            here, steps = at(), []
            for _ in range(r.randrange(1, 6)):
                to = at(); steps.append((to if r.random() < .8 else arc(r.choice(['CW', 'ACW']), *to), r.choice([0, 100, 150, 400, 1000]), r.choice(['', '', '(FIX)'])))
            inside += conn(*r.sample(ends, 2), way(cu(), here, *steps) if r.random() < .9 else '', f'W{r.randrange(3)}')
        out += net(i, inside, r.choice([None, 'A', f'net{i}']))
    for i in range(r.randrange(5)):
        out += pour(i, shape(False), cu(), r.choice(['', 'N1']), look=r.choice(['CC0', 'CC1']), room=r.choice([0, 200, 500]), more=r.choice(['', '(HATCHCODEREF HC1)']))
    for i in range(r.randrange(5)): out += copper(i, shape(), cu(), f'CC{r.randrange(3)}', r.choice(['', '(NETREF N1)']))
    for i in range(r.randrange(5)): out += figure(i, shape(), f'LC{r.randrange(6)}', r.choice(['TSilk', 'BAssy', 'D0', 'C1']))
    for i in range(r.randrange(4)): out += text(i, r.choice(['T', 'two\\nof it', '']), *at(), f'TC{r.randrange(5)}', r.choice(['TSilk', 'BSilk', 'D2']), r.choice([None, 90000, r.randrange(360000)]), r.random() < .3, r.choice([None, 'TOPRIGHT', 'CENTERLEFT']))
    return file(out, symbols(k), part('PAR0', 'PART', [(1, 'IN')]), layers=stack(n, r.choice([(), (2,)]) if n == 4 else ()), count=n, gap=r.choice([100, 300]))

files = []
def put(name, s):
    if re.search(ONLY, name): open(T + name + '.cpa', 'wb').write(s.encode('latin-1')); files.append(T + name + '.cpa')
if SEED == 1:
    for k, s in {**boards, **own}.items(): put(k, s)
for i in range(N): put(f'made-{SEED}-{i}', made())
base = {k: v for k, v in {**own, **boards}.items() if len(v) > 9000}
def span(s, i):
    deep = 0
    for j in range(i, len(s)):
        deep += (s[j] == '(') - (s[j] == ')')
        if deep == 0: return j + 1
    return len(s)
for i in range(N):
    k = r.choice(sorted(base)); s = base[k]
    # What says how things look on the screen is not read.
    end = s.find('(DISPLAY'); end = len(s) if end < 0 else end
    for _ in range(r.choice([1, 2, 5])):
        what = r.random()
        if what < .45:
            m = r.choice(list(re.finditer(r'(?<=[ ])-?\d+(?=[ )\r\n])', s[:end]))); w = r.choice(['0', '1', '-1', '-500', '90000', '7', str(int(m.group()) * 2), str(int(m.group()) // 3), ''])
            s = s[:m.start()] + w + s[m.end():]; end += len(w) - len(m.group())
        elif what < .6:
            m = r.choice(list(re.finditer(r'(?<= )[A-Z]+\d+(?=[ )])', s[:end]))); w = r.choice(re.findall(r'(?<= )[A-Z]+\d+(?=[ )])', s[:end]))
            s = s[:m.start()] + w + s[m.end():]; end += len(w) - len(m.group())
        else:
            m = r.choice([m for m in re.finditer(r'\([A-Z]', s[20:end]) if span(s, 20 + m.start()) - m.start() < 1500]); a = 20 + m.start(); b = span(s, a); w = '' if what < .85 else s[a:b] * 2
            s = s[:a] + w + s[b:]; end += len(w) - (b - a)
    put(f'{k}-{SEED}-{i}', s)
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
