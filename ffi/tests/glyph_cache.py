"""Exercise in-memory C ABI footprint edits. Usage: glyph_cache.py LIB tinytapeout-demo.kicad_pcb"""
import ctypes as c
import math
from pathlib import Path
import re
import sys
import uuid

lib = c.CDLL(str(Path(sys.argv[1]).resolve()))
board = Path(sys.argv[2])
U, I = c.c_uint64, c.c_int64
doc = U()


def string(s):
    b = s.encode()
    return b, c.c_size_t(len(b))


def parts():
    n = U()
    assert lib.kb_doc_serialize(doc, None, 0, c.byref(n)) == -5
    data = c.create_string_buffer(n.value)
    assert lib.kb_doc_serialize(doc, data, n, c.byref(n)) == 1
    return {re.search(r'\(uuid "([^"]+)"', block)[1]: block
            for block in re.split(r'\n\t(?=\()', data.raw.decode()) if block.startswith('(footprint ')}


def angles(block):
    for child in re.split(r'\n\t\t(?=\()', block):
        if child.startswith(('(pad ', '(property ', '(fp_text ')):
            at = re.search(r'\(at ([^)]+)\)', child)
            if at:
                args = at[1].replace('unlocked', '').split()
                yield child.split()[0], args[:2], float(args[2]) if len(args) > 2 else 0


def badge(block):
    cache = block.split('(render_cache "ES0000??" ')[1].split('\n\t\t\t)')[0]
    return float(cache.split()[0]), [(float(x), float(y)) for x, y in re.findall(r'\(xy (\S+) ([^)]*)\)', cache)]


def check():
    before = parts()
    key, = [u for u, b in before.items() if '(render_cache "ES0000??"' in b]
    initial, pts = badge(before[key])
    assert pts
    for deg in (0, 45, 90):
        tx, rev = U(), U()
        assert lib.kb_tx_begin(doc, *string(""), *string("pose"), c.byref(tx)) == 1
        for uid in before:
            v = uuid.UUID(uid).int
            args = doc, tx, U(v >> 64), U(v)
            if deg:
                assert lib.kb_tx_rotate(*args, I(deg * 1000000), I(140000000), I(110000000)) == 1
            else:
                assert lib.kb_tx_move(*args, I(3000000), I(1000000)) == 1
        assert lib.kb_tx_commit(doc, tx, c.byref(rev)) == 1
        after = parts()
        total = pads = 0
        for uid in before:
            for (kind, pos, a), (other, newpos, b) in zip(angles(before[uid]), angles(after[uid]), strict=True):
                assert (kind, pos) == (other, newpos) and abs(math.remainder(b-a-deg, 360)) < 1e-6
                total += 1
                pads += kind == '(pad'
        assert total > pads > 0
        angle, actual = badge(after[key])
        assert abs(math.remainder(angle-initial-deg, 360)) < 1e-6
        co, si = math.cos(math.radians(deg)), math.sin(math.radians(deg))
        for (x, y), p in zip(pts, actual, strict=True):
            expected = (140+(x-140)*co+(y-110)*si, 110+(y-110)*co-(x-140)*si) if deg else (x+3, y+1)
            assert math.dist(p, expected) < 0.000001, (p, expected)
        assert lib.kb_undo(doc, *string("")) == 1 and parts() == before
        print(f"{deg} degrees, {pads} pads, {total-pads} texts, {len(pts)} cached vertices and undo passed")


assert lib.kb_doc_open(*string(str(board.resolve())), c.byref(doc)) == 1
try:
    check()
finally:
    assert lib.kb_doc_close(doc) == 1
