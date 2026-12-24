"""legacy_layers.py SERVER LIB ZoneFill-4.0.7.kicad_pcb

Check the French copper names via IPC and the C API without upgrading the source.
"""
import ctypes as C
import json
from pathlib import Path
import subprocess
import sys

from kipc import ld, one
from zone_test import session

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "ffi/tests"))
from kb import Doc, Lib, SZ, U64
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "test/parity"))
from gerber_bytes import KICAD, OWN, lines


class Layer(C.Structure):
    _fields_ = [("id", C.c_int32), ("kind", C.c_uint32),
                ("offset", C.c_uint32), ("length", C.c_uint32)]


def check(server, library, board):
    source = Path(board).read_bytes()
    assert b"Dessus" in source and b"Dessous" in source
    with session([server], board) as (client, spec, path):
        req = json.dumps(dict(format="gerbers", layers=["F.Cu", "B.Cu"]))
        status, msg, _, data = client.send("kiapi.backplane.v2.Export", ld(1, req))
        assert status == "AS_OK", msg
        files = json.loads(one(data, 1))["files"]
        plots = [f for f in files if not f["name"].endswith(".gbrjob")]
        assert len(plots) == 2
        job, = [json.loads(f["contents"]) for f in files if f["name"].endswith(".gbrjob")]
        assert {row["Path"] for row in job["FilesAttributes"]} == {f["name"] for f in plots}
        oracle = Path(path).parent / "oracle"
        subprocess.run([KICAD, "pcb", "export", "gerbers", "-l", "F.Cu,B.Cu",
                        "-o", str(oracle) + "/", path], check=True)
        for plot in plots:
            actual = [s for s in plot["contents"].encode().split(b"\n") if not OWN.search(s)]
            assert actual == lines(oracle / plot["name"]), plot["name"]
        status, msg, _, data = client.send("kiapi.common.commands.SaveDocumentToString", ld(1, spec))
        assert status == "AS_OK" and one(data, 2) == source, msg
        print("IPC copper plots and original source OK")
        lib = Lib(library)
        doc = Doc(lib, path)
        try:
            layers, n = (Layer * 128)(), U64()
            assert lib.c.kb_scene_layers(doc.h, layers, SZ(len(layers)), C.byref(n)) == 1
            pool = lib.sized(lib.c.kb_scene_strings, doc.h)
            names = {pool[l.offset:l.offset + l.length] for l in layers[:n.value]}
            assert {b"F.Cu", b"B.Cu"} <= names, names
            assert doc.op("QueryRatsnest")["ok"]
            assert doc.text().encode() == source
            print("FFI copper layers and original source OK")
        finally:
            doc.close()
        handle = U64()
        raw_path = path.encode()
        assert lib.c.kb_doc_open_routable(raw_path, SZ(len(raw_path)), C.byref(handle)) == 1
        try:
            assert lib.sized(lib.c.kb_doc_serialize, handle) == source
        finally:
            assert lib.c.kb_doc_close(handle) == 1


if __name__ == "__main__":
    check(*sys.argv[1:])
