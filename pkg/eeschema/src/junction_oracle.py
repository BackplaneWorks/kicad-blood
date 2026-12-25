"""Compares the junctions that KiCad and Screen.repair add to sheets of an older format where wires meet on hidden pins.

    junction_oracle.py --kicad INSTALL [--runs N] [--seed N] PROBE

PROBE is `blood build library_probe.junctions.main`. KiCad sees such a pin only if its box of the symbol, with the fields
that show, reaches over it. So each symbol here has its hidden pin outside the body and random fields around it.
"""

import argparse
import random
import re
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import library_oracle as base

WORDS = ["R1", "10k", "", "~", "Long value text", "a\\nb", "${VALUE}", "x${FOOTPRINT}", "${NONE}", "µ_{1}", "~{RESET}", "ijl.", "{slash}"]


def new_id(rng):
    return str(uuid.UUID(int=rng.getrandbits(128), version=4))


def effects(rng):
    w, h = rng.choice([(1.27, 1.27), (1.27, 1.27), (0.8, 0.8), (1, 2.5), (3, 1.5)])
    justify = " ".join(rng.sample(["left", "right"], rng.randint(0, 1)) + rng.sample(["top", "bottom"], rng.randint(0, 1)))
    font = f"(font (size {h} {w})" + (f" (thickness {rng.choice([0.15, 0.3, 0.5])})" if rng.random() < 0.3 else "")
    font += (" (bold yes)" if rng.random() < 0.2 else "") + (" (italic yes)" if rng.random() < 0.2 else "") + ")"
    return f"(effects {font}" + (f" (justify {justify})" if justify else "") + ")"


def part(rng, name, units):
    """A body off to one side; the hidden pins are at the origin."""
    x, y = rng.choice([4, 8, -12]), rng.choice([-3, 2, 6])
    shape = rng.choice([
        f"(rectangle (start {x} {y}) (end {x + 5} {y - 4}) (stroke (width {rng.choice([0, 0.254, 2])}) (type default)) (fill (type none)))",
        f"(circle (center {x} {y}) (radius 2) (stroke (width 0.254) (type default)) (fill (type none)))",
        f"(polyline (pts (xy {x} {y}) (xy {x + 3} {y + 3}) (xy {x + 6} {-y})) (stroke (width 0.254) (type default)) (fill (type none)))",
        f'(text "body" (at {x} {y} 0) {effects(rng)})'])
    out = f'(symbol "L:{name}" (exclude_from_sim no) (in_bom yes) (on_board yes) (property "Reference" "U" (at 0 0 0) {effects(rng)}) (property "Value" "{name}" (at 0 0 0) {effects(rng)})'
    for u in range(1, units + 1):
        out += f'(symbol "{name}_{u}_1" {shape if rng.random() < 0.9 else ""} (pin passive line (at 0 0 {rng.choice([0, 90, 180, 270])}) (length 2.54) (hide yes) (name "A" (effects (font (size 1.27 1.27)))) (number "{u}" (effects (font (size 1.27 1.27))))))'
    return out + ")"


def sheet(rng, own, paths, extra=""):
    parts = {f"P{i}": rng.choice([1, 1, 2]) for i in range(6)}
    out = [f'(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") (uuid "{own}") (paper "A0")',
           "(lib_symbols " + " ".join(part(rng, n, u) for n, u in parts.items()) + ")"]
    for i in range(48):
        x, y = (20 + 40 * (i % 8)) * 1.27, (20 + 40 * (i // 8)) * 1.27
        name = rng.choice(list(parts))
        turn = rng.choice([0, 90, 180, 270])
        mirror = rng.choice(["", "", "(mirror x)", "(mirror y)"])
        unit = rng.randint(1, parts[name])
        rows = [("Reference", rng.choice(["R1", "LONG123", "U?"])), ("Value", rng.choice(WORDS[1:6])), ("Footprint", "L:F"), ("Datasheet", "")]
        rows += [("Description", rng.choice(WORDS))] if rng.random() < 0.7 else []
        rows += [("Extra", rng.choice(WORDS))] if rng.random() < 0.5 else []
        fields = ""
        for key, text in rows:
            dx, dy = rng.randint(-60, 60) / 10, rng.randint(-40, 40) / 10
            flags = ("(hide yes)" if rng.random() < 0.6 else "") + (" (show_name yes)" if rng.random() < 0.15 else "")
            fields += f'(property "{key}" "{text}" (at {x + dx:.4f} {y + dy:.4f} {rng.choice([0, 0, 90, 180, 270])}) {flags} {effects(rng)})'
        rows = " ".join(f'(path "{p}" (reference "{rng.choice(["R1", "R1234567"])}") (unit {unit}))' for p in paths)
        out.append(f'(symbol (lib_id "L:{name}") (at {x:.4f} {y:.4f} {turn}) {mirror} (unit {unit}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "{new_id(rng)}") {fields} (instances (project "p" {rows})))')
        for dx, dy in ((-7.62, 0), (0, 7.62)):
            out.append(f'(wire (pts (xy {x:.4f} {y:.4f}) (xy {x + dx:.4f} {y + dy:.4f})) (stroke (width 0) (type default)) (uuid "{new_id(rng)}"))')
    return "\n".join(out) + extra + "\n)\n"


def make(rng, folder):
    top, kid = new_id(rng), new_id(rng)
    uses = [new_id(rng) for _ in range(2)]
    extra = "".join(f'(sheet (at {10 + 30 * i} 400) (size 20 15) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "{u}") '
                    f'(property "Sheetname" "S{i}" (at 0 400 0) (effects (font (size 1.27 1.27)))) (property "Sheetfile" "kid.kicad_sch" (at 0 400 0) (effects (font (size 1.27 1.27)))) '
                    f'(instances (project "p" (path "/{top}" (page "{i + 2}")))))' for i, u in enumerate(uses))
    (folder / "p.kicad_pro").write_text("{}")
    (folder / "p.kicad_sch").write_text(sheet(rng, top, [f"/{top}"], extra + '(sheet_instances (path "/" (page "1")))'))
    (folder / "kid.kicad_sch").write_text(sheet(rng, kid, [f"/{top}/{u}" for u in uses]))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--kicad", required=True)
    p.add_argument("--runs", type=int, default=5)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("probe")
    o = p.parse_args()
    kicad = Path(o.kicad).expanduser()
    with tempfile.TemporaryDirectory() as home:
        home = Path(home)
        (home / "bindings").mkdir()
        (home / "server").mkdir()
        base.bindings(kicad, home / "bindings")
        server = base.Server(kicad / "bin/kicad-cli", home / "server")
        from google.protobuf import empty_pb2
        projects, types = base.module("common.commands.project_commands"), base.module("common.types.base_types")
        pins = dots = bad = 0
        try:
            for n in range(o.runs):
                folder = home / f"r{n}"
                folder.mkdir()
                make(random.Random(f"{o.seed}/{n}"), folder)
                before = {f.name: f.read_text() for f in folder.glob("*.kicad_sch")}
                said = subprocess.run([o.probe, str(folder / "p.kicad_sch")], capture_output=True, text=True, check=True, timeout=60).stdout
                ours = {tuple(line.split("\t")) for line in said.splitlines()}
                doc = server.ask(projects.OpenDocument(type=types.DOCTYPE_SCHEMATIC, path=str(folder / "p.kicad_sch")), projects.OpenDocumentResponse).document
                server.ask(projects.SaveDocument(document=doc), empty_pb2.Empty)
                server.ask(projects.CloseDocument(document=doc), empty_pb2.Empty)
                theirs = set()
                for f in folder.glob("*.kicad_sch"):
                    for x, y in re.findall(r"\(junction\s*\(at (\S+) (\S+)\)", f.read_text()):
                        theirs.add((f.name, str(round(float(x) * 1e6)), str(round(float(y) * 1e6))))
                pins += 96
                dots += len(theirs)
                for name, x, y in sorted(ours ^ theirs):
                    bad += 1
                    if bad <= 6:
                        at = f"(at {int(x) / 1e6:.4f} {int(y) / 1e6:.4f}"
                        print("only", "KiCad" if (name, x, y) in theirs else "ours", n, name, next(r for r in before[name].split("\n") if r.startswith("(symbol (lib_id") and at in r[:80]))
        finally:
            server.close()
    print(f"{pins} pins, {dots} seen by KiCad, {bad} different")


if __name__ == "__main__":
    main()
