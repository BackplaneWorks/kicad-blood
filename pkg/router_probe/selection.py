"""Compare the same selected UUIDs against the live fork and router_probe.selection.main."""
import argparse
from collections import Counter
import json
import math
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


LAYERS = {3: "F.Cu", 34: "B.Cu"} | {3 + n: f"In{n}.Cu" for n in range(1, 31)}
SEGMENT = re.compile(r'\(segment \(start (\S+) (\S+)\) \(end (\S+) (\S+)\) \(width (\S+)\) \(layers? ([^)]*)\)'
                     r'(?: \(solder_mask_margin (\S+)\))? \(net "([^"]*)"\) \(uuid "[^"]*"\)\)$')


def nm(text):
    return round(float(text) * 1e6)


def signed(v):
    return v - (1 << 64) if v >> 63 else v


def random_line(rng, x, y):
    layer, heading, width, rows = rng.choice(["F.Cu", "F.Cu", "B.Cu", "In1.Cu"]), rng.randrange(8), 0.2, []
    style = lambda: (rng.random() < 0.6, rng.choice([None, None, "0.05", "-0.02"]))
    mask = style()
    for _ in range(rng.randint(2, 7)):
        heading = (heading + rng.choice([0, 1, -1, 2, -2])) % 8
        step = rng.randint(4, 16) * 0.2
        dx, dy = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)][heading]
        end = (round(x + dx * step, 3), round(y + dy * step, 3))
        if rng.random() < 0.15:
            mask = style()
        if rng.random() < 0.05:
            width = rng.choice([0.2, 0.3])
        rows.append(((x, y), end, width, mask, rng.random() < 0.04))
        x, y = end
    return layer, rows


def apart(a, b, c, d):
    """Distance between two segments."""
    def side(p, q, r):
        return (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])

    def near(p, q, r):
        dx, dy = r[0] - q[0], r[1] - q[1]
        k = max(0, min(1, ((p[0] - q[0]) * dx + (p[1] - q[1]) * dy) / (dx * dx + dy * dy)))
        return math.hypot(q[0] + k * dx - p[0], q[1] + k * dy - p[1])
    if side(a, b, c) * side(a, b, d) < 0 and side(c, d, a) * side(c, d, b) < 0:
        return 0
    return min(near(a, c, d), near(b, c, d), near(c, a, b), near(d, a, b))


def exposed_board(path, lines, seed, pitch=30):
    """Lines of straight tracks that differ in mask, margin, width and lock, one net each. Returns one UUID per line."""
    rng = random.Random(seed)
    uid = lambda n: f"{seed:08x}-0000-4000-8000-{n:012x}"
    out = ['(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A2")'
           ' (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)'
           ' (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0))']
    picked, count, laid = [], 0, []
    for n in range(lines):
        # KiCad joins nets that touch when it loads a board, so lines of different nets stay apart.
        # Some are still nearer than the clearance.
        for _ in range(60):
            layer, rows = random_line(rng, 20 + n % 12 * pitch, 20 + n // 12 * pitch)
            if all(layer != other or apart(a, b, c, d) > 0.35 for a, b, *_ in rows for other, c, d in laid):
                break
        else:
            continue
        first = count
        for a, b, width, mask, locked in rows:
            laid.append((layer, a, b))
            side = {"F.Cu": "F.Mask", "B.Cu": "B.Mask"}.get(layer)
            layers = f'(layers "{layer}" "{side}")' if mask[0] and side else f'(layer "{layer}")'
            margin = f"(solder_mask_margin {mask[1]})" if mask[1] else ""
            if rng.random() < 0.5:
                a, b = b, a
            out.append(f'(segment (start {a[0]} {a[1]}) (end {b[0]} {b[1]}) (width {width}) {"(locked yes)" if locked else ""}'
                       f' {layers} {margin} (net "N{n}") (uuid "{uid(count)}"))')
            count += 1
        picked.append(uid(rng.randrange(first, count)))
    path.write_text("\n".join(out) + "\n)\n")
    path.with_suffix(".kicad_pro").write_text("{}")
    return picked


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
                    mask = one(m, 9, None)
                    margin = one(mask, 1, None) if mask and one(mask, 2, 0) else None
                    layer = one(m, 6)
                    geometry.append((sorted(tuple(signed(one(one(m,p),a,0)) for a in (1,2)) for p in (2,3)),
                                     one(one(m, 4), 1), LAYERS.get(layer, layer), bool(mask and one(mask, 2, 0)),
                                     "" if margin is None else signed(one(margin, 1, 0))))
            return [one(data, k, 0) for k in (1, 2, 6, 7, 8)] + [
                sum(k == 4 for k, _, _ in fields(data)),
                sorted(one(v, 1).decode() for k, _, v in fields(data) if k == 5), sorted(geometry, key=repr)]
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
    written = []
    for text in actual["written"]:
        ax, ay, bx, by, width, layers, margin, _ = SEGMENT.match(text).groups()
        layers = layers.replace('"', "").split()
        assert layers[1:] in ([], [layers[0][0] + ".Mask"]), text
        written.append((sorted([(nm(ax), nm(ay)), (nm(bx), nm(by))]), nm(width), layers[0], len(layers) == 2,
                        "" if margin is None else nm(margin)))
    got.append(sorted(written, key=repr))
    print(board.name, "KiCad", ref[:-2], "Blood", got[:-2], flush=True)
    for label, expected, actual in (
        ("removed UUIDs", Counter(ref[-2]), Counter(got[-2])),
        ("segments (ends, width, layer, mask, margin)", Counter(map(repr, ref[-1])), Counter(map(repr, got[-1]))),
    ):
        print(label, "matched", sum((expected & actual).values()),
              "missing", sum((expected - actual).values()), "extra", sum((actual - expected).values()))
        if verbose and expected != actual:
            print("missing", expected - actual, "extra", actual - expected)
    return ref == got


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("boards", nargs="*", type=Path)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--sample", type=int, default=0, help="sample track UUIDs instead of the collinear pair")
    parser.add_argument("--verbose", action="store_true")
    parser.add_argument("--strict", action="store_true", help="require obtuse angles on both engines")
    parser.add_argument("--exposed", type=int, default=0, metavar="LINES",
                        help="also compare a generated board of this many lines, with and without --strict")
    parser.add_argument("--pitch", type=float, default=30, help="millimetres between the generated lines; they meet below 20")
    args = parser.parse_args()
    if args.sample < 0:
        parser.error("--sample must be nonnegative")
    results = []
    if args.exposed:
        with tempfile.TemporaryDirectory() as d:
            board = Path(d) / f"exposed{args.seed}.kicad_pcb"
            ids = exposed_board(board, args.exposed, args.seed, args.pitch)
            for strict in (False, True):
                results.append(compare(args.binary, board, ids, args.verbose, strict))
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
