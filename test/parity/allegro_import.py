#!/usr/bin/env python3
"""pcb import of Allegro boards against KiCad: test/parity/allegro_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, two of them with layers sent elsewhere, and copies of the small ones with a few numbers changed.
The large boards take KiCad half a minute each: BIG=1 has them too. KICAD_REF is KiCad's source, N the number of changed files (40),
SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, json, os, random, re, shutil, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/allegro-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '40')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {}
for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/allegro/boards/*/*.brd')):
    if os.path.getsize(f) < 5_000_000 or os.environ.get('BIG'): boards[os.path.basename(os.path.dirname(f))] = open(f, 'rb').read()
if not boards: sys.exit('no boards under ' + REF)

files = []
def put(name, data, ways=None):
    if not re.search(ONLY, name): return
    p = T + name + '.brd'; open(p, 'wb').write(data); files.append(p)
    if ways is not None: json.dump(ways, open(p + '.map', 'w'))
if SEED == 1:
    for k, d in boards.items(): put(k, d)
    for k in ('mainBoard2', 'rects'):
        put(k + '-mapped', boards[k], {'TOP': 'B.Cu', 'BOTTOM': 'F.Cu', 'Board Geometry.Outline': 'User.3', 'Package Geometry.Assembly Top': 'F.CrtYd', 'Board Geometry.Silkscreen Top': 'Cmts.User', 'DIMENSION': 'Nowhere', 'NCROUTE_PATH': 'In1.Cu', 'NOT THERE': 'F.SilkS'})
r = random.Random(SEED)
small = sorted(k for k, d in boards.items() if 10_000 < len(d) < 1_500_000)
for i in range(N):
    k = r.choice(small); d = bytearray(boards[k])
    for _ in range(r.choice([1, 1, 3, 10])):
        # Beyond the head, so that the file is still a board.
        at = 4 * r.randrange(0x400, len(d) // 4); old = struct.unpack_from('<i', d, at)[0]
        new = r.choice([0, 1, -1, old + 1, old ^ 1 << r.randrange(31), old * 2, r.randrange(1 << 20)])
        struct.pack_into('<I', d, at, new & 0xffffffff)
    put(f'{k}-{SEED}-{i}', bytes(d))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
