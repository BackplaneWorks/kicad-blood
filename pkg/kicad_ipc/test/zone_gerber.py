"""Edit a copy of KiCad 9 Tiny Tapeout via IPC and compare its saved copper to KiCad.

Usage: zone_gerber.py SERVER BLOOD_CLI KICAD_CLI tinytapeout-demo.kicad_pcb
"""
from pathlib import Path
import re
import subprocess
import sys

from gerber_export import artwork
from zone_test import ZONE, block, ld, nm, one, put, session, zones


def save(client, doc, path):
    status, why, _, _ = client.send("kiapi.common.commands.SaveDocument", ld(1, doc))
    assert status == "AS_OK", (status, why)
    text = path.read_text()
    assert int(re.search(r"\(version (\d+)\)", text)[1]) < 20250210
    return text


def update(client, doc, verb, msg):
    body = ld(1, ld(1, doc)) + ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, msg))
    status, why, _, reply = client.send("kiapi.common.commands." + verb, body)
    row = one(one(reply, 3), 1)
    assert status == "AS_OK" and one(row, 1) == 1, (status, why, row)


def copper(cli, path, tag):
    dest = path.parent / tag
    proc = subprocess.run([cli, "pcb", "export", "gerbers", "-l", "F.Cu,B.Cu",
                           "-o", str(dest) + "/", path], capture_output=True, text=True)
    assert proc.returncode == 0, (tag, proc.stderr, proc.stdout)
    assert "Legacy zone fill strategy" not in proc.stderr + proc.stdout, tag
    files = {p.name: artwork(p.read_text()) for p in dest.iterdir() if p.suffix in (".gtl", ".gbl")}
    assert len(files) == 2, (tag, files.keys())
    return files


def refill(server, blood, oracle, board):
    with session([server], board) as (client, doc, filename):
        path = Path(filename)
        status, why, _, _ = client.send("kiapi.board.commands.RefillZones", ld(1, doc))
        assert status == "AS_OK", (status, why)
        saved = save(client, doc, path)
        assert saved.count("(filled_areas_thickness no)") == 2
        for key in zones(client, doc):
            assert "(fill yes" in block(saved, key)
        expected = copper(oracle, path, "refilled")
        actual = copper(blood, path, "blood")
        assert actual == expected, "Blood and KiCad plot different refilled copper"
        print(path.name, "refill", {k: sum(line.count("G36*") for line in v) for k, v in actual.items()}, "regions match")


def check(server, blood, oracle, board):
    with session([server], board) as (client, doc, filename):
        path = Path(filename)
        original = copper(oracle, path, "original")
        current = zones(client, doc)
        uid = "725b96d8-f69d-47b6-b962-ef074550a858"
        msg = current[uid]
        assert one(msg, 9) == 1 and one(msg, 10)
        msg = put(put(msg, 8, 77), 6, put(one(msg, 6), 2, nm(310000)))
        update(client, doc, "UpdateItems", msg)
        saved = save(client, doc, path)
        assert "(priority 77)" in saved and "(clearance 0.31)" in saved
        assert saved.count("(filled_areas_thickness no)") == 2, "lost zero-thickness fill marker"
        assert "(fill yes" in block(saved, uid), "lost filled flag"
        expected = copper(oracle, path, "edited")
        assert original == expected, "the settings-only edit changed saved copper"
        actual = copper(blood, path, "blood")
        assert expected == actual, "Blood and KiCad plot different copper"
        print(path.name, "set", {k: sum(line.count("G36*") for line in v) for k, v in actual.items()}, "regions match")
        new_id = "a16858a3-443c-4e78-835e-5dbff6e3f8ab"
        empty = put(put(msg, 9, None), 10, None)
        update(client, doc, "CreateItems", put(empty, 1, ld(1, new_id)))
        added = save(client, doc, path)
        assert new_id in added and added.count("(filled_areas_thickness no)") == 3
        assert "(fill yes" not in block(added, new_id)
        assert copper(oracle, path, "added") == copper(blood, path, "blood-added") == expected
        print(path.name, "new unfilled zone has zero-thickness marker and preserves plotted copper")


if __name__ == "__main__":
    check(*sys.argv[1:])
    refill(*sys.argv[1:])
