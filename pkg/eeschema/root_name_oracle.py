#!/usr/bin/env python3
"""root_name_oracle.py KICAD_CLI OURS: what the root sheet is called with different project files, in netlists, tables,
plots and ERC, against kicad-cli. Prints each difference and a count."""
import csv, json, os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

KICAD, OURS = sys.argv[1:3]
ROOT, SUB = "00000000-0000-4000-8000-000000000001", "00000000-0000-4000-8000-000000000002"
NIL = "00000000-0000-0000-0000-000000000000"
WORDS = "SHEETNAME SHEETFILE SHEETPATH FILENAME FILEPATH PROJECTNAME # ##".split()


def symbol(n, path, ref):
    fields = "".join('(property "F%d" "[${%s}]" (at 40 %d 0) (effects (font (size 1.27 1.27))))' % (i, w, 40 + 3 * i) for i, w in enumerate(WORDS))
    return f'''(symbol (lib_id "a:R") (at 25.4 25.4 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "00000000-0000-4000-8000-0000000001{n:02}")
 (property "Reference" "{ref}" (at 30 30 0) (effects (font (size 1.27 1.27)))) (property "Value" "v" (at 30 33 0) (effects (font (size 1.27 1.27))))
 {fields} (pin "1" (uuid "00000000-0000-4000-8000-0000000002{n:02}"))
 (instances (project "a" (path "{path}" (reference "{ref}") (unit 1)))))'''


def sheet(uuid, body):
    texts = "".join('(text "%s=${%s}" (exclude_from_sim no) (at 100 %d 0) (effects (font (size 1.27 1.27))) (uuid "00000000-0000-4000-8000-0000000003%02d"))' % (w, w, 20 + 5 * i, i) for i, w in enumerate(WORDS))
    return f'''(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.99") (uuid "{uuid}") (paper "A4")
 (lib_symbols (symbol "a:R" (exclude_from_sim no) (in_bom yes) (on_board yes) (property "Reference" "R" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property "Value" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))))
 {texts} {body})'''


def top(name, file, uuid=ROOT): return {"name": name, "filename": file, "uuid": uuid}


META = {"meta": {"filename": "a.kicad_pro", "version": 3}}
CASES = {
    "none": None, "empty": {}, "text": "", "bad": "{", "meta": META, "nometa_sheets": {"sheets": [[ROOT, "Old"]]},
    "old": {**META, "sheets": [[ROOT, "Old"], [SUB, "Sub"]]},
    "named": {**META, "schematic": {"top_level_sheets": [top("My {slash} name", "a.kicad_sch")]}},
    "slash": {**META, "schematic": {"top_level_sheets": [top("My/name", "a.kicad_sch")]}},
    "nil": {**META, "schematic": {"top_level_sheets": [top("Nil", "a.kicad_sch", NIL)]}},
    "noname": {**META, "schematic": {"top_level_sheets": [top("", "a.kicad_sch")]}},
    "nometa": {"schematic": {"top_level_sheets": [top("Bare", "a.kicad_sch")]}},
    "gone": {**META, "schematic": {"top_level_sheets": [top("Gone", "gone.kicad_sch")]}},
    "other": {**META, "schematic": {"top_level_sheets": [top("Other", "other.kicad_sch")]}},
    "dot": {**META, "schematic": {"top_level_sheets": [top("Dot", "./a.kicad_sch")]}},
    "two": {**META, "schematic": {"top_level_sheets": [top("First", "a.kicad_sch"), top("Second", "other.kicad_sch", "00000000-0000-4000-8000-000000000004")]}},
    "two_nameless": {**META, "schematic": {"top_level_sheets": [top("", "a.kicad_sch"), top("Second", "other.kicad_sch", "00000000-0000-4000-8000-000000000004")]}},
    "emptylist": {**META, "schematic": {"top_level_sheets": []}},
}


def make(folder, pro):
    os.makedirs(folder)
    child = f'''(sheet (at 60 60) (size 20 10) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "{SUB}")
 (property "Sheetname" "Sub" (at 60 59 0) (effects (font (size 1.27 1.27)))) (property "Sheetfile" "sub/b.kicad_sch" (at 60 71 0) (effects (font (size 1.27 1.27)))) (instances (project "a" (path "/{ROOT}" (page "2")))))'''
    os.makedirs(folder + "/sub")
    for name, uuid, body in (("a", ROOT, symbol(1, "/" + ROOT, "R1") + child + '(sheet_instances (path "/" (page "1")))'), ("sub/b", "00000000-0000-4000-8000-000000000003", symbol(2, f"/{ROOT}/{SUB}", "R2")), ("other", "00000000-0000-4000-8000-000000000004", "")):
        open(f"{folder}/{name}.kicad_sch", "w").write(sheet(uuid, body))
    if pro is not None: open(folder + "/a.kicad_pro", "w").write(pro if isinstance(pro, str) else json.dumps(pro))


def out(cli, folder, way, here):
    dest = tempfile.mkdtemp(dir=here)
    file = dest + "/o"
    args = {"kicadsexpr": ["export", "netlist", "-o", file], "kicadxml": ["export", "netlist", "--format", "kicadxml", "-o", file], "allegro": ["export", "netlist", "--format", "allegro", "-o", file], "spicemodel": ["export", "netlist", "--format", "spicemodel", "-o", file],
            "bom": ["export", "bom", "--fields", "Reference," + ",".join("F%d" % i for i in range(len(WORDS))) + "," + ",".join("${%s}" % w for w in WORDS), "-o", file],
            "svg": ["export", "svg", "-o", dest], "erc": ["erc", "--format", "json", "--severity-all", "-o", file]}[way]
    run = subprocess.run([cli, "sch", *args, folder + "/a.kicad_sch"], capture_output=True, text=True, cwd=folder + "/sub", env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}, timeout=100)
    if way == "svg":
        # The words come out as strokes, so compare the drawing without its header.
        text = "".join(f"== {f}\n" + open(os.path.join(dest, f)).read() for f in sorted(os.listdir(dest)))
    else: text = open(file).read() if os.path.exists(file) else ""
    text = re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[^\s\"<)]*|<title>.*?</title>", "", text, flags=re.S)
    if way == "erc" and text:
        text = "\n".join(sorted(f"{s['path']} {v['type']} {v['description']} " + " | ".join(sorted(i["description"] for i in v["items"])) for s in json.loads(text)["sheets"] for v in s["violations"]))
    return text or f"nothing ({run.returncode}) {run.stderr[-200:] if cli == OURS else ''}"


def main():
    same = bad = 0
    with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as here:
        for name, pro in CASES.items(): make(f"{here}/{name}", pro)
        jobs = [(c, w) for c in CASES for w in ("kicadsexpr", "kicadxml", "allegro", "spicemodel", "bom", "svg", "erc")]
        with ThreadPoolExecutor(6) as pool:
            for (c, w), (a, b) in zip(jobs, pool.map(lambda j: [out(cli, f"{here}/{j[0]}", j[1], here) for cli in (KICAD, OURS)], jobs)):
                if a == b: same += 1; continue
                bad += 1
                x = [(p, q) for p, q in zip(a.splitlines(), b.splitlines()) if p != q]
                print(f"DIFF {c} {w}: {len(x)} lines, {len(a.splitlines())}/{len(b.splitlines())}")
                for p, q in x[:4]: print("   K", p.strip()[:170]); print("   O", q.strip()[:170])
    print(f"root names: {same} same, {bad} differ")
    return 1 if bad else 0


if __name__ == "__main__": sys.exit(main())
