"""Compare live multi-board replies on the public sample. Run with SERVER_BINARY."""
from contextlib import ExitStack
from pathlib import Path
import json
import shutil
import struct
import sys
import tempfile

from oracle_diff import C, RUNTIME, Side, fields, ld, one


SAMPLE = Path(__file__).resolve().parents[3] / "examples" / "multiboard_sample"
API = "kiapi.backplane.assembly."


def pad_nets(side, doc):
    status, msg, _, body = side.ask(C + "GetItems", ld(1, doc) + b"\x10\x02")
    assert status == "AS_OK", msg
    # Sample pads lack persistent IDs. Key by position and pad number.
    pads = [one(v, 2) for n, _, v in fields(body) if n == 3]
    nets = {(one(p, 7), one(p, 3)): one(one(p, 4), 2) for p in pads}
    assert len(nets) == len(pads) and nets
    return nets


def push(side, root, preview, carrier):
    sample = Path(root) / ("project-" + side.tag)
    shutil.copytree(SAMPLE, sample)
    child = sample / "daughter" / "daughter.kicad_pcb"
    doc = ld(1, b"\x08\x03" + ld(4, child.name))
    if side.tag == "oracle":
        assert side.ask(C + "CloseDocument", carrier)[0] == "AS_OK"
    assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, str(child)))[0] == "AS_OK"
    data = ld(2, str(sample / "system.kicad_mbsch")) + ld(3, preview)
    status, msg, _, result = side.ask(API + "ValidateMultiBoard", doc + data)
    assert status == "AS_OK", msg
    diff = one(result, 4)
    assert b"ECO_PUSH_1" in diff
    request = data + b"\x20\x01" + ld(5, diff) + ld(6, "ECO_PUSH_1")
    op = API + "ApplyMultiBoardEco"
    before = pad_nets(side, doc)
    if side.tag == "native":
        other = pad_nets(side, carrier)
        assert side.ask(op, carrier + request)[0] == "AS_BAD_REQUEST"
        assert pad_nets(side, doc) == before
    reply = side.ask(op, doc + request)
    assert reply[0] == "AS_OK", reply[:3]
    after = pad_nets(side, doc)
    assert before.keys() == after.keys()
    assert [(k[1], v, after[k]) for k, v in before.items() if v != after[k]] == [(b"4", b"I2C_SCL", b"+3V3")]
    if side.tag == "native":
        assert pad_nets(side, carrier) == other
        undo = ld(1, json.dumps({"doc_id": str(child)}))
        status, msg, _, result = side.ask("kiapi.backplane.v2.UndoActor", undo)
        assert status == "AS_OK" and json.loads(one(result, 1))["status"] == "OK", msg
        assert pad_nets(side, doc) == before and pad_nets(side, carrier) == other
    return diff, reply, before, after


def discard(side):
    # An unsaved ECO makes KiCad refuse normal shutdown.
    side.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
    assert side.p.wait(20) == 0


def run(server):
    with tempfile.TemporaryDirectory() as root, ExitStack() as stack:
        sample = Path(root) / "sample"
        shutil.copytree(SAMPLE, sample)
        board = sample / "carrier" / "carrier.kicad_pcb"
        sides = []
        for tag, argv in [("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("native", [server])]:
            side = Side(tag, argv, root, str(board))
            stack.callback(discard, side)
            assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"
            sides.append(side)
        doc = ld(1, b"\x08\x03" + ld(4, board.name))
        count = 0

        def check(op, data, status="AS_OK"):
            nonlocal count
            a, b = [s.ask(API + op, doc + data) for s in sides]
            assert a[0] == status and a == b, (
                op, a[:3], b[:3], [i for i in range(1, 10) if one(a[3], i) != one(b[3], i)])
            count += 1
            return a[3]

        for ext in ("mbsch", "mbasm"):
            path = ld(2, str(sample / ("system.kicad_" + ext)))
            initial = check("GetMultiBoard", path)
            source = one(initial, 1)
            assert source
            check("EditMultiBoard", path + ld(6, "stale"), "AS_BAD_REQUEST")
            action = (ld(1, "reverse") + ld(2, "connection") + ld(3, "CONN_MEZZ")
                      if ext == "mbsch" else ld(1, "resolve"))
            preview = check("EditMultiBoard", path + ld(3, source) + ld(4, action) + ld(6, source))
            assert one(preview, 1)
            if ext == "mbsch":
                reversed_source = one(preview, 1)
                assert reversed_source != source
                result = check("ValidateMultiBoard", path)
                assert all(one(result, i) for i in range(2, 7))
                check("ApplyMultiBoardEco", path + ld(5, "stale"), "AS_BAD_REQUEST")
                check("ApplyMultiBoardEco", path + ld(5, one(result, 3)), "AS_BAD_REQUEST")
                # Introduce a net discrepancy in an unsaved IPC preview.
                change = (ld(1, "update") + ld(2, "pin") + ld(3, "3") + ld(4, "carrier")
                          + ld(5, "J1") + ld(6, '(pin "3" "Pin_3" "OLD" bidirectional 0 5.08)'))
                edited = check("EditMultiBoard", path + ld(3, source) + ld(4, change))
                staged = path + ld(3, one(edited, 1))
                diff = one(check("ValidateMultiBoard", staged), 3)
                assert b"ECO_IMP_1" in diff
                applied = check("ApplyMultiBoardEco", staged + ld(5, diff) + ld(6, "ECO_IMP_1"))
                assert b'"OLD"' not in one(applied, 1)
            else:
                for clearance in (0.0, 0.1, 12.0):
                    result = check("ValidateMultiBoard", path + b"\x21" + struct.pack("<d", clearance))
                    assert one(result, 7) and one(result, 9)
                    if clearance == 12.0:
                        assert any(i == 8 for i, _, _ in fields(result))
            assert check("GetMultiBoard", path) == initial
        oracle, native = [push(side, root, reversed_source, doc) for side in sides]
        assert oracle == native
        print("Selected ECO push matched and only the daughter connector pad changed")
        print(f"Multi-board sample passed {count} byte-exact IPC comparisons")


if __name__ == "__main__":
    run(sys.argv[1])
