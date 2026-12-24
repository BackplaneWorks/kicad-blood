"""Place a library symbol through IPC on QPP's child sheet and undo the group."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from kipc import Client, fields, ld, one, varint
from sch_sheets_test import QPP_DIR

COMMAND = "kiapi.schematic.commands.PlaceSymbolFromLibrary"
COMMON = "kiapi.common.commands."


def run(server):
    with tempfile.TemporaryDirectory() as td:
        root = Path(td) / "quad_power_profiler.kicad_sch"
        power = Path(td) / "power.kicad_sch"
        for pattern in ("*.kicad_sch", "QPP.kicad_sym", "sym-lib-table"):
            for f in QPP_DIR.glob(pattern):
                shutil.copy(f, td)
        sock = td + "/ipc.sock"
        proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid())])
        try:
            c = Client(sock)
            assert c.send(COMMON + "OpenDocument", b"\x08\x01" + ld(2, str(root)))[0] == "AS_OK"
            doc = ld(1, b"\x08\x01" + ld(3, ld(2, power.name)))

            def snapshot():
                st, msg, _, out = c.send(COMMON + "SaveDocumentToString", doc)
                assert st == "AS_OK", msg
                return one(out, 2)

            def symbols():
                st, msg, _, out = c.send(COMMON + "GetItems", ld(1, doc) + b"\x10\x23")
                assert st == "AS_OK", msg
                return {one(one(one(v, 2), 1), 1) for f, _, v in fields(out) if f == 3}

            before = snapshot()
            original_ids = symbols()
            pos = b"\x08" + varint(25400000) + b"\x10" + varint(38100000)
            req = ld(1, doc) + ld(2, ld(1, "QPP") + ld(2, "AiP3208")) + ld(3, pos) + b"\x20\x02"
            assert c.send(COMMAND, req + ld(5, b"\x08\x7f"))[0] == "AS_BAD_REQUEST"
            assert snapshot() == before
            st, msg, kind, reply = c.send(COMMAND, req + ld(5, b"\x08\x02") + ld(6, "U9101"))
            assert st == "AS_OK", (st, msg)
            assert kind == COMMON + "PlaceFromLibraryResponse"
            item = one(reply, 2)
            assert one(item, 1).endswith(b".SchematicSymbolInstance")
            sym = one(item, 2)
            sheet = one(sym, 2)
            assert len([f for f, _, _ in fields(sheet) if f == 1]) == 2
            assert one(sheet, 2).strip(b"/").lower() == b"power"
            uid = one(one(sym, 1), 1)
            assert len(uid) == 36 and one(sym, 3) == pos
            assert one(one(sym, 4), 1) == 2 and one(one(sym, 13), 1) == 2
            assert symbols() == original_ids | {uid}, symbols() - original_ids
            after = snapshot()
            assert uid in after and b"U9101" in after and b'(symbol "QPP:AiP3208"' in after
            for action, expected in [("UndoActor", before), ("RedoActor", after)]:
                st, msg, _, response = c.send("kiapi.backplane.v2." + action, ld(1, json.dumps({"doc_id": power.name})))
                assert st == "AS_OK" and json.loads(one(response, 1))["status"] == "OK", (msg, response)
                assert snapshot() == expected
            assert power.read_bytes() == before and uid not in root.read_bytes()
            print("QPP symbol placement, invalid unit, actor undo and redo passed")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    run(sys.argv[1])
