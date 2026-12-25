#!/usr/bin/env python3
"""pcb import of Protel Autotrax and Easytrax boards against KiCad: test/parity/autotrax_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, small ones for the things few boards have, and copies of all of them with a word changed, a line lost or a line twice.
KICAD_REF is KiCad's source, N the number of changed files (120), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/autotrax-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '120')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read().decode('latin-1') for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/autotrax/**/*.PCB', recursive=True))}
if not boards: sys.exit('no boards under ' + REF)

H, E = 'PCB FILE 4\n', 'ENDPCB\n'
def item(kind, *rows): return kind + '\n' + ''.join(str(r) + '\n' for r in rows)
def part(ref='U1', kind='DIP', value='74', at='1000 1000 1 1', name='900 900 60 0 10 7', worth='900 800 60 0 10 7', items=()): return f'COMP\n{ref}\n{kind}\n{value}\n{worth}\n{name}\n{at}\n' + ''.join(items) + 'ENDCOMP\n'
def net(name, *pins): return f'NETDEF\n{name}\n[\nU1\n(\n]\n\n(\n{{\nx-1\n}}\n' + ''.join(p + '\n' for p in pins) + ')\n'
def pad(x, y, u, v, s, d, l, n, f=1, k='CP'): return item(k, f'{x} {y} {u} {v} {s} {d} {f} {l}', n)
def every(k): return [
    *[item(k + 'T', f'{100 * i} 100 {100 * i + 50} {50 * i} {i} {i}') for i in range(15)], *[item(k + 'A', f'{200 * i} 500 {50 + i} {i} 8 {1 + i % 13}') for i in range(-1, 17)],
    *[item(k + 'V', f'{100 * i} 700 {u} {d}') for i, (u, d) in enumerate([(50, 28), (20, 28), (0, 0), (50, 0), (28, 28), (12.7, .5)])],
    *[pad(100 * i, 900 + 10 * s, u, v, s, d, l, f'{i}', k=k + 'P') for i, (s, u, v, d, l) in enumerate([(s, u, v, d, l) for s in range(8) for u, v, d, l in ((60, 60, 30, 13), (60, 90, 30, 1), (90, 60, 0, 1), (60, 60, 0, 6), (60, 60, 0, 13), (0, 0, 30, 6))] + [(1, 60, 60, 30, l) for l in range(14)])], pad(0, 0, 50, 50, 1, 25, 13, 'p', 2, k + 'P'), pad(0, 0, 50, 50, 1, 25, 13, 'p', 3, k + 'P'),
    *[item(k + 'F', f'{200 * i} 1500 {200 * i + 100} {1600 - 30 * i} {i}') for i in range(15)], *[item(k + 'S', f'{200 * i} {2000 + i} {40 + i} {i} {i % 12} {i % 14}', f'text {i}') for i in range(22)], item(k + 'S', '5 5 0 0 0 7', ''), item(k + 'S', '5 5 5 0 0', 'FT'), item(k + 'X', '1 2 3')]
KEEP = [item('FT', f'{a} {b} 10 12') for a, b in (('0 0', '1000 0'), ('1000 0', '1000 1000'), ('1000 1000', '0 1000'), ('0 1000', '0 0'))]
own = {
    'free': H + ''.join(every('F')) + E, 'part': H + part(items=every('C')) + E, 'easytrax': 'PCB FILE 5 x\n' + part(items=every('C')[:20]) + E, 'crlf': (H + part(items=every('C')[30:50]) + E).replace('\n', ' \r\n'),
    'labels': H + ''.join(part(f'U{i}', at=f'{1000 * i} {-50 * i} {i} {4 - i}', name=f'{100 * i} 5 {i * 20} {r} {i} {i + 5}', worth=f'5 {-70 * i} 50 {r + 16} 10 {i * 3}') for i, r in enumerate((0, 1, 2, 3, 16, 17, 18, 19))) + part('', '', '', name='1 2 3', worth='', at='') + part('U99', at='1 2') + part('U98', at='1') + E,
    'keepout_edge': H + ''.join(KEEP) + item('FV', '500 500 50 28') + E, 'keepout_out': H + ''.join(KEEP) + item('FV', '1000.5 500 50 28') + E, 'keepout_touch': H + ''.join(KEEP) + item('FV', '1000 1000 50 28') + E, 'keepout_board': H + ''.join(KEEP) + item('FT', '0 0 5 5 1 11') + E,
    'keepout_part': H + ''.join(KEEP) + part(at='1 1', items=[item('CT', '0 0 5 5 1 12')]) + E, 'keepout_arc': H + item('FA', '500 500 500 15 10 12') + item('FV', '0 500 50 28') + E, 'keepout_quarter': H + item('FA', '500 500 500 3 10 12') + item('FV', '500 500 50 28') + E, 'keepout_text': H + item('FS', '1 2 50 0 5 12', 'x') + E, 'keepout_fill': H + item('FF', '0 0 500 500 12') + part(items=[pad(5, 5, 50, 50, 1, 5, 13, '1')]) + E,
    'nets': H + part(items=[pad(0, 0, 50, 50, 1, 25, 13, n) for n in ('1', '2', '2', 'A-B', '')]) + part('U-2', items=[pad(0, 0, 50, 50, 1, 25, 13, n) for n in ('1', '2-1')]) + part('U', items=[pad(0, 0, 50, 50, 1, 25, 13, '2-1')]) + part('U3') * 2 + part('U4', items=[pad(0, 0, 50, 50, 1, 25, 13, '1')]) * 2 + net('GND', 'U1-1', 'U1-2', 'U1-A-B', 'U1-', '-1', 'x', 'U-2-1') + net('', 'U1-1') + net('/a b~{c}', 'U-2-2-1', 'U3-1', 'U4-1', 'U1-1', '  U-2-1  ') + net('GND', 'U1-1') + 'NETDEF\nLAST\n(\nU1-2\nENDPCB\n' + item('FT', '1 2 3 4 5 1'),
    'names': H + ''.join(part(f'R{i}', n, n) for i, n in enumerate(('a:b', 'a/b', 'a b', '"q"', '\u00b5\u00e9', 'x\\y', '${REFERENCE}', '{x}'))) + item('FS', '1 2 50 0 5 7', '\u00c4 "b" ${x} \\n') + E, 'numbers': H + item('FT', '1e2 .5 3.7x abc 5. 1x') + item('FT', '-1 +2 3 4 -5 01') + item('FT', '1 2 3 4 1e3 6.9') + item('FT\t', ' \t1  2\t3 4 5 6 7') + E,
    'short': H + ''.join(item('F' + k, '1 2') for k in 'TAVPFS') + 'NETDEF', 'blank': '\n\n# x\n  \n' + H, 'late': '# x\n' * 1022 + H, 'too_late': '# x\n' * 1025 + H, 'other': 'PCB FILE 6\n', 'only': H, 'empty': '', 'twice': H + H + item('ft', '1 2 3 4 5 1') + item('FT', '1 2 3 4 5 1') + E + item('FT', '1 2 3 4 5 1'), 'deep': H + item('FT', '1 2 3 4 5 3') + part(items=[item('CT', '1 2 3 4 5 10')]) + E, 'low': H + item('FT', '-100 -200 30 -40 5 1') + E,
}
boards.update(own)

files = []
def put(name, d):
    if re.search(ONLY, name): open(f'{T}{name}.PCB', 'wb').write(d.encode('utf-8' if name.split('-')[0] == 'names' and SEED % 2 else 'latin-1')); files.append(f'{T}{name}.PCB')
if SEED == 1:
    for k, d in boards.items(): put(k, d)
r = random.Random(SEED)
names = sorted(k for k in boards if len(boards[k]) < 20000)
for i in range(N):
    k = names[i % len(names)]; rows = boards[k].split('\n')
    for _ in range(r.choice([1, 1, 2, 5])):
        n = r.randrange(len(rows)); kind = r.randrange(10)
        if kind == 0: rows.insert(n, rows[n])
        elif kind == 1 and len(rows) > 2: rows.pop(n)
        elif kind == 2: rows[n] = rows[n][:r.randrange(len(rows[n]) + 1)]
        else:
            words = list(re.finditer(r'\S+', rows[n]))
            if words: w = r.choice(words); rows[n] = rows[n][:w.start()] + r.choice(['0', '1', '2', '3', '5', '6', '7', '11', '12', '13', '-1', '16', '1000', '12.7', '-33.3', '', 'x', 'FT', 'CP', 'COMP', 'ENDCOMP', '(', ')', '{', '[']) + rows[n][w.end():]
    put(f'{k}-{SEED}-{i}', '\n'.join(rows))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
