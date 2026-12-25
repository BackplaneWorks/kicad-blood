#!/usr/bin/env python3
"""pcb import of gEDA / Lepton boards against KiCad: test/parity/geda_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, small ones for the things few boards have, and copies of all of them with a word changed, a line lost or a line twice.
KICAD_REF is KiCad's source, N the number of changed files (150), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/geda-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '150')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read().decode('latin-1') for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/geda/**/*.pcb', recursive=True))}
if not boards: sys.exit('no boards under ' + REF)

H = 'PCB["a" 400000 300000]\n'
def part(*rows, head='Element["" "d" "R1" "10k" 50000 40000 0 0 0 100 ""]'): return head + '\n(\n' + ''.join('  ' + r + '\n' for r in rows) + '  )\n'
def layer(n, name, *rows): return f'Layer({n} "{name}")\n(\n' + ''.join('  ' + r + '\n' for r in rows) + ')\n'
SOLDER = 'Element["onsolder" "d" "R1" "10k" 50000 40000 0 0 0 100 ""]'
SHAPES = ['ElementLine[0 0 10000 5000 1000]', 'ElementLine[1mm -2mm 3.5mm 20mil 0.2mm]'] + [f'ElementArc[{i * 3000} 2000 {1500 + i * 7} 1500 {a} {s} 1000]' for i, (a, s) in enumerate([(0, 90), (90, 90), (180, -90), (270, 360), (0, -360), (45, 0), (33, 211), (-20, -33), (0, 720), (10, -400), (123, 1)])]
PADS = [f'Pad[{x} {y} {u} {v} 3000 2000 {m} "n" "{i}" "{f}"]' for i, (x, y, u, v, m, f) in enumerate([(0, 0, 0, 0, 4000, ''), (0, 0, 5000, 0, 2000, ''), (0, 0, 0, 5000, 3000, 'square'), (0, 0, 4000, 4000, 4001, '0x0100'), (-1000, 77, 3333, 901, 4001, '0x0180'), (5000, 5000, 100, 200, 0, 'square,onsolder'), (1, 2, 4, 8, 3001, '0x0081')])]
PINS = ['Pin[0 0 6000 2000 7000 3000 "a" "1" ""]', 'Pin[10000 0 6001 2001 7000 3001 "a" "2" "square"]', 'Pin[20000 0 6000 0 0 6000 "a" "3" "0x0101"]', 'Pin[1mm 2mm 3mm 0.5mm 3.1mm 1mm "" "" "hole"]', 'Pin(100 200 60 30 "6" "0x01")', 'Pin(100 300 60 30 "a" "7" "0x0101")', 'Pin(100 400 60 "8" 5)', 'Pin[0 0 0 0 0 0 "" "9" ""]']
OLD = ['ElementLine(0 0 100 50 10)', 'ElementArc(50 50 40 40 0 90 10)', 'Pad(0 0 100 30 50 "1" "0x0100")', 'Pad(0 0 100 0 50 "a" "2" "0x00")', 'Pin(200 100 60 30 "3" "0x01")']
own = {
    'part': part(*SHAPES, *PADS, *PINS), 'part_solder': part(*SHAPES, *PADS, *PINS, head=SOLDER), 'part_old': part(*OLD, head='Element(0x00 "d" "R1" "10k" 100 200 0 0 0 100 0x00)'),
    'part_short': part(*OLD, head='Element("d" "n" "v" 100 100 0 100 0x00)'), 'part_shorter': part(*OLD, head='Element("onsolder" "n" "v" 100 100 0 "")'), 'part_at_zero': part(*SHAPES, *PADS, *PINS, head='Element["" "" "" "" 0 0 0 0 0 100 ""]'),
    'part_zero_solder': part(*SHAPES[:6], *PADS, head='Element["onsolder" "" "" "" 0 0 0 0 0 100 ""]'), 'part_empty': part(), 'part_empty_zero': part(head='Element["" "" "" "" 0 0 0 0 0 100 ""]'),
    'pads_zero': part('Pad[0 0 0 0 0 0 0 "1" "1" ""]', 'Pad[0 0 0 0 -10 0 0 "1" "2" ""]', 'Pad[0 0 100 0 -10 0 0 "1" "3" ""]', PADS[0]), 'counts': part('ElementLine[1 2 3 4]', 'ElementArc[1 2 3]', 'Pad[1 2 3]', 'Pin[1 2]', 'Mark[1 2]'),
    'letters': part(PINS[0], head='Element["" "d\u00e9" "R\u00fc\u00df" "\u00b5 ${REFERENCE} \\\\ ~{x}" 5000 5000 0 0 0 100 ""]') + layer(1, 'top', 'Text[100 200 0 100 "\u00c4 b" ""]'),
    'words': 'Symbol[\'"\' 12]\n(\n SymbolLine[1 2 3 4 5]\n)\n# Via[1 2 3]\nVia[\n 1000 2000\n\n 3000 # x\n 2000 0 1500 "" ""]\nvia[5000 5000 3000 2000 0 1500 "a b" ""] Via[1 1 1 1 1 1 "" ""]\nVia(100 100 40 20 0 20 "" "")\r\nVIA[9mm 8mm 1mm 1mm 1mm 0.5mm "" ""]\nVia[1e3 .5e4 3000. 2000 0 +1500 "" ""]\n',
    'lines': ''.join(layer(i, n, 'Line[0 0 10000 5000 1000 2000 "clearline"]', 'Line[0 0 1mm 5mil 0 2000 ""]', 'Line[0 0 1 1]', *[f'Arc[{i * 9000} 20000 {4000 + i} 4000 1000 2000 {a} {s} ""]' for i, (a, s) in enumerate([(0, 90), (0, -360), (0, 360), (90, 0), (15, 200), (-44, -91)])], 'Text[1000 2000 0 100 "a b" "clearline"]', 'Text[1000 2000 1 150 "c" ""]', 'Text[1000 2000 -1 33 "" ""]', 'Text[1000 2000 6 x "e" 0x0001]') for i, n in enumerate(['component', 'solder', 'GND', 'x', 'outline', 'route', 'silk', 'silk solder', 'top mask', 'bottom mask', 'paste', 'solderpaste', 'fab', 'bottom', 'TOP'], 1)),
    'polygons': ''.join(layer(i, n, *[f'Polygon{b}"clearpoly"{e}\n (\n [1 1] [2 2] [3 3]\n ' + '\n '.join(f'x [{p}] [9 9]' for p in q) + '\n )' for b, e in ('()', '[]') for q in (['100 200', '9000 200', '9000 5000'], ['100 200', '100 200', '9000 200'], ['1000 1000', '9000 1000', '9000 1000', '9000 9000', '1000 1000'], ['1mil 1mil', '20mil 1mil', '20mil 20mil', '1mil 20mil'], ['1e9 5', '7 1e9', '-1e9 0'])]) for i, n in enumerate(['top', 'solder', 'outline', 'silk', 'a'], 1)),
    'nets': part(PINS[0], PINS[1], PINS[1]) + part(PINS[0], PINS[1], head='Element["" "d" "U-1" "10k" 90000 40000 0 0 0 100 ""]') + part(PINS[0], head='Element["" "d" "R1" "2" 90000 90000 0 0 0 100 ""]') + 'NetList()\n(\n' + ''.join(f'  Net({n})\n  (\n' + ''.join(f'    Connect({c})\n' for c in q) + '  )\n' for n, q in [('"A" "x"', ['"R1-1"', '"R1-2"', '"U-1-2"']), ('"A"', ['"nodash"']), ('"/B~{c}" "x"', ['"U-1-1"', '"R9-1"', '"R1-1"']), ('"A" "x"', ['"U-1-1" "y"'])]) + ')\n',
    'no_page': 'PCB["a" 1 ]\n', 'page_small': 'PCB["a" 10 -5]\n', 'page_old': 'PCB("a" 6000 5000)\n', 'page_huge': 'PCB["a" 90000000 5000]\n', 'page_two': 'PCB["a" 90000 5000]\nPCB["a" 5000 70000]\n',
    'bad_via': 'Via[1 2 3]\n', 'bad_part': 'Element["" 1 2]\n(\n)\n', 'bad_number': 'Via[a 2 3 4 5 6 7 8]\n', 'bad_unit': layer(1, 'top', 'Line[mm 0 1 1 1 1 ""]'), 'open_end': 'Layer(1 "top")\n(\n Line[1 2 3 4 5 6 ""]\n', 'late': '\n' * 19, 'too_late': '\n' * 20, 'far': layer(1, 'top', 'Line[9e6 0 1e9 1 1 1 ""]') + 'Via[1e7 -1e8 3000 1 1 1 "" ""]\n',
}
for n in range(1, 34): own[f'copper_{n}'] = layer(n, 'x', 'Line[0 0 10000 5000 1000 2000 ""]') + part(PINS[0], PADS[0]) + 'Via[1000 2000 3000 2000 0 1500 "" ""]\n'
for k, v in own.items(): boards[k] = v + H if k in ('late', 'too_late') else v if k.startswith(('page', 'no_page')) else H + v

files = []
def put(name, d):
    # Pads of a net without a name are on the next one in KiCad, which has let go of theirs.
    if re.search(r'(?i)net\s*[(\[]\s*(""|[^\s"]*\s*[)\]])', d): return
    if re.search(ONLY, name): open(f'{T}{name}.pcb', 'wb').write(d.encode('latin-1' if name.split('-')[0] in KEPT else 'utf-8')); files.append(f'{T}{name}.pcb')
KEPT = [k for k in boards if k not in own]
if SEED == 1:
    for k, d in boards.items(): put(k, d)
r = random.Random(SEED)
names = sorted(k for k in boards if len(boards[k]) < 90000 and not k.startswith('copper_'))
for i in range(N):
    k = names[i % len(names)]; rows = boards[k].split('\n')
    for _ in range(r.choice([1, 1, 1, 3])):
        n = r.randrange(len(rows)); kind = r.randrange(10)
        if kind == 0: rows.insert(n, rows[n])
        elif kind == 1 and len(rows) > 2: rows.pop(n)
        elif kind == 2: rows[n] = rows[n][:r.randrange(len(rows[n]) + 1)]
        else:
            words = list(re.finditer(r'[^\s\[\]()"]+|"[^"]*"|[\[\]()]', rows[n]))
            if words:
                w = r.choice(words); new = r.choice(['0', '1', '-1', '16', '360', '-360', '1000', '12.7mm', '35mil', '-3.3mm', '0x0180', '"square,onsolder"', '""', '"silk"', '', '[', ']', '(', ')', '99999999', 'x', 'Line', '#', '"'])
                rows[n] = rows[n][:w.start()] + new + rows[n][w.end():]
    put(f'{k}-{SEED}-{i}', '\n'.join(rows))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
