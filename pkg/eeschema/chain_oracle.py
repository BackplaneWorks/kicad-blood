#!/usr/bin/env python3
"""Net chains in random schematics: ERC and the net classes of our kicad_cli against those of kicad-cli.

usage: chain_oracle.py KICAD_CLI OURS [SCHEMATICS] [SEED]      env: DUMP=folder keeps the files, SHOW=lines shown
Two sheets hold a lattice of nets joined by parts with two pins, some with a bend or a setting of their own, with pins of
every kind and power symbols on the nets. The root file saves chains whose ends, class and nets may or may not fit."""
import json, os, random, re, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
K, O = sys.argv[1:3]
N, SEED = (int(x) for x in (sys.argv[3:5] + ["40", "1"][len(sys.argv[3:5]):]))
ROOT = os.environ.get("DUMP") or tempfile.mkdtemp()
FONT = "(effects (font (size 1.27 1.27)))"
KINDS = ["input", "output", "bidirectional", "passive", "power_in", "power_out", "tri_state"]


def prop(n, t): return "(property %s %s (at 0 0 0) %s)" % (json.dumps(n), json.dumps(t), FONT)


def library():
    pin = lambda x, a, n, t="passive": '(pin %s line (at %s 0 %d) (length 2.54) (name "~" %s) (number "%s" %s))' % (t, x, a, FONT, n, FONT)
    base = lambda n, ref, extra="": '(symbol "t:%s" %s (exclude_from_sim no) (in_bom yes) (on_board yes) %s %s %s %s %s' % (n, extra, prop("Reference", ref), prop("Value", n), prop("Footprint", ""), prop("Datasheet", ""), prop("Description", ""))
    out = base("R", "R") + '(symbol "R_1_1" %s %s))' % (pin(-5.08, 0, "1"), pin(5.08, 180, "2"))
    for k in KINDS: out += base("U" + k, "U") + '(symbol "U%s_1_1" %s))' % (k, pin(0, 0, "1", k))
    return "(lib_symbols %s%s)" % (out, base("PWR", "#PWR", "(power global)") + '(symbol "PWR_1_1" %s))' % pin(0, 0, "1", "power_in"))


def sheet(r, count, path, parts):
    new = lambda: '(uuid "%s")' % uuid.UUID(int=r.getrandbits(128), version=4)
    out = []
    wire = lambda a, b, c, d: out.append("(wire (pts (xy %s %s) (xy %s %s)) (stroke (width 0) (type default)) %s)" % (round(a, 2), round(b, 2), round(c, 2), round(d, 2), new()))

    def symbol(kind, x, y, angle=0, more="", value=None):
        what = "U" if kind[0] == "U" else kind
        count[what] = count.get(what, 0) + 1
        ref = "#PWR%d" % count[what] if kind == "PWR" else "%s%d" % (what, count[what])
        if what != "PWR" and r.random() < .02: ref = what + "1"
        pins = "".join('(pin "%d" %s)' % (n, new()) for n in ([1, 2] if kind == "R" else [1]))
        asks = "".join(prop("C%d" % n, "${NET_CLASS(%d)}|${NET_NAME(%d)}" % (n, n)) for n in ([1, 2] if kind == "R" else [1]))
        out.append('(symbol (lib_id "t:%s") (at %s %s %d) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) %s %s %s %s %s %s %s (instances (project "a" (path "%s" (reference "%s") (unit 1)))))' % (
            kind, round(x, 2), round(y, 2), angle, more, new(), prop("Reference", ref), prop("Value", value or kind), prop("Footprint", ""), asks, pins, path, ref))
        parts.append((ref, 1 if kind != "R" else r.randint(1, 2)))

    cols, rows, step = r.randint(2, 5), r.randint(1, 3), 25.4
    at = lambda i, j: (50.8 + i * step, 50.8 + j * step)
    mode = lambda: r.choice([""] * 8 + ["(passthrough block)", "(passthrough force)"])
    used = set()
    for j in range(rows):
        for i in range(cols):
            x, y = at(i, j)
            if i + 1 < cols and r.random() < .8:
                used |= {(i, j), (i + 1, j)}
                if r.random() < .15:      # the right wire leaves at an angle
                    symbol("R", x + 7.62, y, 0, mode()); wire(x, y, x + 2.54, y)
                    wire(x + 12.7, y, x + 12.7, y - 5.08); wire(x + 12.7, y - 5.08, x + step, y - 5.08); wire(x + step, y - 5.08, x + step, y)
                else:
                    symbol("R", x + 12.7, y, r.choice([0, 180]), mode()); wire(x, y, x + 7.62, y); wire(x + 17.78, y, x + step, y)
            if j + 1 < rows and r.random() < .4:
                used |= {(i, j), (i, j + 1)}
                symbol("R", x, y + 12.7, r.choice([90, 270]), mode()); wire(x, y, x, y + 7.62); wire(x, y + 17.78, x, y + step)
    names = ["N1", "N2", "Out", "a_b", "D[0..1]", "x{slash}y"]
    for i, j in sorted(used):
        x, y = at(i, j)
        k = r.random()
        if k < .55: symbol("U" + r.choice(KINDS), x, y)
        elif k < .68: symbol("PWR", x, y, 0, "", r.choice(["VCC", "GND"]))
        if r.random() < .35: out.append("(label %s (at %s %s 0) %s %s)" % (json.dumps(r.choice(names[:4] + names[5:])), x, y, FONT, new()))
        elif r.random() < .1: out.append('(global_label "%s" (shape input) (at %s %s 0) %s %s)' % (r.choice(["G", "N1"]), x, y, FONT, new()))
    return "\n".join(out)


def make(k):
    r = random.Random(SEED * 100003 + k)
    d = os.path.join(ROOT, "%d_%d" % (SEED, k)); os.makedirs(d, exist_ok=True)
    root, sub, child = (str(uuid.UUID(int=r.getrandbits(128), version=4)) for _ in range(3))
    count, parts = {}, []
    head = lambda i: '(kicad_sch (version 20260306) (generator "eeschema") (uuid "%s") (paper "A2") %s\n' % (i, library())
    a = sheet(r, count, "/" + root, parts)
    b = sheet(r, count, "/%s/%s" % (root, sub), parts)
    a += '(sheet (at 304.8 50.8) (size 20 10) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "%s") %s %s (instances (project "a" (path "/%s" (page "2")))))' % (sub, prop("Sheetname", "Sub"), prop("Sheetfile", "b.kicad_sch"), root)
    nets = ["/N1", "/N2", "/Sub/N1", "/Out", "GND", "Net-(U1-~)", "Net-(R1-~-Pad1)", "Net-(R2-~-Pad2)", "Net-(U2-~)", "gone", "G"]

    def chains():
        out = ""
        for n in range(r.randint(1, 5)):
            near = r.randrange(max(1, len(parts) - 1)) if parts else 0
            ends = [parts[near], parts[min(len(parts) - 1, near + r.randint(1, 4))]] if parts else [("R1", 1), ("R9", 1)]
            out += '(net_chain "%s" ' % r.choice(["C%d" % n] * 6 + ["A B", "C0"])
            if r.random() < .95: out += '(from "%s" "%s") (to "%s" "%s") ' % (*ends[0], *ends[1])
            if r.random() < .8: out += '(net_class "%s") ' % r.choice(["Fast", "HV", "None", "Default"])
            if r.random() < .8: out += "(nets %s)" % " ".join('"%s"' % x for x in r.sample(nets, r.randint(1, 4)))
            out += ")\n"
        return out
    open(d + "/a.kicad_sch", "w").write(head(root) + a + chains() + '(sheet_instances (path "/" (page "1"))))')
    open(d + "/b.kicad_sch", "w").write(head(child) + b + (chains() if r.random() < .3 else "") + ")")
    cls = lambda n, p: {"name": n, "priority": p, "clearance": .2, "track_width": .2, "via_diameter": .6, "via_drill": .3}
    json.dump({"meta": {"filename": "a.kicad_pro", "version": 3}, "net_settings": {"classes": [cls("Default", 2147483647), cls("Fast", 0), cls("HV", 1)], "netclass_patterns": [{"netclass": "HV", "pattern": "/Out"}], "meta": {"version": 4}}}, open(d + "/a.kicad_pro", "w"))
    said = []
    for tool, tag in ((K, "k"), (O, "o")):
        erc, xml, rows = d + "/%s.json" % tag, d + "/%s.xml" % tag, []
        a1 = subprocess.run([tool, "sch", "erc", "--severity-all", "--format", "json", "-o", erc, d + "/a.kicad_sch"], capture_output=True, text=True, timeout=60)
        a2 = subprocess.run([tool, "sch", "export", "netlist", "--format", "kicadxml", "-o", xml, d + "/a.kicad_sch"], capture_output=True, text=True, timeout=60)
        if not os.path.exists(erc) or not os.path.exists(xml): return k, [], ["%d %s gave no answer: %s" % (k, tag, (a1.stderr + a2.stderr)[-200:])], 0
        chained = 0
        for s in json.load(open(erc))["sheets"]:
            for v in s["violations"]:
                if v["type"] not in ("pin_to_pin", "pin_not_driven", "power_pin_not_driven"): continue
                chained += "net chain" in v["description"]
                rows.append("erc %s %s %s" % (s["path"], v["description"], sorted((i["description"], float(i["pos"]["x"]), float(i["pos"]["y"])) for i in v["items"])))
        for m in re.finditer(r'<comp ref="([^"]*)">(.*?)</comp>', open(xml).read(), re.S):
            for f in re.finditer(r'<field name="(C\d)">(.*?)</field>', m[2]): rows.append("class %s %s %s" % (m[1], f[1], f[2].replace("{slash}", "/")))
        said.append((sorted(rows), chained))
    x, y = list(said[0][0]), list(said[1][0])
    for v in list(x):
        if v in y: x.remove(v); y.remove(v)
    return k, said[0][0], ["%d kicad %s" % (k, v) for v in x] + ["%d ours  %s" % (k, v) for v in y], said[0][1]


rows, bad, boards, chained = 0, [], 0, 0
with ThreadPoolExecutor(2) as pool:
    for k, want, off, n in pool.map(make, range(N)):
        rows += len(want); bad += off; boards += bool(off); chained += n
for l in bad[:int(os.environ.get("SHOW", 30))]: print(l[:330])
print("%d schematics, %d answers of KiCad's (%d findings through a chain): %d lines differ in %d schematics" % (N, rows, chained, len(bad), boards))
