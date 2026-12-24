"""Compare the same selected UUIDs against the live fork and router_probe.selection.main."""
import argparse
from collections import Counter
import json
import random
import re
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
pkg = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(pkg / "kicad_ipc/test"))
from oracle_diff import Side, C, RUNTIME, ld, fields, one

pair = runpy.run_path(str(pkg / "kicad_ffi/router_abi_test.py"))["pair"]


def oracle(board, ids, strict=False):
    with tempfile.TemporaryDirectory() as d:
        server = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], d, str(board))
        try:
            for _ in range(50):
                status, msg, _, _ = server.ask(C + "OpenDocument", b"\x08\x03" + ld(2, server.path))
                if status != "AS_NOT_READY":
                    break
                time.sleep(0.05)
            if status != "AS_OK":
                raise RuntimeError(msg)
            body = ld(1, b"\x08\x03" + ld(4, server.file)) + b"".join(ld(2, ld(1, uid)) for uid in ids)
            if strict:
                body += b"\x18\x01"  # require_obtuse_angles
            status, msg, _, data = server.ask("kiapi.backplane.OptimizeTracks", body)
            if status != "AS_OK":
                raise RuntimeError(msg)
            added = {one(v,1) for k,_,v in fields(data) if k == 4}
            doc = b"\x08\x03" + ld(4,server.file)
            status, msg, _, reply = server.ask(C+"GetItems", ld(1,ld(1,doc))+ld(2,b"\x0b"))
            if status != "AS_OK":
                raise RuntimeError(msg)
            geometry = []
            for k, _, v in fields(reply):
                if k != 3:
                    continue
                m = one(v,2)
                if one(one(m,1),1) in added:
                    geometry.append(sorted(tuple(one(one(m,p),a,0) for a in (1,2)) for p in (2,3)))
            return [one(data, k, 0) for k in (1, 2, 6, 7, 8)] + [
                sum(k == 4 for k, _, _ in fields(data)),
                sorted(one(v, 1).decode() for k, _, v in fields(data) if k == 5), sorted(geometry)]
        finally:
            # This private server has unsaved changes and no editor to
            # answer a save prompt. Discard the isolated project.
            server.p.terminate()
            server.p.wait(10)


def compare(binary, board, ids, verbose, strict=False):
    ref = oracle(board, ids, strict)
    flags = ["--strict"] if strict else []
    actual = json.loads(subprocess.check_output([binary, board.with_suffix(""), *flags, *ids]))
    got = [actual[key] for key in ("considered", "optimized", "skipped_diff_pair", "skipped_arcs", "skipped_locked")]
    got.extend([len(actual["changed"]), sorted(actual["removed"])])
    got.append(sorted(sorted((s[k]["x"],s[k]["y"]) for k in ("a","b")) for s in actual["changed"]))
    print(board.name, "KiCad", ref[:-2], "Blood", got[:-2], flush=True)
    for label, expected, actual in (
        ("removed UUIDs", Counter(ref[-2]), Counter(got[-2])),
        ("segment endpoints", Counter(map(tuple, ref[-1])), Counter(map(tuple, got[-1]))),
    ):
        print(label, "matched", sum((expected & actual).values()),
              "missing", sum((expected - actual).values()), "extra", sum((actual - expected).values()))
        if verbose and expected != actual:
            print("missing", expected - actual, "extra", actual - expected)
    return ref == got


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--sample", type=int, default=0, help="sample track UUIDs instead of the collinear pair")
    parser.add_argument("--verbose", action="store_true")
    parser.add_argument("--strict", action="store_true", help="require obtuse angles on both engines")
    args = parser.parse_args()
    if args.sample < 0:
        parser.error("--sample must be nonnegative")
    results = []
    for board in args.boards:
        text = board.read_text()
        if args.sample:
            tracks = re.findall(r'^\t\((?:segment|arc)\n(?:(?!^\t\)).)*?\(uuid "([^"]+)"', text, re.S | re.M)
            ids = random.Random(args.seed).sample(tracks, min(args.sample, len(tracks)))
            if not ids:
                parser.error(f"{board} contains no selectable tracks")
        else:
            ids = pair(text)[:2]
        results.append(compare(args.binary, board, ids, args.verbose, args.strict))
    sys.exit(int(not all(results)))
