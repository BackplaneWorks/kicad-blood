"""Run with python3 ffi/tests/multiboard.py LIBRARY demos/multiboard-mezzanine."""
import ctypes as C
import json
from contextlib import ExitStack
from pathlib import Path
import sys

from kb import Doc, Lib, SMALL, SZ, U64


def probe(doc, op, req):
    name, body = op.encode(), json.dumps(req).encode()
    size = U64()
    return doc.lib.c.kb_doc_engine_dispatch(
        doc.h, name, SZ(len(name)), body, SZ(len(body)), None, SZ(0), C.byref(size)
    )


def check_push(lib, sch, root):
    edit = dict(action="reverse", kind="connection", id="CONN_MEZZ")
    reverse = sch.op("multiboard.edit", edits=[edit])
    source = reverse["answer"]["source"]
    tx = sch.begin("editor").value
    assert sch.op("multiboard.commit", tx=tx, base_seq=reverse["base_seq"], source=source) == {"ok": True}
    state = sch.op("multiboard.validate")
    diff = state["answer"]["push_diff_json"]
    assert json.loads(diff)["action_count"] == 4
    req = dict(expected_diff_json=diff, action_ids=["ECO_PUSH_1", "ECO_PUSH_2"])
    assert "error" in sch.op("multiboard.push", expected_diff_json="stale", action_ids=req["action_ids"])
    assert "error" in sch.op("multiboard.push", expected_diff_json=diff, action_ids=["unknown"])
    reply = sch.op("multiboard.push", **req)
    assert reply["base_seq"] == state["base_seq"] and "boards" not in reply
    answer = reply["answer"]
    assert answer == lib.engine("multiboard.push", dict(req, path=sch.path, source=source))["answer"]
    assert answer["source"] != source and sch.text() == source
    board, = answer["boards"]
    child = root / "daughter" / "daughter.kicad_pcb"
    assert Path(board["path"]) == child and child.read_bytes() == board["original"].encode()
    expected = board["original"].replace('(net 4 "I2C_SCL"))', '(net 1 "+3V3"))', 1)
    expected = expected.replace('(net 3 "I2C_SDA"))', '(net 2 "GND"))', 1)
    assert board["text"] == expected and board["text"] != board["original"]
    # The proposed system already refers to the new child bytes. Reusing it
    # against the unchanged board on disk must trip the child hash check.
    pending = dict(path=sch.path, source=answer["source"])
    stale = lib.engine("multiboard.validate", pending)["answer"]["push_diff_json"]
    rejected = lib.engine("multiboard.push", dict(pending, expected_diff_json=stale,
                                                   action_ids=["ECO_PUSH_1"]))
    assert "Stale child board" in rejected.get("error", ""), rejected.keys()
    print("Read-only push passed with two selected actions on one board")


def main(library, directory):
    lib = Lib(library)
    root = Path(directory).resolve()
    caps = lib.engine("multiboard.capabilities", {})["capabilities"]
    assert {"multiboard-v1", "assembly-v1"} <= set(caps)
    assert lib.engine("assembly.check_bounds", {"manifest": {"schema": 1, "instances": []}}) == []
    with ExitStack() as stack:
        def opened(path):
            doc = Doc(lib, path)
            stack.callback(doc.close)
            return doc

        assembly = opened(root / "system.kicad_mbasm")
        boards = [opened(p) for p in sorted(root.glob("*/*.kicad_pcb"))]
        assert len(boards) >= 2
        others = [assembly, *boards]
        snapshots = [d.text() for d in others]
        with ExitStack() as active:
            sch = Doc(lib, root / "system.kicad_mbsch")
            active.callback(sch.close)
            original = sch.text()
            for doc in (sch, assembly):
                for op in ("multiboard.get", "multiboard.validate"):
                    req = {"min_clearance_mm": 0.1}
                    live = doc.op(op, **req)
                    assert "answer" in live and live["base_seq"] == 0, live.get("error")
                    assert live == lib.engine(op, dict(req, path=doc.path)), op
            assert "error" in sch.op("multiboard.get", source=original)
            assert probe(boards[0], "multiboard.get", {"path": sch.path}) == -4

            edit = dict(action="create", kind="module", id="TestModule", record="(module TestModule)")
            preview = sch.op("multiboard.edit", edits=[edit])
            assert "answer" in preview, preview.get("error")
            changed = preview["answer"]["source"]
            assert "TestModule" in changed and changed != original
            req = dict(tx=sch.begin("editor").value, base_seq=preview["base_seq"], source=changed)
            assert probe(sch, "multiboard.commit", req) == SMALL
            assert sch.text() == original
            assert sch.op("multiboard.commit", **req) == {"ok": True}
            assert sch.text() == changed
            assert probe(sch, "multiboard.commit", req) == -9  # stale
            assert sch.op("multiboard.get")["base_seq"] == 1
            assert sch.undo("editor") == 1 and sch.text() == original
            assert lib.c.kb_redo(sch.h, b"editor", SZ(6)) == 1 and sch.text() == changed
            if "CONN_MEZZ" in original and (root / "daughter" / "daughter.kicad_pcb").exists():
                check_push(lib, sch, root)
            assert Path(sch.path).read_bytes() == original.encode()
        assert probe(sch, "multiboard.get", {"path": sch.path}) == -1  # closed
        assert [d.text() for d in others] == snapshots
        pcb = Path(boards[0].path).relative_to(root).as_posix()
        instance = dict(action="create", kind="instance", id="Extra",
                        record=f'(board_instance "Extra" (pcb "{pcb}") (translation 0 0 100))')
        preview = assembly.op("multiboard.edit", edits=[instance])
        assert "answer" in preview and preview["base_seq"] == 0, preview.get("error")
        tx = assembly.begin("editor").value
        assert probe(assembly, "multiboard.commit", dict(tx=tx, base_seq=0, source=original)) == -3
        changed = preview["answer"]["source"]
        assert assembly.op("multiboard.commit", tx=tx, base_seq=0, source=changed) == {"ok": True}
        assert "Extra" in assembly.text()
        assert assembly.undo("editor") == 1
        assert [d.text() for d in others] == snapshots
        assert Path(assembly.path).read_bytes() == snapshots[0].encode()
    print(f"Multi-board shared ABI passed with {len(boards)} child boards open")


if __name__ == "__main__":
    main(*sys.argv[1:])
