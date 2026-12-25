#!/usr/bin/env python3
"""Run whole jobsets through KiCad and the native CLI and compare the exit code and every file they leave.

usage: jobset_runs.py CLI [--only WORD] [-v]
KICAD_CLI names KiCad's kicad-cli. The cases are about what runs, in what order, what a path means and what
is delivered; jobset_settings.py is about the settings of each job. A case ends as SAME, BRIDGE (the native
CLI leaves it to KiCad) KNOWN (it differs on purpose, see KNOWN below) or DIFF, which fails the run.
"""
import json, os, re, shutil, subprocess, sys, tempfile, zipfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
KICAD = os.environ.get("KICAD_CLI", os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
TMP = os.environ.get("BP_TMP", os.path.expanduser("~/.cache/bp-tmp"))
PROJECT = os.path.join(HERE, "../../examples/multiboard_sample/carrier")

def job(kind, id="j1", **settings): return {"id": id, "type": kind, "description": "", "settings": settings}
def dest(path="OUT/", id="o1", type="folder", **more): return {"id": id, "type": type, "description": more.pop("description", ""), "only": more.pop("only", []), "settings": {"output_path": path, **more}}
def one(j, *flags, out=None): return ([j], [out or dest()], list(flags))
def net(id="j1", **s): return job("sch_export_netlist", id, **s)
def copy(id="j1", **s): return job("special_copyfiles", id, **s)
def sh(command, id="j1", **s): return job("special_execute", id, command=command, **s)

CASES = {
    "one": one(net()), "no jobs": ([], [dest()], []), "no outputs": ([net()], [], []),
    "unknown job": one(job("special_from_the_future")), "unknown job first": ([job("nothing"), sh("touch ran", "j2")], [dest()], []),
    "unknown job, stop": ([job("nothing"), sh("touch ran", "j2")], [dest()], ["--stop-on-error"]),
    "hpgl board": one(job("pcb_export_hpgl", layers=["F.Cu"])), "hpgl sheet": one(job("sch_export_plot_hpgl", format="hpgl")),
    "hpgl then another": ([job("pcb_export_hpgl", layers=["F.Cu"]), sh("touch ran", "j2")], [dest()], []),
    "job without settings": ([{"id": "j1", "type": "sch_export_netlist"}], [dest()], []), "job without id": ([{"type": "sch_export_netlist", "settings": {}}], [dest()], []),
    "output without settings": ([net()], [{"id": "o1", "type": "folder"}], []), "output without id": ([net()], [{"type": "folder", "settings": {"output_path": "OUT"}}], []),
    "output of another type": one(net(), out=dest(type="ftp")), "output without type": ([net()], [{"id": "o1", "settings": {"output_path": "OUT"}}], []), "archive tar": one(net(), out=dest("a.zip", type="archive", format="tar")),
    "only": ([net("a", output_filename="a"), net("b", output_filename="b")], [dest(only=["b"])], []), "only nothing known": ([net()], [dest(only=["zzz"])], []),
    "only order": ([sh("echo a >> $JOBSET_OUTPUT_WORK_PATH/log", "a", record_output=False), sh("echo b >> $JOBSET_OUTPUT_WORK_PATH/log", "b", record_output=False)], [dest(only=["b", "a", "b"])], []),
    "jobs with one id": ([net("a", output_filename="1"), net("a", output_filename="2")], [dest(only=["a"])], []),
    "two outputs": ([net()], [dest("A"), dest("B.zip", "o2", "archive")], []),
    "chosen by id": ([net()], [dest("A"), dest("B", "o2")], ["--output", "o2"]), "chosen by name": ([net()], [dest("A"), dest("B", "o2", description="Fab")], ["--output", "Fab"]),
    "chosen unknown": ([net()], [dest("A")], ["--output", "nope"]), "chosen twice": ([net()], [dest("A", description="F"), dest("B", "o2", description="F")], ["--output", "F"]),
    "chosen only looks there": ([net("a"), job("pcb_nothing", "b")], [dest("A", only=["b"]), dest("B", "o2", only=["a"])], ["--output", "o2"]),
    "failure keeps others": ([net("a"), sh("exit 3", "b")], [dest("A", only=["b"]), dest("B", "o2", only=["a"])], []),
    "failure stops": ([net("a"), sh("exit 3", "b")], [dest("A", only=["b"]), dest("B", "o2", only=["a"])], ["--stop-on-error"]),
    "violations": one(job("pcb_drc", severity=52)), "violations, archive": one(job("pcb_drc"), out=dest("a.zip", type="archive")),
    "violations, stop": ([job("sch_erc", "a"), job("pcb_drc", "b"), net("c")], [dest()], ["--stop-on-error"]),
    "failed archive": one(sh("exit 1"), out=dest("a.zip", type="archive")),
    "no severity": one(job("pcb_drc", severity=0)), "unknown severity": one(job("sch_erc", severity=1)),
    "empty layers": ([job("pcb_export_pdf", layers=[]), sh("touch ran", "j2")], [dest()], []),
}
for n, p in {"env": "$ENV/x", "env2": "$(JSVAR)/x", "env3": "${JSVAR}/x", "unknown": "${NOPE}/x", "unknown2": "$(NOPE)/x", "text var": "${MYVAR}/x", "project": "${PROJECTNAME}/x", "prj dir": "${KIPRJMOD}/P/x", "up": "../U/x", "inner up": "a/../b/x",
             "absolute": "@TMP@/ABS/x", "colon": "a:b", "title": "${TITLE}-${REVISION}/x", "percent": "%JSVAR%/x", "spaces": "a b/c d", "backslash": "a\\b", "folder": "a/", "dot": "./a", "nested": "${OUTER}/x", "escape": "\\${JSVAR}/x", "date": "${CURRENT_DATE}/x", "sum": "@{1+1}/x", "home": "~/x"}.items():
    CASES["output path " + n] = one(net(), out=dest(p))
    CASES["archive path " + n] = one(net(), out=dest(p, type="archive"))
    CASES["file name " + n] = one(net(output_filename=p))
    CASES["board file name " + n] = one(job("pcb_export_ipcd356", output_filename=p))
    CASES["folder name " + n] = one(job("pcb_export_drill", output_dir=p))
    CASES["report name " + n] = one(job("pcb_export_drill", generate_report=True, report_filename=p))
    CASES["copy to " + n] = one(copy(source="notes.txt", dest=p))
    CASES["log name " + n] = one(sh("echo hi; echo no >&2", output_filename=p))
    CASES["zip name " + n] = one(job("special_archive", output_filename=p))
for n, p in {"nothing": "", "missing": "gone.txt", "missing folder": "gone/*", "folder": "docs", "folder slash": "docs/", "stars": "docs/*", "some": "docs/*.txt", "none": "docs/*.pdf", "marks": "docs/?.txt", "absolute": "@WORK@/notes.txt", "var": "${KIPRJMOD}/notes.txt", "project": "${PROJECTNAME}.kicad_pro",
             "env": "${JSNOTES}.txt", "text var": "${MYVAR}.txt", "up": "../outside.txt", "unknown": "${NOPE}/notes.txt", "hidden": "docs/.*", "case": "docs/*.TXT"}.items():
    CASES["copy " + n] = one(copy(source=p))
    CASES["copy, must copy " + n] = one(copy(source=p, zero_copies_error=True))
CASES.update({
    "copy keeps": one(copy(source="notes.txt", overwrite=False), out=dest("have")), "copy replaces": one(copy(source="notes.txt"), out=dest("have")), "copy keeps folder": one(copy(source="docs", dest="in", overwrite=False), out=dest("have")),
    "copy twice, keep": ([copy("a", source="notes.txt"), copy("b", source="docs/../notes.txt", overwrite=False)], [dest()], []), "copy keeps new": one(copy(source="docs/*", overwrite=False)), "copy keeps in zip": one(copy(source="docs", overwrite=False), out=dest("a.zip", type="archive")),
    "copy deep": one(copy(source="docs", dest="x/y/z")), "copy a job's own": ([net(output_filename="n.net"), copy("b", source="docs/*", dest="d/e")], [dest()], []),
    "archive": one(job("special_archive")), "archive core": one(job("special_archive", include_extra_files=False)), "archive in zip": one(job("special_archive"), out=dest("a.zip", type="archive")),
    "render nothing": one(job("pcb_render")), "render size": one(job("pcb_render", width=80, height=60)), "render bottom": one(job("pcb_render", width=80, height=60, side="bottom")), "render named": one(job("pcb_render", width=80, height=60, output_filename="r.png")),
    "render jpeg": one(job("pcb_render", format="jpeg", width=80, height=60)), "render jpeg named": one(job("pcb_render", format="jpeg", width=80, height=60, output_filename="r.jpg")), "render unknown": one(job("pcb_render", format="tiff", width=80, height=60)),
    "render lights": one(job("pcb_render", width=80, height=60, light_top_intensity=[1, 0, 0], light_side_elevation=30, anti_alias=False)),
})
for n, c in {"plain": "echo hi; pwd", "nothing": "", "fails": "echo a; exit 3", "not there": "no-such-command-here", "error text": "echo a; echo b >&2; echo c", "env": "echo $JSVAR ${JSVAR} $(JSVAR)", "unknown": "echo ${NOPE}x", "shell command": "echo $(echo hi) `echo x`",
             "shell variable": "for i in 1 2; do echo $i; done", "default": "echo ${NOPE:-dflt}", "names": "echo ${PROJECTNAME} ${KIPRJMOD} ${KICAD_PROJECT_PCB} ${KICAD_PROJECT_SCH}", "text var": "echo ${MYVAR}", "folder": "echo x > ${JOBSET_OUTPUT_WORK_PATH}/f; echo y > $JOBSET_OUTPUT_WORK_PATH/g",
             "percent": "echo %JSVAR%", "escape": "echo \\${JSVAR}", "signal": "kill -9 $$", "quotes": "echo 'a  b' \"c\"", "utf8": "echo é; printf '\\377'", "home": "echo ~/x"}.items():
    CASES["run " + n] = one(sh(c))
    CASES["run, any end " + n] = one(sh(c, ignore_exit_code=True))
CASES["run, no log"] = one(sh("echo hi; touch $JOBSET_OUTPUT_WORK_PATH/f", record_output=False))

L = {"layers": ["F.Cu", "Edge.Cuts"]}
for k, more in {"pcb_export_ipcd356": {}, "pcb_export_hyperlynx": {}, "pcb_export_specctra_dsn": {}, "pcb_export_gencad": {}, "pcb_export_idf": {}, "pcb_export_stats": {}, "pcb_export_stackup": {}, "pcb_export_copper_json": {}, "pcb_export_ipc2581": {}, "pcb_export_pos": {},
                "pcb_export_bom": {"fields_ordered": ["Reference"]}, "sch_export_bom": {"fields_ordered": ["Reference"]}, "pcb_drc": {}, "sch_erc": {}, "pcb_export_3d": {"format": "step", "board_only": True}, "pcb_render": {"width": 320, "height": 240}, "sch_export_plot_pdf": {},
                "pcb_export_pdf": {**L, "pdf_gen_mode": "one-page-per-layer-one-file"}, "pcb_export_svg": {**L, "gen_mode": "single"}, "pcb_export_ps": {**L, "gen_mode": "single"}, "pcb_export_dxf": {**L, "gen_mode": "single"}, "pcb_export_png": {**L, "gen_mode": "single"}}.items():
    for n, p in {"folder": "a/", "variable": "${MYVAR}-${REVISION}-${JSVAR}.out"}.items(): CASES[f"each {n} {k}"] = one(job(k, output_filename=p, **more))
for n, p in {"flat": "r.txt", "text var": "${MYVAR}.txt", "env": "$JSVAR.txt", "title": "r${REVISION}.txt", "unknown": "${NOPE}.txt", "absolute": "@TMP@/r.txt"}.items(): CASES["report file " + n] = one(job("pcb_export_drill", generate_report=True, report_filename=p))
CASES["report file in the folder"] = one(job("pcb_export_drill", generate_report=True, report_filename="sub/r.txt", output_dir="sub"))
CASES.update({"copy keeps stars there": one(copy(source="docs/*", dest="docs", overwrite=False), out=dest("have/in")), "copy keeps what is in": one(copy(source="docs/", dest="docs", overwrite=False), out=dest("have/in")),
              "copy keeps folder there": one(copy(source="docs", overwrite=False), out=dest("have/in")), "copy keeps found folder": one(copy(source="doc*", overwrite=False), out=dest("have/in"))})
CASES.update({"copy keeps stars": one(copy(source="docs/*", dest="in", overwrite=False), out=dest("have")), "copy keeps all": one(copy(source="docs/*", overwrite=False), out=dest("have/in/docs")), "copy to a folder of ours": one(copy(source="notes.txt", dest="..")),
    "path from elsewhere": one(net(), out=dest("${NOPE}/x")), "render usual": one(job("pcb_render", width=320, height=240, output_filename="r.png")), "render odd": one(job("pcb_render", width=333, height=247, output_filename="r.png"))})

for k, more in {"pcb_export_ipcd356": {}, "pcb_export_svg": {**L, "gen_mode": "single", "variant": "B"}, "pcb_export_pos": {"variant": "B"}, "sch_export_netlist": {"variant_names": ["B"]}, "sch_export_plot_pdf": {"variant_names": ["B"]},
                "pcb_export_bom": {"fields_ordered": ["Reference"], "variant_names": ["B"]}, "sch_export_bom": {"fields_ordered": ["Reference"], "variant_names": ["B"]}}.items():
    CASES["variant in the name " + k] = one(job(k, output_filename="${VARIANT}.out", **more))
for k in ("pcb_export_bom", "sch_export_bom"):
    CASES["variants in the name " + k] = one(job(k, output_filename="${VARIANT}.out", fields_ordered=["Reference"], variant_names=["B", "A"]))
    CASES["no variant in the name " + k] = one(job(k, output_filename="${VARIANT}.out", fields_ordered=["Reference"]))
CASES.update({"file is broken": ("{", None, []), "file is a list": ("[]", None, []), "file without jobs": ('{"outputs": [{"id": "o1", "type": "folder", "settings": {"output_path": "OUT"}}]}', None, []), "file without outputs": ('{"jobs": []}', None, []),
    "one output is wrong": ([net()], [dest(), {"id": "o2", "type": "folder"}], []), "one job is wrong": ([net(), {"id": "j2", "type": "pcb_drc"}], [dest()], []), "no path": ([net()], [dest("")], []), "no path, then one": ([net()], [dest(""), dest("B", "o2")], []),
    "no jobs in a zip": ([], [dest("a.zip", type="archive")], []), "board is missing": ([job("pcb_drc", output_filename="x"), sh("rm carrier.kicad_pcb", "j2"), job("pcb_drc", "j3")], [dest()], []),
    "command fails as rules do": one(sh("exit 5")), "path has the work folder": one(net(output_filename="${JOBSET_OUTPUT_WORK_PATH}sub/x")), "output path has the work folder": one(net(), out=dest("${JOBSET_OUTPUT_WORK_PATH}/x")),
    "nested folders in a zip": ([net(output_filename="a/b/n.net"), copy("b", source="docs", dest="d")], [dest("a.zip", type="archive")], [])})

# What is meant to differ, and why.
KNOWN = {**{k: "KiCad writes it to the folder for temporary files, where nobody finds it" for k in CASES if re.search(r"^(file|board file|folder|log|zip) name up$", k)}, "copy to a folder of ours": "KiCad copies to the folder for temporary files",
         **{k: "one spelling of a path for every system" for k in CASES if k.endswith("name backslash")}, "each folder pcb_render": "KiCad says it wrote a picture, and did not", "copy to backslash": "one spelling of a path for every system",
         **{k: "KiCad does nothing and says all went well" for k in ("file is broken", "file is a list")}}

def leaves(root, tmp):
    """Every file under a folder with its text, and the members of a ZIP file."""
    got = {}
    def text(name, data):
        if data[:4] == b"\x89PNG": return "PNG %d x %d" % (int.from_bytes(data[16:20], "big"), int.from_bytes(data[20:24], "big"))
        if data[:3] == b"\xff\xd8\xff": return "JPEG"
        t = data.decode("utf8", "backslashreplace").replace(tmp, "TMP")
        if not name.endswith((".txt", ".log", "/f", "/g", "/log", "/x")): return ""
        return re.sub(r"TMP/t[^ /]*/[0-9a-f-]{36}|/tmp/[^ /\n]+(/[0-9a-f-]{36})?", "STAGE", re.sub(r"\d{4}-\d\d-\d\d.*", "DATE", t))
    for d, dirs, names in os.walk(root):
        for n in names + dirs:
            p = os.path.join(d, n); rel = os.path.relpath(p, root)
            if os.path.isdir(p): got[rel + "/"] = ""; continue
            if zipfile.is_zipfile(p):
                with zipfile.ZipFile(p) as z:
                    for m in z.namelist(): got[f"{rel}!{m}"] = text(m, z.read(m)) if not m.endswith((".zip", "/")) else ""
            else: got[rel] = text(rel, open(p, "rb").read())
    return got

def run(cli, case):
    jobs, outs, flags = case
    with tempfile.TemporaryDirectory(dir=TMP) as tmp:
        work = os.path.join(tmp, "w", "p"); shutil.copytree(PROJECT, work)
        for f, t in {"notes.txt": "new", "docs/a.txt": "a", "docs/b.md": "b", "docs/sub/c.txt": "c", "docs/.h": "h", "docs/x.lck": "l", "have/notes.txt": "old", "have/in/docs/a.txt": "old", "../outside.txt": "o"}.items():
            p = os.path.join(work, f); os.makedirs(os.path.dirname(p), exist_ok=True); open(p, "w").write(t)
        pro = os.path.join(work, "carrier.kicad_pro"); d = json.load(open(pro)); d["text_variables"] = {"MYVAR": "mine", "OUTER": "o-${MYVAR}"}; json.dump(d, open(pro, "w"))
        home = os.path.join(tmp, "home"); os.mkdir(home); os.mkdir(os.path.join(tmp, "t"))
        before = leaves(tmp, tmp)
        text = jobs if isinstance(jobs, str) else json.dumps({"meta": {"version": 1}, "jobs": jobs, "outputs": outs}).replace("@TMP@", tmp).replace("@WORK@", work)
        f = os.path.join(tmp, "one.kicad_jobset"); open(f, "w").write(text)
        env = {**os.environ, "JSVAR": "fromenv", "ENV": "e", "JSNOTES": "notes", "HOME": home, "TMPDIR": os.path.join(tmp, "t"), "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": os.path.dirname(os.path.dirname(KICAD))}
        env.pop("BLOOD_KICAD_BRIDGE", None)
        try: r = subprocess.run([cli, "jobset", "run", "-f", f, *flags, pro], cwd=tmp, capture_output=True, timeout=120, stdin=subprocess.DEVNULL, env=env)
        except subprocess.TimeoutExpired: return "none in two minutes", {}, ""
        after = leaves(tmp, tmp)
        # The settings KiCad keeps for a person, its caches and the jobset itself say nothing about a run.
        skip = lambda n: n.startswith(("home/.", "one.")) or n == "t/" or n.endswith((".kicad_prl", "fp-info-cache", ".kicad_pro"))  and "!" not in n and "/p/" in n and "OUT" not in n or n.startswith("t/")
        new = {n: t for n, t in after.items() if before.get(n) != t and not skip(n)}
        return r.returncode, new, (r.stdout + r.stderr).decode(errors="replace").replace(tmp, "TMP")

def compare(cli, name):
    a, b = run(KICAD, CASES[name]), run(cli, CASES[name])
    if "unsupported command or options" in b[2]: return "BRIDGE", f"KiCad: exit {a[0]}, {sorted(a[1])[:4]}", a, b
    if a[:2] == b[:2]: return "SAME", "", a, b
    why = [] if a[0] == b[0] else [f"exit {a[0]} != {b[0]}"]
    why += ["missing " + n for n in sorted(a[1].keys() - b[1].keys())] + ["extra " + n for n in sorted(b[1].keys() - a[1].keys())]
    why += [f"{n}: {a[1][n]!r} != {b[1][n]!r}" for n in sorted(a[1].keys() & b[1].keys()) if a[1][n] != b[1][n]]
    return "KNOWN" if name in KNOWN else "DIFF", KNOWN.get(name) or "; ".join(why[:4]), a, b

def main():
    args = sys.argv[1:]
    verbose = "-v" in args
    only = args.pop(args.index("--only") + 1) if "--only" in args else ""
    cli = os.path.abspath([a for a in args if a not in ("-v", "--only")][0])
    names, count = [n for n in CASES if only in n], {}
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "6"))) as pool:
        for n, (what, why, a, b) in zip(names, pool.map(lambda n: compare(cli, n), names)):
            count[what] = count.get(what, 0) + 1
            if what != "SAME": print(f"{what} {n}: {why}")
            if verbose: print("--- KiCad", a[0], a[1], a[2], "--- native", b[0], b[1], b[2], sep="\n")
    print(", ".join(f"{n} {w}" for w, n in sorted(count.items())))
    sys.exit("DIFF" in count)

if __name__ == "__main__": main()
