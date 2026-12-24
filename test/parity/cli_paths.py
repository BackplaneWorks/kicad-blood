"""Run with CLI, PCB and hierarchical schematic paths on each target OS."""
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile


FORMATS = "kicadsexpr kicadxml spice spicemodel orcadpcb2 pads cadstar allegro".split()
# What one run has and the next one writes anew: the time, and the names of the files themselves.
CLOCK = re.compile(rb"\d{4}[-/.]\d\d[-/.]\d\d[T ]\d\d:\d\d(:\d\d)?([+-]\d\d:?\d\d|Z)?|/CreationDate ?\([^)]*\)|/ModDate ?\([^)]*\)|<title>[^<]*</title>|%%CreationDate:[^\n]*")


def totals(data):
    """Components, libraries, nets and nodes of a KiCad netlist."""
    return tuple(len(re.findall(rb"\(%s\b" % k, data)) for k in (b"comp", b"library", b"net", b"node"))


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
        run("pcb", "export", "pos", "--format", "csv", board.as_posix())
        run("pcb", "export", "pos", "--format", "csv", alternate(board),
            "-o", alternate(nested / "pick.csv"))
        assert (root / board.with_suffix(".csv").name).read_bytes() == (nested / "pick.csv").read_bytes()

        run("pcb", "export", "drill", alternate(board), "-o", alternate(nested / "drill"))
        assert any((nested / "drill").glob(board.stem + "*.drl"))

        run("sch", "export", "bom", sch.as_posix(), "-o", "reference.csv")
        run("sch", "export", "bom", alternate(sch), "-o", alternate(nested / "bom.csv"))
        assert (root / "reference.csv").read_bytes() == (nested / "bom.csv").read_bytes()

        # A path with backslashes must find the child sheets too, so the reference is asked for with slashes.
        for fmt in FORMATS:
            whole, other = root / f"slash.{fmt}", nested / f"net.{fmt}"
            run("sch", "export", "netlist", "--format", fmt, sch.as_posix(), "-o", whole.as_posix())
            run("sch", "export", "netlist", "--format", fmt, alternate(sch), "-o", alternate(other))
            a, b = whole.read_bytes(), other.read_bytes()
            if fmt == "kicadsexpr":
                assert totals(a) == totals(b), (fmt, totals(a), totals(b))
                assert all(totals(a)), ("the schematic must have parts, libraries and nets", totals(a))
            assert CLOCK.sub(b"", a) == CLOCK.sub(b"", b), fmt

        for domain, fmt, source, opts in [("pcb", "pdf", board, ["--layers", "F.Cu"]), ("pcb", "svg", board, ["--layers", "F.Cu"]),
                                          ("pcb", "dxf", board, ["--layers", "F.Cu"]), ("pcb", "ps", board, ["--layers", "F.Cu"]),
                                          ("sch", "pdf", sch, []),
                                          ("sch", "svg", sch, []), ("sch", "dxf", sch, []), ("sch", "ps", sch, [])]:
            whole, other = root / f"{domain}-{fmt}", nested / f"{domain}-{fmt}"
            one = domain == "pcb" or fmt == "pdf"
            more = ["--mode-single"] if domain == "pcb" else []
            for name, p, out in (("slash", source.as_posix(), whole.as_posix()), ("backslash", alternate(source), alternate(other))):
                sep = "/" if name == "slash" else "\\"
                run(domain, "export", fmt, *opts, *more, p, "-o", out + sep + "plot." + fmt if one else out)
            a, b = ({f.name: CLOCK.sub(b"", f.read_bytes()) for f in d.iterdir()} for d in (whole, other))
            assert a and a.keys() == b.keys(), (domain, fmt, sorted(a), sorted(b))
            assert a == b, (domain, fmt, [n for n in a if a[n] != b[n]])

        for domain, source in [("pcb", board), ("sch", sch)]:
            run(domain, "render-view", source.as_posix(), "-o", (root / f"{domain}-view.svg").as_posix())
            run(domain, "render-view", alternate(source), "-o", alternate(nested / f"{domain}-view.svg"))
            assert (root / f"{domain}-view.svg").read_bytes() == (nested / f"{domain}-view.svg").read_bytes(), domain

        for domain, cmd, source in [("pcb", "drc", board), ("sch", "erc", sch)]:
            report = nested / cmd / "results.json"
            run(domain, cmd, "--format", "json", "-o", alternate(report), alternate(source))
            assert json.loads(report.read_bytes())["source"] == source.name

        print("Position, drill, hierarchical BOM, netlist, plot, review, DRC and ERC path checks passed")


if __name__ == "__main__":
    main()
