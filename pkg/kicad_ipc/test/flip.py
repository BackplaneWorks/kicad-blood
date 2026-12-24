"""Compare copper FlipItems and verify position-only footprint edits on isolated documents."""
import re
import sys
import tempfile
from pathlib import Path

from oracle_diff import UUID, B, C, TRACK, ARC, VIA, RUNTIME, Side, fields, items, ld, one, uid, varint


def partial(s, doc, header):
    raw = s.ask(C + "SaveDocumentToString", ld(1, doc))[3]
    before = one(raw, 2)
    reply = s.ask(C + "GetItems", header + ld(2, varint(1)))[3]
    fp = one(one(reply, 3), 2)
    x = one(one(fp, 2), 1, 0) + 1000000
    y = one(one(fp, 2), 2, 0)
    update = ld(1, one(fp, 1)) + ld(2, b"\x08" + varint(x) + b"\x10" + varint(y))
    payload = ld(1, "type.googleapis.com/kiapi.board.types.FootprintInstance") + ld(2, update)
    result = s.ask(C + "UpdateItems", header + ld(2, payload))[3]
    assert one(one(one(result, 3), 1), 1) == 1
    readback = s.ask(C + "GetItemsById", header + ld(2, one(fp, 1)))[3]
    position = one(one(one(readback, 3), 2), 2)
    assert (one(position, 1, 0), one(position, 2, 0)) == (x, y)
    after = one(s.ask(C + "SaveDocumentToString", ld(1, doc))[3], 2)
    assert before != after
    # The target corpus uses KiCad 10 transforms. Check every other byte.
    pose = rb"\(translate\s+[^()]+\)"
    def normalized(raw):
        return re.sub(rb"\(rotate ([-.0-9]+)\)", lambda m: str(float(m[1])).encode(), re.sub(pose, b"", raw))
    assert normalized(before) == normalized(after)
    assert sum(a != b for a, b in zip(re.findall(pose, before), re.findall(pose, after), strict=True)) == 1
    assert before.count(b"(pad ") and before.count(b"(model ")


def check(server, board):
    with tempfile.TemporaryDirectory() as root:
        k = Side("k", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        b = Side("b", [server], root, board)
        try:
            doc = b"\x08\x03" + ld(4, k.file)
            header = ld(1, ld(1, doc))
            file_ids = set(UUID.findall(Path(board).read_bytes()))
            for s in (k, b):
                s.file_ids = file_ids
                assert s.ask(C + "OpenDocument", b"\x08\x03" + ld(2, s.path))[0] == "AS_OK"
            ids = []
            for kind in (TRACK, ARC, VIA):
                found = items(k.ask(C + "GetItems", header + ld(2, varint(kind)))[3])
                ids.extend(list(found)[:20])
            if not ids:
                return
            request = header + b"".join(ld(2, ld(1, key)) for key in ids + [uid(123)])
            # After a commit KiCad may reassign nets based on connectivity.
            # Start each comparison with the exact same input geometry.
            for direction in (1, 2, 0):
                if direction != 1:
                    for side in (k, b):
                        assert side.ask(C + "RevertDocument", ld(1, doc))[0] == "AS_OK"
                        side.known.clear()
                cmd = request + b"\x18" + varint(direction)
                results = [s.ask(B + "FlipItems", cmd) for s in (k, b)]
                assert results[0][:3] == results[1][:3] == ("AS_OK", "", B + "FlipItemsResponse")
                for response in results:
                    assert one(response[3], 1) == one(header, 1)
                    assert one(response[3], 2) == 1
                rows = [[v for n, _, v in fields(r[3]) if n == 3] for r in results]
                assert len(rows[0]) == len(ids) + 1
                for a, z in zip(*rows, strict=True):
                    assert k.norm(a, ids) == b.norm(z, ids), (direction, a, z)
            if Path(board).stem in ("usb-test-board", "fm1_main", "quad_power_profiler"):
                partial(b, doc, header)
            print(k.file, len(ids), "copper items matched for all three flip directions")
        finally:
            k.ask(C + "RevertDocument", ld(1, doc))
            k.ask(C + "CloseDocument", ld(1, doc))
            k.close()
            b.close()


if __name__ == "__main__":
    for path in sys.argv[2:]:
        check(sys.argv[1], path)
