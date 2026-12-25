#!/usr/bin/env python3
"""What the labels of a schematic say of the clock and of version control: ERC's report of our kicad_cli against that of kicad-cli.

usage: world_oracle.py KICAD_CLI OURS [SCHEMATICS] [SEED]      env: DUMP=folder keeps the files
Every label hangs loose, so ERC names it with its text. Most sheets lie in a Git repository with a random history."""
import collections, json, os, random, subprocess, sys, tempfile
from pathlib import Path
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "pcbnew"))
from text_oracle import CLOCK, WORLD, repo

K, O = sys.argv[1:3]
N, SEED = (int(x) for x in (sys.argv[3:5] + ["8", "1"][len(sys.argv[3:5]):]))
ROOT = Path(os.environ.get("DUMP") or tempfile.mkdtemp())


def make(d, r):
    d.mkdir(parents=True, exist_ok=True)
    texts = [t.replace("x.kicad_pcb", r.choice(["x.kicad_sch", "log"])) + r.choice(["", " ${TV}", "${REVISION}"]) for t in WORLD if "DRILL" not in t and "HOLES" not in t]
    out = []
    for n, t in enumerate(texts):
        kind = r.choice(["label", "global_label", "hierarchical_label"])
        out.append('(%s %s %s (at %s 25.4 0) (effects (font (size 1.27 1.27))) (uuid "%08x-1111-4222-8333-444444444444"))'
                   % (kind, json.dumps(t), "" if kind == "label" else "(shape input)", 25.4 + 2.54 * n, n))
    (d / "x.kicad_sch").write_text('(kicad_sch (version 20260101) (generator "eeschema") (uuid "00000000-0000-4000-8000-000000000001") (paper "A0") '
                                   '(title_block (rev %s)) (lib_symbols)\n%s\n(sheet_instances (path "/" (page "1"))))' % (json.dumps(r.choice(["r1", "@{vcsbranch()}", "${CURRENT_DATE}", "${WHO}"])), "\n".join(out)))
    (d / "x.kicad_pro").write_text(json.dumps({"text_variables": {"TV": r.choice(["v", "", "long", "EU"]), "CLOCK": "on ${CURRENT_DATE}", "WHO": "@{vcsauthor()}"}}))


same = differ = 0
kinds = collections.Counter()
for k in range(N):
    r = random.Random(SEED * 1000 + k)
    d = ROOT / ("%d_%d" % (SEED, k))
    make(d, r)
    if k % 8:
        (d / "x.kicad_pcb").write_text("")
        repo(d, r)
    got = []
    for name, exe in (("k", K), ("o", O)):
        p = subprocess.run([exe, "sch", "erc", "--severity-all", "--format", "json", "-o", str(d / (name + ".json")), str(d / "x.kicad_sch")], capture_output=True, text=True, timeout=100, cwd=d)
        got.append(collections.defaultdict(list))
        for s in json.load(open(d / (name + ".json")))["sheets"]:
            for v in s["violations"]:
                for i in v["items"]: got[-1][i["uuid"]].append((v["type"], CLOCK.sub("TIME", v["description"]), CLOCK.sub("TIME", i["description"])))
    for u in sorted(set(got[0]) | set(got[1])):
        a, b = sorted(got[0][u]), sorted(got[1][u])
        for x in a: kinds[x[0]] += 1
        if a == b: same += len(a)
        else:
            differ += 1
            print(k, u[:8], "\n    KiCad", [x for x in a if x not in b], "\n    ours ", [x for x in b if x not in a])
print(N, "schematics:", same, "findings the same,", differ, "labels differ;", dict(kinds))
sys.exit(bool(differ))
