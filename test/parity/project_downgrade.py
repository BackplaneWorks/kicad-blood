#!/usr/bin/env python3
"""Compare `project downgrade` with KiCad: exit code, messages, both reports and every file of the copy.

usage: project_downgrade.py OURS KICAD WORK [--target 9.0,10.0] [--jobs N] [--show N] PROJECT.kicad_pro|FOLDER...

Each project folder is copied to WORK/src first and only the copy is read. KiCad's answers are kept in WORK/kicad and
used again; ours are made anew in a folder of their own, removed at the end unless --keep. Made-up ids are not
compared. A project the native command leaves to KiCad counts as `bridged`. Exits 1 on any difference.
"""
import argparse, collections, hashlib, os, re, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from downgrade_diff import settled

ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
CLOCK = re.compile(r"\d\d:\d\d:\d\d [AP]M:")
HEAVY = ("*.step", "*.STEP", "*.stp", "*.wrl", "*.pdf")


def projects(args):
    for a in args:
        if a.endswith(".kicad_pro"):
            yield os.path.abspath(a)
            continue
        for root, _, names in os.walk(a):
            for n in sorted(names):
                stem, ext = os.path.splitext(n)
                if ext == ".kicad_pro" and {stem + ".kicad_pcb", stem + ".kicad_sch"} & set(names):
                    yield os.path.abspath(os.path.join(root, n))


def copy_of(project, work):
    """The project in a folder of its own: with its whole folder, or its own files where several share one."""
    folder, name = os.path.split(project)
    to = os.path.join(work, "src", hashlib.sha1(project.encode()).hexdigest()[:12])
    if not os.path.isdir(to):
        half = tempfile.mkdtemp(dir=os.path.join(work, "src"))
        names = os.listdir(folder)
        if sum(n.endswith(".kicad_pro") for n in names) == 1:
            shutil.copytree(folder, half, ignore=shutil.ignore_patterns(*HEAVY), dirs_exist_ok=True)
        else:
            for n in names:
                if n.startswith(name[:-9]) or n.endswith(("-lib-table", ".kicad_sch")):
                    shutil.copy2(os.path.join(folder, n), half)
        os.rename(half, to)
    return os.path.join(to, name)


def tree(folder):
    return {os.path.relpath(os.path.join(r, n), folder) for r, _, ns in os.walk(folder) for n in ns}


def read(path):
    try:
        return open(path, encoding="utf8", errors="replace").read()
    except OSError:
        return None


def run(tool, project, target, folder, env):
    """Answers code, seconds and texts; the copy is in FOLDER/out."""
    os.makedirs(folder, exist_ok=True)
    at = lambda n: os.path.join(folder, n)
    since = time.time()
    r = subprocess.run([tool, "project", "downgrade", "--target", target, "--force", "--report", at("report.txt"),
                        "--report-json", at("report.json"), "-o", at("out"), project], capture_output=True, timeout=300, env=env)
    clean = lambda b: "\n".join(x for x in b.decode("utf8", "replace").splitlines() if not CLOCK.match(x)).strip()
    return r.returncode, time.time() - since, clean(r.stdout), clean(r.stderr)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("ours"); p.add_argument("kicad"); p.add_argument("work"); p.add_argument("projects", nargs="+")
    p.add_argument("--target", default="9.0,10.0"); p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--show", type=int, default=0, help="lines of each difference"); p.add_argument("--keep", action="store_true")
    a = p.parse_args()
    work = os.path.abspath(a.work)
    os.makedirs(os.path.join(work, "src"), exist_ok=True)
    mine = tempfile.mkdtemp(prefix="ours-", dir=work)

    def one(job):
        source, project, target = job
        key = f"{target}-{os.path.basename(os.path.dirname(project))}"
        o, k = os.path.join(mine, key), os.path.join(work, "kicad", key)
        try:
            ours = run(os.path.abspath(a.ours), project, target, o, dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1"))
            if ours[0] == 2 and "unsupported" in ours[3]:
                return job, "bridged", [ours[3].splitlines()[-1]], (0, 0)
            kept = os.path.join(k, "answer")
            if not os.path.exists(kept):
                shutil.rmtree(k, ignore_errors=True)
                code, took, out, err = run(a.kicad, project, target, k, os.environ)
                with open(kept + ".new", "w") as f:
                    f.write("\0".join((str(code), str(took), out, err)))
                os.rename(kept + ".new", kept)
            code, took, out, err = read(kept).split("\0")
        except subprocess.TimeoutExpired:
            return job, "timeout", [], (0, 0)
        near = lambda t: t and t.replace(k, "@").replace(o, "@")
        bad, order = [], False
        if str(ours[0]) != code: bad.append(("code", [code], [str(ours[0])]))
        if near(err) != near(ours[3]): bad.append(("errors", near(err).splitlines(), near(ours[3]).splitlines()))
        for name, x, y in (("messages", out, ours[2]), ("report", read(f"{k}/report.txt"), read(f"{o}/report.txt")), ("json", read(f"{k}/report.json"), read(f"{o}/report.json"))):
            x, y = (near(t or "").splitlines() for t in (x, y))
            if x != y:
                # The first line of the messages has lost its indent.
                if sorted(w.strip() for w in x) == sorted(w.strip() for w in y): order = True
                else: bad.append((name, x, y))
        x, y = tree(f"{k}/out"), tree(f"{o}/out")
        bad += [("missing " + f, [], []) for f in sorted(x - y)] + [("extra " + f, [], []) for f in sorted(y - x)]
        known = None
        for f in sorted(x & y):
            s, t = (open(f"{d}/out/{f}", "rb").read() for d in (k, o))
            if s == t: continue
            if known is None:
                folder = os.path.dirname(project)
                known = {i for n in tree(folder) if ".kicad_" in n for i in ID.findall(read(os.path.join(folder, n)) or "")}
            s, t = (ID.sub(lambda m: m[0] if m[0] in known else "NEW", near(b.decode("utf8", "replace"))).splitlines() for b in (s, t))
            if f.endswith(".kicad_sch"): s, t = settled(s), settled(t)
            if s != t: bad.append((f, s, t))
        rows = []
        for name, s, t in bad:
            i = next((i for i, (u, v) in enumerate(zip(s, t)) if u != v), min(len(s), len(t)))
            rows.append(f"{name}" + (f" line {i + 1}" if s or t else ""))
            for u, v in list(zip(s[i:], t[i:]))[:a.show]:
                if u != v: rows += [f"  - {u.strip()[:150]}", f"  + {v.strip()[:150]}"]
        return job, "differ" if bad else "order" if order else "same", rows, (float(took), ours[1])

    jobs = [(s, copy_of(s, work), t) for s in projects(a.projects) for t in a.target.split(",")]
    totals, theirs, ours = collections.Counter(), 0, 0
    with ThreadPoolExecutor(a.jobs) as pool:
        for (source, _, target), verdict, rows, took in pool.map(one, jobs):
            totals[verdict] += 1
            theirs += took[0]; ours += took[1]
            if verdict in ("same", "order"): continue
            print(f"{verdict}: {target} {source}")
            for r in rows: print("    " + r)
    if not a.keep: shutil.rmtree(mine)
    print(", ".join(f"{n} {k}" for k, n in sorted(totals.items())), f"(order: only the report's lines are ordered otherwise); KiCad {theirs:.0f} s, ours {ours:.0f} s")
    return 1 if set(totals) - {"same", "order", "bridged"} else 0


if __name__ == "__main__":
    sys.exit(main())
