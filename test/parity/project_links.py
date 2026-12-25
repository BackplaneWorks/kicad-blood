#!/usr/bin/env python3
"""`project downgrade` of a folder with links, pipes and other programs' folders, against KiCad: code, messages, files.

usage: project_links.py OURS KICAD-CLI WORK PROJECT.kicad_pro FOOTPRINT.kicad_mod
"""
import os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor


def link(to, at):
    os.symlink(to, at)


def pyenv(marker, name):
    def make(mod):
        os.makedirs(name + "/lib"); open(f"{name}/{marker}", "w").close(); link("lib", name + "/lib64")
        shutil.copy(mod, name + "/lib")
    return make


def in_folder(name, target):
    def make(mod):
        os.makedirs(name); link(target, name + "/z.kicad_mod")
    return make


def outside(ext):
    def make(mod):
        n = next(f for f in os.listdir(".") if f.endswith(ext))
        shutil.move(n, "../away/" + n); link("../away/" + n, n)
    return make


CASES = {
    "nothing special": lambda mod: None,
    "link to a library": lambda mod: link("../away/L.pretty", "L.pretty"),
    "link to a folder called backups": lambda mod: link("../away/L.pretty", "x-backups"),
    "link to another project": lambda mod: (shutil.copy(next(f for f in os.listdir(".") if f.endswith(".kicad_pro")), "../away/L.pretty/o.kicad_pro"), link("../away/L.pretty", "other")),
    "link to a footprint": in_folder("M.pretty", "../../away/x.kicad_mod"),
    "dead link": lambda mod: link("nowhere", "dead.txt"),
    "dead link to a footprint": in_folder("M.pretty", "nowhere"),
    "dead link in a backup": in_folder("x-backups", "nowhere"),
    "dead link of a lock": lambda mod: link("nowhere", "~p.kicad_pcb.lck"),
    "dead hidden link": lambda mod: link("nowhere", ".dead"),
    "hidden folder": pyenv("x", ".venv"),
    "hidden link": lambda mod: link("../away", ".hid"),
    "node_modules": pyenv("x", "node_modules"),
    "__pycache__": pyenv("x", "__pycache__"),
    "python folder": pyenv("pyvenv.cfg", "env"),
    "cache folder": pyenv("CACHEDIR.TAG", "c"),
    "folder that holds itself": lambda mod: (os.makedirs(".c"), link(".", ".c/loop"), shutil.copy(mod, ".c")),
    "pipe": lambda mod: os.mkfifo("pipe"),
    "linked board": outside(".kicad_pcb"),
    "linked sheet": outside(".kicad_sch"),
    "no board": lambda mod: (outside(".kicad_pcb")(mod), [os.remove(f) for f in os.listdir(".") if f.endswith(".kicad_pcb")], link("../away", "far")),
}


def main():
    ours, kicad, work, project, mod = (os.path.abspath(a) for a in sys.argv[1:])
    root = tempfile.mkdtemp(prefix="links-", dir=work)
    stem = os.path.basename(project)[:-10]
    jobs = []
    for i, (name, make) in enumerate(CASES.items()):
        folder = f"{root}/{i}/p"
        os.makedirs(folder); os.makedirs(f"{root}/{i}/away/L.pretty")
        for ext in ("pro", "sch", "pcb"): shutil.copy(f"{project[:-3]}{ext}", folder)
        shutil.copy(mod, f"{root}/{i}/away/L.pretty"); shutil.copy(mod, f"{root}/{i}/away/x.kicad_mod")
        os.chdir(folder); make(mod)
        jobs += [(i, name, dry) for dry in (True, False)]
    os.chdir(root)

    def answer(tool, i, dry):
        out = f"{root}/{i}/{'k' if tool == kicad else 'o'}{'-dry' if dry else ''}"
        a = ["--dry-run"] if dry else ["--force", "-o", out]
        r = subprocess.run([tool, "project", "downgrade", "--target", "10.0", *a, f"{root}/{i}/p/{stem}.kicad_pro"], capture_output=True,
                           text=True, timeout=100, env=dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1"))
        files = sorted(os.path.relpath(os.path.join(d, n), out) for d, _, ns in os.walk(out) for n in ns)
        return r.returncode, r.stdout.replace(out, "@").strip(), r.stderr.replace(out, "@").strip(), files

    def one(job):
        i, name, dry = job
        return name, dry, answer(kicad, i, dry), answer(ours, i, dry)

    bad = 0
    with ThreadPoolExecutor(4) as pool:
        for name, dry, k, o in pool.map(one, jobs):
            if k == o: continue
            bad += 1
            print(f"{name}{' (dry run)' if dry else ''}")
            for x, y in zip(k, o):
                if x != y: print(f"  KiCad {str(x)[:300]}\n  ours  {str(y)[:300]}")
    shutil.rmtree(root)
    print(f"{len(jobs) - bad} of {len(jobs)} the same")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
