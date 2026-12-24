"""Load the fanout probe's checked, refilled output with KiCad on Linux."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import tempfile


def findings(cli, board, folder, fds=()):
    report = folder / "drc.json"
    report.unlink(missing_ok=True)
    subprocess.run(
        [cli, "pcb", "drc", "--format", "json", "--severity-all",
         "--all-track-errors", "-o", report, board],
        pass_fds=fds, check=True, stdout=subprocess.DEVNULL,
        env=dict(os.environ, KICAD_CONFIG_HOME=str(folder), LC_ALL="C"),
    )
    return json.loads(report.read_bytes())


def rows(result, exact):
    # Compare a multiset: report order may change under parallel DRC.
    # Exact mode retains item order inside a finding.
    def key(section, row):
        details = json.dumps(row, sort_keys=True, ensure_ascii=False) if exact else None
        return (section, row["type"], row["severity"], row.get("excluded", False),
                row.get("layer", ""), tuple(sorted(item["uuid"] for item in row["items"])), details)

    return Counter(
        key(section, row)
        for section in ("violations", "unconnected_items", "schematic_parity")
        for row in result[section]
    )


def compare(cli, base, stream, exact=False):
    # Keep the original basename and project inputs. DRC selects the
    # loader by extension, so give the anonymous edit a temporary alias.
    original = Path(base + ".kicad_pcb").absolute()
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        edited = folder / original.name
        edited.symlink_to(f"/proc/self/fd/{stream.fileno()}")
        inputs = [original.with_suffix(s) for s in (".kicad_pro", ".kicad_dru", ".pro")]
        inputs.append(original.parent / "fp-lib-table")
        inputs.extend(original.parent.glob("*.pretty"))
        inputs.extend(original.parent.glob("*.kicad_wks"))
        for path in inputs:
            if path.exists():
                (folder / path.name).symlink_to(path)
        before = rows(findings(cli, original, folder), exact)
        stream.seek(0)
        after = rows(findings(cli, edited, folder, (stream.fileno(),)), exact)
        if before != after:
            raise SystemExit(f"KiCad DRC changed: missing {before-after}, extra {after-before}")
        errors = sum(n for (_, _, severity, excluded, _, _, _), n in before.items()
                     if severity == "error" and not excluded)
        print(f"KiCad DRC matched {sum(before.values())} findings including {errors} active errors")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", help="compiled router_probe.fanout.main")
    parser.add_argument("base", help="board path without .kicad_pcb")
    parser.add_argument("query", nargs="?", help="shove JSON, omit for via drag")
    parser.add_argument("--cli", default="kicad-cli")
    parser.add_argument("--drc", action="store_true",
                        help="compare KiCad DRC finding identities before and after refill")
    parser.add_argument("--exact-drc", action="store_true",
                        help="compare full KiCad findings including coordinates and descriptions")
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
        if args.drc or args.exact_drc:
            compare(args.cli, args.base, stream, args.exact_drc)


if __name__ == "__main__":
    main()
