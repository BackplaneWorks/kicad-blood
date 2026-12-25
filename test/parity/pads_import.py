#!/usr/bin/env python3
"""Imports PADS boards in text with ours and with KiCad, and compares what they write and say.

pads_import.py CLI KICAD_CLI [BOARD.asc ...]

Without boards it makes small ones for the things few real boards have: units, layer tables and maps, vias of every reach, pads of every
shape on every layer, arcs, parts turned on both sides, texts, dimensions, keepouts, pours with their fills, test points and broken files.
Compared are the board, the design rules it writes beside the input, the report and the messages.
"""
import json, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
CLI, KICAD, GIVEN = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), [os.path.abspath(p) for p in sys.argv[3:]]
ROOT = tempfile.mkdtemp(prefix='pads-import-', dir=os.environ.get('BP_TMP'))
D = ROOT + '/in/'
os.makedirs(D)
MAPS, RULED = {}, {}

HEAD = '!PADS-POWERPCB-V9.5-MILS! DESIGN DATABASE ASCII FILE 1.0'
def setup(layers=2, units=0, more=''): return f'*PCB*\nUNITS {units}\nMAXIMUMLAYER {layers}\n{more}'
def edge(w=2000, h=1500, kind='CLOSED'): return f'*LINES*\nEDGE BOARD 0 0 1 0\n{kind} 5 5 0 0\n0 0\n{w} 0\n{w} {h}\n0 {h}\n0 0\n'
VIAS = '*VIA*\nV1 12 3\n-2 24 R\n0 24 R\n-1 24 R\n'
def c(name, *parts, head=HEAD, layers=2, units=0, more='', board=None, end='*END*\n', map=None, rules=None, raw=False, option=()):
    text = ''.join(parts) if raw else head + '\n' + setup(layers, units, more) + ''.join(parts) + (edge() if board is None else board) + end
    open(D + name + '.asc', 'wb').write(text if isinstance(text, bytes) else text.encode('latin-1' if raw else 'utf-8'))
    if map: MAPS[name + '.asc'] = map
    if rules: RULED[name + '.asc'] = rules

def label(what='Ref.Des.', shown='VALUE', x=0, y=50, turn=0, layer=1, high=50, pen=5, mirror='N', across='LEFT', down='DOWN', font=True): return f'{shown} {x} {y} {turn} {layer} {high} {pen} {mirror} {across} {down}\n' + ('Regular <Romansim Stroke Font>\n' if font else '') + what + '\n'
def decal(name, pins, stacks, pieces='', units='I', labels='', texts=0):
    n = len(re.findall(r'(?m)^(?:OPEN|CLOSED|CIRCLE|COPCLS|COPOPN|COPCIR|KPTCLS)', pieces)); m = labels.count('Regular') or labels.count('Ref.Des.')
    rows = ''.join(f'PAD {k} {len(v)} {bore}\n' + ''.join(r + '\n' for r in v) for k, bore, v in stacks)
    return f'{name} {units} 0 0 {n} {len(pins)} {len(stacks)} {texts} {m}\n{pieces}{labels}' + ''.join(f'T{x} {y} {x} {y} {p}\n' for p, x, y in pins) + rows + '\n'
def part(ref, kind, x, y, turn=0, side='N', tail='0 -1 0 -1 0', labels=''): return f'{ref} {kind} {x} {y} {turn} U {side} {tail}\n{labels}'

DRAWN = 'OPEN 3 8 26 -1\n-60 40\n60 40\n60 -40\nCLOSED 5 5 26 -1\n-50 30\n50 30\n50 -30\n-50 -30\n-50 30\nOPEN 2 5 26 -1\n0 40 0 1800 -20 20 20 60\n30 60\nCIRCLE 2 5 26 -1\n-10 0\n10 0\nCLOSED 4 5 21 -1\n-20 0\n20 0\n0 20\n-20 0\nOPEN 2 5 1 -1\n0 0\n9 9\nOPEN 2 5 77 -1\n0 0\n9 9\nCIRCLE 2 5 27 -1\n30 0\n50 0\n'
D1 = decal('D1', [('1', -50, 0), ('2', 50, 0), ('3', 0, 50)], [(0, 'P 30', ['-2 60 R', '-1 60 S', '0 60 R']), (2, 'P 0', ['-2 40 RF 0 60 0', '-1 0 R', '0 0 R'])], DRAWN, labels=label() + label('Part Type', y=-50))
D2 = decal('D2', [('A', 0, 0)], [(0, 'P 20', ['-2 50 OF 30 90 10', '-1 50 OF 30 90 10', '0 50 R'])])
DECALS = '*PARTDECAL*\n' + D1 + D2
KINDS = '*PARTTYPE*\nT1 D1:D2 I UND 1 0 0 0 Y\nG 0 3\n1.0.U.A 2.0.U.B 3.0.U.C\n{\n"Part Number" 12 b\nTolerance 5%\n}\nT2 D2 I UND 1 0 0 0 Y\nG 0 1\n1.0.U.A\n'
NETS = '*NET*\n*SIGNAL* GND\nR1.1 R2.1\n*SIGNAL* /RST\nR1.2\n'
def parts(*p): return '*PART*\n' + ''.join(p)

# Heads and units
for i, h in enumerate(['!PADS-POWERPCB-V9.5-MILS!', '!PADS-POWERPCB-V9.5-METRIC!', '!PADS-POWERPCB-V9.5-MM-250L!', '!PADS-POWERPCB-V9.5-INCH!', '!PADS-POWERPCB-V9.5-BASIC!', '!PADS-POWERPCB-V3.0-MILS!', '!PADS-V2007.0-MILS!', '!PADS-V8!', '!PADS-POWERPCB-V10.0-MILS', '!PADS-POWERPCB-Vx-MILS!']):
    old = 'V3.0' in h or 'V8' in h
    for u in (0, 1, 2) if i in (0, 4) else (None,):
        text = setup(units=u or 0) if u is not None else '*PCB*\nMAXIMUMLAYER 2\n'
        k = 0.01 if u == 2 or 'INCH' in h else 0.1 if u == 1 or '-M' in h and 'MILS' not in h else 1
        rows = VIAS + f'*ROUTE*\n*SIGNAL* GND V1\n{100 * k} {100 * k} 1 {8 * k} 0\n{200 * k} {100 * k} 1 {8 * k} 0 V1\n{200 * k} {300 * k} 2 {8 * k} 0\n*TEXT*\n{100 * k} {200 * k} 30 26 {50 * k} 5 N LEFT DOWN\n' + ('' if old else 'Regular <Romansim Stroke Font>\n') + 'One_Two\\nThree\n'
        c(f'head_{i}_{u}', h + ' DESIGN\n', text, rows, DECALS.replace('Regular <Romansim Stroke Font>\n', '') if old else DECALS, parts(part('R1', 'D1', 500 * k, 500 * k)), edge(2000 * k, 1500 * k), '*END*\n', raw=True)
c('large', more='', units=2); c('origin', VIAS, more='ORIGIN 300 200\n', board=''); c('origin_edge', VIAS, more='ORIGIN 300 200\n'); c('mask', more='MASKCLEAR 4.5\nTHERLINEWID 9\nSTMINCLEAR 6\n'); c('empty', board=''); c('noend', end='')
c('crlf', (HEAD + '\n' + setup() + VIAS + DECALS + parts(part('R1', 'D1', 500, 500, 90)) + edge() + '*END*\n').replace('\n', '\r\n'), raw=True); c('remarks', '*REMARK* a\n', VIAS.replace('V1 12', '*REMARK* b\n\nV1 12'))
c('nothing', '', raw=True); c('headonly', HEAD, raw=True); c('notpads', '!OTHER!\n*PCB*\n', raw=True); c('latin', HEAD + '\n' + setup() + '*TEXT*\n100 200 30 26 50 5 N LEFT DOWN\nRegular\nGr\xfc\xdfe \xb5\n' + edge() + '*END*\n', raw=True); c('letters', '*TEXT*\n100 200 30 26 50 5 N LEFT DOWN\nRegular\nGrüße µ 中\n')

# Layers
def tier(n, name, job='ROUTING', more=''): return f'LAYER {n}\n{{\nLAYER_NAME {name}\nLAYER_TYPE {job}\n{more}}}\n'
def tiers(*t): return '*MISC*\nLAYER MILS\n{\nLAYER DATA\n{\n' + ''.join(t) + '}\n}\n'
def tiers2(*t): return '*MISC*\nLAYER DATA\n{\n' + ''.join(t) + '}\n'
SOME = [tier(0, 'Zero', 'UNASSIGNED'), tier(1, 'Top side', more='LAYER_THICKNESS 10\nCOPPER_THICKNESS 1.4\nDIELECTRIC 4.2\n'), tier(2, 'Bottom', more='COPPER_THICKNESS 2\n'), tier(18, 'Bores', 'DRILL'), tier(19, 'Notes A', 'DOCUMENTATION'), tier(21, 'Solder mask Bottom', 'SOLDER_MASK'), tier(22, 'Paste top', 'PASTE_MASK'), tier(23, 'Silk bot', 'SILK_SCREEN'), tier(24, 'Asm top', 'ASSEMBLY'), tier(26, 'Free', 'UNASSIGNED'), tier(40, 'Strange', 'ELSE')]
MARKS = '*TEXT*\n' + ''.join(f'100 {20 * i} 0 {n} 15 2 N LEFT DOWN\nRegular\nL{n}\n' for i, n in enumerate([0, 1, 2, 3, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 40, 77]))
for n in (1, 2, 3, 4, 5, 8): c(f'layers_{n}', MARKS, VIAS, '*ROUTE*\n*SIGNAL* A V1\n' + ''.join(f'{100 * i} 0 {i} 8 0\n{100 * i} 500 {i} 8 0\n' for i in range(1, n + 2)), layers=n)
c('layers_32', layers=32); c('layers_40', layers=40); c('table', MARKS, end=tiers(*SOME) + '*END*\n'); c('table2', MARKS, end=tiers2(*SOME) + '*END*\n'); c('table4', MARKS, layers=4, end=tiers2(*SOME, tier(3, 'Third', 'PLANE'), tier(4, 'Fourth', 'MIXED', 'LAYER_THICKNESS 5\n')) + '*END*\n')
c('twins', MARKS, layers=4, end=tiers2(tier(1, 'Same'), tier(2, 'Same'), tier(3, 'Same'), tier(4, 'Last'), tier(26, 'Same', 'SILK_SCREEN')) + '*END*\n')
c('map', MARKS, map={'Top': 'In1.Cu', 'Bottom': 'F.SilkS', 'Silkscreen Top': 'B.SilkS', 'Paste Top': 'No.Such', 'Nowhere': 'F.Cu', 'Assembly Top': 'F.CrtYd'}); c('map_table', MARKS, map={'Top side': 'B.Cu', 'Bottom': 'F.Cu', 'Notes A': 'Dwgs.User', 'Bores': 'Edge.Cuts', 'Strange': 'User.1'}, end=tiers2(*SOME) + '*END*\n'); c('map_twins', MARKS, layers=4, map={'Same': 'In2.Cu'}, end=tiers2(tier(1, 'Same'), tier(2, 'Same'), tier(3, 'x'), tier(4, 'Last')) + '*END*\n')

# Vias and tracks
STACKS = '*VIA*\n' + ''.join(f'{n} {d} {len(r)}{e}\n' + ''.join(x + '\n' for x in r) for n, d, e, r in [('THRU', 12, '', ['-2 24 R', '0 24 R', '-1 24 R']), ('WIDE', 12, '', ['-2 24 R', '0 34 R', '-1 28 R']), ('TOPB', 8, ' 1 2', ['1 20 R', '2 20 R']), ('BOTM', 8, ' 3 4', ['3 20 R', '4 20 R']), ('LONG', 8, ' 1 3', ['1 20 R', '2 20 R', '3 20 R']), ('INNER', 8, ' 2 3', ['2 20 R', '3 20 R']), ('BACK', 8, ' 4 1', ['-2 20 R', '-1 20 R']), ('BYROWS', 8, '', ['2 20 R', '3 22 R']), ('OPENF', 12, '', ['-2 24 R', '-1 24 R', '25 30 R']), ('OPENB', 12, '', ['-2 24 R', '-1 24 R', '28 30 R']), ('OPEN2', 12, '', ['-2 24 R', '-1 24 R', '25 30 R', '28 30 R']), ('SQUARE', 12, '', ['-2 24 S 3', '-1 24 S', '0 24 RT 45 40 10 4']), ('EMPTY', 0, '', []), ('LOST', 5, ' 1 9', ['1 10 R'])])
NAMES = ['THRU', 'WIDE', 'TOPB', 'BOTM', 'LONG', 'INNER', 'BACK', 'BYROWS', 'OPENF', 'OPENB', 'OPEN2', 'SQUARE', 'EMPTY', 'LOST']
c('vias', STACKS, '*ROUTE*\n*SIGNAL* GND THRU\n' + ''.join(f'{100 * i + 50} 100 1 8 0 {n}\n{100 * i + 50} 200 4 8 0 {n}\n{100 * i + 50} 200 0 8 0\n' for i, n in enumerate(NAMES)), layers=4)
def route(*rows, name='A', via=' V1', vias=VIAS): return vias + f'*ROUTE*\n*SIGNAL* {name}{via}\nR1.1 R2.1\n' + ''.join(r + '\n' for r in rows)
c('route_plain', route('0 0 1 8 0', '100 0 1 8 0', '100 100 1 12 0', '200 100 1 12 0', '200 100 2 12 0', '300 100 2 12 0', '300 200 1 8 0', '300 300 65 8 0')); c('route_plane', route('0 0 1 8 0', '100 0 0 8 0', '200 0 0 8 0', '300 0 1 8 0', '400 0 1 8 0', '400 0 0 8 0', '500 0 65 8 0', '500 0 1 8 0', '600 0 1 8 0'))
c('route_arcs', route('100 100 1 8 0', '200 100 1 8 0 CW', '200 200 1 8 0', '300 200 1 8 0', '300 300 1 8 0 CCW', '400 300 1 8 0', '500 300 1 8 0 CCW', '500 300 1 8 0', '600 300 2 8 0 CW V1', '700 400 2 8 0')); c('route_words', route('0 0 1 8 0 TEARDROP P 90 100 N 80 100', '100 0 1 8 0 V1', '200 0 2 8 0 THERMAL', '300 0 2 8 0 POWER', '400 0 1 8 0 REUSE a b', '500 0 1 8 0 V1 S', '500 100 2 8 0 TEARDROP P 90 100 1 V1', '600 100 1 8 0 S 1 V1'))
c('route_twice', route('0 0 1 8 0', '100 0 1 8 0', '0 0 1 8 0', '0 0 1 8 0', '0.01 0 1 8 0', '50 50 1 0 0', '50 80 1 0 0')); c('route_novia', route('0 0 1 8 0', '100 0 1 8 0', '100 0 2 8 0', '100 100 2 8 0', via='')); c('route_nets', NETS, route('0 0 1 8 0', '100 0 1 8 0', name='/RST'), '*SIGNAL* NEW V1;\n0 0 2 8 0\n100 0 2 8 0\n*SIGNAL* A\n0 50 2 8 0\n100 50 2 8 0\n'); c('route_off', route('0 0 26 8 0', '100 0 26 8 0', '100 0 77 8 0', '200 0 77 8 0')); c('route_bad', route('0 0 1 8 0', '100 x', '200 0 1 8 0', 'R9.1', '300 0 1 8 0'))

# Pads
ROWS = {'round': ('P 30', ['-2 60 R', '0 60 R', '-1 60 R']), 'square': ('P 30', ['-2 60 S', '0 60 S', '-1 60 S']), 'soft': ('P 30', ['-2 60 S 10', '0 60 S 10', '-1 60 S 10']), 'cut': ('P 30', ['-2 60 S -10', '0 60 S -10', '-1 60 S -10']), 'oval': ('P 30', ['-2 60 OF 0 90 0', '0 60 OF 0 90 0', '-1 60 OF 0 90 0']), 'ovalturn': ('P 30', ['-2 60 OF 30 90 10', '0 60 R', '-1 60 OF 30 90 10']), 'finger': ('P 0', ['-2 40 RF 90 70 0', '-1 0 R', '0 0 R']), 'shift': ('P 0', ['-2 40 RF 20 70 12', '-1 0 R', '0 0 R']), 'softfinger': ('P 0', ['-2 40 RF 0 70 0 8', '-1 0 R', '0 0 R']), 'cutfinger': ('P 0', ['-2 40 RF 0 70 0 -8', '-1 0 R', '0 0 R']), 'rc': ('P 0', ['-2 40 RC 0 70 0 8', '-1 0 R', '0 0 R']), 'rcnone': ('P 0', ['-2 40 RC 0 70 0', '-1 0 R', '0 0 R']), 'back': ('P 0', ['-2 0 R', '-1 40 R', '0 0 R']), 'sides': ('P 30', ['-2 60 R', '0 50 R', '-1 70 S']), 'sides2': ('P 30', ['-2 60 S 9', '0 50 S', '-1 70 S -9']), 'sides3': ('P 30', ['-2 60 R', '-1 70 S']), 'inner': ('P 30', ['0 60 R']), 'inner0': ('P 0', ['0 60 S']), 'bare': ('N 30', ['-2 60 R', '0 60 R', '-1 60 R']), 'bare0': ('N 30', ['-2 0 R', '0 0 R', '-1 0 R']), 'slot': ('P 20 30 60 0', ['-2 60 OF 30 90 0', '0 60 OF 30 90 0', '-1 60 OF 30 90 0']), 'slot2': ('P 20 120 60 0', ['-2 60 OF 30 90 0', '0 60 OF 30 90 0', '-1 60 OF 30 90 0']), 'annular': ('P 30', ['-2 60 A 20', '0 60 A 20', '-1 60 A 20']),
        'thermal': ('P 30', ['-2 60 R', '0 60 R', '-1 60 R', '-2 60 RT 45 80 12 4', '-1 60 ST 0 90 10 4']), 'thermal2': ('P 30', ['-2 60 R', '0 60 R', '-1 60 S', '-2 60 RT 30 80 12 4', '0 60 RT 45 100 9 4', '-1 60 ST 0 90 10 4']), 'anti': ('P 30', ['-2 60 R', '0 60 R', '-1 60 R', '0 90 RA', '0 90 SA']), 'mask': ('P 0', ['-2 40 R', '-1 0 R', '0 0 R', '25 50 R', '29 30 R']), 'mask2': ('P 0', ['-2 40 S', '-1 0 R', '0 0 R', '28 50 S']), 'maskonly': ('P 0', ['25 50 R', '29 50 R']), 'numbered': ('P 30', ['1 60 R', '2 50 S', '3 40 R', '4 70 S']), 'none': ('P 30', []), 'zero': ('P 0', ['-2 0 R', '-1 0 R', '0 0 R']), 'odd': ('P 30', ['-2 60 XX', '-1 60 XX', '0 60 XX']), 'nogood': ('P 30', ['-2 60', '-1', '0 60 R'])}
for i, (k, (bore, rows)) in enumerate(ROWS.items()):
    d = decal('X', [('1', 0, 0), ('2', 100, 20)], [(0, bore, rows)])
    for n in (2, 4) if k in ('round', 'sides', 'sides2', 'inner', 'numbered', 'thermal2', 'bare') else (2,): c(f'pad_{k}_{n}', '*PARTDECAL*\n' + d, parts(part('U1', 'X', 300, 300), part('U2', 'X', 600, 300, 90), part('U3', 'X', 900, 300, 30), part('U4', 'X', 300, 800, 0, 'M'), part('U5', 'X', 600, 800, 60, 'M')), layers=n)
c('pad_own', '*PARTDECAL*\n' + decal('X', [('1', 0, 0), ('2', 100, 0), ('3', 200, 0)], [(0, 'P 30', ['-2 60 R', '-1 60 R']), (2, 'P 30', ['-2 60 S', '-1 60 S']), (3, 'P 0', ['-2 40 S'])]), parts(part('U1', 'X', 300, 300)), '*NET*\n*SIGNAL* GND\nU1.{1-2}\n*SIGNAL* V\nU1.3 U9.1\n')

# Parts
for back in 'NM':
    for a in (0, 30, 90, 135, 180, 211.7, 270, 330, 359.9): c(f'part_{back}_{a}', DECALS, KINDS, parts(part('R1', 'T1', 700, 500, a, back, '0 -1 0 -1 2', label(x=20, y=60, turn=15) + label('Part Type', 'VALUE', x=-20, y=-60, turn=90, across='RIGHT', down='UP')), part('R2', 'D2', 300, 300, a, back)), NETS)
c('labels', DECALS, KINDS, '*MISC*\nPART R1\n{\nTolerance 1%\nPlace "x y"\n}\n*PART*\n', part('R1', 'T1', 700, 500, 0, 'N', '0 -1 0 -1 8', ''.join(label(w, s, 10 * i, 5 * i, 20 * i, l, 30 + i, i, across=h, down=v) for i, (w, s, l, h, v) in enumerate([('Ref.Des.', 'NONE', 1, 'CENTER', 'CENTER'), ('Part Type', 'FULL_NAME', 26, 'LEFT', 'UP'), ('Part Number', 'NAME', 26, 'RIGHT', 'DOWN'), ('Tolerance', 'BOTH', 1, 'LEFT', 'DOWN'), ('Place', 'FULL_BOTH', 27, 'LEFT', 'DOWN'), ('Nothing', 'VALUE', 26, 'LEFT', 'DOWN'), ('VALUE', 'VALUE', 26, 'LEFT', 'DOWN'), ('Tolerance', 'VALUE', 77, 'LEFT', 'DOWN')]))))
c('kinds', DECALS, KINDS, parts(part('U1', 'T1', 100, 100, 0, 'N', '1 -1 0 -1 0'), part('U2', 'T1@D2', 300, 100), part('U3', 'D1:D2', 500, 100), part('U4', 'NONE', 700, 100), part('U{5-7}', 'T2', 900, 100), part('U{8-x}', 'T2', 900, 300), part('U9', 'T1:D2:D1', 100, 500), 'bad line\n', '{\n', 'U10 T2 1 x\n'))
for u in ('M', 'MM', 'MIL', 'INCH', 'D', 'x'): c('units_' + u, '*PARTDECAL*\n' + decal('X', [('1', 0, 0), ('2', 2, 1)], [(0, 'P 0.6', ['-2 1.2 R', '-1 1.2 S', '0 1.2 R'])], 'OPEN 2 0.2 26 -1\n0 0\n2 2\n', units=u, labels=label(x=1, y=1, high=1.5, pen=0.2)), parts(part('U1', 'X', 700, 500, 30)))
c('reuse', DECALS, parts(part('R1', 'D1', 700, 500) , '.REUSE. a b\n', part('R2', 'D1', 900, 500))); c('blocks', DECALS, parts(part('R1', 'D1', 700, 500)), '*REUSE*\nTYPE Block A\nTIMESTAMP 5\nPART R1\nPART R2\n'); c('blocks_two', DECALS, parts(part('R1', 'D1', 700, 500, 30), part('R2', 'D1', 900, 500, 40, 'M'), part('R3', 'D1', 300, 500)), '*REUSE*\nTYPE Block "B"\nPART R1\nPART R2\nTYPE A\nPART R2\nPART R3\n'); c('blocks_none', DECALS, parts(part('R1', 'D1', 700, 500)), '*REUSE*\nTYPE Block A\nPART R7\n'); c('cluster', route('0 0 1 8 0', '100 0 1 8 0'), '*CLUSTER*\n1 C\nA B\n'); c('cluster_two', route('0 0 1 8 0', '100 0 1 8 0 V1', '200 0 2 8 0 CW', '200 100 2 8 0'), '*SIGNAL* /B V1\n0 300 1 8 0\n100 300 1 8 0\n', '*CLUSTER*\n1 C\nA /B\n2\n/B X\n3 E\nQ\n'); c('cluster_none', route('0 0 1 8 0', '100 0 1 8 0'), '*CLUSTER*\n1 C\nR1.1 B\n')
c('decal_arcs', '*PARTDECAL*\n' + decal('X', [('1', 0, 0)], [(0, 'P 0', ['-2 40 R'])], 'OPEN 3 5 26 -1\n0 0\n50 0 900 900 0 -50 100 50\n0 90\nCLOSED 3 5 26 -1\n-60 0 1800 -900 -100 -50 0 50\n-60 60\n-90 80\nOPEN 1 5 26 -1\n0 0\nCIRCLE 1 5 26 -1\n0 0\nCOPCLS 4 1 1 -1\n0 0\n10 0\n10 10\n0 0\n'), parts(part('U1', 'X', 500, 500), part('U2', 'X', 900, 500, 40, 'M')))

# Drawings, copper, keepouts, dimensions
def drawn(name, kind, body, n=1, x=100, y=100, tail='0', reuse=''): return f'{name} {kind} {x} {y} {n} {tail}\n{reuse}{body}'
ROUND = '0 0\n200 0 2700 900 150 0 250 100\n250 200\n0 200\n0 0\n'; BOX4 = ['0 0\n100 0\n', '100 0\n100 100\n', '100 100\n0 100\n', '0 100\n0 0\n']
LN = '*LINES*\n'
c('lines', LN, drawn('D1', 'LINES', 'OPEN 3 5 0 26\n0 0\n100 0\n100 100\nCLOSED 4 5 0 1\n0 0\n100 0\n100 100\n0 0\nCIRCLE 2 5 0 19\n0 0\n100 0\nCIRCLE 1 5 0 19\n0 0\nOPEN 2 5 0 77\n0 0\n9 9\nCLOSED 5 5 0 27\n' + ROUND + 'OPEN 1 5 0 26\n5 5\nOPEN 2 0 0 18\n3 3\n30 3\n', 8), drawn('D2', 'LINES', 'OPEN 2 5 0 26\n0 0\n10 10\n', tail='0 2', x=500) + '50 60 30 26 50 5 N LEFT DOWN\nRegular\nIn a drawing\n10 20 0 1 40 0 M RIGHT UP\nRegular\nBack\n')
c('copper', NETS, LN, drawn('C1', 'COPPER', 'COPOPN 3 10 0 1\n0 0\n100 0\n100 100\nCOPCLS 5 10 0 2\n' + ROUND + 'COPCIR 2 10 0 1\n300 0\n400 0\nCOPCUT 4 10 0 1\n0 0\n9 0\n9 9\n0 0\nCOPCCO 2 1 0 1\n0 0\n9 9\nCOPCLS 2 1 0 1\n0 0\n9 9\nCOPOPN 2 5 0 77\n0 300\n90 300\nCOPOPN 5 5 0 1\n' + ROUND, 8, tail='0 GND'), drawn('C2', 'COPPER', 'COPCLS 4 10 0 26\n0 0\n100 0\n100 100\n0 0\n', x=700, tail='0 NEW'), drawn('C3', 'COPCUT', 'COPCLS 4 10 0 1\n0 0\n100 0\n100 100\n0 0\n', x=900))
c('boxes', LN, drawn('C1', 'COPPER', ''.join('COPOPN 2 5 0 26\n' + b for b in BOX4), 4), drawn('C2', 'COPPER', ''.join('COPOPN 2 5 0 1\n' + b for b in BOX4), 4, x=300), drawn('C3', 'COPPER', ''.join('COPOPN 2 5 0 26\n' + b for b in BOX4[1:] + BOX4[:1]) + 'COPOPN 2 5 0 26\n0 0\n50 50\n', 5, x=500), drawn('C4', 'COPPER', ''.join('COPOPN 2 5 0 26\n' + b for b in [BOX4[0], BOX4[2], BOX4[1], BOX4[3]]), 4, x=700), drawn('C5', 'COPPER', 'COPOPN 2 5 0 26\n0 0\n50 0\n' * 4, 4, x=900))
SQ = '0 0\n100 0\n100 100\n0 100\n0 0\n'
c('keepouts', LN, *[drawn(f'K{i}', k, f'KPTCLS 5 5 0 {l} {b}\n' + SQ, x=150 * i, y=100 if i % 2 else 400) for i, (k, l, b) in enumerate([('KEEPOUT', 1, 'PR'), ('KEEPOUT', 0, 'RVC'), ('KEEPOUT', 2, ''), ('RESTRICTVIA', 1, ''), ('RESTRICTROUTE', 0, ''), ('RESTRICTAREA', 1, 'V'), ('PLACEMENT_KEEPOUT', 0, ''), ('KEEPOUT', 77, 'P'), ('KEEPOUT', 26, 'P'), ('KEEPOUT', 1, '5')])], drawn('KC', 'KEEPOUT', 'KPTCIR 2 5 0 1 PRV\n0 0\n100 0\n', x=100, y=900), drawn('KA', 'KEEPOUT', 'KPTCLS 5 5 0 1 PRV\n' + ROUND, x=400, y=900), drawn('K2', 'KEEPOUT', 'KPTCLS 5 5 0 1 PRV\n' + SQ + 'KPTCLS 5 5 0 2 C\n' + SQ, 2, x=900, y=900))
def dim(name, x1, y1, x2, y2, bar, texts='', n=0): return f'{name} LINES 100 100 {4 if bar else 2} 0 {n}\nBASPNT 1 0 0 19\n{x1} {y1}\nBASPNT 1 0 0 19\n{x2} {y2}\n' + (f'ARWLN1 2 5 0 19\n{bar[0]} {bar[1]}\n0 0\nARWHD1 3 5 0 19\n0 0\n1 1\n2 0\n' if bar else '') + texts
SAY = '50 60 30 19 50 5 N LEFT DOWN\nRegular\n1.25 mm\n'
c('dimensions', LN, dim('DIM1', 0, 0, 500, 10, (0, 100), SAY, 1), dim('DIM2', 0, 0, 10, 500, (-90, 0), SAY + SAY, 2), dim('DIM3', 0, 300, 400, 300, (0, 200)), dim('DIM4', 0, 0, 300, 0, None), dim('DIM5', 0, 0, 200, 200, (0, 50), 'x y\nRegular\nLost\n', 1), dim('DIM6', 500, 0, 0, 0, (0, 60), SAY.replace(' 50 5 ', ' 0 0 '), 1))
c('texts', '*TEXT*\n' + ''.join(f'{100 + 300 * (i % 5)} {100 + 200 * (i // 5)} {a} {l} {h} {p} {m} {x} {y}\nRegular\n{t}\n' for i, (a, l, h, p, m, x, y, t) in enumerate([(0, 26, 50, 5, 'N', x, y, x + y) for x in ('LEFT', 'CENTER', 'RIGHT') for y in ('UP', 'CENTER', 'DOWN')] + [(30, 27, 50, 5, 'M', 'LEFT', 'DOWN', 'Back "q" \\ {x} ~{y}'), (350, 1, 0, 0, 'N', '', '', ''), (720, 26, 5000, 300, 'N', 'x', 'y', 'Large'), (-45, 77, 1, 1, 'N', 'LEFT', 'UP', '  spaces  here ')])))
c('edges', board='*BOARD*\nE1 BOARD 100 100 2 0\nCLOSED 5 5 0 0\n' + ROUND + 'CIRCLE 2 5 0 0\n50 50\n90 50\n' + LN + drawn('E2', 'BOARD', 'OPEN 3 0 0 0\n300 0\n500 0\n500 100\nBRDCIR 2 5 0 0\n600 0\n700 0\nBRDCLS 4 5 0 0\n800 0\n900 0\n900 90\n800 0\nELSE 2 5 0 0\n0 0\n9 9\n', 4)); c('edge_circle', board=LN + drawn('E', 'BOARD', 'CIRCLE 2 5 0 0\n0 0\n900 0\n')); c('edge_flat', board=LN + drawn('E', 'BOARD', 'OPEN 2 5 0 0\n0 0\n900 0\n')); c('edge_short', board=LN + 'E BOARD 0 0 1 0\nCLOSED 5 5 0 0\n0 0\n900 0\n')

# Pours
def pour(name, kind, form, points, width=10, layer=1, owner='', net='', priority=0, arcs=0, x=100, y=100, n=None): return f'{name} {kind} {x} {y} 1 0 {owner or name} {net} 0 0 {priority}\n{form} {len(points) if n is None else n} {arcs} {width} {layer}\n' + ''.join(p + '\n' for p in points)
S5 = ['0 0', '900 0', '900 700', '0 700', '0 0']; HOLE = ['200 200', '400 200', '400 400', '200 400', '200 200']; CURVED = ['0 0', '900 0', '900 100 2700 900', '1000 100', '1000 700', '0 700', '0 0']
P = '*POUR*\n'
c('pour_plain', NETS, P, pour('P1', 'POUROUT', 'POLY', S5, net='GND', priority=1), pour('H1', 'HATOUT', 'POLY', ['10 10', '890 10', '890 690', '10 690', '10 10'], owner='P1', net='GND'), pour('V1', 'VOIDOUT', 'POLY', HOLE, owner='H1'), pour('P2', 'POUROUT', 'POLY', S5, layer=2, net='NEW', priority=3), pour('P3', 'POUROUT', 'POLY', S5, layer=77, net='GND', priority=2), pour('P4', 'POUROUT', 'POLY', S5[:2], net='GND'), more='THERLINEWID 9\nSTMINCLEAR 6\n')
c('pour_curved', NETS, P, pour('P1', 'POUROUT', 'POLY', CURVED, net='GND', arcs=1, n=6), pour('H1', 'HATOUT', 'POLY', CURVED, owner='P1', net='GND', arcs=1, n=6, width=14), pour('V1', 'VOIDOUT', 'CIRCLE', ['200 200', '400 200'], owner='H1', width=7), pour('V2', 'VOIDOUT', 'CIRCUT', ['350 200', '500 400'], owner='H1')); c('pour_forms', P, pour('P1', 'POUROUT', 'SEG', S5, net='GND'), pour('P2', 'POUROUT', 'CIRCLE', ['0 0', '500 0'], x=1100, net='GND'), pour('P3', 'POUROUT', 'POCUT', HOLE, owner='P1'), pour('P4', 'PADTHERM', 'POLY', HOLE), pour('P5', 'VIATHERM', 'SEG', HOLE), pour('P6', 'COPOUT', 'CUTOUT', HOLE, owner='P1'), pour('P7', 'POUROUT', 'CIRCLE', ['0 0'], net='GND'))
CROSS = ['0 0', '900 700', '900 0', '0 700', '0 0']; NARROW = ['0 0', '900 0', '900 700', '450 0.2', '0 700', '0 0']
c('pour_crossed', P, pour('P1', 'POUROUT', 'POLY', CROSS, net='GND'), pour('H1', 'HATOUT', 'POLY', CROSS, owner='P1'), pour('V1', 'VOIDOUT', 'POLY', CROSS[1:], owner='H1')); c('pour_narrow', P, pour('P1', 'POUROUT', 'POLY', NARROW, net='GND'), pour('H1', 'HATOUT', 'POLY', NARROW, owner='P1')); c('pour_open', P, pour('P1', 'POUROUT', 'POLY', S5[:4], net='GND'), pour('H1', 'HATOUT', 'POLY', S5[:4], owner='P1'), pour('H2', 'HATOUT', 'POLY', HOLE, owner='P1'), pour('H3', 'HATOUT', 'POLY', HOLE, owner='P9'), pour('V9', 'VOIDOUT', 'POLY', HOLE, owner='H9')); c('pour_zero', P, pour('P1', 'POUROUT', 'POLY', S5, net='GND', width=0), pour('H1', 'HATOUT', 'POLY', S5, owner='P1', width=0), pour('V1', 'VOIDOUT', 'POLY', S5, owner='H1', width=0))

# Test points and pairs
c('testpoints', STACKS, NETS, route('100 100 1 8 0 THRU', '200 100 1 8 0 TOPB', vias=''), '*TESTPOINT*\nVIA 100 100 1 GND THRU\nVIA 200 100 1 GND TOPB\nVIA 300 100 2 GND BYROWS\nPIN 400 100 1 GND NONE\nVIA 500 100 1 LOST OPENB\nVIA 600 100 1\nVIA 700 100 2 A EMPTY\n', layers=4)
PAIRS = '*MISC*\nDIF_PAIR One\n{\nNET GND\nNET /RST\nGAP 8\n}\nDIF_PAIR Two\n{\nASSOCIATED NET A\'B\nASSOCIATED NET C"D\nGAP 5.5\n}\nDIF_PAIR Three\n{\nNET A\nNET B\\\nGAP 5\n}\nDIF_PAIR Four\n{\nNET A\n}\n'
c('pairs', NETS, end=PAIRS + '*END*\n'); c('pairs_kept', NETS, end=PAIRS + '*END*\n', rules='(version 2)\n'); c('pairs_section', NETS, '*DIFFPAIRS*\nDIFFPAIR One GND /RST 8\nPAIR Two\nPOS A\nNEG B\nGAP 7.25\nPAIR Three A B\n'); c('sections', '*JUMPER*\nx y\n', '*NETCLASS*\nx\n', '*NETDEF*\ny\n', '*ELSE*\nz\n', NETS)
c('nets', '*NET*\n*SIGNAL* A\nR1.1 R{1-3}.{2-4}\n.REUSE. a b R9.1\n*SIGNAL* A\nR2.1\n*SIGNAL* -1\nR3.1\n*SIGNAL*\nR4.1\n*SIGNAL* "Q"\nR5.1\n*SIGNAL* ///x\n', DECALS, parts(*[part(f'R{i}', 'D1', 200 * i, 300) for i in range(1, 6)]))


def load(cli, file, side):
    n = os.path.basename(file); stem = n.rsplit('.', 1)[0]; d = f'{ROOT}/{side}/{stem}'; os.makedirs(d + '/in'); shutil.copy(file, d + '/in/' + n)
    if n in RULED: open(f'{d}/in/{stem}.kicad_dru', 'w').write(RULED[n])
    more = []
    if n in MAPS: json.dump(MAPS[n], open(d + '/map.json', 'w')); more = ['--layer-map', 'map.json']
    elif os.path.exists(file + '.map'): shutil.copy(file + '.map', d + '/map.json'); more = ['--layer-map', 'map.json']
    r = subprocess.run([cli, 'pcb', 'import', 'in/' + n, '-o', 'out.kicad_pcb', '--report-format', 'json', '--report-file', 'r.json'] + more, cwd=d, env=dict(os.environ, BLOOD_KICAD_BRIDGE='/nonexistent'), capture_output=True, text=True, timeout=300)
    said = re.sub(r'(?m)^\d\d:\d\d:\d\d [AP]M: ', '', r.stdout + r.stderr)
    text = lambda p: open(p).read() if os.path.exists(p) else None
    return r.returncode, said, text(d + '/r.json'), text(f'{d}/in/{stem}.kicad_dru'), d + '/out.kicad_pcb'

def one(file):
    n = os.path.basename(file)
    ours, theirs = load(CLI, file, 'ours'), load(KICAD, file, 'kicad')
    if ours[0] in (127, 254): return n, f'left to KiCad ({theirs[0]}) {theirs[1].splitlines()[-1][:300] if theirs[1].strip() else ""}'
    if ours[:2] != theirs[:2]: return n, f'DIFFERS: {ours[0]} {ours[1]!r}\n  KiCad: {theirs[0]} {theirs[1]!r}'
    if ours[2:4] != theirs[2:4]:
        k = 2 if ours[2] != theirs[2] else 3; a, b = (ours[k] or '').split('\n'), (theirs[k] or '').split('\n')
        return n, f'DIFFERS: {("the report", "the design rules")[k - 2]}\n  ours: {[x for x in a if x not in b][:4]}\n  KiCad: {[x for x in b if x not in a][:4]}'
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
