"""Compare IPC Gerber artwork to KiCad and require atomic rejection of unsupported plots.

Usage: gerber_export.py SERVER KICAD_CLI UNSUPPORTED_BOARD BOARD [BOARD ...]
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from review import Actor


def artwork(data):
    return [line for line in data.splitlines()
            if not re.search(r'TF\.(GenerationSoftware|CreationDate)|G04 Created by', line)]


def check(server, oracle, board, decline):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        path = root / board.name
        for suffix in (".kicad_pcb", ".kicad_pro", ".kicad_prl", ".kicad_dru"):
            source = board.with_suffix(suffix)
            if source.is_file():
                shutil.copy(source, root)
        sock = str(root / "gerber.sock")
        proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid()), str(path)])
        client = Actor(sock, "agent:gerber")
        try:
            layers = ["Edge.Cuts", "F.Cu", "B.Cu", "F.Mask", "B.Mask", "F.Paste", "B.Paste", "F.Fab"]
            if decline:
                client.ask("Export", format="gerbers", layers=layers, want="AS_BAD_REQUEST")
                print(board.name, "declined")
                return
            reply = client.ask("Export", format="gerbers", layers=layers)
            files = {row["name"]: row["contents"] for row in reply["files"]}
            job = json.loads(files.pop(path.stem + "-job.gbrjob"))
            assert {row["Path"] for row in job["FilesAttributes"]} == set(files)
            dest = root / "expected"
            subprocess.run([oracle, "pcb", "export", "gerbers", "-l", ",".join(layers),
                            "-o", str(dest) + "/", path], check=True, stdout=subprocess.DEVNULL)
            expected = {p.name: p for p in dest.iterdir() if p.suffix != ".gbrjob"}
            assert files.keys() == expected.keys(), (files.keys(), expected.keys())
            for name, text in files.items():
                assert artwork(text) == artwork(expected[name].read_text()), name
            client.ask("Export", format="gerbers", layers=["F.Cu", "F.Cu"], want="AS_BAD_REQUEST")
            sidecar = Path(str(path) + ".backplane.json")
            for key in ("items", "extensions"):
                sidecar.write_text(json.dumps({key: {"root": {"board_structure": {"regions": [{}]}}}}))
                client.ask("Export", format="gerbers", layers=["F.Cu"], want="AS_BAD_REQUEST")
            cleared = {"root": {"board_structure": None}}
            stale = {"root": {"board_structure": {"regions": [{}]}}}
            for metadata in ({"board_structure": "", "viewer_folded_view": False},
                             {"items": cleared}, {"extensions": cleared, "items": stale}):
                sidecar.write_text(json.dumps(metadata))
                assert client.ask("Export", format="gerbers", layers=["F.Cu"])["files"]
            print(board.name, len(files), "plots matched and job paths verified")
        finally:
            client.send("kiapi.backplane.Shutdown")
            assert proc.wait(timeout=10) == 0
            assert path.read_bytes() == board.read_bytes()


if __name__ == "__main__":
    server, oracle, reject, *boards = sys.argv[1:]
    check(server, oracle, Path(reject), True)
    for filename in boards:
        check(server, oracle, Path(filename), False)
