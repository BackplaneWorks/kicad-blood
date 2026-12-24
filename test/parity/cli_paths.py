"""Run with CLI, PCB and hierarchical schematic paths on each target OS."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    cli, board, sch = [Path(s).resolve(strict=True) for s in sys.argv[1:]]
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    env.pop("PWD", None)

    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)

        def run(*args):
            subprocess.run([cli, *args], cwd=root, env=env, check=True)

        def alternate(p):
            return p.as_posix().replace("/", "\\")

        nested = root / "part list Ω" / "組立"
        run("pcb", "export", "pos", "--format", "csv", board)
        run("pcb", "export", "pos", "--format", "csv", alternate(board),
            "-o", alternate(nested / "pick.csv"))
        assert (root / board.with_suffix(".csv").name).read_bytes() == (nested / "pick.csv").read_bytes()

        run("pcb", "export", "drill", alternate(board), "-o", alternate(nested / "drill"))
        assert any((nested / "drill").glob(board.stem + "*.drl"))

        run("sch", "export", "bom", sch, "-o", "reference.csv")
        run("sch", "export", "bom", alternate(sch), "-o", alternate(nested / "bom.csv"))
        assert (root / "reference.csv").read_bytes() == (nested / "bom.csv").read_bytes()

        for domain, cmd, source in [("pcb", "drc", board), ("sch", "erc", sch)]:
            report = nested / cmd / "results.json"
            run(domain, cmd, "--format", "json", "-o", alternate(report), alternate(source))
            assert json.loads(report.read_bytes())["source"] == source.name

        print("Position, drill, hierarchical BOM, DRC and ERC path checks passed")


if __name__ == "__main__":
    main()
