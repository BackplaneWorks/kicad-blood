"""Run library placement against a packaged IPC server on disposable project copies.

python3 pkg/kicad_ipc/test/library_acceptance.py SERVER [PROJECT.kicad_pro]
Set KICAD_DEMOS to a KiCad demos directory for the project-library pin tests.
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

from kipc import RUNTIME, Client, fields, ld, one, varint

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


def verify_pins(instance, item, distance):
    """Library-local coordinates and orientations from the 17.4 placement reply."""
    definition = one(instance, 6)
    identifier = one(definition, 1)
    assert (one(identifier, 1), one(identifier, 2)) == tuple(item.encode().split(b":")), item
    pins = []
    for field, _, child in fields(definition):
        if field != 9 or one(one(child, 2), 1, 0) not in (0, 1):
            continue
        message = one(child, 1)
        if not one(message, 1).endswith(b".SchematicPin"):
            continue
        pin = one(message, 2)
        pos = one(pin, 4)
        y = one(pos, 2, 0)
        if y >= 1 << 63:
            y -= 1 << 64
        pins.append((one(pin, 3), one(pos, 1, 0), y, one(pin, 6)))
    assert sorted(pins) == [(b"1", 0, -distance, 4), (b"2", 0, distance, 3)], (item, pins)


def read_pins(ask, docs, uid, item, distance):
    # GetItems: KOT_SCH_SYMBOL, selecting by the placed instance's UUID.
    for cmd, query in [("GetItems", b"\x10\x23"), ("GetItemsById", ld(2, ld(1, uid)))]:
        result = ask(COMMON + cmd, ld(1, docs[1]) + query)
        found = [one(v, 2) for n, _, v in fields(result)
                 if n == 3 and one(one(one(v, 2), 1), 1) == uid]
        assert len(found) == 1, (cmd, item, uid)
        verify_pins(found[0], item, distance)


def place(ask, docs, item, x, missing=False, distance=None):
    nick, name = item.split(":")
    symbol = nick == "Device" or distance is not None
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
    if distance is not None:
        for response in (template, item_msg):
            verify_pins(one(response, 2), item, distance)
        uid = one(one(one(item_msg, 2), 1), 1)
        assert uid
        return uid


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


def create_by_id(ask, docs, item, distance):
    """No drawing in the request. Check a dropped trial and two committed instances."""
    nick, name = item.split(":")
    lib = ld(1, nick) + ld(2, name)
    url = ld(1, "type.googleapis.com/kiapi.schematic.types.SchematicSymbolInstance")
    header = ld(1, docs[1])

    def request(identifier, index):
        point = b"\x08" + varint(40000000 + index * 10000000) + b"\x10" + varint(20000000)
        field = ld(2, "Reference") + ld(3, ld(5, "R80" + str(index)))
        return ld(2, url + ld(2, ld(3, point) + identifier + ld(7, field) + ld(13, b"\x08\x01")))

    def submit():
        body = header + request(ld(6, ld(1, lib)), 1) + request(ld(22, lib), 2)
        rows = [row for n, _, row in fields(ask(COMMON + "CreateItems", body)) if n == 3]
        assert len(rows) == 2
        ids = []
        for row in rows:
            assert one(one(row, 1), 1) == 1, one(row, 1)
            instance = one(one(row, 2), 2)
            verify_pins(instance, item, distance)
            assert any(n == 9 and one(one(v, 1), 1).endswith(b".SchematicGraphicShape")
                       for n, _, v in fields(one(instance, 6))), item
            ids.append(one(one(instance, 1), 1))
        assert all(ids) and ids[0] != ids[1]
        return ids

    before = one(ask(COMMON + "SaveDocumentToString", docs[1]), 2)
    token = one(ask(COMMON + "BeginCommit", header), 1)
    submit()
    ask(COMMON + "EndCommit", ld(1, token) + b"\x10\x02" + ld(4, docs[1]))
    bad = request(ld(6, ld(1, ld(1, nick) + ld(2, "NoSuchPart"))), 3)
    refusal = one(one(ask(COMMON + "CreateItems", header + bad), 3), 1)
    assert one(refusal, 1) != 1 and b"NoSuchPart" in one(refusal, 2), refusal
    assert before == one(ask(COMMON + "SaveDocumentToString", docs[1]), 2)
    ids = submit()
    for uid in ids:
        read_pins(ask, docs, uid, item, distance)
    print("CreateItems by definition.id and lib_id passed", item)
    return ids


def project_pins(server, source, demos):
    for demo, library, item, distance in [
        ("ecc83", "ecc83-pp.kicad_sym", "ecc83-pp:R", 3810000),
        ("video", "libs/video_schlib.kicad_sym", "video_schlib:CAPAPOL", 5080000),  # extends CP
    ]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / "project" / source.name
            (project.parent / library).parent.mkdir(parents=True)
            for ext in (".kicad_pro", ".kicad_sch", ".kicad_pcb"):
                shutil.copyfile(source.with_suffix(ext), project.with_suffix(ext))
            for f in ("sym-lib-table", library):
                shutil.copyfile(demos / demo / f, project.parent / f)
            with session(server, root, project) as (ask, docs):
                created = create_by_id(ask, docs, item, distance)
                uid = place(ask, docs, item, 20, distance=distance)
                read_pins(ask, docs, uid, item, distance)
                ask(COMMON + "SaveDocument", docs[1])
            with session(server, root, project) as (ask, docs):
                read_pins(ask, docs, uid, item, distance)
                for key in created:
                    read_pins(ask, docs, key, item, distance)
            print(item, "template, placement and live/reopened pins passed")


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
            created = create_by_id(ask, docs, SYMBOL, 2540000)
            stock_id = place(ask, docs, SYMBOL, 20, distance=2540000)
            read_pins(ask, docs, stock_id, SYMBOL, 2540000)
            for x, item in enumerate([RESISTOR, HOLE], 2):
                place(ask, docs, item, 20 * x)
            statuses(ask)
            for item in ["Resistor_SMD:NoSuchPart", "NoSuchLibrary:NoSuchPart", "Device:NoSuchPart"]:
                place(ask, docs, item, 80, missing=True)
            for doc in docs.values():
                ask(COMMON + "SaveDocument", doc)
        with session(server, root, project) as (ask, docs):
            read_pins(ask, docs, stock_id, SYMBOL, 2540000)
            for key in created:
                read_pins(ask, docs, key, SYMBOL, 2540000)
            for k, item in [(1, SYMBOL), (3, RESISTOR), (3, HOLE)]:
                saved = one(ask(COMMON + "SaveDocumentToString", docs[k]), 2)
                token = ('(lib_id "' if k == 1 else '(footprint "') + item + '"'
                assert saved.count(token.encode()) == before[k].count(token.encode()) + (3 if k == 1 else 1), item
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
    server = Path(sys.argv[1]).resolve()
    source = Path(sys.argv[2]) if len(sys.argv) > 2 else SAMPLE
    project_pins(server, source, Path(os.environ.get("KICAD_DEMOS", Path(RUNTIME) / "share/kicad/demos")))
    run(server, source)
