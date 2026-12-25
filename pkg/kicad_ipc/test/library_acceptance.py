"""Run library placement against a packaged IPC server on disposable project copies.

python3 pkg/kicad_ipc/test/library_acceptance.py SERVER [PROJECT.kicad_pro]
Use a paired schematic and PCB. No project tables are copied. To test a bare
development binary, set KICAD_STOCK_DATA_HOME to the package's share/kicad.
"""
from contextlib import contextmanager
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from kipc import Client, fields, ld, one, varint

COMMON = "kiapi.common.commands."
SYMBOL = "Device:R_Small"
RESISTOR = "Resistor_SMD:R_0603_1608Metric"
HOLE = "Backplane_MountingHole:MountingHole_2.1mm_ExposedSubstrate"
SAMPLE = Path(__file__).resolve().parents[3] / "examples/multiboard_sample/carrier/carrier.kicad_pro"


@contextmanager
def session(server, root, project):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("KICAD", "BACKPLANE_KICAD"))}
    env.update(HOME=str(root), XDG_CONFIG_HOME=str(root / "config"),
               KICAD_CONFIG_HOME=str(root / "config/kicad"), XDG_CACHE_HOME=str(root / "cache"))
    if "KICAD_STOCK_DATA_HOME" in os.environ:
        env["KICAD_STOCK_DATA_HOME"] = os.environ["KICAD_STOCK_DATA_HOME"]
    sock = str(root / "ipc")
    proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid())], env=env)
    try:
        client = Client(sock)

        def ask(cmd, body, expected="AS_OK"):
            status, msg, _, data = client.send(cmd, body)
            assert status == expected, (cmd, status, msg)
            return data if status == "AS_OK" else msg

        docs = {}
        for kind, ext in [(1, ".kicad_sch"), (3, ".kicad_pcb")]:
            result = ask(COMMON + "OpenDocument", b"\x08" + varint(kind) + ld(2, str(project.with_suffix(ext))))
            docs[kind] = ld(1, one(result, 1))
        yield ask, docs
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def place(ask, docs, item, x, missing=False):
    nick, name = item.split(":")
    symbol = nick == "Device"
    cmd = "kiapi.schematic.commands.PlaceSymbolFromLibrary" if symbol else "kiapi.board.commands.PlaceFootprintFromLibrary"
    point = b"\x08" + varint(x * 1000000) + b"\x10" + varint(40000000)
    body = ld(1, docs[1 if symbol else 3]) + ld(2, ld(1, nick) + ld(2, name)) + ld(3, point)
    if symbol:
        body += ld(5, b"\x08\x01") + ld(6, "R9101")
    if missing:
        msg = ask(cmd, body, "AS_BAD_REQUEST")
        assert nick in msg and (nick == "NoSuchLibrary" or name in msg), msg
        assert "library" in msg.lower(), msg
        print("Refused", msg)
        return
    # The hub first obtains a template in a dropped commit.
    header = docs[1 if symbol else 3]
    commit = one(ask(COMMON + "BeginCommit", ld(1, header)), 1)
    template = one(ask(cmd, body), 2)
    assert one(template, 2), item
    ask(COMMON + "EndCommit", ld(1, commit) + b"\x10\x02" + ld(4, header))
    item_msg = one(ask(cmd, body), 2)
    assert one(item_msg, 2), item
    print("Placed", item)


def statuses(ask):
    data = ask(COMMON + "GetLibraryStatuses", ld(1, bytes([1, 2])) + b"\x10\x03")
    rows = {}
    for field, _, value in fields(data):
        if field == 1:
            entry = one(value, 1)
            rows[one(entry, 3), one(entry, 1).decode()] = one(value, 2)
    for key in [(1, "Device"), (2, "Resistor_SMD"), (2, "Backplane_MountingHole")]:
        assert rows.get(key) == 3, (key, rows.get(key))
    assert (2, "NoSuchLibrary") not in rows


def run(server, source):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        project = root / "project" / source.name
        project.parent.mkdir()
        for ext in (".kicad_pro", ".kicad_sch", ".kicad_pcb"):
            shutil.copyfile(source.with_suffix(ext), project.with_suffix(ext))
        with session(server, root, project) as (ask, docs):
            def snapshot(kind):
                return one(ask(COMMON + "SaveDocumentToString", docs[kind]), 2)

            before = {k: snapshot(k) for k in docs}
            for x, item in enumerate([SYMBOL, RESISTOR, HOLE], 1):
                place(ask, docs, item, 20 * x)
            statuses(ask)
            for item in ["Resistor_SMD:NoSuchPart", "NoSuchLibrary:NoSuchPart", "Device:NoSuchPart"]:
                place(ask, docs, item, 80, missing=True)
            for doc in docs.values():
                ask(COMMON + "SaveDocument", doc)
        with session(server, root, project) as (ask, docs):
            for k, item in [(1, SYMBOL), (3, RESISTOR), (3, HOLE)]:
                saved = one(ask(COMMON + "SaveDocumentToString", docs[k]), 2)
                token = ('(lib_id "' if k == 1 else '(footprint "') + item + '"'
                assert saved.count(token.encode()) == before[k].count(token.encode()) + 1, item
                ids = rb'\((?:lib_id|footprint)\s+"([^"]+)"'
                added = set(re.findall(ids, saved)) - set(re.findall(ids, before[k]))
                for lib_id in added:
                    assert b"/" not in lib_id and b"\\" not in lib_id, lib_id
                assert str(root).encode() not in saved
        print("Save and fresh-process reopen passed")

        # Map a stock nickname to a different real library through a nested personal table.
        config = root / "config/kicad/10.99"
        config.mkdir(parents=True, exist_ok=True)
        nested = config / "nested"
        nested.write_text('(fp_lib_table (version 7) (lib (name "Resistor_SMD")(type "KiCad")'
                          '(uri "${BACKPLANE_KICAD_LIBRARY}/libraries/Backplane_MountingHole.pretty")(options "")(descr "")))')
        (config / "fp-lib-table").write_text('(fp_lib_table (version 7) (lib (name "Personal")(type "Table")'
                                              f'(uri "{nested.as_posix()}")(options "")(descr "")))')
        with session(server, root, project) as (ask, docs):
            statuses(ask)
            place(ask, docs, RESISTOR, 80, missing=True)
            place(ask, docs, "Resistor_SMD:" + HOLE.split(":")[1], 80)
        print("Nested personal override passed")


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]) if len(sys.argv) > 2 else SAMPLE)
