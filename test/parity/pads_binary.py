#!/usr/bin/env python3
"""pcb import of binary PADS boards against KiCad: test/parity/pads_binary.py BLOOD_CLI KICAD_CLI

KiCad's own test boards as they are, and with a word changed in the list of sections, in a row of a section or in the settings.
KICAD_REF is KiCad's source, N the number of changed files (120), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, shutil, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/pads-binary-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '120')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f)[:-4]: open(f, 'rb').read() for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/pads/**/*.pcb', recursive=True))}
if not boards: sys.exit('no boards under ' + REF)


def sections(d):
    """The start and size of each section, the way KiCad finds them."""
    u = lambda at: struct.unpack_from('<I', d, at)[0]
    v, n = d[2] | d[3] << 8, u(26)
    s = [(u(10 + 16 * i), u(14 + 16 * i)) for i in range(n)]
    row = {41: 180 if v == 0x2017 else 188, 42: 80, 45: 116 if v == 0x2017 else 124, 46: 32 if v <= 0x2019 else 40, 47: 24, 48: 48 if v <= 0x2019 else 856 if v <= 0x2022 else 864, 65: 28, 66: 28 if v <= 0x2022 else 280, 74: 276}
    at, out, live = 6 + n * 16, {}, {}
    def take(t, size):
        nonlocal at
        out[t] = (at, size); at += size
    for t in range(2, 28): take(t, s[t][1])
    paged = [t for t in (65, 66, 45, 46, 47, 48, 41, 42, 74) if t < n]
    page = out[26][0] + (s[26][0] - sum(s[t][1] for t in paged)) * 12
    for t in paged: live[t] = sum(u(page + 12 * k + 8) for k in range(s[t][1])); page += 12 * s[t][1]
    take(29, s[29][1])
    for t in (41, 42, 45, 46, 47, 48): take(t, live[t] * row[t])
    a = out[46][0]; rules = sum(u(a + k * row[46]) < 0x80000000 and u(a + k * row[46] + 4) != 0 for k in range(live[46]))
    take(49, s[49][1]); at += rules * 4
    for t in (51, 50, *range(52, 65)): take(t, s[t][1])
    for t in (65, 66): take(t, live[t] * row[t])
    for t in (67, 68): take(t, s[t][1])
    take(69, s[69][1] + 12)
    return {t: q for t, q in out.items() if q[1] >= 4}, n


USED = [4, 5, 8, 9, 10, 11, 12, 13, 14, 15, 17, 22, 23, 24, 25, 26, 27, 29, 48, 49, 52, 53, 54, 60, 61, 62, 63, 64, 68, 69]
files = []
def put(name, d):
    if re.search(ONLY, name): open(f'{T}{name}.pcb', 'wb').write(d); files.append(f'{T}{name}.pcb')
if SEED == 1:
    for k, d in boards.items(): put(k, d)
r = random.Random(SEED)
names = sorted(boards, key=lambda k: (len(boards[k]), k))
for i in range(N):
    k = names[i % len(names)]; d = bytearray(boards[k]); where, n = sections(d)
    kind = r.randrange(12)
    if kind == 0: at = 10 + 16 * r.randrange(n) + 4 * r.randrange(2); what = f'list{(at - 10) // 16}'
    elif kind == 1: at = 6 + n * 16 + where.get(2, (0, 0))[1] + 4 * r.randrange(25); what = 'settings'
    elif kind == 2: at = 2; what = 'version'
    elif kind == 3: at = r.choice([len(d) - 4, len(d) - 42, r.randrange(0, len(d) - 4)]); what = 'any'
    else: t = r.choice([t for t in USED if t in where]); at = where[t][0] + 4 * r.randrange(where[t][1] // 4); what = f'section{t}'
    old = struct.unpack_from('<I', d, at)[0]
    if what == 'version': new = r.choice([0x2017, 0x2019, 0x2021, 0x2022, 0x2023, 0x2024, 0x2025, 0x2026, 0x2027])
    else: new = r.choice([0, 1, 2, 0xffffffff, old + 1, old - 1, old ^ 1 << r.randrange(32), old ^ 1 << r.randrange(8), r.randrange(1 << r.randrange(1, 33)), 0x20, 0x41414141]) & 0xffffffff
    if what == 'version': struct.pack_into('<H', d, at, new)
    else: struct.pack_into('<I', d, at, new)
    put(f'{k}-{SEED}-{i}-{what}-{at:x}-{new:x}', d)
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
