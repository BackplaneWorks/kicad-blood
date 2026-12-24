"""Check saved IPC zone fills with KiCad's DRC on disposable project copies.

Usage: refill_drc_live.py SERVER BOARD.kicad_pcb ...
"""
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import time

from kipc import ld, one
from zone_test import ORACLE, session


def drc(path, *options):
    report = Path(path).with_suffix(".drc.json")
    subprocess.run([ORACLE[0], "pcb", "drc", "--format", "json", "--severity-all",
                    "--all-track-errors", *options, "-o", report, path],
                   check=True, stdout=subprocess.DEVNULL, timeout=180)
    result = json.loads(report.read_bytes())
    report.unlink()
    issues = Counter()
    for category in ("violations", "unconnected_items"):
        for issue in result[category]:
            # KiCad regenerates teardrop IDs on every refill. Compare the
            # affected objects by description and location, including counts.
            items = tuple(sorted((item["description"], item["pos"]["x"], item["pos"]["y"])
                                 for item in issue["items"]))
            issues[issue["severity"], category, issue["type"], issue["description"], items] += 1
    return issues


def check(server, board):
    with session([server], board) as (client, doc, path):
        expected = drc(path, "--refill-zones")
        saved = None
        for rpc in ("kiapi.board.commands.RefillZones", "kiapi.common.commands.SaveDocument"):
            deadline = time.monotonic() + 120
            while True:
                status, message, _, _ = client.send(rpc, ld(1, doc))
                if status not in ("AS_BUSY", "AS_NOT_READY") or time.monotonic() >= deadline:
                    break
                time.sleep(.05)
            assert status == "AS_OK", (rpc, status, message)
            if rpc.endswith(".RefillZones"):
                status, msg, _, data = client.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))
                assert status == "AS_OK", msg
                saved = one(data, 2)
        assert saved and Path(path).read_bytes() == saved, "save diverged from the live board"
        actual = drc(path)
    print(Path(board).stem, "KiCad / IPC then KiCad DRC", sum(expected.values()), sum(actual.values()))
    for label, delta in (("added", actual - expected), ("removed", expected - actual)):
        if delta:
            counts = Counter()
            for (severity, _, kind, _, _), count in delta.items():
                counts[severity, kind] += count
            print(" ", label, dict(counts))
            for key, count in delta.most_common(3):
                print(" ", count, key)
    return actual == expected


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    sys.exit(not all([check(sys.argv[1], board) for board in sys.argv[2:]]))
