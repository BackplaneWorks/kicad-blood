"""Run with python3 zone_abi_test.py LIBRARY BOARD... on in-memory handles."""
import ctypes as c
import json
from pathlib import Path
import sys
from uuid import UUID


def replay(lib, board):
    u64, size, data = c.c_uint64, c.c_size_t, c.c_char_p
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
    handle = u64()
    assert lib.kb_doc_open_bytes(original, len(original), c.byref(handle)) == 1

    def call(op, request, expect=1):
        raw = json.dumps(request).encode() if not isinstance(request, bytes) else request
        args = (handle, op, len(op), raw, len(raw))
        needed = u64()
        rc = lib.kb_doc_engine_dispatch(*args, None, 0, c.byref(needed))
        if rc != -5:
            assert rc == expect and expect != 1, (op, rc, expect)
            return
        buf = c.create_string_buffer(needed.value)
        rc = lib.kb_doc_engine_dispatch(*args, buf, len(buf), c.byref(needed))
        assert rc == expect, (op, rc, expect)
        return buf.raw[:needed.value]

    def begin(name):
        tx = u64()
        assert lib.kb_tx_begin(handle, name, len(name), b'zone', 4, c.byref(tx)) == 1
        return tx.value

    def serialize():
        n = u64()
        assert lib.kb_doc_serialize(handle, None, 0, c.byref(n)) == -5
        buf = c.create_string_buffer(n.value)
        assert lib.kb_doc_serialize(handle, buf, len(buf), c.byref(n)) == 1
        return buf.raw

    query = b'kiapi.backplane.v2.QueryNetPoursAndIslands'
    try:
        call(b'zone.patch', b'{', -3)
        rows = json.loads(call(query, {'layer': 'F.Cu'}))
        row = next(x for x in rows if x['pours'] and not x['keepout'])
        uid = UUID(row['uuid']).int
        hi, lo = uid >> 64, uid & (2**64 - 1)
        edit = {k: row[k] for k in ('uuid', 'layer', 'pours')}
        pts = edit['pours'][0]['points']
        pts.append(pts.pop(0))
        preview = call(b'zone.patch', edit)
        assert preview.startswith(b'(zone') and row['uuid'].encode() in preview
        assert serialize() == original
        tx, other = begin(b'power'), begin(b'rf')
        cmd = dict(tx=tx, base_seq=0, replacements=[edit])
        assert lib.kb_hold(handle, hi, lo, 1) == 1
        call(b'zone.commit', cmd, -10)
        assert serialize() == original
        assert lib.kb_hold(handle, hi, lo, 0) == 1
        assert json.loads(call(b'zone.commit', cmd)) == {'ok': True}
        call(b'zone.commit', cmd, -11)
        call(b'zone.commit', dict(cmd, tx=other), -9)
        assert lib.kb_tx_rollback(handle, other) == 1
        changed = json.loads(call(query, {'layer': 'F.Cu'}))
        assert changed == rows
        assert lib.kb_undo(handle, b'power', 5) == 1
        assert serialize() == original
    finally:
        assert lib.kb_doc_close(handle) == 1
    call(query, {'layer': 'F.Cu'}, -1)
    print(board.name, len(rows), 'zone records, preview/hold/commit/stale/undo/close passed')


if __name__ == '__main__':
    if len(sys.argv) < 3 or not __debug__:
        raise SystemExit(__doc__)
    library = c.CDLL(str(Path(sys.argv[1]).resolve()))
    for path in sys.argv[2:]:
        replay(library, Path(path))
