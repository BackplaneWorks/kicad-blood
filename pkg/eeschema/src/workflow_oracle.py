"""Replays random schematic workflow commands on KiCad's API server and on eeschema.workflow.

    workflow_oracle.py --kicad INSTALL [--runs N] [--seed N] [--project ROOT.kicad_sch ...] PROBE [OP ...]

PROBE is `blood build library_probe.ops.main`. Each run makes two equal projects (or
copies the given one), sends one command to both sides and compares the reply, then
what every symbol and sheet of the saved files says.
"""

import argparse
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import library_oracle as base

FONT = "(effects (font (size 1.27 1.27)))"


def new_id(rng):
    return str(uuid.UUID(int=rng.getrandbits(128), version=4))


def lib_symbol(name, units, power=False, more=""):
    out = [f'(symbol "L:{name}"']
    if power:
        out.append("(power global)")
    out.append("(exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes)")
    for key, text in (("Reference", "U"), ("Value", name), ("Footprint", ""), ("Datasheet", ""), ("Description", "")):
        out.append(f'(property "{key}" "{text}" (at 0 0 0) {FONT})')
    for u in range(1, units + 1):
        out.append(f'(symbol "{name}_{u}_1" (pin passive line (at 0 0 0) (length 2.54) '
                   f'(name "A" {FONT}) (number "{u}" {FONT})))')
    return " ".join(out) + ")"


PARTS = {"R": 1, "C": 1, "Q": 1, "OP": 3, "GATE": 4, "GND": 1}


def make(rng, folder):
    """A project of a few sheets, some of them used more than once."""
    names = ["p"] + [f"s{i}" for i in range(rng.randint(0, 3))]
    ids = {n: new_id(rng) for n in names}
    children = {n: [] for n in names}
    for i, n in enumerate(names[1:], 1):
        for _ in range(rng.choice([1, 1, 2, 3])):
            children[rng.choice(names[:i])].append((new_id(rng), n))
    paths = {n: [] for n in names}

    def walk(name, path):
        paths[name].append(path)
        for kid, target in children[name]:
            walk(target, f"{path}/{kid}")

    walk("p", "/" + ids["p"])
    every = [p for n in names for p in paths[n]]
    pages = {p: str(i + 1) for i, p in enumerate(rng.sample(every, len(every)))}
    if rng.random() < 0.3:
        for p in every:
            if rng.random() < 0.3:
                pages[p] = rng.choice(["", "A", "2", "1.1", "B10", "B9"])
    settings = {}
    if rng.random() < 0.3:
        settings = {"schematic": {"reuse_designators": False, "used_designators": "R1-6,U2,C1,C3-4"}}
    # Suffixes tell the instances of a reused sheet apart: R1_A and R1_B.
    suffixed = "SUFFIX" in os.environ
    tails = {}
    if suffixed:
        settings.setdefault("schematic", {})["annotation"] = {"reused_sheet_suffixes": rng.random() < 0.85}
        words = rng.choice([["_A", "_B", "_C", "_D", "_E"], ["_A", "_B", "_C", "_D", "_E"], ["1", "2", "A", "B", "_B"], ["", "_X", "_X_X", "X", "0"], ["_A", "_A", "", "_B", "_B"]])
        turn = 0
        for n in names:
            for kid, _ in children[n]:
                tails[kid] = words[turn % 5] if rng.random() < 0.9 else rng.choice(words)
                turn += 1
    tail = lambda p: "".join(tails.get(k, "") for k in p.split("/"))
    known = rng.random() < 0.8
    (folder / "p.kicad_pro").write_text(json.dumps(settings))
    grid = [n * 1.27 for n in range(20, 60, 4)]
    pool = ["?", "?", "1", "2", "3", "4", "7", "12", "007", "101", ""]
    dup = new_id(rng)
    for n in names:
        used = rng.sample(sorted(PARTS), rng.randint(2, len(PARTS)))
        out = [f'(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") (uuid "{ids[n]}") (paper "A4")',
               "(lib_symbols " + " ".join(lib_symbol(u, PARTS[u], u == "GND") for u in used) + ")"]
        for i in range(rng.randint(0, 14)):
            kind = rng.choice(used)
            prefix = {"R": "R", "C": "C", "Q": rng.choice(["Q", "q", "D_X"]), "OP": "U", "GATE": "U", "GND": "#PWR"}[kind]
            if rng.random() < 0.05:
                prefix = rng.choice(["12", "R 5", "µ", "A1B"])
            value = rng.choice([kind, kind, "10k", "~", ""])
            at = []
            for p in paths[n]:
                at.append((p, prefix + rng.choice(pool), rng.randint(1, PARTS[kind])))
            if suffixed:
                if rng.random() < 0.8:
                    at = [(p, at[0][1], at[0][2] if rng.random() < 0.95 else u) for p, _, u in at]
                if known:
                    at = [(p, q if q.endswith("?") or rng.random() < 0.05 else q + tail(p), u) for p, q, u in at]
            # KiCad renames a second one in a file while it loads, so at most one a file.
            sid = dup if i == 0 and rng.random() < 0.2 else new_id(rng)
            inst = " ".join(f'(path "{p}" (reference "{r}") (unit {u}))' for p, r, u in at if rng.random() < 0.95)
            out.append(f'(symbol (lib_id "L:{kind}") (at {rng.choice(grid):.4g} {rng.choice(grid):.4g} 0) (unit {at[0][2]}) '
                       f'(exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "{sid}") '
                       f'(property "Reference" "{at[0][1]}" (at 0 0 0) {FONT}) (property "Value" "{value}" (at 0 0 0) {FONT}) '
                       f'(property "Footprint" "" (at 0 0 0) {FONT}) (property "Datasheet" "" (at 0 0 0) {FONT}) '
                       f'(instances (project "p" {inst})))')
        for i, (kid, target) in enumerate(children[n]):
            inst = " ".join(f'(path "{p}" (page "{pages[p + "/" + kid]}"))' for p in paths[n])
            out.append(f'(sheet (at {30 + 10 * (i % 3)} {40 + 20 * i}) (size 20 15) (stroke (width 0) (type solid)) '
                       f'(fill (color 0 0 0 0)) (uuid "{kid}") (property "Sheetname" "N{rng.randint(0, 3)}{i}" (at 0 0 0) {FONT}) '
                       f'(property "Sheetfile" "{target}.kicad_sch" (at 0 0 0) {FONT}) '
                       + (f'(property "Reference Suffix" "{tails[kid]}" (at 0 0 0) {FONT}) ' if kid in tails else "")
                       + f'(instances (project "p" {inst})))')
        if n == "p":
            out.append(f'(sheet_instances (path "/" (page "{pages[paths["p"][0]] or 1}")))')
        (folder / f"{n}.kicad_sch").write_text("\n".join(out) + "\n)\n")
    return folder / "p.kicad_sch"


# ---- Reading what a file says ----

TOKEN = re.compile(r'"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+')


ESCAPE = re.compile(r"\\(.)", re.S)


def parse(text):
    stack = [[]]
    for t in TOKEN.findall(text):
        if t == "(":
            stack.append([])
        elif t == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(ESCAPE.sub(lambda m: {"n": "\n", "r": "\r", "t": "\t"}.get(m[1], m[1]), t[1:-1]) if t[0] == '"' else t)
    return stack[0][0]


def kid(x, name):
    return next((k for k in x if isinstance(k, list) and k and k[0] == name), None)


def references(folder, ids):
    out = {}
    for f in sorted(folder.glob("**/*.kicad_sch")):
        rows = []
        for x in parse(f.read_text()):
            if not isinstance(x, list) or x[0] != "symbol":
                continue
            if kid(x, "uuid")[1] not in ids:
                continue
            ref = next((p[2] for p in x if isinstance(p, list) and p[0] == "property" and p[1] == "Reference"), "")
            inst = sorted((p[1], kid(p, "reference")[1], kid(p, "unit")[1])
                          for j in (kid(x, "instances") or [])[1:] for p in j[2:])
            rows.append([kid(x, "uuid")[1], kid(x, "lib_id")[1], [round(float(v), 4) for v in kid(x, "at")[1:3]], ref, kid(x, "unit")[1], inst])
        out[str(f.relative_to(folder))] = rows
    # An id in two files can't say which of them changed, and a new id is random.
    seen = [r[0] for rows in out.values() for r in rows]
    return {f: sorted((r[1:] for r in rows if seen.count(r[0]) == 1), key=str) for f, rows in out.items()}


# ---- Commands ----

def annotate_request(rng, _root):
    ask = dict(scope=rng.choice(["all", "all", "sheet"]), order=rng.choice("xy"),
               algo=rng.choice(["incremental", "incremental", "sheet_x100", "sheet_x1000"]))
    for k in ("reset_existing", "regroup_units", "recursive"):
        ask[k] = rng.random() < 0.5
    if rng.random() < 0.3:
        ask["start_number"] = rng.choice([5, 100])
    if rng.random() < 0.15:
        ask["repair_timestamps"] = True
    return ask


def their_annotate(server, doc, ask):
    w = base.module("backplane.sch_workflow")
    r = w.AnnotateSchematic(start_number=ask.get("start_number", 0))
    r.document.CopyFrom(doc)
    r.scope = {"all": w.AS_ALL, "sheet": w.AS_CURRENT_SHEET}[ask["scope"]]
    r.order = {"x": w.AO_SORT_BY_X, "y": w.AO_SORT_BY_Y}[ask["order"]]
    r.algo = {"incremental": w.AA_INCREMENTAL, "sheet_x100": w.AA_SHEET_X100, "sheet_x1000": w.AA_SHEET_X1000}[ask["algo"]]
    for k in ("reset_existing", "regroup_units", "recursive", "repair_timestamps"):
        setattr(r, k, ask.get(k, False))
    c, t = base.module("common.commands.editor_commands"), base.module("common.types.enums")
    items = c.GetItems(types=[t.KOT_SCH_SYMBOL])
    items.header.document.CopyFrom(doc)
    ids = []
    for x in server.ask(items, c.GetItemsResponse).items:
        one = base.module("schematic.schematic_types").SchematicSymbolInstance()
        x.Unpack(one)
        ids.append(one.id.value)
    a = server.ask(r, w.AnnotateSchematicResponse)
    return dict(give=dict(symbol_order=ids), ids={c.symbol_id.value for c in a.changes}, changes=sorted(([c.sheet_path, c.value, c.unit, c.old_reference, c.new_reference] for c in a.changes), key=str),
                total=a.total_symbols_checked, count=a.annotated_count, warnings=sorted(a.warnings))


def our_annotate(a):
    if a["error"]:
        return dict(error=a["error"])
    return dict(changes=sorted(([c["sheet_path"], c["value"], c["unit"], c["old_reference"], c["new_reference"]]
                                for c in a["changes"]), key=str),
                total=a["total_symbols_checked"], count=a["annotated_count"], warnings=sorted(a["warnings"]))


# ---- Library symbols on sheets ----

STYLE = "(effects (font (size %s 1.27)) (justify %s) %s)"


def field(rng, name, text, hide=None):
    hide = rng.random() < 0.3 if hide is None else hide
    where = f"{rng.randint(-6, 6) * 1.27:.4g} {rng.randint(-6, 6) * 1.27:.4g} {rng.choice([0, 0, 90])}"
    inside = rng.random() < 0.5
    return (f'(property "{name}" "{text}" (at {where}) {"(hide yes)" if hide and not inside else ""} '
            + STYLE % (rng.choice(["1.27", "1"]), rng.choice(["left", "right", "left top"]), "(hide yes)" if hide and inside else "") + ")")


def library_part(rng, name, more=False):
    """A symbol's items after its name, and its pins as (number, alternates)."""
    units, styles = rng.randint(1, 3), rng.choice([1, 1, 1, 2])
    out = ["(power global)"] if rng.random() < 0.15 else []
    if styles == 2:
        out.append("(body_styles demorgan)")
    if rng.random() < 0.3:
        out.append("(pin_names (offset 0.5) (hide yes))")
    for flag in ("exclude_from_sim", "in_bom", "on_board", "in_pos_files"):
        out.append(f"({flag} {rng.choice(['yes', 'no'])})")
    prefix = rng.choice(["U", "R", "#PWR", "IC1", "J?"])
    texts = [("Reference", prefix), ("Value", rng.choice([name, "a{slash}b", "10k"])), ("Footprint", rng.choice(["", "Lib:F"])),
             ("Datasheet", rng.choice(["", "~", "http://x"])), ("Description", rng.choice(["", "what it is"]))]
    texts += [(f"F{i}", rng.choice(["", "v1", "v2"])) for i in rng.sample(range(4), rng.randint(0, 3))]
    out += [field(rng, *t) for t in texts]
    if rng.random() < 0.5:
        out.append(f'(property "ki_keywords" "{rng.choice(["a b", "c"])}" (at 0 0 0) {FONT})')
    pins, numbers = [], rng.sample(range(1, 30), units * styles * 3)
    for u in range(1, units + 1):
        for b in range(1, styles + 1):
            items = [f"(rectangle (start -2.54 2.54) (end {2.54 * rng.randint(1, 3):.4g} -2.54) (stroke (width 0.254) (type default)) (fill (type background)))"]
            for _ in range(rng.randint(1, 3)):
                n = str(numbers.pop())
                alts = [(f"ALT{i}", rng.choice(["input", "output"]), "line") for i in rng.sample(range(4), rng.choice([0, 0, 2]))]
                pins.append((n, alts, b))
                items.append(f'(pin {rng.choice(["passive", "input"])} line (at {rng.randint(-4, 4) * 2.54:.4g} 0 0) (length 2.54) '
                             f'(name "P{n}" {FONT}) (number "{n}" {FONT}) ' + " ".join('(alternate "%s" %s %s)' % a for a in alts) + ")")
            out.append(f'(symbol "%s_{u}_{b}" ' + " ".join(items) + ")")
    return " ".join(out), pins, units, prefix


def make_placed(rng, folder):
    """Sheets of symbols whose library has partly moved on."""
    ids = {n: new_id(rng) for n in ("p", "kid")}
    kids = [new_id(rng) for _ in range(rng.randint(0, 2))]
    paths = {"p": ["/" + ids["p"]], "kid": [f"/{ids['p']}/{k}" for k in kids]}
    names = ["A", "B", "C{slash}D"]
    old = {n: library_part(rng, n) for n in names}
    # KiCad loses the new version of a name with a slash: it keeps `C{slash}D` and `C/D` apart until it saves.
    new = {n: old[n] if rng.random() < 0.3 or "/" in n or "{" in n else library_part(rng, n) for n in names}
    lib = " ".join(f'(symbol "{n}" ' + new[n][0].replace("%s", n) + ")" for n in names)
    (folder / "L.kicad_sym").write_text(f'(kicad_symbol_lib (version 20251024) (generator "x") {lib})')
    (folder / "sym-lib-table").write_text('(sym_lib_table (version 7) (lib (name "L") (type "KiCad") (uri "${KIPRJMOD}/L.kicad_sym") (options "") (descr "")))')
    settings = {}
    tails = {}
    if "SUFFIX" in os.environ:
        settings = {"schematic": {"annotate_start_num": rng.choice([0, 0, 3]), "annotation": {"reused_sheet_suffixes": rng.random() < 0.85, "method": rng.choice([0, 0, 1, 2])}}}
        tails = dict(zip(kids, rng.choice([["_A", "_B"], ["_A", "_B"], ["7", "_B"], ["", "_B"], ["_B", "_A_B"], ["_A", "_A"]])))
    tail = lambda p: "".join(tails.get(k, "") for k in p.split("/"))
    (folder / "p.kicad_pro").write_text(json.dumps(settings))
    for f in ("p", "kid") if kids else ("p",):
        copies = {n: ("L:" + n, n, old[n]) for n in names}
        copies["A_1"] = ("A_1", "A_1", library_part(rng, "A_1"))
        used, body = set(), []
        for _ in range(rng.randint(0, 6)):
            key = rng.choice([*names, "A_1"] if rng.random() < 0.6 else names)
            used.add(key)
            _, pins, units, prefix = copies[key][2]
            lib_id = "L:" + ("A" if key == "A_1" else key)
            if rng.random() < 0.1:
                lib_id = "L:Gone"
            style = 1
            x, y = rng.randint(20, 80) * 1.27, rng.randint(20, 80) * 1.27
            at = [(p, f"{prefix.rstrip('?1')}{rng.randint(1, 5)}", rng.randint(1, units)) for p in paths[f]]
            if tails and rng.random() < 0.8:
                at = [(p, at[0][1] + tail(p), at[0][2]) for p, _, _ in at]
            props = [("Reference", at[0][1]), ("Value", rng.choice(["mine", key])), ("Footprint", ""), ("Datasheet", ""), ("Description", "")]
            props += [(f"F{i}", "own") for i in rng.sample(range(6), rng.randint(0, 2))]
            rows = []
            for n, alts, b in pins:
                if b == style and rng.random() < 0.95:
                    alt = f'(alternate "{rng.choice(alts)[0]}")' if alts and rng.random() < 0.5 else ""
                    rows.append(f'(pin "{n}" (uuid "{new_id(rng)}") {alt})')
            named = "" if key in names and lib_id != "L:Gone" else f'(lib_name "{copies[key][0]}")'
            body.append(f'(symbol {named} (lib_id "{lib_id}") (at {x:.4f} {y:.4f} {rng.choice([0, 90, 180, 270])}) '
                        f'{rng.choice(["", "", "(mirror x)", "(mirror y)"])} (unit {at[0][2]}) (body_style {style}) (exclude_from_sim no) (in_bom yes) '
                        f'(on_board yes) (in_pos_files yes) (dnp no) (uuid "{new_id(rng)}") '
                        + " ".join(f'(property "{k}" "{v}" (at {x + rng.randint(-3, 3):.4f} {y:.4f} 0) {"(hide yes)" if rng.random() < 0.3 else ""} {FONT})' for k, v in props)
                        + " ".join(rows) + '(instances (project "p" ' + " ".join(f'(path "{p}" (reference "{q}") (unit {u}))' for p, q, u in at) + ")))")
        for key in names + ["A_1"]:
            if rng.random() < 0.2:
                used.add(key)
        libs = " ".join(f'(symbol "{copies[k][0]}" ' + copies[k][2][0].replace("%s", copies[k][1]) + ")" for k in sorted(used))
        sheets = ""
        if f == "p":
            sheets = " ".join(f'(sheet (at {30 + 30 * i} 40) (size 20 15) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "{k}") '
                              f'(property "Sheetname" "K{i}" (at 0 0 0) {FONT}) (property "Sheetfile" "kid.kicad_sch" (at 0 0 0) {FONT}) '
                              + (f'(property "Reference Suffix" "{tails[k]}" (at 0 0 0) {FONT}) ' if tails else "")
                              + f'(instances (project "p" (path "/{ids["p"]}" (page "{i + 2}")))))' for i, k in enumerate(kids)) + ' (sheet_instances (path "/" (page "1")))'
        (folder / f"{f}.kicad_sch").write_text(
            f'(kicad_sch (version 20251024) (generator "eeschema") (generator_version "9.99") (uuid "{ids[f]}") (paper "A4")\n(lib_symbols {libs})\n'
            + "\n".join(body) + f"\n{sheets})\n")
    return folder / "p.kicad_sch"


def drawn(x, name):
    """A library symbol's items without its own name, in an order of their own."""
    if not isinstance(x, list):
        return x
    if x[0] == "symbol":
        return [["symbol", x[1].rsplit("_", 2)[1:] if name else ""], *sorted((drawn(y, True) for y in x[2:]), key=str)]
    return [drawn(y, name) for y in x]


def placed_state(folder, ids):
    out = {}
    before = folder.parent / "ids"
    known = set(re.findall(r'\(uuid "?([^")]+)', before.read_text()))
    for f in sorted(folder.glob("**/*.kicad_sch")):
        doc, rows = parse(f.read_text()), []
        libs = {x[1]: drawn(x, False) for x in kid(doc, "lib_symbols")[1:]}
        for x in doc:
            if not isinstance(x, list) or x[0] != "symbol":
                continue
            key = (kid(x, "lib_name") or kid(x, "lib_id"))[1]
            pins = []
            row = [["library", libs.get(key)]]
            fresh = kid(x, "uuid")[1] not in known
            for y in x[1:]:
                if y[0] == "pin":
                    u = kid(y, "uuid")
                    u[1] = u[1] if u[1] in known else "new"
                    pins.append(y)
                elif y[0] not in ("lib_name", *(["body_style"] if fresh else [])):
                    row.append(y)
            if not (fresh and any("body_styles" == z[0] for z in libs.get(key) or [])):
                row.append(sorted(pins, key=str))
            if fresh and any("power" == z[0] for z in libs.get(key) or []) or fresh and "#PWR" in str(row):
                row = json.loads(re.sub(r'"(#PWR|U|R|IC|J)(0?)\d+', r'"P\2', json.dumps(row)))
            rows.append(row)
        out[f.name] = rows
    return out


def place_request(rng, root):
    names = ["A", "B", "C{slash}D", "Nope"]
    ids = re.findall(r'\(path "([^"]+)" \(ref', root.read_text())
    ask = dict(lib_id="L:" + rng.choice(names), x=rng.randint(100, 900) * 100000 + rng.choice([0, 30, 77]), y=rng.randint(100, 900) * 127000,
               angle=rng.choice([0, 90, 180, 270]), unit=rng.choice([1, 1, 2, 3]), global_table="", env={})
    if rng.random() < 0.4:
        ask["reference"] = rng.choice(["U7", "bad ref", "Q?"])
    if ids and rng.random() < 0.3:
        ask["sheet"] = ids[0]
    if "SUFFIX" in os.environ:
        kids = re.findall(r'\(uuid "([^"]+)"\) \(property "Sheetname"', root.read_text())
        top = re.search(r'\(uuid "([^"]+)', root.read_text())[1]
        if kids and rng.random() < 0.7:
            ask["sheet"] = f"/{top}/{rng.choice(kids)}"
        if "reference" in ask:
            ask["reference"] = rng.choice(["U7", "U1", "U2", "R3", "Q?", "bad ref"]) + rng.choice(["", "_A", "_B", "_A_B", "7"])
    return ask


def their_place(server, doc, ask):
    c, y = base.module("schematic.schematic_commands"), base.module("schematic.schematic_types")
    q = c.PlaceSymbolFromLibrary()
    q.header.document.CopyFrom(doc)
    for part in ask.get("sheet", "").split("/")[1:]:
        q.header.document.sheet_path.path.add().value = part
    q.lib_id.library_nickname, q.lib_id.entry_name = ask["lib_id"].split(":")
    q.position.x_nm, q.position.y_nm = ask["x"], ask["y"]
    q.orientation = ask["angle"] // 90 + 1
    q.unit.unit = ask["unit"]
    q.reference = ask.get("reference", "")
    a = server.ask(q, base.module("common.commands.library_commands").PlaceFromLibraryResponse)
    item = y.SchematicSymbolInstance()
    a.item.Unpack(item)
    # KiCad gives power symbols numbers that are taken.
    return dict(give=dict(id=item.id.value), reference=unnumbered(item.reference_field.text.text))


def unnumbered(name):
    return re.sub(r"^(#\D+0?|\D+0)\d+", r"\1", name)


def our_place(a):
    if a["error"]:
        return dict(error=a["error"])
    return dict(reference=unnumbered(a["reference"]))


def update_request(rng, root):
    texts = " ".join(f.read_text() for f in root.parent.glob("*.kicad_sch"))
    ask = dict(global_table="", env={})
    for k in ("update_fields", "reset_attributes", "reset_field_positions", "reset_field_visibilities"):
        ask[k] = rng.random() < 0.4
    if rng.random() < 0.3:
        ask["field_names"] = rng.sample(["Value", "Datasheet", "F0", "F1", "Reference", "Description"], 2)
    if rng.random() < 0.6:
        kind = rng.choice(["symbol_ids", "references", "lib_ids"])
        have = {"symbol_ids": re.findall(r'\(dnp no\) \(uuid "([^"]+)', texts), "references": re.findall(r'"Reference" "([^"]+\d)"', texts), "lib_ids": ["L:A", "L:B"]}[kind]
        ask[kind] = rng.sample(sorted(set(have)), min(len(set(have)), rng.randint(1, 3))) or ["none"]
    return ask


def row_of(x):
    return [x.symbol_id.value, x.sheet_path, x.reference, f"{x.lib_id.library_nickname}:{x.lib_id.entry_name}"]


def their_update(server, doc, ask):
    w = base.module("backplane.sch_workflow")
    q = w.UpdateSymbolsFromLibrary(reload_libraries=True)
    q.document.CopyFrom(doc)
    for k in ask.get("symbol_ids", []):
        q.symbol_ids.add().value = k
    q.references.extend(ask.get("references", []))
    q.field_names.extend(ask.get("field_names", []))
    for k in ask.get("lib_ids", []):
        q.lib_ids.add(library_nickname=k.split(":")[0], entry_name=k.split(":")[1])
    for k in ("update_fields", "reset_attributes", "reset_field_positions", "reset_field_visibilities"):
        setattr(q, k, ask[k])
    # The command only sees libraries something has loaded, so have one loaded by a placement that fails.
    try:
        their_place(server, doc, dict(lib_id="L:A", x=0, y=0, angle=0, unit=99))
    except RuntimeError as e:
        assert "out of range" in str(e), e
    a = server.ask(q, w.UpdateSymbolsFromLibraryResponse)
    return dict(updated=sorted(map(row_of, a.updated)), skipped=sorted(row_of(x) + [x.reason] for x in a.skipped))


def our_update(a):
    if a["error"]:
        return dict(error=a["error"])
    row = lambda x: [x["symbol_id"], x["sheet_path"], x["reference"], x["lib_id"]]
    return dict(updated=sorted(map(row, a["updated"])), skipped=sorted(row(x) + [x["reason"]] for x in a["skipped"]))


# ---- ERC rules ----

RULES = ["pin_not_connected", "similar_labels", "missing_unit", "wire_dangling", "pin_to_pin", "generic-warning", "unresolved_variable", "duplicate_pins"]


def make_rules(rng, folder):
    root = make(rng, folder)
    some = lambda: rng.choice(["", new_id(rng), "00000000-0000-0000-0000-000000000000"])
    path = lambda: rng.choice(["", f"/{new_id(rng)}", f"/{new_id(rng)}/{new_id(rng)}"])
    erc, form = {}, rng.choice(["none", "old", "new", "new"])
    if form != "none":
        erc["rule_severities"] = {k: rng.choice(["error", "warning", "ignore"]) for k in rng.sample(RULES[:4], rng.randint(0, 4))}
        if rng.random() < 0.6:
            erc["pin_map"] = [[rng.choice([0, 1, 2, 3]) for _ in range(12)] for _ in range(rng.choice([12, 12, 12, 11]))]
        lines, objects = [], []
        for _ in range(rng.randint(0, 5)):
            line = f"{rng.choice(RULES)}|{rng.randint(-3, 9) * 1000}|{rng.randint(0, 9) * 1000}|{some() or new_id(rng)}|{some()}"
            if rng.random() < 0.5:
                line += f"|{path()}|{path()}|{path()}"
            lines.append(line if rng.random() < 0.5 else [line, rng.choice(["", "because", 'a "b" µ'])])
            objects.append(json.loads(exclusion(rng)))
        erc["erc_exclusions"] = lines if form == "old" else objects + ([objects[0]] if objects else [])
        erc["meta"] = {"version": 0 if form == "old" else 1}
    (folder / "p.kicad_pro").write_text(json.dumps({"erc": erc, "text_variables": {"A": "1.0"}, "x": 1.50}, indent=2) + "\n")
    return root


def exclusion(rng):
    marker = {"error_type": rng.choice(["ERCET_PIN_NOT_CONNECTED", "ERCET_MISSING_UNIT", "ERCET_PIN_TO_PIN_ERROR"]),
              "position": {"x_nm": str(rng.randint(1, 5) * 1000), "y_nm": "100"}, "items": [{"value": new_id(rng)} for _ in range(rng.randint(1, 2))]}
    if rng.random() < 0.3:
        marker["sheet_specific_path"] = {"path": [{"value": new_id(rng)}], "path_human_readable": "/x"}
    if rng.random() < 0.3:
        marker["description"] = "what it says"
    out = {"marker": marker}
    if rng.random() < 0.5:
        out["comment"] = "note"
    return json.dumps(out)


def rules_request(rng, _root):
    if rng.random() < 0.3:
        return dict(get=True)
    some = lambda n: rng.randint(0, n) if rng.random() < 0.7 else 0
    return dict(severities=[dict(rule_type=rng.choice([*range(1, 53), *range(59, 65)] + ([0, 55, 70] if rng.random() < 0.1 else [])), severity=rng.choice([1, 2, 4])) for _ in range(some(5))],
                pin_map=[dict(first=rng.randint(1, 12), second=rng.randint(1, 12), severity=rng.randint(1, 4) if rng.random() < 0.98 else 0) for _ in range(some(4))],
                reset_pin_map=rng.random() < 0.3, clear_exclusions=rng.random() < 0.3, add_exclusions=[exclusion(rng) for _ in range(some(3))])


def their_rules(server, doc, ask):
    from google.protobuf import json_format

    w = base.module("backplane.sch_workflow")
    q = w.GetSchematicErcRules() if ask.get("get") else w.SetSchematicErcRules()
    q.document.CopyFrom(doc)
    for x in ask.get("severities", []):
        q.severities.add(**x)
    for x in ask.get("pin_map", []):
        q.pin_map.add(**x)
    if not ask.get("get"):
        q.reset_pin_map, q.clear_exclusions = ask["reset_pin_map"], ask["clear_exclusions"]
        for x in ask["add_exclusions"]:
            json_format.Parse(x, q.add_exclusions.add())
    a = server.ask(q, w.SchematicErcRulesResponse)
    return dict(severities=[[x.rule_type, x.severity] for x in sorted(a.severities, key=lambda x: x.rule_type)], pin_map=[[x.first, x.second, x.severity] for x in a.pin_map],
                exclusions=sorted(json.dumps(json_format.MessageToDict(x, preserving_proto_field_name=True), sort_keys=True) for x in a.exclusions))


def our_rules(a):
    if a["error"]:
        return dict(error=a["error"])
    return dict(severities=[[x["rule_type"], x["severity"]] for x in a["severities"]], pin_map=[[x["first"], x["second"], x["severity"]] for x in a["pin_map"]],
                exclusions=sorted(json.dumps(json.loads(x), sort_keys=True) for x in a["exclusions"]))


def rules_state(folder, _ids):
    """What KiCad reads back from the project file, asked through a fresh file."""
    pro = json.loads((folder / "p.kicad_pro").read_text())
    return dict(other=[pro["x"], pro["text_variables"]])


# ---- Sheet pins ----

SHAPES = ["input", "output", "bidirectional", "tri_state", "passive"]


def make_pins(rng, folder):
    root = make(rng, folder)
    names = ["A", "B", "CLK", "D{slash}Q", "~{RST}", "a", "µ", "X[0..3]", "IN 1"]
    for f in folder.glob("*.kicad_sch"):
        text = f.read_text()
        labels = "\n".join(f'(hierarchical_label "{n}" (shape {rng.choice(SHAPES)}) (at {30 + 5 * i} 30 0) {FONT} (uuid "{new_id(rng)}"))'
                           for i, n in enumerate(rng.sample(names, rng.randint(0, 9))))

        def pins(m):
            x, y, w, h = map(float, re.search(r"\(sheet \(at (\S+) (\S+)\) \(size (\S+) (\S+)\)", m[0]).groups())
            out = []
            for n in rng.sample(names + ["GONE"], rng.randint(0, 5)):
                side = rng.choice([0, 180, 90, 270])
                at = {0: (x + w, y + 2.54 * rng.randint(1, 5)), 180: (x, y + 2.54 * rng.randint(1, 5)), 90: (x + 5, y), 270: (x + 5, y + h)}[side]
                out.append(f'(pin "{n}" {rng.choice(SHAPES)} (at {at[0]:.4f} {at[1]:.4f} {side}) {FONT} (uuid "{new_id(rng)}"))')
            return m[0].replace("(instances", " ".join(out) + " (instances")

        text = re.sub(r"\(sheet \(at .*?\(instances", pins, text, flags=re.S)
        f.write_text(text.replace("\n)\n", "\n" + labels + "\n)\n") if text.endswith("\n)\n") else text)
    return root


def pins_request(rng, root):
    sheets = re.findall(r'\(fill \(color 0 0 0 0\)\) \(uuid "([^"]+)', " ".join(f.read_text() for f in root.parent.glob("*.kicad_sch")))
    ask = {k: rng.random() < 0.4 for k in ("remove_orphan_pins", "preserve_existing_shapes", "dry_run")}
    ask["dry_run"] = rng.random() < 0.15
    if rng.random() < 0.3:
        ask["sheet_id"] = rng.choice([*sheets, new_id(rng)])
    return ask


PIN_LISTS = ("added_pins", "removed_pins", "updated_pins", "existing_pins")


def their_pins(server, doc, ask):
    w = base.module("backplane.sch_workflow")
    q = w.SyncSheetPins()
    q.document.CopyFrom(doc)
    if ask.get("sheet_id"):
        q.sheet_id.value = ask["sheet_id"]
    for k in ("remove_orphan_pins", "preserve_existing_shapes", "dry_run"):
        setattr(q, k, ask[k])
    a = server.ask(q, w.SyncSheetPinsResponse)
    return dict(sheets=sorted([x.sheet_id.value, x.sheet_name, x.sheet_file, *(list(getattr(x, k)) for k in PIN_LISTS)] for x in a.sheets),
                totals=[a.total_added, a.total_removed, a.total_updated])


def our_pins(a):
    if a["error"]:
        return dict(error=a["error"])
    return dict(sheets=sorted([x["sheet_id"], x["sheet_name"], x["sheet_file"], *(x[k] for k in PIN_LISTS)] for x in a["sheets"]),
                totals=[a["total_added"], a["total_removed"], a["total_updated"]])


def pins_state(folder, _ids):
    known = set(re.findall(r'\(uuid "?([^")]+)', (folder.parent / "ids").read_text()))
    out = {}
    for f in sorted(folder.glob("*.kicad_sch")):
        rows = []
        for x in parse(f.read_text()):
            if isinstance(x, list) and x[0] == "sheet":
                for y in x:
                    if y[0] == "pin" and kid(y, "uuid")[1] not in known:
                        kid(y, "uuid")[1] = "new"
                rows.append(x)
        out[f.name] = sorted(rows, key=lambda x: kid(x, "uuid")[1])
    return out


OPS = {"SyncSheetPins": (pins_request, their_pins, our_pins, pins_state, make_pins),
       "SetSchematicErcRules": (rules_request, their_rules, our_rules, rules_state, make_rules),
       "AnnotateSchematic": (annotate_request, their_annotate, our_annotate, references, make),
       "PlaceSymbolFromLibrary": (place_request, their_place, our_place, placed_state, make_placed),
       "UpdateSymbolsFromLibrary": (update_request, their_update, our_update, placed_state, make_placed)}


def apart(x, y):
    """The first items that differ in each symbol."""
    one, two = [], []
    for f in x:
        for p, q in zip(x[f], y.get(f, [])):
            if p != q:
                one.append([i for i in p if i not in q])
                two.append([i for i in q if i not in p])
        if len(x[f]) != len(y.get(f, [])):
            one.append([f, len(x[f])])
            two.append([f, len(y.get(f, []))])
    return one, two


WROTE = []
KEEP = os.environ.get("KEEP")


def fill_in(a, b, symbol):
    """KiCad leaves the other instances of the sheet out of a new symbol, and they take what the one it writes has. But
    suffixes the project doesn't use come off that one when the file is read again, and so off the others."""
    pro = a / "p.kicad_pro"
    if json.loads(pro.read_text()).get("schematic", {}).get("annotation", {}).get("reused_sheet_suffixes", True):
        return
    start = lambda text: text.index("(instances", text.index(f'(uuid "{symbol}")'))
    for f in a.rglob("*.kicad_sch"):
        x, y = f.read_text(), (b / f.relative_to(a)).read_text()
        if f'(uuid "{symbol}")' not in x or f'(uuid "{symbol}")' not in y:
            continue
        i, j = start(x), start(y)
        row = re.compile(r'\s*\(path ("[^"]+")\s*\(reference ("(?:[^"\\]|\\.)*")\)\s*\(unit (\d+)\)\s*\)')
        rows = lambda text, at: {m[1]: (m[2], m[3]) for m in iter_rows(row, text, text.index("(path", at))}
        at = x.index("(path", i)
        have = rows(x, i)
        name = next(iter(have.values()))[0]
        f.write_text(x[:at] + "".join(f"(path {p} (reference {name}) (unit {u})) " for p, (_, u) in rows(y, j).items() if p not in have) + x[at:])


def iter_rows(row, text, at):
    while m := row.match(text, at):
        yield m
        at = m.end()


def bad_so_far(a, b, state, ids):
    return state is placed_state and state(a, ids) != state(b, ids)


def only(x, y):
    """What x says and y doesn't, by key."""
    if not (isinstance(x, dict) and isinstance(y, dict)):
        return x
    return {k: [i for i in v if i not in y.get(k, [])] if isinstance(v, list) and isinstance(y.get(k), list) else v for k, v in x.items() if v != y.get(k)}


def ours(probe, op, ask):
    out = subprocess.run([probe], input=f"{op}\t{json.dumps(ask)}\n", capture_output=True, text=True, timeout=120)
    if out.returncode:
        raise RuntimeError(f"probe failed with {out.returncode}: {out.stderr[-500:]}")
    return json.loads(out.stdout)


def run(server, probe, op, rng, given, work):
    from google.protobuf import empty_pb2

    request, ask_them, read_ours, state, maker = OPS[op]
    a, b = work / "a", work / "b"
    if given:
        for f in [*given.parent.rglob("*.kicad_sch"), *given.parent.glob("*.kicad_pro"), *given.parent.glob("sym-lib-table"), *given.parent.rglob("*.kicad_sym")]:
            for to in (a, b):
                into = to / f.relative_to(given.parent)
                into.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(f, into)
        root = given.name
    else:
        a.mkdir()
        root = maker(rng, a).name
        shutil.copytree(a, b)
    ask = request(rng, a / root)
    (work / "ids").write_text(" ".join(f.read_text() for f in a.rglob("*.kicad_sch")))
    projects, types = base.module("common.commands.project_commands"), base.module("common.types.base_types")
    try:
        doc = server.ask(projects.OpenDocument(type=types.DOCTYPE_SCHEMATIC, path=str(a / root)), projects.OpenDocumentResponse).document
    except RuntimeError as e:
        if not given:
            raise
        return ask, f"KiCad: {e}"
    try:
        theirs = ask_them(server, doc, ask)
        server.ask(projects.SaveDocument(document=doc), empty_pb2.Empty)
    except RuntimeError as e:
        theirs = dict(error=str(e))
    finally:
        server.ask(projects.CloseDocument(document=doc), empty_pb2.Empty)
    ids = theirs.pop("ids", None)
    ask.update(theirs.pop("give", {}))
    theirs_error = "error" in theirs
    reply = ours(probe, "GetSchematicErcRules" if ask.get("get") else op, dict(ask, path=str(b / root), texts={}))
    WROTE.append((bool(reply.get("files")), theirs_error))
    for f in reply.get("files", []):
        Path(f["path"]).write_text(f["text"])
    mine = read_ours(reply)
    if "not supported yet" in reply["error"] or "saved by KiCad 6" in reply["error"]:
        return ask, "refused"
    bad = []
    mine, theirs = (json.loads(json.dumps(x).replace(str(side), "")) for x, side in ((mine, b), (theirs, a)))
    if mine != theirs:
        bad.append(("reply", theirs, mine))
    if state in (placed_state, pins_state) and "error" not in theirs:
        # KiCad puts both in its own words.
        if state is placed_state and "id" in ask:
            fill_in(a, b, ask["id"])
        for side in (a, b):
            doc = server.ask(projects.OpenDocument(type=types.DOCTYPE_SCHEMATIC, path=str(side / root)), projects.OpenDocumentResponse).document
            server.ask(projects.SaveDocument(document=doc), empty_pb2.Empty)
            server.ask(projects.CloseDocument(document=doc), empty_pb2.Empty)
    if state is rules_state and "error" not in theirs:
        # What KiCad reads from the file we wrote is what it answered.
        doc = server.ask(projects.OpenDocument(type=types.DOCTYPE_SCHEMATIC, path=str(b / root)), projects.OpenDocumentResponse).document
        again = ask_them(server, doc, dict(get=True))
        server.ask(projects.CloseDocument(document=doc), empty_pb2.Empty)
        if again != theirs:
            bad.append(("read back", theirs, again))
    if KEEP and bad_so_far(a, b, state, ids):
        shutil.copytree(work, KEEP, dirs_exist_ok=True)
    if "error" not in theirs and (theirs.get("count", 1) or not given):
        x, y = state(a, ids), state(b, {c["symbol_id"] for c in reply.get("changes", [])})
        if x != y and theirs.get("count", 1):
            bad.append(("files", *(apart(x, y) if state in (placed_state, pins_state) else ([r for f in x for r in x[f] if r not in y.get(f, [])], [r for f in y for r in y[f] if r not in x.get(f, [])]))))
    return ask, bad


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--kicad", required=True)
    p.add_argument("--runs", type=int, default=20)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--show", type=int, default=2)
    p.add_argument("--projects", type=Path, help="a file of root sheets, one a line")
    p.add_argument("probe")
    p.add_argument("ops", nargs="*")
    o = p.parse_args()
    kicad = Path(o.kicad).expanduser()
    home = tempfile.TemporaryDirectory()
    root = Path(home.name)
    (root / "bindings").mkdir()
    (root / "server").mkdir()
    base.bindings(kicad, root / "bindings")
    server = base.Server(kicad / "bin/kicad-cli", root / "server")
    given_roots = [Path(x) for x in o.projects.read_text().split("\n") if x] if o.projects else []
    different = refused = 0
    runs = 0
    try:
        for op in o.ops or OPS:
            for n in range(o.runs):
                rng = random.Random(f"{op}/{o.seed}/{n}")
                for given in given_roots or [None]:
                    with tempfile.TemporaryDirectory() as t:
                        ask, bad = run(server, o.probe, op, rng, given, Path(t))
                    runs += 1
                    if isinstance(bad, str):
                        refused += 1
                        print("  not compared:", given, bad)
                        continue
                    if bad:
                        different += 1
                        if different <= o.show:
                            print(op, n, given or "", json.dumps({k: v for k, v in ask.items() if k != "symbol_order"}))
                            for what, x, y in bad:
                                print("  ", what, "\n    kicad", json.dumps(only(x, y))[:1500], "\n    ours ", json.dumps(only(y, x))[:1500])
    finally:
        server.close()
    print(f"{runs} runs, {refused} not compared, {different} different; {sum(w for w, _ in WROTE)} wrote files, {sum(e for _, e in WROTE)} refused by KiCad")
    return 1 if different else 0


if __name__ == "__main__":
    sys.exit(main())
