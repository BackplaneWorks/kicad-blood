"""Change copies of real projects at random and compare schematic-to-board parity with KiCad's.

Each case is one of KiCad's own demo or QA projects with a few random edits to its board, its schematic sheets and its
project variables; both programs then run `pcb drc --schematic-parity` with every other check switched off.

usage: parity_oracle.py KICAD_CLI_NEXT CORPUS... [--seed N] [--cases N] [--most BYTES] [--jobs N] [--keep DIR] [--show N] [--only CASE] [--variants]
       (with --variants the designs get variants at random, and one of them is asked for)
       (KICAD_CLI_NEXT is kicad_cli.main.main; CORPUS are folders with projects; $KICAD_CLI is KiCad's)"""
import argparse, difflib, json, os, random, re, resource, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

KINDS = ("duplicate_footprints missing_footprint extra_footprint footprint_symbol_mismatch net_conflict "
         "footprint_symbol_field_mismatch footprint_filters_mismatch").split()
TEXTS = ["", "~", "X", "10k", "10K", "${VALUE}", "${REFERENCE}", "${TV}", "a${TV}b", "${NOPE}", "${DNP}", "${LAYER}", "${TITLE}",
         "{slash}", "a{slash}b", "a/b", "{nope}", "µF", 'q"t', "b\\s", "two\nlines", " x ", "${Datasheet}", "${Extra}",
         "${FOOTPRINT_NAME}", "${FOOTPRINT_LIBRARY}", "~{RST}", "${R1:VALUE}", "@{1+1}", "\\${VALUE}", "${value}", "${EXCLUDE_FROM_BOM}",
         "${NET_NAME(1)}", "${SHORT_NET_NAME(1)}", "${PIN_NAME(1)}", "${PROJECTNAME}", "${TV2}", "a{space}b", "100%", "%s", "${}"]
NAMES = ["Extra", "MPN", "datasheet", "Description", "Datasheet", "value", "Reference", "Component Class", "a{slash}b", "Sim.Device",
         "ki_keywords", "ki_fp_filters", "ki_description", "Footprint", "footprint", "a b", "${TV}"]


VARIANTS = ["V1", "V1", "v two", "V1", "v1", "{slash}x"]


def words(r):
    """A text for a field: one of the above, two of them, or a name made of others."""
    k = r.random()
    if k < .6:
        return r.choice(TEXTS)
    if k < .8:
        return r.choice(TEXTS) + r.choice(["", " ", "{", "}"]) + r.choice(TEXTS)
    return r.choice(["${%s}", "@{%s}", "~{%s}", "@{'%s'+1}", "\\${%s}", "${R1:%s}", "${%s"]) % r.choice(TEXTS + NAMES + ["VAL", "2*3", "TV"]) + r.choice(["", "x", "${TV}"])


def q(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


class Tree:
    """Spans of lists in an S-expression text: `kids(span)` gives the lists right below."""

    def __init__(s, text):
        s.text, s.at, stack = text, {}, []
        for m in re.finditer(r'"(?:[^"\\]|\\.)*"|[()]', text, re.S):
            if m[0] == "(":
                stack.append([m.start(), []])
            elif m[0] == ")" and stack:
                a, kids = stack.pop()
                s.at[a] = (m.end(), kids)
                if stack:
                    stack[-1][1].append(a)
        s.edits = []

    def head(s, a):
        return re.match(r"\(\s*([^\s()\"]+)", s.text[a:a + 60])[1] if re.match(r"\(\s*([^\s()\"]+)", s.text[a:a + 60]) else ""

    def kids(s, a, *names):
        return [k for k in s.at[a][1] if not names or s.head(k) in names]

    def word(s, a, n):
        """The span of the nth word after the head."""
        it = re.finditer(r'"(?:[^"\\]|\\.)*"|[^\s()"]+|\(', s.text[a + 1:s.at[a][0]], re.S)
        for i, m in enumerate(it):
            if m[0] == "(":
                return None
            if i == n + 1:
                return a + 1 + m.start(), a + 1 + m.end()

    def get(s, a, n):
        w = s.word(a, n)
        t = s.text[w[0]:w[1]] if w else ""
        return re.sub(r"\\(.)", r"\1", t[1:-1]) if t[:1] == '"' else t

    def put(s, w, new):
        if w and not any(a < w[1] and w[0] < b or (a, b) == w for a, b, _ in s.edits):
            s.edits.append((*w, new))

    def cut(s, a):
        s.put((a, s.at[a][0]), "")

    def add(s, a, new):
        s.put((s.at[a][0] - 1,) * 2, new)

    def done(s):
        t = s.text
        for a, b, new in sorted(s.edits, reverse=True):
            t = t[:a] + new + t[b:]
        return t


def variant(r, sch):
    """A variant of a part: a few flags and field texts. A sheet's parts know a few more flags than a board's."""
    out = "(name %s)" % q(r.choice(VARIANTS))
    flags = ["dnp", "exclude_from_sim"] + (["in_bom", "on_board", "in_pos_files"] if sch else ["exclude_from_bom", "exclude_from_pos_files"])
    for k in r.sample(flags, r.randint(0, 3)):
        out += " (%s %s)" % (k, r.choice(["yes", "no"]))
    for _ in range(r.randint(0, 3)):
        name = r.choice(["Value", "Value", "Datasheet", "Description", "New"] + NAMES)
        out += " (field (name %s) (value %s))" % (q(name), q(r.choice(["Lib:Other", "Other", "a:b:c", ""]) if name == "Footprint" else words(r)))
    return "(variant %s)" % out


def fresh(r, text):
    """A copy with new ids."""
    return re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
                  lambda m: "%08x-1111-4222-8333-%012x" % (r.getrandbits(32), r.getrandbits(48)), text)


def board(r, text, count):
    t = Tree(text)
    root = text.index("(")
    fps = t.kids(root, "footprint", "module")
    nets = sorted({t.get(n, 0) for f in fps for p in t.kids(f, "pad") for n in t.kids(p, "net")}) if "(net_name" not in text else []
    log = []
    refs = [t.get(p, 1) for f in fps for p in t.kids(f, "property") if t.get(p, 0) == "Reference"]
    for _ in range(count if fps else 0):
        f = r.choice(fps)
        props = t.kids(f, "property")
        pads = t.kids(f, "pad")
        kind = r.choice("value value ref field field field name drop newfield fpid attr attr attr net net net nonet padnum padcut cut twin twin lower type".split())
        named = {t.get(p, 0): p for p in props}
        if kind == "value" and "Value" in named:
            t.put(t.word(named["Value"], 1), q(words(r)))
        elif kind == "ref" and "Reference" in named:
            t.put(t.word(named["Reference"], 1), q(r.choice(["", "R1", "r1", "ZZ9", "${TV}", "R?", r.choice(refs or ["R1"])])))
        elif kind == "field" and props:
            t.put(t.word(r.choice(props), 1), q(words(r)))
        elif kind == "name" and props:
            t.put(t.word(r.choice(props), 0), q(r.choice(NAMES)))
        elif kind == "drop" and props:
            t.cut(r.choice(props))
        elif kind == "newfield":
            t.add(f, "(property %s %s (at 0 0 0) (layer \"F.Fab\") (hide yes) (uuid \"%08x-1111-4222-8333-444444444444\") (effects (font (size 1 1) (thickness 0.15))))"
                  % (q(r.choice(NAMES)), q(words(r)), r.getrandbits(32)))
        elif kind == "fpid":
            t.put(t.word(f, 0), q(r.choice(["Lib:Other", "Other", "", "Lib:A{slash}B", "Lib:A/B", "resistor_smd:r_0402", t.get(f, 0).split(":")[-1], t.get(f, 0).upper()])))
        elif kind == "attr":
            flags = r.sample("smd through_hole dnp exclude_from_bom exclude_from_sim exclude_from_pos_files board_only allow_missing_courtyard".split(), r.randint(0, 3))
            for a in t.kids(f, "attr"):
                t.cut(a)
            t.add(f, "(attr %s)" % " ".join(flags) if flags else "")
        elif kind == "net" and pads:
            p = r.choice(pads)
            for n in t.kids(p, "net"):
                if t.word(n, 1) is None:
                    old = t.get(n, 0)
                    t.put(t.word(n, 0), q(r.choice(["ZZ", "/A{slash}B", "unconnected-(R1-Pad1)", old + "_1", old + "_2", "unconnected-" + old, old[1:] or "x", r.choice(nets or ["N"])])))
        elif kind == "nonet" and pads:
            for n in t.kids(r.choice(pads), "net"):
                t.cut(n)
        elif kind == "padnum" and pads:
            t.put(t.word(r.choice(pads), 0), q(r.choice(["", "1", "99", "A1", "[1,2]", " ", "mp"])))
        elif kind == "padcut" and pads:
            t.cut(r.choice(pads))
        elif kind == "type" and pads:
            for n in t.kids(r.choice(pads), "pintype"):
                t.put(t.word(n, 0), q(r.choice(["no_connect", "passive", "passive+no_connect", "input+no_connect"])))
        elif kind == "cut":
            t.cut(f)
        elif kind in ("twin", "lower"):
            body = fresh(r, text[f:t.at[f][0]])
            if kind == "lower":
                body = re.sub(r'(\(property "Reference" ")([^"]*)"', lambda m: m[1] + m[2].lower() + '"', body, count=1)
            if r.random() < .3:
                body = re.sub(r'^(\(\w+\s+")[^"]*"', r'\1Lib:Twin"', body)
            t.add(root, body)
        log.append("pcb " + kind)
    if A.variants:
        for f in fps:
            for _ in range(r.choice([0, 0, 1, 1, 2])):
                t.add(f, variant(r, False))
        for v in t.kids(root, "variants"):
            t.cut(v)
        names = ["V1", "v two", "{slash}x"] if r.random() < .9 else ["V1"]
        for a in t.kids(root, "layers")[:1]:
            t.put((t.at[a][0],) * 2, "(variants %s)" % " ".join('(variant (name "%s") (description "about %s"))' % (n, n) for n in names))
    return t.done(), log


def sheet(r, text, count):
    t = Tree(text)
    root = text.index("(")
    parts = [s for s in t.kids(root, "symbol")]
    lib = [s for l in t.kids(root, "lib_symbols") for s in t.kids(l, "symbol")]
    log = []
    for _ in range(count if parts else 0):
        f = r.choice(parts)
        props = t.kids(f, "property")
        named = {t.get(p, 0): p for p in props}
        kind = r.choice("value value field field name drop newfield foot foot flag flag flag filter filter pin pin cut twin".split())
        if kind == "value" and "Value" in named:
            t.put(t.word(named["Value"], 1), q(r.choice(TEXTS)))
        elif kind == "foot" and "Footprint" in named:
            t.put(t.word(named["Footprint"], 1), q(r.choice(["Lib:Other", "Other", "", "~", "Lib:A{slash}B", "Lib:A/B", "${TV}", "Lib:${TV}", "a:b:c", " Lib:X"])))
        elif kind == "field" and props:
            p = r.choice(props)
            if t.get(p, 0) not in ("Reference", "Footprint"):
                t.put(t.word(p, 1), q(r.choice(TEXTS)))
        elif kind == "name" and props:
            p = r.choice(props)
            if t.get(p, 0) not in ("Reference", "Footprint", "Value"):
                t.put(t.word(p, 0), q(r.choice(NAMES)))
        elif kind == "drop" and props:
            p = r.choice(props)
            if t.get(p, 0) != "Reference":
                t.cut(p)
        elif kind == "newfield":
            t.add(f, "(property %s %s (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))" % (q(r.choice(NAMES)), q(r.choice(TEXTS))))
        elif kind == "flag":
            k = t.kids(f, "dnp", "in_bom", "on_board", "exclude_from_sim")
            if k:
                k = r.choice(k)
                t.put(t.word(k, 0), "no" if t.get(k, 0) == "yes" else "yes")
        elif kind == "filter" and lib:
            l = r.choice(lib)
            new = r.choice(["R_*", "r_*", "*", "Lib:*", "C_* R_*", "?_*", "R*:R_*", "", " ", "[RC]_*", "R_*  *0402*", "*{slash}*", "${TV}", "SOIC*\tR*"])
            k = [p for p in t.kids(l, "property") if t.get(p, 0) == "ki_fp_filters"]
            if k:
                t.put(t.word(k[0], 1), q(new))
            else:
                t.add(l, '(property "ki_fp_filters" %s (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))' % q(new))
        elif kind == "pin" and lib:
            pins = [p for u in t.kids(r.choice(lib), "symbol") for p in t.kids(u, "pin")]
            nums = [n for p in pins for n in t.kids(p, "number")]
            if nums:
                n = r.choice(nums)
                t.put(t.word(n, 0), q(r.choice(["99", "1", "[1,2]", "[1-3]", "[1,3-4]", "[A1-A3]", "[1", "~", "A{slash}1"])))
        elif kind == "cut":
            t.cut(f)
        elif kind == "twin":
            t.add(root, fresh(r, text[f:t.at[f][0]]).replace("(at ", "(at 1", 1) if r.random() < .3 else "")
        log.append("sch " + kind)
    if A.variants:
        for f in parts + t.kids(root, "sheet"):
            for i in t.kids(f, "instances"):
                for p in t.kids(i, "project"):
                    for path in t.kids(p, "path"):
                        for _ in range(r.choice([0, 0, 1, 1, 2])):
                            t.add(path, variant(r, True))
    return t.done(), log


def sheets(path):
    """The schematic files below one, by relative name."""
    out, todo = {}, [Path(path.name)]
    while todo:
        p = todo.pop()
        f = path.parent / p
        if p in out or not f.exists():
            continue
        out[p] = f.read_text(encoding="utf-8", errors="replace")
        todo += [p.parent / m for m in re.findall(r'\(property "Sheet ?file" "([^"]*)"', out[p])]
    return out


def project(r, text):
    try:
        j = json.loads(text)
    except ValueError:
        j = {}
    d = j.setdefault("board", {}).setdefault("design_settings", {})
    old = d.get("rule_severities", {})
    d["rule_severities"] = {**{k: "ignore" for k in ALL}, **{k: r.choice(["warning", "error", old.get(k, "warning")]) for k in KINDS}}
    if r.random() < .15:
        d["rule_severities"][r.choice(KINDS)] = r.choice(["ignore", "ignore", "warning"])
    j.setdefault("text_variables", {}).update({"TV": r.choice(["tv", "", "10k", "${TV2}"]), "TV2": "${VALUE}"})
    if A.variants:
        j.setdefault("schematic", {})["variants"] = [{"name": n, "description": "about " + n} for n in ("V1", "v two", "{slash}x")[:r.randint(1, 3)]]
    return json.dumps(j)


def rows(path):
    j = json.loads(path.read_text())
    out = Counter()
    for v in j["schematic_parity"]:
        # Ids of things without one in the file are drawn at random.
        out[v["type"], v["severity"], v["description"], json.dumps(v.get("pos")),
            tuple((i["description"], json.dumps(i["pos"]), i["uuid"] if i["uuid"] in IDS else "") for i in v["items"])] += 1
    return out


def plain(net, variant=""):
    """Compare the sections read by drc_parity.parse_netlist for the selected variant.

    This is a structural diagnostic. Even a difference here can be immaterial
    (for example, a base value overridden in both exports).
    """
    tree = Tree(net)
    root = len(net) - len(net.lstrip())
    if root not in tree.at or tree.head(root) != "export" or net[tree.at[root][0]:].strip():
        raise ValueError("invalid netlist export")
    selected = variant.lower()
    if selected == "< default >":
        selected = ""

    def name(item):
        return next((tree.get(k, 0) for k in tree.kids(item, "name")), "")

    def tokens(item):
        # Keep quoted spaces, parentheses and escaped quotes intact.
        return " ".join(re.findall(r'"(?:[^"\\]|\\.)*"|[^\s()"]+|[()]', net[item:tree.at[item][0]], re.S))

    def fields(item, varied=False):
        flags = {"dnp", "exclude_from_bom", "exclude_from_sim"}
        for k in tree.kids(item):
            head = tree.head(k)
            if head == "fields":
                for field in tree.kids(k, "field"):
                    yield tokens(field)
            elif head == "property":
                key = name(k)
                if (key.lower() in flags if varied else key in flags | {"ki_fp_filters", "exclude_from_board"}):
                    yield tokens(k)
            elif not varied and head in ("ref", "value", "footprint"):
                yield tokens(k)

    lines = []
    for section in tree.kids(root, "components"):
        for comp in tree.kids(section, "comp"):
            lines.append("comp")
            lines.extend(fields(comp))
            if selected:
                matches = [v for vs in tree.kids(comp, "variants") for v in tree.kids(vs, "variant")
                           if name(v).lower() == selected]
                if matches:
                    lines.extend("variant " + f for f in fields(matches[-1], True))
    for section in tree.kids(root, "nets"):
        for entry in tree.kids(section, "net"):
            lines.append("net")
            for k in tree.kids(entry, "name", "code", "node"):
                if tree.head(k) == "node":
                    lines.append("node " + " ".join(tokens(x) for x in tree.kids(k, "ref", "pin")))
                else:
                    lines.append(tokens(k))
    return lines


def fresh_output(cmd, out, read):
    """A retained case may have succeeded on an earlier run."""
    out.unlink(missing_ok=True)
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=120, preexec_fn=limit)
        if p.returncode or not out.is_file():
            return None, f"exit {p.returncode}: " + (p.stdout + p.stderr)[-200:]
        return read(out), (p.stdout + p.stderr)[-200:]
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as e:
        return None, str(e)


def limit():
    # A field that names itself can make KiCad take memory without end.
    resource.setrlimit(resource.RLIMIT_DATA, (1_500_000_000, 1_500_000_000))


def run(case):
    n, src = case
    r = random.Random(A.seed * 1000003 + n)
    d = Path(A.keep or ROOT) / ("%d_%d" % (A.seed, n))
    d.mkdir(parents=True, exist_ok=True)
    stem, log = src.stem, [src.stem]
    text = src.read_text(encoding="utf-8", errors="replace")
    text, l = board(r, text, r.randint(0, 6))
    log += l
    (d / src.name).write_text(text, encoding="utf-8")
    pages = sheets(src.with_suffix(".kicad_sch"))
    for p, t in pages.items():
        f = d / p
        if ".." in p.parts:
            return n, log, None, None, "sheet outside"
        f.parent.mkdir(parents=True, exist_ok=True)
        t, l = sheet(r, t, r.randint(0, 6)) if r.random() < .7 else (t, [])
        log += l
        f.write_text(t, encoding="utf-8")
    (d / (stem + ".kicad_pro")).write_text(project(r, src.with_suffix(".kicad_pro").read_text(encoding="utf-8", errors="replace")))
    ask = ["--variant", r.choice(["V1", "V1", "v1", "v two", "V TWO", "{slash}x", "< default >", "Nope", ""])] if A.variants else []
    log += ask
    got = []
    for name, exe in (("k", KICAD), ("o", A.ours)):
        out = d / (name + ".json")
        got.append(fresh_output([exe, "pcb", "drc", "--schematic-parity", "--severity-all", "--format", "json",
                                 *ask, "-o", str(out), str(d / src.name)], out, rows))
    err = " | ".join(g[1] for g in got)
    if all(g[0] is not None for g in got) and got[0][0] != got[1][0]:
        # Like pcb drc, export the whole netlist and select the variant when reading it.
        nets = []
        for name, exe in (("k", KICAD), ("o", A.ours)):
            out = d / (name + ".net")
            data, detail = fresh_output([exe, "sch", "export", "netlist", "-o", str(out),
                                         str(d / (stem + ".kicad_sch"))], out,
                                        lambda path: plain(path.read_text(), ask[-1] if ask else ""))
            if data is None:
                err = f"netlist diagnostic unavailable ({name}): {detail}"
                break
            nets.append(data)
        if len(nets) == 2 and nets[0] != nets[1]:
            err = nets
    if not A.keep:
        shutil.rmtree(d, ignore_errors=True)
    return n, log, got[0][0], got[1][0], err


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("ours")
    ap.add_argument("corpus", nargs="+")
    for k, v in (("seed", 1), ("cases", 200), ("most", 400_000), ("jobs", 4), ("show", 3), ("only", -1)):
        ap.add_argument("--" + k, type=int, default=v)
    ap.add_argument("--keep")
    ap.add_argument("--variants", action="store_true")
    A = ap.parse_args()
    KICAD = os.environ.get("KICAD_CLI", "kicad-cli")
    all_ = [p for c in A.corpus for p in sorted(Path(c).rglob("*.kicad_pcb"))
            if p.is_file() and 200 < p.stat().st_size < A.most and p.with_suffix(".kicad_sch").exists() and p.with_suffix(".kicad_pro").exists()]
    ALL = set()
    for c in A.corpus:
        for p in Path(c).rglob("*.kicad_pro"):
            ALL |= set(re.findall(r'"(\w+)": *"(?:error|warning|ignore)"', p.read_text(errors="replace")))
    IDS = set()
    for p in all_:
        IDS |= set(re.findall(r"[0-9a-f]{8}-[0-9a-f-]{27}", p.read_text(errors="replace")))
    ROOT = tempfile.mkdtemp(prefix="parity")
    same = bad = both = alone = other = 0
    diff, seen, why = Counter(), Counter(), Counter()
    with ThreadPoolExecutor(A.jobs) as ex:
        for n, log, k, o, err in ex.map(run, [(i, all_[i % len(all_)]) for i in (range(A.cases) if A.only < 0 else [A.only])]):
            if k is None and o is None:
                both += 1
                continue
            if k is None or o is None:
                alone += 1
                why["no answer from " + ("KiCad" if k is None else "ours")] += 1
                if seen["alone"] < A.show * 3:
                    seen["alone"] += 1
                    print(n, log[0], "only", "ours" if k is None else "KiCad", "answers:", err.replace("\n", " "))
                continue
            case = log[0] + (f" --variant {log[-1]!r}" if A.variants else "")
            miss, more = k - o, o - k
            same += sum((k & o).values())
            for q_ in [x for x in k & o]:
                why["same " + q_[0]] += (k & o)[q_]
            bad += bool(miss or more)
            if isinstance(err, list):
                other += 1
                if seen["net"] < A.show * 4:
                    seen["net"] += 1
                    print(n, case, "netlist", " / ".join("%s %s" % (x[0], x[2:]) for x in difflib.ndiff(*err) if x[0] in "+-")[:300])
            elif err.startswith("netlist diagnostic unavailable"):
                why["netlist diagnostic unavailable"] += 1
                if why["netlist diagnostic unavailable"] <= A.show:
                    print(n, case, err)
            for w, l in (("kicad", miss), ("ours", more)):
                for x, c in l.items():
                    diff[x[0], w] += c
                    seen[x[0], w] += 1
                    if seen[x[0], w] <= A.show:
                        print(n, case, w, *x[:3], x[3], x[4])
    shutil.rmtree(ROOT, ignore_errors=True)
    print(A.cases if A.only < 0 else 1, "cases on", len(all_), "projects:", same, "findings the same;", bad, "cases differ;", other, "of those also differ in netlist inputs;", both, "read by neither;", alone, "by one")
    print("  different:", dict(diff))
    print("  " + ", ".join("%s %d" % x for x in sorted(why.items())))
    sys.exit(bool(bad or alone))
