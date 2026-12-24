"""Compare all v2 drill files from an open board with native CLI output."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from review import Actor


def check(server, cli, board):
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / Path(board).name
        shutil.copy(board, path)
        socket = str(Path(root) / "drill.sock")
        proc = subprocess.Popen([server, "--socket", socket, "--parent-pid", str(os.getpid()), str(path)])
        agent = Actor(socket, "agent:drill")
        try:
            agent.ask("Export", format="drill", drill_format="invalid", want="AS_BAD_REQUEST")
            for kind in ("excellon", "gerber"):
                result = agent.ask("Export", format="drill", drill_format=kind, tenting=kind == "gerber")
                files = {f["name"]: f["contents"] for f in result["files"]}
                dest = Path(root) / kind
                dest.mkdir()
                env = os.environ.copy()
                env.pop("BLOOD_KICAD_BRIDGE", None)
                subprocess.run([cli, "pcb", "export", "drill", "--format", kind, "--generate-tenting",
                                "-o", str(dest) + "/", path], check=True, env=env)
                reference = {p.name: p.read_text() for p in dest.iterdir()}
                assert reference and reference == files, (reference.keys(), files.keys())
                print(path.name, kind, len(files), "files matched")
            assert path.read_bytes() == Path(board).read_bytes()
        finally:
            agent.send("kiapi.backplane.Shutdown")
            assert proc.wait(timeout=10) == 0


if __name__ == "__main__":
    for filename in sys.argv[3:]:
        check(sys.argv[1], sys.argv[2], filename)
