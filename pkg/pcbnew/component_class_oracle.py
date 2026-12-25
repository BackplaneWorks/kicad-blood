"""The component classes a project gives footprints by its assignments, against KiCad.

Every footprint is tested for each class by an assertion in the design rules, and has a small text that reads its classes.

usage: component_class_oracle.py KICAD_CLI OURS [BOARDS] [SEED]     (OURS is kicad_cli.main.main; DUMP=folder keeps the files)"""
import collections, json, os, random, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

KICAD, OURS = sys.argv[1:3]
BOARDS, SEED = [int(x) for x in sys.argv[3:5] + ["20", "1"][len(sys.argv) - 3:]]
ROOT = Path(os.environ.get("DUMP") or tempfile.mkdtemp())
SHEETS = ["", "/", "/Power/", "/Power/Sub/", "/It's/", '/say \\"x\\"/', "/a b/"]
CLASSES = ["PWR", "pwr", "RF 1", "X", "zz", "/Power/"]


def condition(r):
    """The kind, first and second value of one condition."""
    kind = r.choice("REFERENCE REFERENCE FOOTPRINT SIDE ROTATION FOOTPRINT_FIELD CUSTOM SHEET_NAME".split())
    second = ""
    if kind == "REFERENCE":
        first = r.choice(["R1", " R1 , R2", "R1,R2,U3", "r1", "R*", "R?", "R1,", ",", "", "U3 ", "R1 R2", "?1"])
    elif kind == "FOOTPRINT":
        first = r.choice(["Lib:A", "lib:a", "Lib:*", "Lib:B ", "A", "", "*"])
    elif kind == "SIDE":
        first = r.choice(["Any", "Front", "Back", "front", ""])
    elif kind == "ROTATION":
        first = r.choice(["Any", "0", "90", " 180 ", "-90", "270", "45", "+90", "90.5", "x", "", "1e1", "450"])
    elif kind == "FOOTPRINT_FIELD":
        first, second = r.choice(["Note", "note", " Value", "Reference", "Nope", ""]), r.choice(["n1", "N1", "n*", "10k", " 10k ", "", "R1"])
    elif kind == "CUSTOM":
        # KiCad crashes on one that asks for a component class.
        first = r.choice(["A.Reference == 'R1'", "A.Value == '10k' && A.Layer == 'F.Cu'", "A.memberOfSheet('/Power/*')", "A.Pad_Count > 1", "true", "1", "0",
                          "", " A.Orientation > 45 deg ", "A.Position_X > 60mm", "A.Nope == 1", "A.Reference ==", "A.insideCourtyard('R1')", "A.getField('Note') == 'n1'", "A.Reference == R1", "B.Reference == 'R1'",
                          "A.isBackLayer()", "A.Type == 'Footprint'", "!A.Do_not_Populate", "A.memberOfGroup('g')", "A.enclosedByArea('z')"])
    else:
        first = r.choice(["/Power/", "/Power/*", "Power", "/", "", "/It's/", "/a b/", "/power/"])
    return kind, first, second


def make(d, r):
    d.mkdir(parents=True, exist_ok=True)
    u = lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))
    eff = "(effects (font (size 1 1) (thickness 0.15)))"
    parts = []
    for n, ref in enumerate(["R1", "R2", "U3", "R10", "r1", "R1", "C?", ""][:r.randint(3, 8)]):
        sheet = r.choice(SHEETS)
        own = "(component_classes %s)" % " ".join('(class "%s")' % c for c in r.sample(CLASSES, r.randint(1, 3))) if r.random() < .3 else ""
        parts.append('''(footprint "%s" (layer "%s") (uuid "%s") (at %d 50 %s) %s
  (property "Reference" "%s" (at 0 0 0) (layer "F.Fab") (uuid "%s") %s) (property "Value" "%s" (at 0 0 0) (layer "F.Fab") (uuid "%s") %s)
  %s %s (attr smd%s) (fp_text user "<${PROPERTY.Component Class}>" (at 0 0 0) (layer "F.SilkS") (uuid "%s") (effects (font (size 0.3 0.3) (thickness 0.05))))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "%s") (uuid "%s")))''' % (
            r.choice(["Lib:A", "Lib:B", "A", "lib:a"]), "FB"[r.random() < .3] + ".Cu", u(), 40 + 10 * n, r.choice(["0", "90", "180", "-90", "45", "270", "90.5"]),
            own, ref, u(), eff, r.choice(["10k", "10K", "x"]), u(), eff,
            '(property "Note" "%s" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") %s)' % (r.choice(["n1", "N1", "n2"]), u(), eff) if r.random() < .6 else "",
            '(sheetname "%s") (sheetfile "p.kicad_sch")' % sheet if sheet else "", r.choice(["", "", " dnp"]), u(), "F.Cu", u()))
    (d / "b.kicad_pcb").write_text('''(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user "F.Silkscreen") (7 "B.SilkS" user "B.Silkscreen") (25 "Edge.Cuts" user) (35 "F.Fab" user))
''' + "\n".join(parts) + ")")
    rows = []
    for _ in range(r.randint(0, 4)):
        said, count = {}, collections.Counter()
        for _ in range(r.choice([0, 1, 1, 2, 3])):
            kind, first, second = condition(r)
            key = kind + ("-%d" % count[kind] if count[kind] else "")
            count[kind] += 1
            said[key] = {k: v for k, v in (("primary", first), ("secondary", second)) if v}
        rows.append({"component_class": r.choice(CLASSES + [""]), "conditions": said, "conditions_operator": r.choice(["ALL", "ANY"])})
    cc = {"assignments": rows, "sheet_component_classes": {"enabled": r.random() < .4}, "meta": {"version": 0}}
    (d / "b.kicad_pro").write_text(json.dumps({"component_class_settings": cc, "board": {"design_settings": {"rules": {"min_text_height": 0.8, "min_text_thickness": 0.01}}}, "meta": {"version": 3}}))
    names = CLASSES + ["/Power/Sub/", "/Its/", "/It's/", "/say x/", "/a b/"]
    (d / "b.kicad_dru").write_text("(version 1)\n" + "\n".join('(rule "is %d" (constraint assertion "A.hasComponentClass(\'%s\')") (condition "A.Type == \'Footprint\'"))' % (n, c) for n, c in enumerate(names) if c != "/It's/"))
    return rows


def read(exe, d, name):
    out = d / (name + ".json")
    p = subprocess.run([exe, "pcb", "drc", "--severity-all", "--format", "json", "-o", str(out), str(d / "b.kicad_pcb")], capture_output=True, text=True, timeout=100)
    if not out.exists():
        return {"": {p.stdout + p.stderr}}
    said = collections.defaultdict(set)
    for v in json.load(open(out))["violations"]:
        if v["type"] in ("assertion_failure", "text_height"):
            for i in v["items"]:
                said[i["uuid"]].add((v["type"], v["description"], i["description"]))
    return said


def one(k):
    d = ROOT / ("%d_%d" % (SEED, k))
    rows = make(d, random.Random(SEED * 1000 + k))
    return rows, read(KICAD, d, "k"), read(OURS, d, "o")


same = bad = 0
with ThreadPoolExecutor(3) as ex:
    for k, (rows, a, b) in enumerate(ex.map(one, range(BOARDS))):
        wrong = [u for u in set(a) | set(b) if a.get(u) != b.get(u)]
        same += sum(len(v) for u, v in a.items() if u not in wrong)
        bad += bool(wrong)
        if wrong:
            print(k, json.dumps(rows))
            for u in wrong[:3]:
                print("    KiCad", sorted(a.get(u, set()) - b.get(u, set()))[:4], "\n    ours ", sorted(b.get(u, set()) - a.get(u, set()))[:4])
print(BOARDS, "boards:", same, "answers the same,", bad, "boards differ")
sys.exit(bool(bad))
