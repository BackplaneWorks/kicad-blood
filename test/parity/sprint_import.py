#!/usr/bin/env python3
"""pcb import of Sprint Layout boards against KiCad: test/parity/sprint_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, files of versions 1 to 6 with every kind of thing in them, made at random, and copies of small boards with some bytes changed.
KICAD_REF is KiCad's source, N the number of made and changed files (60 each), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, shutil, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/sprint-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '60')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
boards = {os.path.basename(f): open(f, 'rb').read() for f in sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/sprint_layout/**/*.lay*', recursive=True))}
if not boards: sys.exit('no boards under ' + REF)

LINE, PIN, WORDS, POLY, ROUND, PATH, TEXT, LAND = range(1, 9)

class File:
    def __init__(s, v): s.v = v
    def n(s, k): return struct.pack('<I' if s.v >= 3 else '<H', k & (0xffffffff if s.v >= 3 else 0xffff))
    def i(s, k): return struct.pack('<i', k) if s.v >= 3 else struct.pack('<h', max(-32768, min(32767, k)))
    def c(s, x):
        # Coordinates are given in hundredths of a millimetre.
        return struct.pack('<f', x * (100 if s.v == 6 else 1)) if s.v >= 5 else struct.pack('<i', int(x)) if s.v >= 3 else struct.pack('<h', max(-32768, min(32767, int(x))))
    def words(s, t): t = t if isinstance(t, bytes) else t.encode(); return struct.pack('<I', len(t)) + t
    def field(s, t, room): t = (t if isinstance(t, bytes) else t.encode())[:room]; return bytes([len(t)]) + t.ljust(room, b'\0')
    def points(s, all): return s.n(len(all)) + b''.join(s.c(x) + s.c(y) for x, y in all)
    def thing(s, kind, x=0, y=0, outer=0, inner=0, width=0, layer=1, shape=0, owner=0, start=0, shown=0, clear=0, across=0, down=0, keep=0, turn=0, plated=0, open=1, text='', mark='', groups=(), points=(), kids=(), part=None, kid=False):
        v, i32, z = s.v, lambda k: struct.pack('<i', k), lambda n: b'\0' * n
        out = bytes([kind]) + s.c(x) + s.c(y) + s.c(outer) + s.c(inner) + s.i(width) + z(1) + bytes([layer, shape])
        if v >= 5: out += z(4) + struct.pack('<H', owner) + z(1) + i32(start) + z(5) + bytes([shown]) + i32(clear) + z(5) + bytes([across, down, keep]) + i32(turn) + bytes([plated, open]) + z(18) + (b'' if kid else s.words(text) + s.words(mark))
        elif v == 4: out += z(7) + i32(start) + z(5) + bytes([shown]) + i32(clear) + z(9) + bytes([across, down, keep]) + z(18) + (b'' if kid else s.words(text))
        elif kind == WORDS: out += s.field(text, 15) + z(7) + struct.pack('<h', max(-32768, min(32767, turn))) + z(25 if v == 3 else 10)
        elif v == 3: out += z(23) + i32(start) + z(3) + bytes([across, down]) + z(1) + i32(clear) + z(13)
        else: out += z(35)
        if v >= 2 and not kid: out += s.n(len(groups)) + b''.join(s.n(g) for g in groups)
        if kind in (POLY, PATH) or (kind in (PIN, LAND) and v >= 5): out += s.points(points)
        elif kind == PIN and v >= 3: out += b'\xff' * 4
        elif kind == TEXT:
            out += struct.pack('<I', len(kids)) + b''.join(s.thing(kid=True, **k) for k in kids)
            if v >= 6 and shape == 1: a, package, note = part or (0, '', ''); out += z(9) + struct.pack('<d', a) + s.words(package) + s.words(note) + z(1)
        return out
    def board(s, things, size=(5000, 4000), planes=(0,) * 7, inside=0):
        size = struct.pack('<II', *(int(k * (100 if s.v == 6 else 1)) for k in size))
        out = size if s.v < 3 else s.field('b', 30) + b'\0' * 4 + size + bytes(planes) + (b'\0' * 479 + bytes([inside]) if s.v >= 5 else b'\0' * (471 if s.v == 4 else 463))
        out += s.n(len(things)) + b''.join(s.thing(**t) for t in things)
        if s.v >= 3: out += b''.join(s.n(2) + s.n(1) + s.n(2) for t in things if t['kind'] in (PIN, LAND))
        return out
    def file(s, *all):
        out = bytes([s.v, 0x33, 0xaa, 0xff]) + (s.n(len(all)) if s.v >= 3 else b'') + b''.join(all)
        return out + (b'\0' * 4 + s.field('p', 100) + s.field('a', 100) + s.field('c', 100) + s.words('x') if s.v >= 4 else b'')

TEXTS = ['R1', 'Ab~{c}', 'two\nlines', ' ', '', '\u0416\u00e4 \u03a9', b'\xcf\xeb\xe0\xf2\xe0', b'M\xfcller', b'\x98\xe9', b'a\x80\xb9\xa8', '"q" \\n', 'x' * 40, '{slash}', 'A B  ']
def things(r, v, k=None):
    pick, near = r.choice, lambda s=2000: round(r.uniform(-s, s) if r.random() < .5 else r.randrange(-s, s, 50), 3)
    x, y, layer = near() + 2500, near() + 2000, pick([1, 1, 2, 2, 3, 3, 4, 5, 6, 7, 0, 9])
    kind = k or pick([LINE, PIN, WORDS, POLY, ROUND, PATH, LAND] + [TEXT] * (v >= 3))
    owner = pick([0, 0, 1, 2, 3, 65535]) if v >= 5 else 0
    t = dict(kind=kind, x=x, y=y, layer=layer, owner=owner, clear=pick([0, 0, 40, 4000, -5]), groups=r.sample([1, 2, 3, 4, 900], pick([0, 0, 1, 2, 3])), shown=pick([0, 1]))
    if kind == LINE: t.update(outer=x + near(500), inner=y + near(500), width=pick([0, 1, 20, 2000, -3]))
    elif kind in (PIN, LAND):
        w, h, a = r.uniform(20, 200), r.uniform(20, 200), pick([0, 0, 90, 45, 180, 270, 33.3])
        import math
        c, s = math.cos(math.radians(a)), math.sin(math.radians(a)); spot = lambda p, q: (round(x + p * c - q * s, 2), round(y + p * s + q * c, 2))
        n = pick([2, 4, 8]) if kind == PIN else 4
        t['points'] = pick([[], {2: [spot(-w, 0), spot(w, 0)], 4: [spot(-w, h), spot(w, h), spot(w, -h), spot(-w, -h)], 8: [spot(-w, h / 2), spot(-w / 2, h), spot(w / 2, h), spot(w, h / 2), spot(w, -h / 2), spot(w / 2, -h), spot(-w / 2, -h), spot(-w, -h / 2)]}[n], [spot(0, 0)]] if r.random() < .3 else [{2: [spot(-w, 0), spot(w, 0)], 4: [spot(-w, h), spot(w, h), spot(w, -h), spot(-w, -h)]}.get(n, [spot(k * 9, k % 3 * 7) for k in range(8)])])
        t.update(outer=round(w, 1), inner=pick([0, 15, 40, round(h, 1)]), shape=r.randrange(11), plated=pick([0, 1]), open=pick([0, 1, 1]), across=pick([0, 0, 1]), start=pick([0, 0x55, 0xaa, 0xff, -1431655766, 0x55000000]), turn=pick([0, 40, 55, 400000]))
    elif kind in (POLY, PATH):
        t.update(points=[(round(x + near(600), 2), round(y + near(600), 2)) for _ in range(pick([0, 1, 2, 3, 4, 7]))], width=pick([0, 5, 20, 2000, -4]), keep=pick([0, 0, 1]))
        if t['points'] and r.random() < .3: t['points'].append(pick(t['points']))
    elif kind == ROUND: o = r.uniform(10, 600); t.update(outer=round(o, 2), inner=round(o - pick([0, 10, 20.5, 700, -5]), 2), start=pick([0, 0, 30, 90, 270, 360, -45, 90000, 45500]), width=pick([0, 0, 60, 90, 180, 359, 400, 180000, 12345, -30]))
    else:
        t.update(text=pick(TEXTS), across=pick([0, 0, 1]), down=pick([0, 0, 1]), turn=pick([0, 0, 90, 180, 270, 45, -30, 400]), start=pick([0, 1, 2, 3]), outer=pick([0, 100, 150, 173.3]), inner=pick([0, 1, 2]), width=pick([0, 1, 2]))
        if kind == WORDS: t['width'] = pick([-133, -200, 100, 0, -5000])
        else:
            t.update(shape=pick([0, 0, 1, 1, 2, 3]), mark=pick(['', 'value', b'\xe9']), part=(pick([0, 90, 180, 270, 45, 12.34, -90, 725]), pick(['', 'DIP8', b'\xc4']), pick(['', 'note', b'\xcf'])))
            t['kids'] = pick([[], [dict(kind=PATH, points=[(x + near(100), y + near(50)) for _ in range(4)]) for _ in range(3)], [dict(kind=LINE, x=x, y=y, outer=x + 50, inner=y + 20)], [dict(kind=ROUND, x=x, y=y, outer=5, inner=2)]])
    return t
def made(r, v, n):
    all = [things(r, v) for _ in range(n)]
    if r.random() < .5: all = [t for t in all if t['layer'] != 7]
    if r.random() < .6:
        # An outline in pieces, some of them the other way round, one of them twice.
        c = [(0, 0), (4000, 0), (4000, 2500.3), (1000, 3000), (0, 3000)]; side = [(c[k], c[(k + 1) % 5]) for k in range(5)]; side.append(r.choice(side)); r.shuffle(side)
        for a, b in side:
            if r.random() < .5: a, b = b, a
            all.append(dict(kind=LINE, x=a[0], y=a[1], outer=b[0], inner=b[1], layer=7) if r.random() < .5 else dict(kind=PATH, points=[a, ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2), b], layer=7))
    return dict(things=all, size=r.choice([(5000, 4000), (0, 0), (300.5, 77)]), planes=[r.choice([0, 0, 1]) for _ in range(7)] if r.random() < .6 else (0,) * 7, inside=r.choice([0, 0, 1]))

files = []
def put(name, d):
    if re.search(ONLY, name): open(T + name, 'wb').write(d); files.append(T + name)
if SEED == 1:
    for k, d in boards.items(): put(k, d)
    one = random.Random(7)
    for v in range(7):
        f = File(v)
        for k in range(1, 9): put(f'kind{k}-v{v}.lay', f.file(f.board([things(one, v, k) for _ in range(12)])))
        put(f'two-v{v}.lay6', f.file(*[f.board(**made(one, v, 4)) for _ in range(2 if v >= 3 else 1)])); put(f'empty-v{v}.lay', f.file(f.board([]))); put(f'bare-v{v}.lay', f.file(f.board([], (0, 0)))); put(f'none-v{v}.lay', f.file())
        put(f'words-v{v}.lay', f.file(f.board([dict(kind=k, text=t, x=700, y=900 + 90 * i, outer=100, inner=1, width=-133 if k == WORDS else 1, shape=0) for i, t in enumerate(TEXTS) for k in ((WORDS, TEXT) if v >= 3 else (WORDS,))])))
    put('short.lay', b'\x06\x33\xaa'); put('v7.lay', b'\x07\x33\xaa\xff' + b'\0' * 9); put('other.lay6', b'hello there'); put('many.lay', b'\x06\x33\xaa\xff' + struct.pack('<I', 101)); put('nil.lay', b'')
r = random.Random(SEED)
for i in range(N): v = r.choice([1, 2, 3, 4, 5, 6, 6, 6]); f = File(v); put(f'made{v}-{SEED}-{i}.lay', f.file(f.board(**made(r, v, r.choice([3, 8, 20])))))
small = sorted(k for k in boards if len(boards[k]) < 200000)
for i in range(N):
    k = small[i % len(small)]; d = bytearray(boards[k])
    for _ in range(r.choice([1, 2, 5, 20])): p = r.randrange(520, len(d)); d[p] = r.choice([0, 1, 2, 3, 7, 8, 255, d[p] ^ 1, d[p] ^ 128, r.randrange(256)])
    if r.random() < .1: d = d[:r.randrange(len(d))]
    put(f'{k[:-5]}-{SEED}-{i}.lay6', bytes(d))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode
if not bad: shutil.rmtree(T)
sys.exit(bad)
