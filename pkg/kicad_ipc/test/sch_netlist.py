"""Differential live netlist test. Compare ordered protobufs with each server’s own document header."""
from pathlib import Path
import shutil
import sys
import tempfile

from kipc import fields, ld, one, RUNTIME
from oracle_diff import C, Side

CMD = "kiapi.schematic.commands.GetSchematicNetlist"


def many(msg, field):
    return [v for k, _, v in fields(msg) if k == field]


def netlist(side, options):
    status, msg, kind, data = side.ask(CMD, ld(1, side.document) + options)
    if status != "AS_OK":
        return status, msg
    assert kind == "kiapi.schematic.commands.SchematicNetlistResponse"
    assert one(data, 1) == side.document
    return many(data, 2)


def run(server, board):
    sch = Path(board).with_suffix(".kicad_sch")
    with tempfile.TemporaryDirectory() as root:
        ref = Side("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        local = Side("bp", [server], root, board)
        try:
            for side in (ref, local):
                for child in sch.parent.rglob("*.kicad_sch"):
                    if any(part.startswith(".") for part in child.relative_to(sch.parent).parts):
                        continue
                    target = Path(side.dir) / child.relative_to(sch.parent)
                    target.parent.mkdir(exist_ok=True, parents=True)
                    shutil.copy(child, target)
                status, msg, _, out = side.ask(C + "OpenDocument", b"\x08\x01" + ld(2, str(Path(side.dir) / sch.name)))
                assert status == "AS_OK", msg
                side.document = one(out, 1)
            bad_path = ld(3, ld(1, ld(1, "ff111111-2222-4333-8444-555555555555")))
            errors = [side.ask(CMD, ld(1, side.document + bad_path))[:2] for side in (ref, local)]
            assert errors[0] == errors[1] and errors[0][0] == "AS_BAD_REQUEST", errors
            for options in (b"", b"\x10\x17", ld(2, bytes([38, 36])), b"\x10\x1b"):
                a, b = (netlist(side, options) for side in (ref, local))
                if options == b"\x10\x1b":
                    assert a == b and a[0] == "AS_BAD_REQUEST", (a, b)
                else:
                    assert isinstance(a, list) and a and a == b, (sch.name, options, len(a), len(b))
            wires = netlist(local, b"\x10\x17")
            if sch.stem == "usb-test-board":
                # Remove one root wire without saving. The next query must see
                # the edit, and actor undo must restore the exact old reply.
                wire = next(i for n in wires for sh in many(n, 2) for i in many(sh, 2))
                header = ld(1, local.document)
                assert local.ask(C + "DeleteItems", ld(1, header) + ld(2, wire))[0] == "AS_OK"
                changed = netlist(local, b"\x10\x17")
                assert isinstance(changed, list) and wire not in b"".join(changed)
                undo = ld(1, '{"doc_id":"sch"}')
                assert local.ask("kiapi.backplane.v2.UndoActor", undo)[0] == "AS_OK"
                assert netlist(local, b"\x10\x17") == wires
            print(sch.name, len(wires), "nets, ordered netlist matched with full, wire and pin filters")
        finally:
            local.close()
            ref.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
            assert ref.p.wait(20) == 0


if __name__ == "__main__":
    for path in sys.argv[2:]:
        run(sys.argv[1], path)
