"""Usage: python3 sheet_create.py SERVER ECC83-PP.kicad_pro"""
from pathlib import Path
import shutil
import sys
import tempfile

from library_acceptance import COMMON, session
from kipc import fields, ld, one, varint


def num(key, value):
    return varint(key << 3) + varint(value)


def xy(x, y):
    return num(1, x) + num(2, y)


def replace(data, key, value):
    return b"".join(ld(n, v) if w == 2 else num(n, v)
                    for n, w, v in fields(data) if n != key) + ld(key, value)


def label(key, value, y, va):
    attrs = ld(14, xy(1270000, 1270000)) + num(2, 1) + num(3, va)
    return ld(2, key) + ld(3, ld(2, xy(10000000, y)) + ld(3, attrs) + ld(5, value)) + num(4, 1)


def run(server, source):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        project = root / source.name
        child = root / "power.kicad_sch"
        for ext in [".kicad_pro", ".kicad_sch", ".kicad_pcb"]:
            shutil.copyfile(source.with_suffix(ext), project.with_suffix(ext))
        for reopen in [False, True]:
            with session(server, root, project) as (ask, docs):
                doc = docs[1]

                def write(cmd, item, drop=False):
                    token = one(ask(COMMON + "BeginCommit", ld(1, doc)), 1)
                    row = one(ask(COMMON + cmd, ld(1, doc) + ld(2, item)), 3)
                    assert one(one(row, 1), 1) == 1, one(row, 1)
                    ask(COMMON + "EndCommit", ld(1, token) + num(2, 2 if drop else 1) + ld(4, doc))
                    return one(row, 2)

                def resistor():
                    symbols = ask(COMMON + "GetItems", ld(1, doc) + num(2, 35))
                    return next(v for n, _, v in fields(symbols) if n == 3 and
                                one(one(one(one(v, 2), 7), 3), 5) == b"R1")

                if not reopen:
                    sym = resistor()
                    value = one(one(sym, 2), 8)
                    t = replace(one(value, 3), 3, ld(14, xy(1500000, 1500000)) + num(8, 1))
                    write("UpdateItems", ld(1, one(sym, 1)) + ld(2, replace(one(sym, 2), 8, replace(value, 3, t))))
                    name = label("Sheetname", "Power", 9288400, 3)
                    file = label("Sheetfile", str(child), 20744600, 1)
                    pin = ld(2, xy(10000000, 12540000)) + ld(3, ld(5, "IN")) + num(5, 1) + num(6, 1)
                    sheet = ld(2, xy(10000000, 10000000)) + ld(3, xy(25400000, 10160000))
                    sheet += ld(7, name) + ld(8, file) + ld(10, pin) + ld(16, "2")
                    url = ld(1, "type.googleapis.com/kiapi.schematic.types.SheetSymbol")
                    write("CreateItems", url + ld(2, sheet), drop=True)
                    assert b"power.kicad_sch" not in ask("kiapi.schematic.commands.GetSchematicHierarchy", doc)
                    made = one(write("CreateItems", url + ld(2, sheet)), 2)
                    assert one(one(one(made, 10), 3), 5) == b"IN"
                    file = replace(one(made, 8), 3, replace(one(one(made, 8), 3), 5, child.name))
                    write("UpdateItems", url + ld(2, replace(made, 8, file)))
                    assert not child.exists()
                hierarchy = ask("kiapi.schematic.commands.GetSchematicHierarchy", doc)
                entry = one(one(hierarchy, 2), 5)
                assert one(entry, 2) == b"Power" and one(entry, 3) == child.name.encode(), entry
                target = ld(1, one(doc, 1) + ld(3, one(entry, 1)))
                ask(COMMON + "GetItems", ld(1, target) + num(2, 35))
                attrs = one(one(one(one(resistor(), 2), 8), 3), 3)
                assert one(attrs, 14) == xy(1500000, 1500000), attrs
                assert one(attrs, 8) == 1, attrs
                if not reopen:
                    ask(COMMON + "SaveDocument", doc)
                    assert child.is_file()
                print("Sheet, pin, child and R1 value size passed", "after reopen" if reopen else "live")


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]))
