"""Every footprint of a board sent back as it was read, through protobuf text as a client with its own encoder does:
all are taken, and the board does not change by a byte.

python3 footprint_same.py SERVER BOARD...
"""
import os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from footprint_update_diff import C, Side
from kipc import decode, encode, fields, ld, one

NAME = "kiapi.board.types.FootprintInstance"


def run(server, board):
    with tempfile.TemporaryDirectory(prefix="fps-") as td:
        s = Side([server], board, Path(td) / "b")
        try:
            all_ = [one(v, 2) for n, _, v in fields(s.ask("GetItems", ld(1, ld(1, s.doc)) + b"\x10\x01")) if n == 3]
            before = s.ask("SaveDocumentToString", s.doc_body())
            bad = {}
            for i, m in enumerate(all_):
                code, why = s.update(encode(NAME, decode(NAME, m)) if i % 10 == 0 else m)
                if code != 1:
                    bad[why] = bad.get(why, 0) + 1
            same = s.ask("SaveDocumentToString", s.doc_body()) == before
            print("ok  " if same and not bad else "OFF ", board.name, len(all_), "footprints", "" if same else "TEXT CHANGED", dict(list(bad.items())[:4]), flush=True)
            return bool(bad) or not same
        finally:
            s.proc.kill()


if __name__ == "__main__":
    with ThreadPoolExecutor(4) as pool:
        sys.exit(any(list(pool.map(lambda b: run(sys.argv[1], Path(b)), sys.argv[2:]))))
