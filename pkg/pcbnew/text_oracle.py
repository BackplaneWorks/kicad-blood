"""Compare how texts on a board are read, with variables, escapes and expressions in them, with KiCad's.

Every text stands alone in a cell with a copper track beside it. The clearance both programs report between the two tells how
far the text reaches, and so what it says; unresolved variables and notes (`${DRC_ERROR ...}`) are compared as well.

usage: text_oracle.py KICAD_CLI_NEXT [--seed N] [--boards N] [--jobs N] [--keep DIR] [--show N]
       ($KICAD_CLI is KiCad's)"""
import argparse, json, os, random, resource, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_oracle import q, words

CELL, SIDE = 90, 7
NOTES = ["${DRC_ERROR no}", "a${DRC_WARNING  b c}d", "\\\\${DRC_ERROR x}", "${DRC_WARNING}", "${ERC_ERROR e}", "${DRC_ERROR a}${DRC_ERROR b}", "${FILENAME}", "${KIPRJMOD}"]

MARKS = ["~{", "_{", "^{", "}", "{", "{x}", "{a1}", "{1}", "a", "RST", " ", "b c", "http://", "https://x.y", "~", "\t", "\n", "${SHORT_NET_NAME(1)}", "${REFERENCE}", "µ"]


def uid(*n):
    return "%08x-1111-4222-8333-%012x" % (n[0], n[1] if len(n) > 1 else 0)


def make(seed, marks=0):
    r = random.Random(seed)
    out, says = [], {}
    for n in range(SIDE * SIDE):
        x, y = 20 + n % SIDE * CELL, 20 + n // SIDE * CELL
        t = r.choice(NOTES) if r.random() < .12 else words(r)
        if r.random() < marks:
            t = "".join(r.choice(MARKS) for _ in range(r.randint(2, 9)))
        kind = r.choice("text text box field field user cell dim".split())
        if kind == "cell" and r.random() < .5:
            t = r.choice(["${ROW}", "${COL}", "${ADDR}", "@{${ROW}*2}", "${ROW}${VALUE}"]) + t
        i = uid(n + 1, 1)
        eff = '(effects (font (size 1 1) (thickness 0.15)) (justify left))'
        says[i] = kind + " " + t
        if kind == "text":
            out.append('(gr_text %s (at %d %d) (layer "F.Cu") (uuid "%s") %s)' % (q(t), x, y, i, eff))
        elif kind == "box":
            out.append('(gr_text_box %s (start %d %d) (end %d %d) (margins 1 1 1 1) (layer "F.Cu") (uuid "%s") %s (border no))'
                       % (q(t), x, y, x + r.choice([8, 20, 40]), y + 5, i, eff))
        elif kind == "dim":
            out.append('(dimension (type orthogonal) (layer "F.Cu") (uuid "%s") (pts (xy %d %d) (xy %d %d)) (height 5) (orientation 0) '
                       '(format (prefix %s) (suffix "") (units 3) (units_format 0) (precision 4)%s) '
                       '(style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58) (extension_offset 0.5) (keep_text_aligned yes)) '
                       '(gr_text "x" (at %d %d) (layer "F.Cu") (uuid "%s") (effects (font (size 1 1) (thickness 0.15)))))'
                       % (i, x, y, x + 10, y, q(t if r.random() < .5 else ""), ' (override_value %s)' % q(t) if r.random() < .5 else "", x + 5, y + 4, i))
        elif kind == "cell":
            out.append('(table (column_count 1) (uuid "%s") (layer "F.Cu") (border (external no) (header no)) (separators (rows no) (cols no)) (column_widths 40) (row_heights 6) '
                       '(cells (table_cell %s (start %d %d) (end %d %d) (margins 1 1 1 1) (span 1 1) (layer "F.Cu") (uuid "%s") %s)))' % (uid(n + 1, 7), q(t), x, y, x + 40, y + 6, i, eff))
        else:
            flags = " ".join(r.sample("exclude_from_bom exclude_from_sim exclude_from_pos_files dnp".split(), r.randint(0, 2)))
            value = words(r) if kind == "user" else t
            fields = '(property "Value" %s (at 0 0 0) (layer %s) (uuid "%s") %s)' % (q(value), '"F.Cu"' if kind == "field" else '"F.Fab"', i if kind == "field" else uid(n + 1, 2), eff)
            fields += '(property "Extra" %s (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") %s)' % (q(words(r)), uid(n + 1, 3), eff)
            fields += '(property "Datasheet" %s (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "%s") %s)' % (q(words(r)), uid(n + 1, 4), eff)
            if kind == "user":
                fields += '(fp_text user %s (at 0 0 0) (layer "F.Cu") (uuid "%s") %s)' % (q(t), i, eff)
            out.append('(footprint "Lib:R_%d" (layer "F.Cu") (uuid "%s") (at %d %d) (property "Reference" "R%d" (at 0 0 0) (layer "F.Fab") (uuid "%s") %s) %s (attr smd %s) '
                       '(pad "1" smd rect (at -5 0) (size 1 1) (layers "F.Mask") (net "/a{slash}b/N%d") (pinfunction "P{slash}Q") (uuid "%s")) '
                       '(pad "1" smd rect (at -5 0) (size 0.5 0.5) (layers "F.Cu") (net "/a{slash}b/N%d") (pinfunction "P{slash}Q") (uuid "%s")))'
                       % (n, uid(n + 1, 5), x, y, n + 1, uid(n + 1, 6), eff, fields, flags, n, uid(n + 1, 8), n, uid(n + 1, 9)))
        out.append('(segment (start %d %d) (end %d %d) (width 0.2) (layer "F.Cu") (net "T%d") (uuid "%s"))' % (x + 42, y - 20, x + 42, y + 20, n, uid(n + 1, 10)))
    title = '(title_block (title %s) (rev "r1") (comment 1 "${TV}"))' % q(words(r)) if r.random() < .7 else ""
    text = ('(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A0") %s (layers (0 "F.Cu" signal "Top") (2 "B.Cu" signal) (25 "Edge.Cuts" user) (35 "F.Fab" user)) '
            '(property "TV2" "board") (property "ONLY" "o{slash}n")\n%s)' % (title, "\n".join(out)))
    pro = {"board": {"design_settings": {"rule_severities": {k: "ignore" for k in "copper_edge_clearance invalid_outline courtyards_overlap missing_courtyard track_dangling lib_footprint_issues lib_footprint_mismatch text_thickness text_height isolated_copper silk_over_copper silk_overlap shorting_items unconnected_items footprint_type_mismatch padstack net_conflict".split()}}},
           "text_variables": {"TV": r.choice(["tv", "", "10k", "${TV2}", "a{slash}b", "@{1+2"]), "TV2": r.choice(["${TV}", "v", "${VALUE}"])}}
    rule = "(version 1)\n(rule far (constraint clearance (min 41mm)) (condition \"A.Type == 'Track'\"))"
    return text, json.dumps(pro), rule, says


def limit():
    resource.setrlimit(resource.RLIMIT_DATA, (2_000_000_000, 2_000_000_000))


def run(n):
    d = Path(A.keep or ROOT) / ("%d_%d" % (A.seed, n))
    d.mkdir(parents=True, exist_ok=True)
    text, pro, rule, says = make(A.seed * 100003 + n, A.marks / 100)
    for end, body in ((".kicad_pcb", text), (".kicad_pro", pro), (".kicad_dru", rule)):
        (d / ("x" + end)).write_text(body, encoding="utf-8")
    got = []
    for name, exe in (("k", KICAD), ("o", A.ours)):
        out = d / (name + ".json")
        try:
            p = subprocess.run([exe, "pcb", "drc", "--severity-all", "--format", "json", "-o", str(out), str(d / "x.kicad_pcb")], capture_output=True, text=True, timeout=40, preexec_fn=limit)
        except subprocess.TimeoutExpired:
            return n, says, None, None, name + ": no answer in 40 s"
        if not out.exists():
            return n, says, None, None, name + ": " + (p.stdout + p.stderr)[-300:]
        got.append(Counter((v["type"], v["description"], tuple(sorted((i["uuid"], i["description"]) for i in v["items"]))) for v in json.load(open(out))["violations"]))
    if not A.keep:
        shutil.rmtree(d, ignore_errors=True)
    return n, says, *got, ""


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("ours")
    for k, v in (("seed", 1), ("boards", 20), ("jobs", 4), ("show", 20), ("marks", 0)):
        ap.add_argument("--" + k, type=int, default=v)
    ap.add_argument("--keep")
    A = ap.parse_args()
    KICAD = os.environ.get("KICAD_CLI", "kicad-cli")
    ROOT = tempfile.mkdtemp(prefix="texts")
    same = bad = 0
    kinds = Counter()
    with ThreadPoolExecutor(A.jobs) as ex:
        for n, says, k, o, err in ex.map(run, range(A.boards)):
            if k is None:
                print(n, err)
                bad += 1
                continue
            for t in says:
                a, z = (Counter({x: c for x, c in g.items() if any(i[0] == t for i in x[2])}) for g in (k, o))
                same += sum(a.values()) if a == z else 0
                if a != z:
                    bad += 1
                    if bad <= A.show:
                        print(n, repr(says[t]), "\n    KiCad", sorted((a - z).items()), "\n    ours ", sorted((z - a).items()))
            for x in k:
                kinds[x[0]] += 1
    shutil.rmtree(ROOT, ignore_errors=True)
    print(A.boards, "boards:", same, "findings the same,", bad, "texts differ;", dict(kinds))
    sys.exit(bool(bad))
