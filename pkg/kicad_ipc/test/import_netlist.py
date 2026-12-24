"""Import an exported netlist with one value change on disposable boards."""
from collections import Counter
from pathlib import Path
import os
import re
import shutil
import subprocess
import sys
import tempfile

from kipc import RUNTIME, ld, one, varint
from oracle_diff import B, C, Side


def run(server, board):
    with tempfile.TemporaryDirectory() as root:
        cli = RUNTIME + "/bin/kicad-cli"
        ref = Side("ki", [cli, "api-server"], root, board)
        local = Side("bp", [server], root, board)
        try:
            folder = Path(ref.dir)
            for sheet in board.parent.rglob("*.kicad_sch"):
                rel = sheet.relative_to(board.parent)
                if any(part.startswith(".") for part in rel.parts):
                    continue
                target = folder / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(sheet, target)
            net = folder / "board.net"
            subprocess.run([cli, "sch", "export", "netlist", "-o", net, folder / board.with_suffix(".kicad_sch").name],
                           check=True, env=dict(os.environ, XDG_CONFIG_HOME=root, XDG_CACHE_HOME=root))
            data = net.read_text()
            changed, n = re.subn(r'(\(comp\s+\(ref "[^"]+"\)\s+\(value )"[^"]*"', r'\1"Review_Test"', data, count=1)
            assert n == 1
            rename = board.stem == "usb-test-board"
            if rename:
                changed = changed.replace('(name "/USB_Output2/ATTACH_N")', '(name "/USB_Output2/RENAME_N")')
            net.write_text(changed)
            for s in (ref, local):
                if s is local:
                    shutil.copy(net, s.dir)
                status, msg, _, out = s.ask(C + "OpenDocument", b"\x08\x03" + ld(2, s.path))
                assert status == "AS_OK", msg
                s.doc = ld(1, one(out, 1))
                assert s.ask(B + "ImportNetlist", s.doc + ld(2, "missing.net"))[0] == "AS_BAD_REQUEST"

            def snapshot():
                st, msg, _, out = local.ask(C + "SaveDocumentToString", local.doc)
                assert st == "AS_OK", msg
                return one(out, 2)

            before = snapshot()
            for mode, dry in ((1, True), (2, True), (2, False)):
                results = []
                for s in (ref, local):
                    req = s.doc + ld(2, "board.net") + b"\x18" + varint(dry) + b"\x20" + varint(mode)
                    st, msg, kind, out = s.ask(B + "ImportNetlist", req)
                    assert st == "AS_OK" and kind == B + "ImportNetlistResponse", (st, msg)
                    results.append(([one(out, i, 0) for i in (1, 2, 3)], Counter(one(out, 4).splitlines())))
                (a, x), (b, y) = results
                assert a == b and x == y, (a, b, (x-y).most_common(3), (y-x).most_common(3))
                if dry:
                    assert snapshot() == before
            applied = snapshot()
            assert b"Review_Test" in applied
            if rename:
                old = b'(net "/USB_Output2/ATTACH_N")'
                new = b'(net "/USB_Output2/RENAME_N")'
                oracle = one(ref.ask(C + "SaveDocumentToString", ref.doc)[3], 2)
                assert old not in applied and old not in oracle
                assert applied.count(new) == oracle.count(new) == before.count(old) == 16
            if board.stem == "fm1_main":
                assert applied.count(b"(units") == 227
            # A second preview reads the in-memory result, not the original
            # file. No field or unit edits should still be pending.
            for s in (ref, local):
                req = s.doc + ld(2, "board.net") + b"\x18\x01\x20\x02"
                st, msg, _, out = s.ask(B + "ImportNetlist", req)
                assert st == "AS_OK", msg
                lines = one(out, 4).splitlines()
                assert not any(line.startswith((b"Change ", b"Update ")) for line in lines), s.tag
            assert snapshot() == applied
            assert local.ask("kiapi.backplane.v2.UndoActor", ld(1, '{"doc_id":"pcb"}'))[0] == "AS_OK"
            assert snapshot() == before
            print(board.stem, "ImportNetlist matched counts and report lines, UUID/reference dry runs, apply and undo")
        finally:
            local.close()
            ref.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
            ref.p.wait(20)


if __name__ == "__main__":
    fcc = Path(sys.argv[2])
    for board in (fcc, fcc.parents[1] / "MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb",
                  fcc.parents[1] / "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"):
        run(sys.argv[1], board)
