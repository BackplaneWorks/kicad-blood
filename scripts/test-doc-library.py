#!/usr/bin/env python3
"""Check lossless open/serialize via the compiled Blood ABI, without writing inputs."""
import ctypes as c
import os
from pathlib import Path
import sys


def check(lib, path):
    data = path.read_bytes()
    handle = c.c_uint64()
    status = lib.kb_doc_open_bytes(data, len(data), c.byref(handle))
    if status != 1:
        return f"open returned {status}"
    try:
        needed = c.c_uint64()
        out = c.create_string_buffer(len(data))
        status = lib.kb_doc_serialize(handle, out, len(data), c.byref(needed))
        if status != 1 or needed.value != len(data) or out.raw != data:
            return f"serialization mismatch (status {status}, {needed.value} bytes)"
    finally:
        if lib.kb_doc_close(handle) != 1:
            raise RuntimeError(f"failed to close {path}")


def main():
    root = Path(__file__).resolve().parents[1]
    lib = c.CDLL(os.environ.get("KB_LIBRARY", str(root / "build/libkicad_blood.so")))
    lib.kb_doc_open_bytes.argtypes = [c.c_char_p, c.c_size_t, c.POINTER(c.c_uint64)]
    lib.kb_doc_serialize.argtypes = [c.c_uint64, c.c_void_p, c.c_size_t, c.POINTER(c.c_uint64)]
    lib.kb_doc_close.argtypes = [c.c_uint64]
    base = Path.home() / "Documents/KiCad"
    roots = list(map(Path, sys.argv[1:])) or [base / "kicad-symbols", base / "kicad-footprints"]
    failed = 0
    for directory in roots:
        total = 0
        for path in sorted(directory.rglob("*.kicad_*")):
            if not path.is_file() or path.suffix not in {".kicad_sym", ".kicad_mod"}:
                continue
            total += 1
            problem = check(lib, path)
            if problem:
                print(path, problem, file=sys.stderr)
                failed += 1
        if not total:
            raise SystemExit(f"No library files in {directory}")
        print(f"{directory.name}: checked {total}", flush=True)
    print(f"{failed} failures")
    return int(failed != 0)


if __name__ == "__main__":
    sys.exit(main())
