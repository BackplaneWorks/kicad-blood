"""Compare live command discovery, type declarations and descriptor closure."""
import time, fcntl
import json
import os
import re
from pathlib import Path
import subprocess
import shutil
import sys
import tempfile

from oracle_diff import C, DESC, RUNTIME, Side, fields, ld, one

BP = "kiapi.backplane."


def snapshot(path):
    stat = path.stat()
    return stat.st_ino, stat.st_mtime_ns, path.read_bytes()


def opened(side, reference, payload):
    """OpenDocument; only the reference server gets time to start up."""
    end = time.monotonic() + (15 if reference else 0)
    while True:
        r = side.ask(C + "OpenDocument", payload)
        if r[0] != "AS_NOT_READY" or time.monotonic() >= end:
            return r
        time.sleep(0.025)


def unique_caps(names):
    caps = set(names)
    assert len(caps) == len(names), sorted(name for name in caps if names.count(name) > 1)
    return caps


def check_locks(server, board):
    manifest = json.loads(subprocess.check_output([server, "--describe"]))
    caps = unique_caps(manifest["capabilities"])
    reference = json.loads(subprocess.check_output([RUNTIME + "/bin/kicad-cli", "api-server", "--describe"]))
    for key in ("manifestVersion", "apiVersion", "kicadVersion", "fileFormats", "downgradeTargets"):
        assert manifest[key] == reference[key], (key, manifest[key], reference[key])
    # The standalone server has no editor frames.
    unavailable = {
        "embed-autopanels", "embed-gl-fallback", "comment-key-63", "runaction-frame",
        "sim-frame", "em-sim-frame", "plan-select",
    }
    assert not (caps & unavailable), sorted(caps & unavailable)
    ref_caps = set(reference["capabilities"])
    required = ref_caps - unavailable
    assert required <= caps, sorted(required - caps)
    print(f"All {len(required)} required reference capabilities advertised "
          f"({len(caps & ref_caps)}/{len(ref_caps)} shared, {len(caps - ref_caps)} additional, "
          f"{len(caps)} total)")
    print("Editor-only capabilities omitted:", ", ".join(sorted(ref_caps - caps)))
    owner = b'{"username":"Alex","hostname":"workstation","token":"private"}'
    for kind, suffix, content, held in [
        (3, ".kicad_pcb", owner, True), (6, ".kicad_pro", owner, False),
        (1, ".kicad_sch", owner, False), (3, ".kicad_pcb", b"{bad", True),
        (3, ".kicad_pcb", None, False),
    ]:
        src = Path(board).with_suffix(suffix)
        if not src.exists() or not src.with_suffix(".kicad_pro").exists():
            continue
        with tempfile.TemporaryDirectory() as root:
            for tag, argv in (("ref", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("local", [server])):
                side = Side(tag, argv, root, board)
                path = Path(side.dir) / src.name
                if kind == 1:
                    for sheet in src.parent.glob("*.kicad_sch"):
                        shutil.copy(sheet, side.dir)
                lock = path.with_name("~" + src.stem + ".kicad_pro.lck")
                handle = None
                try:
                    wire = side.ask(BP + "GetCapabilities", b"")[3]
                    info = reference if tag == "ref" else manifest
                    assert one(wire, 4) == info["apiVersion"]
                    assert one(wire, 7) == info["fileFormats"]["board"]
                    assert one(wire, 8) == info["fileFormats"]["schematic"]
                    advertised = unique_caps([v.decode() for n, _, v in fields(wire) if n == 5])
                    expected = ref_caps if tag == "ref" else caps
                    assert advertised == expected, (tag, sorted(advertised ^ expected))
                    if content is not None:
                        lock.write_bytes(content)
                        original = snapshot(lock)
                        handle = lock.open("rb")
                        if held:
                            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    before = snapshot(path)
                    status, msg, _, response = opened(side, tag == "ref", bytes([8, kind]) + ld(2, str(path)))
                    assert status == "AS_OK", (tag, msg)
                    record = one(response, 100)
                    if content is not None:
                        assert one(record, 1) == os.fsencode(lock), (tag, kind, record)
                        assert one(record, 2) == (b"Alex" if content == owner else b"")
                        assert one(record, 3) == (b"workstation" if content == owner else b"")
                        assert one(record, 4, 0) == int(held), (tag, record)
                        assert b"private" not in record
                    else:
                        assert not record and not lock.exists()
                    if kind != 6 and tag == "local":
                        spec = ld(1, one(response, 1))
                        rendered = side.ask(C + "SaveDocumentToString", spec)
                        assert rendered[0] == "AS_OK", rendered[:2]
                        text = one(rendered[3], 2)
                        # On a UUID-less PCB, open_text gives items stable IDs in memory.
                        # Allow only those insertions. The on-disk snapshot stays exact.
                        if kind == 3 and b"(uuid " not in before[2] and text != before[2]:
                            uuid = rb' \(uuid "([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})"\)'
                            ids = re.findall(uuid, text)
                            assert ids and len(set(ids)) == len(ids)
                            assert re.sub(uuid, b"", text) == before[2]
                            assert side.ask(C + "SaveDocumentToString", spec) == rendered
                        else:
                            assert text == before[2]
                        assert side.ask(C + "SaveDocument", spec)[0] == "AS_OK"
                        assert snapshot(path) == before
                finally:
                    side.close()
                    if handle:
                        handle.close()
                if content is not None:
                    assert snapshot(lock) == original
                else:
                    assert not lock.exists()
    print("Foreign lock, unchanged save and capability discovery checks passed")


def run(server, board):
    os.environ["KICAD_API_DESCRIPTOR"] = DESC
    check_locks(server, board)
    with tempfile.TemporaryDirectory() as root:
        ref = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        local = Side("native", [server], root, board)
        try:
            for side in (ref, local):
                assert opened(side, side is ref, b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"

            def both(command, payload):
                answers = [side.ask(BP + command, payload) for side in (ref, local)]
                assert answers[0][:3] == answers[1][:3], answers
                return (answers[0][3], answers[1][3])

            for name in ("GetBoardOrigin", "GetBoardLayerName", "GetChanges", "Ping", "GetItemsById"):
                a, b = both("DescribeApi", ld(1, name.lower()))
                assert one(a, 1) == one(b, 1) and one(b, 3) == 1, (name, a, b)
            for name in ("GetBoardOrigin", "GetItems", "BoardOriginType", "Ping", "Vector2", "DocumentSpecifier"):
                a, b = both("DescribeTypes", ld(1, name))
                assert a == b, (name, a, b)
            for query in ("GetBoardOrigin", "", "GetBoardLayerName"):
                a, b = both("SearchApi", ld(1, query))
                assert a == b, (query, a, b)
            a, b = both("DescribeTypes", ld(1, "GetBoardOrigin") + b"\x10\x01\x18\x01")
            names = lambda result: [one(v, 1) for n, _, v in fields(result) if n == 1]
            assert names(a) == names(b), (names(a), names(b))
            assert set(names(one(a, 3))) == set(names(one(b, 3)))
            print("API discovery passed")
        finally:
            local.close()
            ref.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
