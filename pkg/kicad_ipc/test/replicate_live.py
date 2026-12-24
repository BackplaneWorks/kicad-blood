"""Compare ReplicateLayout with KiCad on two disposable Quad Power Profiler copies."""
import json
import struct
import sys
import tempfile
import time

from kipc import RUNTIME, fields, ld, one, varint
from oracle_diff import C, Side, UUID

RPC = "kiapi.backplane.ReplicateLayout"


def scalar(n, v):
    return varint(n << 3) + varint(v)


def summary(body):
    # New UUIDs differ and KiCad emits unordered component and item sets.
    out = []
    for n, _, value in fields(body):
        if n == 7:
            items = [(k, b"new" if k == 14 else v) for k, _, v in fields(value)]
            value = sorted(items)
        out.append((n, value))
    return sorted(out)


def run(server, board):
    with tempfile.TemporaryDirectory() as root:
        oracle = Side("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        blood = Side("bp", [server], root, board)
        try:
            for side in (oracle, blood):
                deadline = time.monotonic() + 5
                while True:
                    st, msg, _, out = side.ask(C + "OpenDocument", scalar(1, 3) + ld(2, side.path))
                    if st != "AS_NOT_READY" or time.monotonic() >= deadline:
                        break
                    time.sleep(.025)
                assert st == "AS_OK", msg
                side.doc = ld(1, one(out, 1))

            def snapshot():
                st, msg, _, body = blood.ask(C + "SaveDocumentToString", blood.doc)
                assert st == "AS_OK", msg
                return one(body, 2)

            def compare(request, expected="AS_OK"):
                a, b = [s.ask(RPC, s.doc + request) for s in (oracle, blood)]
                assert a[0] == b[0] == expected, (a[:3], b[:3])
                if expected != "AS_OK":
                    assert a[1] == b[1], (a[1], b[1])
                    return
                assert a[2] == b[2] == RPC + "Response"
                left, right = summary(a[3]), summary(b[3])
                if left != right:
                    for x, y in zip(left, right):
                        if x != y and x[0] == y[0] == 7:
                            raise AssertionError((str(sorted(set(x[1])-set(y[1])))[:300],
                                                  str(sorted(set(y[1])-set(x[1])))[:300]))
                    raise AssertionError((str(left)[:160], str(right)[:160]))
                return one(b[3], 7)

            before = snapshot()
            src = ld(2, "Channel 1") + scalar(3, 2)
            req = src + ld(4, ld(1, "Channel 2"))
            dry = scalar(16, 1)
            compare(ld(2, "missing") + dry, "AS_BAD_REQUEST")
            compare(req + ld(14, "missing") + dry, "AS_BAD_REQUEST")
            compare(req + dry)
            compare(req + scalar(9, 1) + scalar(10, 0) + dry)
            offset = scalar(1, -12000000) + scalar(2, 24000000)
            angle = b"\x09" + struct.pack("<d", 90.0)
            rotated = ld(1, "Channel 3") + ld(3, offset) + ld(4, angle)
            compare(req + ld(4, rotated) + dry)
            compare(req + scalar(11, 1) + scalar(12, 1) + scalar(13, 1) + dry)
            compare(src + ld(4, ld(1, "missing")) + dry, "AS_BAD_REQUEST")
            assert snapshot() == before
            result = compare(req)
            assert one(result, 3) and one(result, 9) and one(result, 10)
            after = snapshot()
            assert after != before
            live = set(UUID.findall(after))
            for n, _, v in fields(result):
                if n in (14, 15, 16):
                    assert (one(v, 1) in live) == (n != 16)
            st, msg, _, out = blood.ask("kiapi.backplane.v2.UndoActor", ld(1, "{}"))
            assert st == "AS_OK" and json.loads(one(out, 1))["status"] == "OK", (msg, out[:200])
            assert snapshot() == before
            print("ReplicateLayout matched KiCad, undo restored original board")
        finally:
            blood.close()
            oracle.c.send("kiapi.backplane.Shutdown", scalar(1, 1))
            assert oracle.p.wait(20) == 0


if __name__ == "__main__":
    run(*sys.argv[1:])
