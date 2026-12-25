"""Exercise board-only commands against a disposable FCC board over IPC."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from kipc import Client, fields, ld, one, varint

BOARD = "kiapi.board.commands."
COMMON = "kiapi.common.commands."


def run(server, source):
    library = source.parent / "fcc.pretty"
    part = next(iter(sorted(library.glob("*.kicad_mod"))))
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / source.name
        shutil.copy(source, path)
        (path.parent / "fp-lib-table").write_text(
            f'(fp_lib_table (version 7) (lib (name "fcc")(type "KiCad")(uri "{library}")(options "")(descr "")))')
        sock = str(path.parent / "board.sock")
        proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid()), str(path)])
        try:
            client = Client(sock)
            doc = ld(1, b"\x08\x03" + ld(4, path.name))

            def call(name, payload):
                status, reason, _, result = client.send(name, payload)
                assert status == "AS_OK", (name, status, reason)
                return result

            caps = call("kiapi.backplane.GetCapabilities", b"")
            commands = {v.decode() for k, _, v in fields(caps) if k == 6}
            for op in ("GetBoardStackup", "RefillZones", "PlaceFootprintFromLibrary"):
                assert BOARD + op in commands
                assert client.send(BOARD + op, ld(1, b"\x08\x01"))[0] != "AS_OK"
            stack = one(call(BOARD + "GetBoardStackup", doc), 1)
            assert len(fields(stack)) > 2
            snapshot = lambda: call(COMMON + "SaveDocumentToString", doc)
            before = snapshot()
            call(BOARD + "RefillZones", doc)
            filled = snapshot()
            assert filled != before
            lib = ld(1, "fcc") + ld(2, part.stem)
            pos = b"\x08" + varint(125000000) + b"\x10" + varint(100000000)
            placed = call(BOARD + "PlaceFootprintFromLibrary", ld(1, doc) + ld(2, lib) + ld(3, pos))
            assert placed and snapshot().count(b"(footprint ") == filled.count(b"(footprint ") + 1
            assert path.read_bytes() == source.read_bytes()
            print("Board stackup, zone refill and library placement passed on live FCC")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]))
