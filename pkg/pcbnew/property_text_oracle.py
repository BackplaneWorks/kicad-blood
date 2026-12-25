"""What ${PROPERTY.NAME} reads in random footprints, against KiCad.

Each footprint's value names one property; the parity check says what it reads, as no symbol has that value.

usage: property_text_oracle.py KICAD_CLI OURS [BOARDS] [SEED]     (OURS is kicad_cli.main.main; DUMP=1 prints KiCad's side)"""
import json, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

KICAD, OURS = sys.argv[1:3]
BOARDS, SEED = [int(x) for x in sys.argv[3:5] + ["4", "1"][len(sys.argv) - 3:]]
ACROSS = float(os.environ.get("ACROSS", ".3"))  # how many ask another footprint; with 1 none asks itself
PRO = os.environ.get("PRO", "") not in ("", "0")  # move ${PROPERTY.*} into .kicad_pro text_variables only
NAMES = """Layer|Orientation|Scale X|Scale Y|Reference|Library Link|Library Description|Keywords|Height|Component Class|Footprint Type
Not in Schematic|Exclude From Position Files|Exclude From Bill of Materials|Exclude From Simulation|Do not Populate
Exempt From Courtyard Requirement|Clearance Override|Solderpaste Margin Override|Solderpaste Margin Ratio Override|Zone Connection Style
Parent|Position X|Position Y|Locked|Region|Regional Stack|Allowed Copper|Type|Value|Datasheet|Description|Note|My Field|odd_name|Width|""".replace("\n", "|").split("|")


def make(r, d):
    n, parts, symbols, pro_vars = 0, [], [], {}
    root = str(uuid.UUID(int=r.getrandbits(128)))
    num = lambda *a: "%.6g" % r.uniform(*a)
    for name in NAMES * 3:
        n += 1
        key = r.choice([name, name, name.lower(), name.upper()]).replace(" ", r.choice(["_", " "]))
        form = r.choice(["${PROPERTY.%s}", "${PROPERTY.%s}", "<${PROPERTY.%s}>", "${property.%s}", "${%s}"] if r.random() < .3 else ["${PROPERTY.%s}"]) % key
        if r.random() < ACROSS:
            form = "${%s:%s.%s}" % (r.choice(["R%d", "R%d", "R%d", "r%d"]) % r.randint(1, len(NAMES) * 3 + 2), r.choice(["PROPERTY", "PROPERTY", "PROPERTY", "property"]), key)
        val_form = form
        if PRO:
            pro_vars[f"P{n}"] = form
            val_form = f"${{P{n}}}"
        some = lambda text, p=.5: text if r.random() < p else ""
        attr = " ".join(r.sample("dnp exclude_from_bom exclude_from_sim exclude_from_pos_files board_only allow_missing_courtyard".split(), r.randint(0, 4)))
        lib = r.choice(["Lib:Part", "Part", "Lib:A/B"])
        note = r.choice(["plain", "${VALUE}", "${PROPERTY.Layer}" if (ACROSS < 1 and not PRO) else "x", "a{slash}b", "", "${Datasheet}"])
        parts.append(f'''(footprint "{lib}" {some("(locked yes)")} (layer "{r.choice(["F.Cu", "B.Cu"])}") (uuid "{uuid.UUID(int=r.getrandbits(128))}")
  (at {num(-200, 200)} {num(-1, 200)} {r.choice(["0", "90", "180", "270", "-90", "45", num(-360, 360), "359.96", "0.04"])})
  {some('(descr "%s")' % r.choice(["some words", "${VALUE}", "a{slash}b"]))} {some('(tags "one two")')}
  (property "Reference" "R{n}" (at 0 0 0) (layer "F.SilkS") (uuid "{uuid.UUID(int=r.getrandbits(128))}") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "{val_form}" (at 0 0 0) (layer "F.Fab") (uuid "{uuid.UUID(int=r.getrandbits(128))}") (effects (font (size 1 1) (thickness 0.15))))
  {some('(property "Datasheet" "http://x" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") (effects (font (size 1 1) (thickness 0.15))))' % uuid.UUID(int=r.getrandbits(128)))}
  {some('(property "Note" "%s" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") (effects (font (size 1 1) (thickness 0.15))))' % (note, uuid.UUID(int=r.getrandbits(128))))}
  {some('(property "My Field" "m" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") (effects (font (size 1 1) (thickness 0.15))))' % uuid.UUID(int=r.getrandbits(128)))}
  {some('(property "odd_name" "o" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") (effects (font (size 1 1) (thickness 0.15))))' % uuid.UUID(int=r.getrandbits(128)))}
  {some('(component_classes (class "%s"))' % r.choice(["CLS", '1" (class "0']).replace('" (class "', '") (class "'))}
  {some(f'(solder_paste_margin {num(-1, 1)})')} {some(f'(solder_paste_ratio {num(-1, 1)})')} {some(f'(clearance {num(0, 2)})')} {some(f'(zone_connect {r.randint(0, 3)})')}
  (attr {r.choice(["smd", "through_hole", ""])} {attr}))''')
        symbols.append(f'''(symbol (lib_id "t:P") (at {n % 20 * 10} {n // 20 * 10} 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "{uuid.UUID(int=r.getrandbits(128))}")
  (property "Reference" "R{n}" (at 0 0 0) (effects (font (size 1 1)))) (property "Value" "zz" (at 0 0 0) (effects (font (size 1 1))))
  (property "Footprint" "{lib}" (at 0 0 0) (effects (font (size 1 1)))) (instances (project "b" (path "/{root}" (reference "R{n}") (unit 1)))))''')
    (d / "b.kicad_pcb").write_text('''(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4")
(layers (0 "F.Cu" signal "Top") (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user "F.Silkscreen") (7 "B.SilkS" user "B.Silkscreen") (25 "Edge.Cuts" user) (35 "F.Fab" user) (33 "B.Fab" user))
''' + "\n".join(parts) + ")")
    (d / "b.kicad_sch").write_text(f'''(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.99") (uuid "{root}") (paper "A4")
(lib_symbols (symbol "t:P" (exclude_from_sim no) (in_bom yes) (on_board yes) (property "Reference" "R" (at 0 0 0) (effects (font (size 1 1)))) (property "Value" "P" (at 0 0 0) (effects (font (size 1 1)))) (symbol "P_0_1" (rectangle (start -1 -1) (end 1 1) (stroke (width 0) (type default)) (fill (type none))))))
{chr(10).join(symbols)} (sheet_instances (path "/" (page "1"))))''')
    pro = {"board": {"design_settings": {"rule_severities": {"footprint_symbol_mismatch": "error"}}}}
    if pro_vars:
        pro["text_variables"] = pro_vars
    (d / "b.kicad_pro").write_text(json.dumps(pro))


def read(exe, d, name):
    out = d / (name + ".json")
    p = subprocess.run([exe, "pcb", "drc", "--schematic-parity", "--severity-error", "--format", "json", "-o", str(out), str(d / "b.kicad_pcb")], capture_output=True, text=True, timeout=100)
    if not out.exists():
        sys.exit("%s: %s" % (exe, p.stdout + p.stderr))
    said = {}
    for v in json.load(open(out))["schematic_parity"]:
        m = re.match(r"Value \((.*)\) doesn't match symbol value", v["description"], re.S)
        if m:
            said[v["items"][0]["uuid"]] = m[1]
    return said


def one(k):
    with tempfile.TemporaryDirectory() as t:
        d = Path(t)
        make(random.Random(SEED * 1000 + k), d)
        asked = dict(re.findall(r'\(uuid "([^"]+)"\)\s*\(at (?:.*\n)*?.*?"Value" "([^"]*)"', (d / "b.kicad_pcb").read_text()))
        return asked, read(KICAD, d, "k"), read(OURS, d, "o")


same = bad = 0
with ThreadPoolExecutor(3) as ex:
    for asked, k, o in ex.map(one, range(BOARDS)):
        for u in sorted(set(k) | set(o), key=lambda u: asked.get(u, "")):
            if os.environ.get("DUMP"):
                print(asked.get(u), "=>", k.get(u))
            if k.get(u) == o.get(u):
                same += 1
            else:
                bad += 1
                if bad < 40:
                    print(asked.get(u), "KiCad", repr(k.get(u)), "ours", repr(o.get(u)))
print(same, "texts the same,", bad, "differ")
sys.exit(bad > 0)
