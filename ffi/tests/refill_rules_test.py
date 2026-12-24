"""Run with LIBRARY BOARD... on the reference boards and optional issue5830, using in-memory documents."""
from collections import Counter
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
        if op == b"zone.commit":
            # Measuring the reply must leave both transaction and document intact.
            assert serialized() == data
        buf = c.create_string_buffer(size.value)
        assert lib.kb_doc_engine_dispatch(*args, buf, len(buf), c.byref(size)) == 1
        return json.loads(buf.raw)

    def serialized():
        size = c.c_uint64()
        assert lib.kb_doc_serialize(doc, None, 0, c.byref(size)) == -5
        buf = c.create_string_buffer(size.value)
        assert lib.kb_doc_serialize(doc, buf, len(buf), c.byref(size)) == 1
        return buf.raw

    try:
        if path.stem == "issue5830":
            # KiCad 17.4 keeps 35 inner-layer via rings on this four-layer
            # board. The original file has empty lists for all 48 vias.
            for redraw in (False, True):
                result = call(b"RefillBoard", dict(base_seq=0, project=project, dru=dru,
                                                   teardrops=redraw))
                kept = {r["uuid"]: tuple(r["layers"]) for r in result["rings"]}
                assert len(kept) == len(result["rings"]) == 48
                assert Counter(kept.values()) == {("In1.Cu",): 29, ("In2.Cu",): 6, (): 13}
                assert serialized() == data
            print(path.stem, "48 via ring decisions match KiCad layer counts", flush=True)
            return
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
        board = b"RefillBoard"
        request = dict(base_seq=0, project=project, dru=dru)
        call(board, dict(request, base_seq=1), -9)
        call(board, dict(request, project="{"), -3)
        preview = call(board, request)
        assert preview["base_seq"] == 0 and preview["rules"] is True
        assert preview.get("drops") is None
        call(board, dict(request, teardrops=True, uuids=base["uuids"]), -13)
        # An empty list means remove all prior drops. A missing result would
        # leave stale copper on the board when the editor applies the preview.
        settings = {"board": {"design_settings": {"teardrop_parameters": [
            {"td_target_name": "td_track_end", "td_enabled": True}
        ]}}}
        rebuild = dict(base_seq=0, teardrops=True, project=json.dumps(settings))
        rebuilt = call(board, rebuild)
        for result in (preview, rebuilt):
            rings = result["rings"]
            assert len({r["uuid"] for r in rings}) == len(rings)
            assert all(r["uuid"] and isinstance(r["layers"], list) for r in rings)
        assert isinstance(rebuilt["drops"], list)
        assert all("(attr (teardrop" in drop for drop in rebuilt["drops"])
        assert serialized() == data
        changes = preview["replacements"]
        by_key = {(r["uuid"], r["layer"]): r["pours"] for r in changes}
        assert changes and len(changes) == len(by_key)
        print(path.stem, len(changes), "replacements for", len({k[0] for k in by_key}), "zones", flush=True)
        actor = b"agent:refill"
        tx = c.c_uint64()
        assert lib.kb_tx_begin(doc, actor, len(actor), b"Fill", 4, c.byref(tx)) == 1
        assert serialized() == data
        # Different layers of one UUID are valid. Repeating a layer is ambiguous.
        commit = dict(tx=tx.value, base_seq=0, replacements=changes)
        call(b"zone.commit", dict(commit, replacements=[changes[0], changes[0]]), -13)
        assert serialized() == data
        assert call(b"zone.commit", commit) == {"ok": True}
        call(board, request, -9)
        after = serialized()
        assert after != data
        for layer in sorted({k[1] for k in by_key}):
            saved = call(b"QueryNetPoursAndIslands", {"layer": layer})
            actual = {r["uuid"]: r["pours"] for r in saved}
            for (uid, name), pours in by_key.items():
                if name == layer:
                    assert actual[uid] == pours, (uid, layer)
        assert lib.kb_undo(doc, actor, len(actor)) == 1 and serialized() == data
        assert lib.kb_redo(doc, actor, len(actor)) == 1 and serialized() == after
        print(path.stem, "commit, readback, stale rejection, undo and redo passed", flush=True)
    finally:
        lib.kb_doc_close(doc)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    library = c.CDLL(sys.argv[1])
    u, p, n = c.c_uint64, c.c_char_p, c.c_size_t
    library.kb_doc_open_bytes.argtypes = [p, n, c.POINTER(u)]
    library.kb_doc_engine_dispatch.argtypes = [u, p, n, p, n, p, n, c.POINTER(u)]
    library.kb_doc_serialize.argtypes = [u, p, n, c.POINTER(u)]
    library.kb_tx_begin.argtypes = [u, p, n, p, n, c.POINTER(u)]
    library.kb_undo.argtypes = library.kb_redo.argtypes = [u, p, n]
    library.kb_doc_close.argtypes = [u]
    assert sys.argv[2:], "pass at least one reference board"
    for board in sys.argv[2:]:
        check(library, Path(board))
