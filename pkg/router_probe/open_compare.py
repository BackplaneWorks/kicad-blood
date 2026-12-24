"""Compare both editor opens on a track returned by the live KiCad API server.

Run with a release libkicad_blood.so followed by one or more PCB paths.
Timings exclude disk I/O, KiCad setup and serialization verification.
"""
import argparse
import ctypes as c
import json
from pathlib import Path
from statistics import median
import sys
import tempfile
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "kicad_ipc/test"))
from oracle_diff import Side, C, RUNTIME, ld, fields, one


def point(vector):
    return {"x": c.c_int64(one(vector, 1, 0)).value, "y": c.c_int64(one(vector, 2, 0)).value}


def reference(board):
    with tempfile.TemporaryDirectory() as directory:
        api = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], directory, str(board))
        try:
            for _ in range(50):
                status, msg, _, _ = api.ask(C + "OpenDocument", b"\x08\x03" + ld(2, api.path))
                if status != "AS_NOT_READY":
                    break
                time.sleep(.05)
            if status != "AS_OK":
                raise RuntimeError(msg)
            doc = b"\x08\x03" + ld(4, api.file)
            status, msg, _, reply = api.ask(C + "GetItems", ld(1, ld(1, doc)) + ld(2, b"\x0b"))
            if status != "AS_OK":
                raise RuntimeError(msg)
            for k, _, item in fields(reply):
                if k != 3:
                    continue
                track = one(item, 2)
                # KiCad protobuf BL_F_Cu is 3. Use only front copper.
                if one(track, 6, 0) != 3:
                    continue
                a, b = point(one(track, 2)), point(one(track, 3))
                path = [dict(a=a, b=b, trace=dict(net=0, width=150000, layers=1))]
                query = dict(net="", copper=100000, edge=200000, hole=150000, path=path)
                return one(one(track, 1), 1).decode(), json.dumps(query).encode()
            raise ValueError(f"{board} has no front copper track")
        finally:
            api.p.terminate()
            api.p.wait(10)


def measure(lib, opener, data, payload):
    handle, n = c.c_uint64(), c.c_uint64()
    op = b"route.board_hits"
    out = c.create_string_buffer(262144)
    start = time.perf_counter_ns()
    assert opener(data, len(data), c.byref(handle)) == 1
    opened = time.perf_counter_ns()
    try:
        rc = lib.kb_doc_engine_dispatch(handle, op, len(op), payload, len(payload), out, len(out), c.byref(n))
        end = time.perf_counter_ns()
        assert rc == 1, rc
        result = out.raw[:n.value]
        saved = c.create_string_buffer(len(data) + 1)
        assert lib.kb_doc_serialize(handle, saved, len(saved), c.byref(n)) == 1
        assert saved.raw[:n.value] == data
        return (opened - start, end - opened, end - start), result
    finally:
        assert lib.kb_doc_close(handle) == 1


def compare(lib, board, runs):
    uid, query = reference(board)
    data = board.read_bytes()
    modes = [lib.kb_doc_open_bytes, lib.kb_doc_open_bytes_routable]
    results = [[], []]
    expected = None
    for i in range(runs):
        for mode in (i % 2, 1 - i % 2):
            times, reply = measure(lib, modes[mode], data, query)
            if expected is None:
                expected = reply
                assert uid in {hit["uuid"] for hit in json.loads(reply)}
            assert reply == expected
            results[mode].append(times)
    for opener, rows in zip(modes, results):
        print(board.stem, opener.__name__, "median ms (open, query, total)",
              *(round(median(col) / 1e6, 3) for col in zip(*rows)), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    if not __debug__ or args.runs < 1:
        parser.error("requires assertions and at least one run")
    lib = c.CDLL(str(args.library.resolve()))
    data, size, u64 = c.c_char_p, c.c_size_t, c.c_uint64
    ptr = c.POINTER(u64)
    lib.kb_doc_open_bytes.argtypes = lib.kb_doc_open_bytes_routable.argtypes = [data, size, ptr]
    lib.kb_doc_engine_dispatch.argtypes = [u64, data, size, data, size, data, size, ptr]
    lib.kb_doc_serialize.argtypes = [u64, data, size, ptr]
    lib.kb_doc_close.argtypes = [u64]
    for board in args.boards:
        compare(lib, board.resolve(), args.runs)
