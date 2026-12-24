"""Import an exported FCC netlist with one value change on disposable boards."""
from collections import Counter
from pathlib import Path
import os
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
            assert '(ref "C2")' in data and '(value "1uF")' in data
            net.write_text(data.replace('(value "1uF")', '(value "Review_Test")', 1))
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
            assert b"Review_Test" in snapshot()
            assert local.ask("kiapi.backplane.v2.UndoActor", ld(1, '{"doc_id":"pcb"}'))[0] == "AS_OK"
            assert snapshot() == before
            print("ImportNetlist matched FCC counts and report lines, UUID/reference dry runs, apply and undo")
        finally:
            local.close()
            ref.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
            ref.p.wait(20)


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]))
