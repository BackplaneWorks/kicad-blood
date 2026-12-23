"""Check Blood route.board_hits against CLI Gerber strokes on connection_width_rules."""
import ctypes as c
import json
from math import hypot
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory


def strokes(board, original):
    ids = re.findall(r'\(gr_text .*?\(layer "F.Cu"\) \(tstamp ([0-9a-f-]+)\)', original)
    with TemporaryDirectory() as out:
        subprocess.run([os.environ.get('KICAD_CLI', 'kicad-cli'), 'pcb', 'export', 'gerbers',
                        '--layers', 'F.Cu', '-o', out + '/', str(board)], check=True)
        gerber = next(Path(out).glob('*.gtl')).read_text()
    # This fixture has six plain copper labels, all plotted in source
    # order using the same 40 um circular aperture. Reject format drift.
    assert '%FSLAX46Y46*%' in gerber and '%MOMM*%' in gerber
    assert '%TA.AperFunction,NonConductor*%\n%ADD11C,0.040000*%' in gerber
    groups = re.findall(r'^D11\*\n(.*?)(?=^D\d+\*)', gerber, re.S | re.M)
    assert len(groups) == len(ids) == 6
    for uid, group in zip(ids, groups):
        edges = []
        last = None
        for line in group.splitlines():
            if not line.startswith('X'):
                continue
            x, y, action = re.fullmatch(r'X(-?\d+)Y(-?\d+)D0([12])\*', line).groups()
            point = int(x), -int(y)
            if action == '1':
                assert last is not None
                edges.append((last, point))
            last = point
        assert edges
        yield uid, edges


def distance(x, y, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    dot = (x - a[0]) * dx + (y - a[1]) * dy
    t = max(0, min(1, dot / max(1, dx*dx + dy*dy)))
    return hypot(x - a[0] - t*dx, y - a[1] - t*dy)


def replay(lib, board):
    ptr = c.POINTER(c.c_uint64)
    lib.kb_doc_open_bytes.argtypes = [c.c_char_p, c.c_size_t, ptr]
    lib.kb_doc_close.argtypes = [c.c_uint64]
    dispatch = lib.kb_doc_engine_dispatch
    dispatch.argtypes = [c.c_uint64, c.c_char_p, c.c_size_t, c.c_char_p, c.c_size_t,
                         c.c_void_p, c.c_size_t, ptr]
    source = board.read_bytes()
    handle = c.c_uint64()
    assert lib.kb_doc_open_bytes(source, len(source), c.byref(handle)) == 1
    op = b'route.board_hits'
    buf = c.create_string_buffer(16384)
    n = c.c_uint64()

    def hit(uid, x, y, mask):
        p = dict(x=x, y=y)
        trace = dict(width=10000, net=0, layers=mask)
        path = [dict(a=p, b=p, trace=trace)]
        raw = json.dumps(dict(net='', path=path, copper=0, edge=0, hole=0)).encode()
        rc = dispatch(handle, op, len(op), raw, len(raw), buf, len(buf), c.byref(n))
        assert rc == 1, rc
        return any(item['uuid'] == uid for item in json.loads(buf.raw[:n.value]))

    positives = negatives = back = errors = 0
    try:
        for uid, edges in strokes(board, source.decode()):
            for a, b in edges:
                x, y = (a[0]+b[0])//2, (a[1]+b[1])//2
                errors += hit(uid, x, y, 4)
                back += 1
                for shift in (0, 32000, -32000):
                    d = min(distance(x, y+shift, u, v) for u, v in edges)
                    expected = d < 25000  # 20 um ink radius plus 5 um probe radius
                    errors += hit(uid, x, y+shift, 1) != expected
                    positives += expected
                    negatives += not expected
    finally:
        assert lib.kb_doc_close(handle) == 1
    print(positives, 'positive,', negatives, 'negative,', back, 'opposite layer,', errors, 'errors')
    assert positives and negatives and errors == 0


if __name__ == '__main__':
    if not __debug__ or len(sys.argv) != 3:
        raise SystemExit('python3 router_text_test.py LIBRARY connection_width_rules.kicad_pcb')
    replay(c.CDLL(str(Path(sys.argv[1]).resolve())), Path(sys.argv[2]))
