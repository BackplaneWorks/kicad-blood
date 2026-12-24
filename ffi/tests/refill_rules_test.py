"""Run with LIBRARY BOARD... on the three reference boards, using in-memory previews."""
import ctypes as c
import json
import sys
from pathlib import Path


def check(lib, path):
    data = path.read_bytes()
    project = path.with_suffix(".kicad_pro").read_text()
    custom = path.with_suffix(".kicad_dru")
    dru = custom.read_text() if custom.exists() else ""
    doc = c.c_uint64()
    assert lib.kb_doc_open_bytes(data, len(data), c.byref(doc)) == 1

    def call(op, request, expected=-5):
        raw = json.dumps(request).encode()
        size = c.c_uint64()
        args = doc, op, len(op), raw, len(raw)
        rc = lib.kb_doc_engine_dispatch(*args, None, 0, c.byref(size))
        assert rc == expected, (path, op, rc)
        if rc != -5:
            return
        buf = c.create_string_buffer(size.value)
        assert lib.kb_doc_engine_dispatch(*args, buf, len(buf), c.byref(size)) == 1
        return json.loads(buf.raw)

    try:
        rows = call(b"QueryNetPoursAndIslands", {"layer": "F.Cu"})
        row = next(r for r in rows if r["pours"] and not r["keepout"])
        base = dict(base_seq=0, layer="F.Cu", uuids=[row["uuid"]])
        configured = dict(base, project=project, dru=dru)
        op = b"RefillZones"
        original = call(op, base)
        assert original["rules"] is False
        result = call(op, configured)
        assert result["rules"] is True and result["rings"][0]
        # Change JSON field order to bypass the exact sizing-response cache.
        assert call(op, dict(reversed(configured.items()))) == result
        call(op, dict(configured, project="{"), -3)
        wide = '(version 1) (rule "wide" (constraint clearance (min 1.0mm)))'
        assert call(op, dict(configured, dru=wide))["rings"] != result["rings"]
        assert call(op, configured) == result
        assert call(op, base) == original
        print(path.stem, row["uuid"], "rule-aware rings", len(result["rings"][0]),
              "project changed geometry", result["rings"] != original["rings"], flush=True)
    finally:
        lib.kb_doc_close(doc)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    library = c.CDLL(sys.argv[1])
    u, p, n = c.c_uint64, c.c_char_p, c.c_size_t
    library.kb_doc_open_bytes.argtypes = [p, n, c.POINTER(u)]
    library.kb_doc_engine_dispatch.argtypes = [u, p, n, p, n, p, n, c.POINTER(u)]
    library.kb_doc_close.argtypes = [u]
    assert sys.argv[2:], "pass at least one reference board"
    for board in sys.argv[2:]:
        check(library, Path(board))
