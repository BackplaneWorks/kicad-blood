"""Run with MERGE_BINARY BOARD... and KICAD_CLI set to the KiCad oracle."""
from collections import Counter
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile

pair = runpy.run_path(str(Path(__file__).resolve().parents[1] / "kicad_ffi/router_abi_test.py"))["pair"]


def drc(path):
    output = subprocess.check_output([os.environ["KICAD_CLI"], "pcb", "drc",
                                      "--format", "json", "-o", "/dev/stdout", path])
    report, _ = json.JSONDecoder().raw_decode(output[output.index(b"{"):].decode())
    return Counter((key, v["type"], v["severity"])
                   for key in ("violations", "unconnected_items")
                   for v in report[key])


def check(binary, source):
    keep, remove, _, _ = pair(source.read_text())
    with tempfile.TemporaryDirectory() as folder:
        saved = Path(folder) / source.name
        table = source.parent / "fp-lib-table"
        if table.exists():
            shutil.copyfile(table, saved.parent / table.name)
            for library in source.parent.glob("*.pretty"):
                (saved.parent / library.name).symlink_to(library.resolve(), target_is_directory=True)
        for suffix in (".kicad_pro", ".kicad_dru"):
            if source.with_suffix(suffix).exists():
                shutil.copyfile(source.with_suffix(suffix), saved.with_suffix(suffix))
        with saved.open("wb") as out:
            subprocess.run([binary, source, keep, remove], stdout=out, check=True)
        text = saved.read_text()
        if keep not in text or remove in text:
            raise ValueError("unexpected saved track IDs")
        before, after = drc(source), drc(saved)
        print(source.name, "before", before.total(), "after", after.total(),
              "added", after - before, "removed", before - after, flush=True)
        return before == after


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    sys.exit(int(not all([check(sys.argv[1], Path(p)) for p in sys.argv[2:]])))
