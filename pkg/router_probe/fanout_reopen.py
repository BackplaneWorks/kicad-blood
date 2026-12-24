"""Load the fanout probe's checked, refilled output with KiCad on Linux."""

import argparse
import os
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", help="compiled router_probe.fanout.main")
    parser.add_argument("base", help="board path without .kicad_pcb")
    parser.add_argument("query", nargs="?", help="shove JSON, omit for via drag")
    parser.add_argument("--cli", default="kicad-cli")
    args = parser.parse_args()
    cmd = [args.probe, args.base]
    if args.query is not None:
        cmd.append(args.query)
    # The native PCB_IO_KICAD_SEXPR loader accepts a seekable stdin.
    # An ordinary pipe fails the CLI regular-file check.
    with os.fdopen(os.memfd_create("fanout"), "w+b") as stream:
        subprocess.run([*cmd, "--stdout"], stdout=stream, check=True)
        size = stream.tell()
        if not size:
            raise SystemExit("fanout returned no board data")
        stream.seek(0)
        with tempfile.TemporaryDirectory() as config:
            subprocess.run(
                [args.cli, "pcb", "downgrade", "--dry-run", "/dev/stdin"],
                stdin=stream,
                env=dict(os.environ, KICAD_CONFIG_HOME=config),
                check=True,
            )
        print(f"KiCad loaded {size} bytes from the refilled edit")


if __name__ == "__main__":
    main()
