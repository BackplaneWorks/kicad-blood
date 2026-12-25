#!/usr/bin/env python3
"""Every `${...}` a symbol's field can hold, in random schematics: the netlist of our kicad_cli against that of kicad-cli.

usage: variable_oracle.py KICAD_CLI OURS [SCHEMATICS] [SEED]      env: DUMP=folder keeps the files, SHOW=lines shown,
     WHOLE=1 also counts every other line of the two netlists that differs, by kind;
     SLASH=1 lets an {slash} pass that the netlist writer should have written as /
A root sheet and a sub-sheet used once or twice hold parts of one or three units, some power symbols, wires, labels and
net class directives, rule areas and nets that cross into the sub-sheet. Each part's fields X0, X1, ... are one variable or a random mix."""
import collections, difflib, os, random, re, resource, subprocess, sys, tempfile, uuid, json
from concurrent.futures import ThreadPoolExecutor
K, O = sys.argv[1:3]
N, SEED = (int(x) for x in (sys.argv[3:5] + ["12", "1"][len(sys.argv[3:5]):]))
ROOT = os.environ.get("DUMP") or tempfile.mkdtemp()
os.makedirs(ROOT, exist_ok=True)

PINS = ["1", "2", "3", "4", "5", "6", "9", ""]
ABOUT_PIN = ["NET_NAME", "SHORT_NET_NAME", "NET_CLASS", "PIN_NAME", "PIN_BASE_NAME", "PIN_ALT_LIST", "REFERENCE", "SHORT_REFERENCE", "UNIT"]
PROPERTIES = ["Position X", "Position_Y", "Orientation", "Mirror X", "Mirror Y", "Pin numbers", "Pin_names", "Reference", "Composed Reference",
              "Value", "Library Link", "Library Description", "Keywords", "Unit", "Body Style", "Local Power", "Exclude From Simulation",
              "Exclude From Bill of Materials", "Exclude_From_Board", "Exclude From Position Files", "Do not Populate", "Locked", "Private",
              "Footprint", "Datasheet", "Extra", "extra", "nope", "value", "X0", "MPN"]
PLAIN = ["REFERENCE", "VALUE", "FOOTPRINT", "DATASHEET", "DESCRIPTION", "Extra", "extra", "FOOTPRINT_LIBRARY", "FOOTPRINT_NAME", "UNIT", "SHORT_REFERENCE",
         "SYMBOL_LIBRARY", "SYMBOL_NAME", "SYMBOL_DESCRIPTION", "SYMBOL_KEYWORDS", "SYMBOL_IS_POWER", "SYMBOL_IS_LOCAL_POWER", "EXCLUDE_FROM_BOM",
         "EXCLUDE_FROM_BOARD", "EXCLUDE_FROM_SIM", "DNP", "SIM.DEVICE", "SIM.NAME", "TITLE", "REVISION", "COMPANY", "ISSUE_DATE", "COMMENT1",
         "COMMENT4", "COMMENT0", "#", "##", "SHEETPATH", "SHEETNAME", "SHEETFILE", "FILENAME", "PROJECTNAME", "VARIANT", "VARIANTNAME", "VARIANT_DESC",
         "TV", "TV2", "SELF", "LOOP", "MPN", "Tolerance", "PAPER", "LAYER", "NOPE", "OPTION", "OPT1", "KICAD_VERSION", "Rating", "SHEETFIELD", ""]


def small():
    # Texts that name themselves twice grow without end in KiCad.
    resource.setrlimit(resource.RLIMIT_AS, (3 << 30, 3 << 30))


def name(r):
    k = r.random()
    if k < .45: return r.choice(PLAIN)
    if k < .7: return "%s(%s)" % (r.choice(ABOUT_PIN), r.choice(PINS))
    if k < .85: return "PROPERTY." + r.choice(PROPERTIES)
    who = r.choice(["R1", "R2", "U1", "U1A", "U2B", "U2", "#PWR1", "Q9", "@"])
    return "%s:%s" % (who, name(r)) if r.random() < .5 else who + ":" + r.choice(PLAIN + ["VALUE", "DNP"])


def text(r):
    k = r.random()
    if k < .7: return "${%s}" % name(r)
    if k < .8: return "${%s}%s${%s}" % (name(r), r.choice(["", " ", "-", "{slash}"]), name(r))
    if k < .85: return "\\${%s} ${%s}" % (name(r), name(r))
    if k < .9: return "@{%s}" % r.choice(["1+${TV}", "2*3.5", "'${VALUE}'", "${UNIT}", "upper(\"${TV}\")", "1/0", "${NOPE}+1", "if(1>2, 3, 4)"])
    if k < .94: return "${${TV2}}"
    if k < .97: return "${%s" % name(r)
    return "${NET_NAME(${TV})}"


def q(s): return json.dumps(s, ensure_ascii=False)
FONT = "(effects (font (size 1.27 1.27)))"
def prop(n, t): return "(property %s %s (at 0 0 0) %s)" % (q(n), q(t), FONT)


def symbols(r):
    def pin(x, y, a, n, nm, t="passive", alt=""): return '(pin %s line (at %s %s %d) (length 2.54) (name "%s" %s) (number "%s" %s) %s)' % (t, x, y, a, nm, FONT, n, FONT, alt)
    base = lambda n, ref, d, extra="": '(symbol "t:%s" %s (exclude_from_sim no) (in_bom yes) (on_board yes) %s %s %s %s %s %s' % (n, extra, prop("Reference", ref), prop("Value", n), prop("Footprint", r.choice(["", "L{slash}M:N"])), prop("Datasheet", ""), prop("Description", d), prop("ki_keywords", "kw ${TV}"))
    alts = '(alternate "Z" input line) (alternate "ALT" output line)'
    out = base("R", "R", "A resistor") + '(symbol "R_1_1" %s %s))' % (pin(0, 5.08, 270, "1", "~"), pin(0, -5.08, 90, "2", "B{slash}C"))
    out += base("U", "U", r.choice(["Three ${SYMBOL_NAME}", "${TV} ${value}", "${SYMBOL_LIBRARY}/${Footprint}|${FOOTPRINT_LIBRARY}|${FOOTPRINT_NAME}", "${SYMBOL_KEYWORDS} ${NOPE}", "${DNP}${SIM.TYPE} ${REFERENCE}{slash}${UNIT}", " \\${VALUE} @{1+1} ${${NOPE}} "]), "(pin_numbers (hide yes))")
    for u in (1, 2, 3):
        out += '(symbol "U_%d_1" %s %s %s)' % (u, '(unit_name "XY")' if u == 3 else "", pin(0, 5.08, 270, 2 * u - 1, "P%d" % u, alt=alts), pin(0, -5.08, 90, 2 * u, "Q%d" % u))
    out += ")" + base("PWR", "#PWR", "", "(power global)") + '(symbol "PWR_1_1" %s))' % pin(0, 0, 90, "1", "~", "power_in")
    out += base("LOC", "#PWR", "", "(power local)") + '(symbol "LOC_1_1" %s))' % pin(0, 0, 90, "1", "~", "power_in")
    return "(lib_symbols " + out + ")"


def sheet(r, ident, places, count, texts, hier=False):
    """The items of a file; `places` are (path) of its uses."""
    out, x = [], 25.4
    ids = []
    refs = count
    for i in range(r.randint(3, 6)):
        kind = r.choice(["R", "R", "U", "U", "PWR", "LOC"])
        me, unit = str(uuid.UUID(int=r.getrandbits(128), version=4)), r.randint(1, 3) if kind == "U" else 1
        ids.append(me)
        use = ""
        for p in places:
            refs[kind] += 1
            use += '(path "%s" (reference "%s") (unit %d))' % (p, {"R": "R%d", "U": "U%d", "PWR": "#PWR%d", "LOC": "#PWR0%d"}[kind] % (max(1, (refs[kind] + 1) // 2) if kind == "U" else refs[kind]), unit)
        flags = " ".join("(%s %s)" % (f, r.choice(["yes", "yes", "no"])) for f in ["exclude_from_sim", "in_bom", "on_board", "in_pos_files", "dnp"])
        flags = flags.replace("(on_board no)", "(on_board yes)" if r.random() < .8 else "(on_board no)")
        fields = [prop("Reference", "R?"), prop("Value", {"PWR": "VCC", "LOC": "VEE"}.get(kind) or r.choice(["10k", "a{slash}b", "${TV}", "${Extra}", " 1u "])),
                  prop("Footprint", r.choice(["", "Lib:F_1", "Lib:A{slash}B", "Plain"])), prop("Datasheet", r.choice(["", "http://x"])), prop("Description", r.choice(["", "own ${VALUE}"]))]
        if r.random() < .7: fields.append(prop("Extra", r.choice(["e", "e ${REFERENCE}", "${TV2}", "${Extra}", "p{slash}q ${VALUE}"])))
        fields += [prop("X%d" % n, text(r).replace("@:", r.choice(ids) + ":")) for n in range(texts)]
        y = 50.8
        out.append('(symbol (lib_id "t:%s") (at %s %s %d) %s (unit %d) (body_style 1) %s (uuid "%s") %s %s (instances (project "a" %s)))' % (
            kind, x, y, r.choice([0, 0, 90, 180, 270]), r.choice(["", "", "(mirror x)", "(mirror y)"]), unit, flags, me, "\n".join(fields),
            "".join('(pin "%s" (uuid "%s") %s)' % (n, uuid.UUID(int=r.getrandbits(128), version=4), '(alternate "ALT")' if kind == "U" and int(n) % 2 and r.random() < .4 else "") for n in ([2 * unit - 1, 2 * unit] if kind == "U" else [1] if kind in ("PWR", "LOC") else [1, 2])), use))
        # a wire from one end of the part, for every way it may be turned
        for dx, dy in [(0, 5.08), (0, -5.08), (5.08, 0), (-5.08, 0)]:
            if r.random() < .6:
                a, b = x + dx, y + dy
                out.append('(wire (pts (xy %s %s) (xy %s %s)) (stroke (width 0) (type default)) (uuid "%s"))' % (a, b, a + dx, b + dy, uuid.UUID(int=r.getrandbits(128), version=4)))
                k = r.random()
                lab = '(uuid "%s")' % uuid.UUID(int=r.getrandbits(128), version=4)
                if k < .4: out.append('(label %s (at %s %s 0) %s %s)' % (q(r.choice(["N1", "a{slash}b", "HV_1", "N2", "${TV}"])), a + dx, b + dy, FONT, lab))
                elif k < .6: out.append('(global_label %s (shape input) (at %s %s 0) %s %s)' % (q(r.choice(["GL", "HV_2", "N1"])), a + dx, b + dy, FONT, lab))
                elif k < .7 and hier: out.append('(hierarchical_label %s (shape input) (at %s %s 0) %s %s)' % (q(r.choice(["H1", "H2"])), a + dx, b + dy, FONT, lab))
                elif k < .8: out.append('(netclass_flag "" (length 2.54) (shape round) (at %s %s 0) %s %s %s)' % (a + dx, b + dy, FONT, lab, prop("Netclass", r.choice(["Fast", "HV", "Other", "${TV}"]))))
        x += 25.4
    # rule areas around parts of the row, each with a class of its own
    for _ in range(r.randint(0, 2)):
        a, b = 25.4 * r.randint(1, 5) - 2.54, 50.8 + r.choice([-12.7, -7.62, 0, 3.81])
        c, d = a + r.choice([5.08, 30.48, 60.96]), b + r.choice([5.08, 12.7])
        new = lambda: '(uuid "%s")' % uuid.UUID(int=r.getrandbits(128), version=4)
        out.append('(rule_area (polyline (pts (xy %s %s) (xy %s %s) (xy %s %s) (xy %s %s) (xy %s %s)) (stroke (width 0) (type dash)) (fill (type none)) %s))' % (a, b, c, b, c, d, a, d, a, b, new()))
        out.append('(netclass_flag "" (length 2.54) (shape round) (at %s %s 0) %s %s %s)' % (a + 2.54, b, FONT, new(), prop("Netclass", r.choice(["Area", "HV", "${TV}"]))))
    return out


def write(k):
    """Schematic number k of the seed, in a folder of its own."""
    r = random.Random(SEED * 100003 + k)
    d = os.path.join(ROOT, "%d_%d" % (SEED, k)); os.makedirs(d, exist_ok=True)
    root = str(uuid.UUID(int=r.getrandbits(128), version=4))
    subs = [str(uuid.UUID(int=r.getrandbits(128), version=4)) for _ in range(r.randint(1, 2))]
    block = lambda t: '(title_block (title %s) (date "2020-01-02") (rev "${TV}") (company %s) (comment 1 "c1 ${TITLE}") (comment 4 "${COMMENT4}"))' % (q(t), q(r.choice(["", "ACME ${PROJECTNAME}"])))
    head = lambda i, t: '(kicad_sch (version 20260306) (generator "eeschema") (uuid "%s") (paper "A4") %s %s' % (i, block(t), symbols(r))
    count = collections.Counter()
    items = sheet(r, root, ["/" + root], count, 8)
    for n, s in enumerate(subs):
        items.append('(sheet (at 25.4 %s) (size 20 10) (exclude_from_sim no) (in_bom %s) (on_board yes) (dnp %s) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "%s") %s %s %s (instances (project "a" (path "/%s" (page "%d")))))' % (
            100 + 20 * n, r.choice(["yes", "no"]), r.choice(["yes", "no"]), s, prop("Sheetname", "Sub{slash}%d" % n), prop("Sheetfile", "b.kicad_sch"), prop("SHEETFIELD", "sf ${SHEETNAME} ${#}") + "".join('(pin "H%d" input (at 25.4 %s 180) %s (uuid "%s"))' % (h, 100 + 20 * n + 2.54 * h, FONT, uuid.UUID(int=r.getrandbits(128), version=4)) for h in (1, 2)), root, n + 2))
        for h in (1, 2):
            if r.random() < .5: continue
            items.append('(wire (pts (xy 25.4 %s) (xy 12.7 %s)) (stroke (width 0) (type default)) (uuid "%s"))' % (100 + 20 * n + 2.54 * h, 100 + 20 * n + 2.54 * h, uuid.UUID(int=r.getrandbits(128), version=4)))
            items.append('(label "%s" (at 12.7 %s 0) %s (uuid "%s"))' % (r.choice(["N1", "N2", "UP"]), 100 + 20 * n + 2.54 * h, FONT, uuid.UUID(int=r.getrandbits(128), version=4)))
    open(d + "/a.kicad_sch", "w").write(head(root, "Main ${TV}") + "\n".join(items) + '(sheet_instances (path "/" (page "1"))))')
    child = str(uuid.UUID(int=r.getrandbits(128), version=4))
    open(d + "/b.kicad_sch", "w").write(head(child, r.choice(["Child", "${TITLE}"])) + "\n".join(sheet(r, child, ["/%s/%s" % (root, s) for s in subs], count, 8, True)) + ")")
    cls = lambda n, p: {"name": n, "priority": p, "clearance": .2, "track_width": .2, "via_diameter": .6, "via_drill": .3}
    json.dump({"meta": {"filename": "a.kicad_pro", "version": 3}, "text_variables": {"TV": r.choice(["2", "Fast", "tv"]), "TV2": "VALUE", "SELF": "${SELF}", "LOOP": "x${LOOP}", "COMMENT0": "zero"},
               "schematic": {"drawing": {"field_names": [{"name": "Tolerance", "url": False, "visible": False}, {"name": "Rating", "url": False, "visible": True}]}},
               "net_settings": {"classes": [cls("Default", 2147483647), cls("Fast", 0), cls("HV", 1)], "netclass_assignments": {"/N1": ["Other"], "GL": ["HV"]}, "netclass_patterns": [{"netclass": "HV", "pattern": "*HV_*"}, {"netclass": "Fast", "pattern": "/N?"}], "meta": {"version": 4}}},
              open(d + "/a.kicad_pro", "w"))
    return d


def make(k):
    d = write(k)
    said = []
    for tool, out in ((K, "k"), (O, "o")):
        why = ""
        try:
            p = subprocess.run([tool, "sch", "export", "netlist", "--format", "kicadxml", "-o", d + "/%s.xml" % out, d + "/a.kicad_sch"], capture_output=True, text=True, timeout=20, preexec_fn=small)
            why = (p.stderr + p.stdout)[-200:]
        except subprocess.TimeoutExpired:
            why = "out of time"
        got = {}
        if os.path.exists(d + "/%s.xml" % out):
            for m in re.finditer(r'<comp ref="([^"]*)">(.*?)</comp>', open(d + "/%s.xml" % out).read(), re.S):
                for f in re.finditer(r'<field name="([^"]*)"(?:/>|>(.*?)</field>)', m[2], re.S): got[(m[1], f[1])] = f[2] or ""
                got[(m[1], "Value")] = re.search(r"<value>(.*?)</value>", m[2], re.S)[1]
        else:
            print(k, {"k": "KiCad", "o": "ours"}[out], "gave no netlist:", why.strip()[-160:])
            got = None
        said.append(got)
        if out == "k" and got is None: return k, None, {}
    src = {}
    for f in "ab":
        t = open(d + "/%s.kicad_sch" % f).read()
        for m in re.finditer(r'\(symbol \(lib_id.*?\(instances.*?\)\)\)\)', t, re.S):
            for ref in re.findall(r'\(reference "([^"]*)"', m[0]):
                for a, b in re.findall(r'\(property "([^"]*)" ("(?:[^"\\]|\\.)*")', m[0]): src.setdefault((ref, a), json.loads(b))
    return k, said, src


def whole(k, count, example):
    """Every differing line of the two netlists, by its form."""
    a, b = ([l.strip() for l in open(os.path.join(ROOT, "%d_%d" % (SEED, k), x + ".xml")) if "<date>" not in l and "<field " not in l] for x in "ko")
    for t, i, j, m, n in difflib.SequenceMatcher(None, a, b, False).get_opcodes():
        if t == "equal": continue
        kind = re.sub(r'"[^"]*"', '""', (a[i:j] + b[m:n])[0])
        kind = re.sub(r">[^<]*<", "><", kind)
        count[kind] += 1
        example.setdefault(kind, (k, " ".join(a[i:j])[:160], " ".join(b[m:n])[:160]))


if __name__ == "__main__":
    same, lines, mute = 0, [], 0
    kinds, example = collections.Counter(), {}
    with ThreadPoolExecutor(2) as pool:
        for k, both, src in pool.map(make, range(N)):
            if both is None: mute += 1; continue
            a, b = both[0], both[1] or {}
            if os.environ.get("WHOLE") and both[1] is not None: whole(k, kinds, example)
            for key in sorted(set(a) | set(b)):
                if a.get(key) == b.get(key) or os.environ.get("SLASH") and a.get(key) == (b.get(key) or "").replace("{slash}", "/"): same += 1; continue
                t = src.get(key, "?")
                lines.append("%d %s %s | %s | kicad %r ours %r" % (k, *key, t, a.get(key), b.get(key)))
    for kind, n in kinds.most_common(): print("%d x %s\n    schematic %d, KiCad: %s\n    ours: %s" % (n, kind, *example[kind]))
    for l in lines[:int(os.environ.get("SHOW", 40))]: print(l)
    print("%d schematics (%d that KiCad does not finish): %d texts the same, %d differ" % (N, mute, same, len(lines)))
