#!/usr/bin/env python3
"""Compares `pcb export stackup` with KiCad's, byte for byte.

stackup_diff.py CLI KICAD_CLI BOARD... [--made]    --made adds stackups KiCad's boards do not have.
"""
import collections, concurrent.futures as cf, os, subprocess, sys, tempfile

WAYS = [["--format", "json"], [], ["--units", "in", "--exclude-material", "--exclude-finish"],
        ["--exclude-thickness", "--exclude-color", "--exclude-epsilon-r", "--exclude-loss-tangent", "--exclude-board-options"]]


def made(folder):
    def board(name, stackup, version=20260206, layers='(0 "F.Cu" signal "a<b>&\'é/\\\\t")(2 "B.Cu" signal)(5 "F.SilkS" user)(1 "F.Mask" user)(25 "Edge.Cuts" user)', thick="1.6"):
        path = f"{folder}/{name}.kicad_pcb"
        with open(path, "w") as f:
            f.write(f'(kicad_pcb (version {version})(generator "pcbnew")(generator_version "10.0")(general (thickness {thick}))(paper "A4")'
                    f'(layers {layers})(setup {stackup}(pad_to_mask_clearance 0)))')
        return path
    deep = '(0 "F.Cu" signal)' + "".join(f'({2 * n + 2} "In{n}.Cu" signal)' for n in range(1, 31)) + '(2 "B.Cu" signal)(25 "Edge.Cuts" user)'
    colors = ["Green", "Red", "Purple", "White", "FR4 natural", "Polyimide", "Aluminum", "User defined", "not specified", "", "#102030", "#10203040", "#1020", "#123",
              "R1G2B3", " Red ", "GrEEN", "#zz2030", "#10203z4050", "#1020304", "transparent", "orange red", "DARK SLATE GREY", "violet red", "goldenrod", "#112233445566"]
    lines = "".join(f'(layer "dielectric {i}" (type "{["core", "prepreg", "x"][i % 3]}") (color "{c}") (thickness 0.1) (material "m"))' for i, c in enumerate(colors))
    odd = ('(stackup (layer "F.SilkS" (type "Silk"))(layer "F.Cu" (type "copper"))(layer "dielectric 1" (type "core") (thickness 0.1 locked) (material "A<\\"&,é")'
           ' (epsilon_r 0.00001) (loss_tangent 0.123456789012345) (spec_frequency 1e20) (dielectric_model djordjevic_sarkar) addsublayer (thickness 0.2) (color "Red"))'
           ' (layer "B.Cu" (type "copper") (thickness 0.0123456))(copper_finish "")(dielectric_constraints yes)(edge_connector bevelled)(edge_plating yes))')
    return [board("colors", f"(stackup {lines})", layers=deep), board("old", f"(stackup {lines}(layer \"F.Mask\" (color \"#102030\")))".replace("(stackup ", "(stackup ", 1), 20210101, deep + '(39 "F.Mask" user)'),
            board("odd", odd), board("none", ""), board("thin", "", thick="0.03"), board("deep", "", layers=deep), board("empty", "(stackup)"),
            board("twice", '(stackup (layer "F.Cu")(layer "x")(layer "F.Cu")(layer "y")(layer "B.Cu"))'), board("shown", '(stackup (layer "F.Mask" (thickness 0.02))(layer "F.Silkscreen" (thickness 0.3))(edge_connector yes))'),
            board("bad", '(stackup (layer "Edge.Cuts"))')]


def main():
    ours, theirs, *rest = sys.argv[1:]
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}
    with tempfile.TemporaryDirectory() as tmp:
        boards = [b for b in rest if b != "--made"] + (made(tmp) if "--made" in rest else [])

        def one(job):
            n, (board, way) = job
            got = []
            for tag, exe in (("k", theirs), ("b", ours)):
                out = f"{tmp}/{n}{tag}"
                r = subprocess.run([exe, "pcb", "export", "stackup", *way, "-o", out, board], capture_output=True, env=env, timeout=120)
                got.append((r.returncode, open(out, "rb").read() if os.path.exists(out) else b""))
                if os.path.exists(out): os.remove(out)
            (kc, k), (bc, b) = got
            if kc == bc and k == b: return "SAME", board, way, ""
            if bc == 2: return "KICAD REFUSES" if kc else "BRIDGE", board, way, ""
            for x, y in zip(k.split(b"\n"), b.split(b"\n")):
                if x != y: return "DIFF", board, way, f"{x[:90]} / {y[:90]}"
            return "DIFF", board, way, f"codes {kc} {bc}, sizes {len(k)} {len(b)}"

        count = collections.Counter()
        with cf.ThreadPoolExecutor(6) as pool:
            for state, board, way, why in pool.map(one, enumerate([(b, w) for b in boards for w in WAYS])):
                count[state] += 1
                if state != "SAME": print(state, os.path.basename(board), " ".join(way), why)
        print(dict(count))
        return 1 if count["DIFF"] else 0


sys.exit(main())
