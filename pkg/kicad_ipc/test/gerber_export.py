"""Compare IPC Gerber artwork to KiCad and require atomic rejection of unsupported plots.

Usage: gerber_export.py SERVER KICAD_CLI BOARD [BOARD ...] [--layers F.SilkS,B.SilkS] [--decline UNSUPPORTED_BOARD]
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from kipc import ld
from review import Actor


def artwork(data):
    return [line for line in data.splitlines()
            if not re.search(r'TF\.(GenerationSoftware|CreationDate)|G04 Created by', line)]


def check(server, oracle, board, decline, selected, blood_cli, substitute):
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
            # Only request declared layers. Some fixtures omit Edge.Cuts.
            # Include inner copper, where padstack shapes can change.
            source_text = path.read_text()
            declared = re.findall(r'^\s*\(\d+\s+"([^"]+)"\s+', source_text, re.M)
            layers = [name for name in declared
                      if name.endswith((".Cu", ".Mask", ".Paste")) or name in ("Edge.Cuts", "F.Fab")]
            if selected:
                layers = selected.split(",")
                assert set(layers).issubset(declared), (board, layers)
            else:
                assert "F.Cu" in layers, board
            if decline:
                # A drill chart contributes marks even when its drawing layer is omitted.
                chart = "(drill_chart" in source_text
                cases = [{"layers": layers}]
                if chart:
                    cases.extend([{}, {"layers": ["F.Cu"]}, {"layers": ["Dwgs.User"]}])
                for case in cases:
                    request = ld(1, json.dumps({"format": "gerbers", **case}))
                    status, message, _, body = client.send("kiapi.backplane.v2.Export", request)
                    assert status == "AS_BAD_REQUEST" and not body, (case, status, message)
                    assert message.startswith("cannot export Gerbers:"), message
                    if chart:
                        assert "drill_chart" in message, (case, message)
                print(board.name, len(cases), "requests declined without files", message)
                return
            reply = client.ask("Export", format="gerbers", layers=layers)
            warnings = reply["warnings"]
            assert isinstance(warnings, list) and all(isinstance(w, str) for w in warnings)
            if substitute:
                assert any(f"font '{substitute}'" in w and re.search(r"drawn in [^,]+, as KiCad does", w)
                           for w in warnings), warnings
            if blood_cli:
                cli = subprocess.run([blood_cli, "pcb", "export", "gerbers", "-l", ",".join(layers),
                                      "-o", str(root / "cli") + "/", path], check=True, capture_output=True, text=True)
                notes = [line.removeprefix("warning: ") for line in cli.stderr.splitlines()
                         if line.startswith("warning: ")]
                assert notes == warnings, (notes, warnings)
                print(board.name, "CLI and IPC warnings match", warnings)
            files = {row["name"]: row["contents"] for row in reply["files"]}
            job = json.loads(files.pop(path.stem + "-job.gbrjob"))
            assert {row["Path"] for row in job["FilesAttributes"]} == set(files)
            dest = root / "expected"
            subprocess.run([oracle, "pcb", "export", "gerbers", "-l", ",".join(layers),
                            "-o", str(dest) + "/", path], check=True, stdout=subprocess.DEVNULL)
            expected = {p.name: p for p in dest.iterdir() if p.suffix != ".gbrjob"}
            assert files.keys() == expected.keys(), (files.keys(), expected.keys())
            for name, text in files.items():
                actual, reference = artwork(text), artwork(expected[name].read_text())
                for i, (given, want) in enumerate(zip(actual, reference)):
                    assert given == want, (name, i, given, want)
                assert len(actual) == len(reference), (name, len(actual), len(reference))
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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server")
    parser.add_argument("oracle")
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--layers", help="Exact comma-separated layer names for the live and reference exports")
    parser.add_argument("--blood-cli", help="Compare IPC warnings with this Blood CLI's stderr")
    parser.add_argument("--expect-substitute", help="Require a warning naming this missing font and its replacement")
    parser.add_argument("--decline", action="append", type=Path, default=[])
    args = parser.parse_args()
    for board in args.decline:
        check(args.server, args.oracle, board, True, args.layers, args.blood_cli, args.expect_substitute)
    for board in args.boards:
        check(args.server, args.oracle, board, False, args.layers, args.blood_cli, args.expect_substitute)
