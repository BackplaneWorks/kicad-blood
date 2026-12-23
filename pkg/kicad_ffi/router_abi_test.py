"""Run with python3 router_abi_test.py LIBRARY BOARD... on in-memory handles."""
from collections import defaultdict
import ctypes as c
from decimal import Decimal
import json
from pathlib import Path
import re
import sys
from uuid import UUID


def spans(text):
    for body in re.findall(r'^\t\(segment\n(.*?)^\t\)', text, re.M | re.S):
        t = dict(re.findall(r'\((\w+) (.*)\)', body))
        if t.keys() != {'start', 'end', 'width', 'layer', 'net', 'uuid'}:
            continue
        a, b = [tuple(map(Decimal, t[k].split())) for k in ('start', 'end')]
        yield t['uuid'].strip('"'), a, b, (t['width'], t['layer'], t['net'])


def pair(text):
    joints = defaultdict(list)
    for uid, a, b, style in spans(text):
        joints[a, style].append((uid, b))
        joints[b, style].append((uid, a))
    for ((x, y), style), items in joints.items():
        if len(items) != 2:
            continue
        (i, a), (j, b) = items
        u, v = a[0] - x, a[1] - y
        r, s = b[0] - x, b[1] - y
        if u*s == v*r and u*r + v*s < 0:
            return i, j, {a, b}, style
    raise ValueError('no collinear pair')


def replay(lib, board):
    data, size, u64 = c.c_char_p, c.c_size_t, c.c_uint64
    ptr = c.POINTER(u64)
    lib.kb_doc_open_bytes.argtypes = [data, size, ptr]
    lib.kb_doc_engine_dispatch.argtypes = [u64, data, size, data, size, data, size, ptr]
    lib.kb_doc_serialize.argtypes = [u64, data, size, ptr]
    lib.kb_tx_begin.argtypes = [u64, data, size, data, size, ptr]
    lib.kb_tx_rollback.argtypes = [u64, u64]
    lib.kb_hold.argtypes = [u64, u64, u64, c.c_uint32]
    lib.kb_undo.argtypes = [u64, data, size]
    lib.kb_doc_close.argtypes = [u64]
    original = board.read_bytes()
    keep, remove, ends, style = pair(original.decode())
    handle = u64()
    assert lib.kb_doc_open_bytes(original, len(original), c.byref(handle)) == 1

    def serialize():
        n = u64()
        assert lib.kb_doc_serialize(handle, None, 0, c.byref(n)) == -5
        buf = c.create_string_buffer(n.value)
        assert lib.kb_doc_serialize(handle, buf, len(buf), c.byref(n)) == 1
        return buf.raw

    def begin(name):
        tx = u64()
        assert lib.kb_tx_begin(handle, name, len(name), b'route', 5, c.byref(tx)) == 1
        return tx.value

    def call(tx, op=b'route.optimize.commit', expected=1):
        raw = json.dumps(dict(tx=tx, base_seq=0, keep=keep, remove=remove)).encode()
        args = (handle, op, len(op), raw, len(raw))
        n = u64()
        rc = lib.kb_doc_engine_dispatch(*args, None, 0, c.byref(n))
        if rc == -5:
            assert serialize() == original
            buf = c.create_string_buffer(n.value)
            rc = lib.kb_doc_engine_dispatch(*args, buf, len(buf), c.byref(n))
            if rc == 1:
                assert expected == 1
                return json.loads(buf.raw)
        assert rc == expected and expected != 1, (board, rc, expected)

    try:
        tx, other = begin(b'power'), begin(b'rf')
        preview = call(tx, b'route.optimize.preview')
        assert preview['actor_id'] == 'power'
        assert preview['touched_uuids'] == [keep, remove]
        assert serialize() == original
        for item in (keep, remove):
            uid = UUID(item).int
            args = handle, uid >> 64, uid & (2**64-1)
            assert lib.kb_hold(*args, 1) == 1
            call(tx, expected=-10)
            assert serialize() == original
            assert lib.kb_hold(*args, 0) == 1
        assert call(tx) == preview
        call(tx, expected=-11)
        call(other, expected=-9)
        assert lib.kb_tx_rollback(handle, other) == 1
        changed = serialize()
        assert remove.encode() not in changed
        assert preview['replacement'].encode() in changed
        _, a, b, new_style = next(spans('\t' + preview['replacement']))
        assert {a, b} == ends and style == new_style
        assert lib.kb_undo(handle, b'power', 5) == 1
        assert serialize() == original
    finally:
        assert lib.kb_doc_close(handle) == 1
    call(tx, expected=-1)
    print(board.name, 'preview, both holds, merge geometry, stale, undo and close passed')


if __name__ == '__main__':
    if not __debug__ or len(sys.argv) < 3:
        raise SystemExit(__doc__)
    lib = c.CDLL(str(Path(sys.argv[1]).resolve()))
    for path in sys.argv[2:]:
        replay(lib, Path(path))
