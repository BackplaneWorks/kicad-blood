"""Compare symbol transforms with KiCad 17.6. Run with kicad-blood-ipc as argument."""
import os
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from contextlib import contextmanager
from pathlib import Path

from kipc import Client, RUNTIME, fields, ld, one, varint
from sch_sheets_test import remade

REFERENCE = [RUNTIME + "/bin/kicad-cli", "api-server"]
DATA = Path(RUNTIME) / "share/kicad"
VIDEO = Path(os.environ.get("KICAD_DEMOS", DATA / "demos")) / "video"
CASES = [(angle, x, y) for angle in range(1, 5) for x, y in ((0, 0), (1, 0), (0, 1), (1, 1))]


@contextmanager
def opened(argv, folder, name="pal-ntsc"):
    sock = folder + "/" + uuid.uuid4().hex[:6]
    proc = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())],
                            env=dict(os.environ, HOME=folder, XDG_CONFIG_HOME=folder,
                                     KICAD_STOCK_DATA_HOME=str(DATA)), stdout=subprocess.DEVNULL)
    try:
        client = Client(sock)

        def call(command, body):
            for _ in range(100):
                status, reason, _, result = client.send("kiapi.common.commands." + command, body)
                if status != "AS_NOT_READY":
                    break
                time.sleep(.05)
            assert status == "AS_OK", (command, status, reason)
            return result

        opened_doc = call("OpenDocument", b"\x08\x01" + ld(2, folder + "/" + name + ".kicad_sch"))
        doc = ld(1, one(opened_doc, 1))
        yield call, doc
        client.s.close()
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def uid(item):
    return one(one(one(item, 2), 1), 1)


def pose(item):
    transform = one(one(item, 2), 4)
    return tuple(one(transform, n, 0) for n in (1, 2, 3))


def symbols(call, doc):
    result = call("GetItems", ld(1, doc) + b"\x10\x23")
    return {uid(item): item for n, _, item in fields(result) if n == 3}


def change(call, doc, command, items):
    result = call(command, ld(1, doc) + b"".join(ld(2, item) for item in items))
    rows = [row for n, _, row in fields(result) if n == 3]
    assert len(rows) == len(items)
    for row in rows:
        assert one(one(row, 1), 1) == 1, (command, one(row, 1))
    return [one(row, 2) for row in rows]


def exercise(argv, library=False):
    with tempfile.TemporaryDirectory() as folder:
        shutil.copytree(VIDEO, folder, dirs_exist_ok=True)
        with opened(argv, folder) as (call, doc):
            original = symbols(call, doc)
            ids = sorted(original)[:9]
            assert len(ids) == 9
            initial = {key: pose(item) for key, item in original.items()}
            updates, created = [], {}
            for index, (angle, x, y) in enumerate(CASES):
                tf = bytes([8, angle, 16, x, 24, y])
                if not library:
                    batch = [remade(original[key], {2: remade(one(original[key], 2), {4: tf})})
                             for key in ids]
                    replies = change(call, doc, "UpdateItems", batch)
                    after = symbols(call, doc)
                    assert {uid(item) for item in replies} == set(ids)
                    assert all(pose(item) == pose(after[uid(item)]) for item in replies)
                    updates.append([pose(after[key]) for key in ids])
                template = original[ids[0]]
                pos = b"\x08" + varint(10000000 + 5000000 * index) + b"\x10" + varint(10000000)
                if library:
                    body = ld(3, pos) + ld(4, tf) + ld(22, ld(1, "Device") + ld(2, "R"))
                else:
                    # Keep the complete definition, omit unrelated field style overrides.
                    symbol = one(template, 2)
                    body = ld(1, ld(1, str(uuid.uuid4()))) + ld(3, pos) + ld(4, tf)
                    body += b"".join(ld(n, one(symbol, n)) for n in (6, 7, 8, 13, 22))
                item, = change(call, doc, "CreateItems", [remade(template, {2: body})])
                created[uid(item)] = pose(item)
            assert len(created) == len(CASES)
            final = {key: pose(item) for key, item in symbols(call, doc).items()}
            assert all(final[key] == value for key, value in created.items())
            call("SaveDocument", doc)
        for reader in [argv, REFERENCE] if argv != REFERENCE else [REFERENCE]:
            with opened(reader, folder) as (call, doc):
                disk = {key: pose(item) for key, item in symbols(call, doc).items()}
                assert disk == final, (reader, [(k, v, disk.get(k)) for k, v in final.items() if disk.get(k) != v])
        return initial, updates, list(created.values())


# KiCad 17.6 sets X and Y sequentially. At 180 degrees this loses X.
# Preserve the requested geometry, including when both reflections cancel the turn.
# Keys are (orientation enum, X, Y), values are (17.6 reply, intended result).
DIFFERENCES = {
    (3, 1, 0): ((1, 0, 0), (1, 0, 1)),
    (3, 1, 1): ((1, 0, 1), (1, 0, 0)),
}


if __name__ == "__main__":
    initial, updates, creates = exercise(REFERENCE)
    actual, changed, made = exercise([sys.argv[1]])
    assert actual == initial
    placed = exercise([sys.argv[1]], library=True)[2]
    for index, case in enumerate(CASES):
        reference, expected = DIFFERENCES.get(case, (creates[index], creates[index]))
        assert creates[index] == reference and updates[index] == [reference] * 9, case
        assert changed[index] == [expected] * 9, ("update", case, expected, changed[index])
        assert made[index] == expected, ("create", case, expected, made[index])
        assert placed[index] == expected, ("library", case, expected, placed[index])
    print("Passed initial read, 9 x 16 updates, 16 creates, 16 library placements and reopen")
