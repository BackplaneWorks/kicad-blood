"""Compare complete sheet instance trees, including reused sheet UUID paths."""
from pathlib import Path
import shutil
import sys
import tempfile

from oracle_diff import C, RUNTIME, Side, ld, one

HIERARCHY = "kiapi.schematic.commands.GetSchematicHierarchy"


def run(server, board):
    sch = Path(board).with_suffix(".kicad_sch")
    if not sch.is_file():
        return
    with tempfile.TemporaryDirectory() as root:
        ref = Side("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        local = Side("bp", [server], root, board)
        try:
            def compare(cmd, make):
                answers = []
                for side in (ref, local):
                    status, msg, name, payload = side.ask(cmd, make(side))
                    answers.append((status, msg, name, payload.replace(side.dir.encode(), b"DIR")))
                    if cmd == C + "OpenDocument":
                        side.document = one(payload, 1)
                a, b = answers
                assert a[:3] == b[:3], (cmd, a[:3], b[:3])
                if a[3] != b[3]:
                    i = next((i for i, pair in enumerate(zip(a[3], b[3])) if pair[0] != pair[1]), 0)
                    raise AssertionError((cmd, i, a[3][i:i+180], b[3][i:i+180]))
                return a[0]

            for side in (ref, local):
                for child in sch.parent.rglob("*.kicad_sch"):
                    target = Path(side.dir) / child.relative_to(sch.parent)
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy(child, target)
            assert compare(C + "OpenDocument", lambda s: b"\x08\x01" + ld(2, str(Path(s.dir) / sch.name))) == "AS_OK"
            compare(C + "GetOpenDocuments", lambda s: b"\x08\x01")
            assert compare(HIERARCHY, lambda s: ld(1, b"\x08\x01")) == "AS_BAD_REQUEST"
            assert compare(HIERARCHY, lambda s: ld(1, s.document)) == "AS_OK"
            print(sch.name, "hierarchy matched")
        finally:
            local.close()
            ref.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
            assert ref.p.wait(20) == 0


if __name__ == "__main__":
    for path in sys.argv[2:]:
        run(sys.argv[1], path)
