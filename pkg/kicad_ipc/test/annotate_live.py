"""Holds AnnotateSchematic and its save against KiCad's own server, on copies of whole projects.

    python3 annotate_live.py path/to/kicad_ipc_server root.kicad_sch...

KICAD_ROOT names the KiCad to compare with (see kipc.py).
"""
from pathlib import Path
import re
import sys
import tempfile

from check_tasks import C, Project, many
from kipc import RUNTIME, ld, one

A = "kiapi.backplane.AnnotateSchematic"
WAYS = (("by x", b""), ("from scratch by y", b"\x18\x01\x28\x01"), ("from scratch by sheet number", b"\x20\x01\x28\x01"))


def texts(side):
    return {p.relative_to(side.dir): p.read_bytes() for p in sorted(Path(side.dir).rglob("*.kicad_sch"))}


def names(side):
    """Every use of every symbol with its reference, file by file."""
    return {str(p): sorted(re.findall(rb'\(path "([^"]*)"\s*\(reference "([^"]*)"\)', t)) for p, t in texts(side).items()}


def check(server, file):
    ok = True
    for label, options in WAYS:
        with tempfile.TemporaryDirectory(prefix="annot") as root:
            sides = [Project("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, file),
                     Project("bp", [server], root, file)]
            try:
                told, disk, dirty, after = [], [], [], []
                for s in sides:
                    d, before = s.open(1, s.path), texts(s)
                    status, words, _, reply = s.ask(A, ld(1, d) + options)
                    told.append((status, words, sorted(many(reply, 1)), one(reply, 2, 0), one(reply, 3, 0)))
                    disk.append(texts(s) == before)
                    dirty.append(s.ask(C + "GetDocumentModifiedState", ld(1, d))[3])
                    s.ask(C + "SaveDocument", ld(1, d))
                    after.append(names(s))
                same = [x[0] == x[1] for x in (told, disk, dirty, after)]
                print("  %-5s %s: %s, %d renamed; reply, disk before saving (%s), modified state, saved files %s" % (
                    "same" if all(same) else "DIFF", label, told[0][0], told[0][4], disk, same))
                ok &= all(same)
            finally:
                for s in sides:
                    s.stop()
    return ok


if __name__ == "__main__":
    good = 0
    for name in sys.argv[2:]:
        print(Path(name).name)
        good += check(sys.argv[1], Path(name).resolve())
    print("%d of %d files the same" % (good, len(sys.argv) - 2))
