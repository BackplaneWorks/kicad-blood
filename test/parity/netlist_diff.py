#!/usr/bin/env python3
"""`sch export netlist` of the Blood CLI against kicad-cli's, kicadsexpr and kicadxml.

  netlist_diff.py CLI [SCHEMATIC.kicad_sch | FOLDER ...] [--jobs N] [--show N] [--cache FOLDER]

Without a schematic: every root schematic with a project file in the KiCad
sources' qa and demos. Files are read where they are and never written.

Texts are compared line by line; only the date is left out. Where they differ,
the elements are compared by content, each with its place: `components/comp C1/
units ...`. A pair that differs only in the order of
a group's members or of a part's unit ids is counted as `order`: KiCad takes those
from memory order. Pins at one spot count there too: KiCad's order for them is
that of its library's unstable sort, which the exporter follows.
A layout difference is one where the content is the same and the text is not.
--cache keeps KiCad's netlists between runs."""
import argparse, difflib, hashlib, os, re, subprocess, sys, tempfile
import xml.etree.ElementTree as ET
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
SHARE = Path(ORACLE).resolve().parent.parent / "share/kicad"
ENV = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
# What the oracle's start script sets for itself.
ENV.setdefault("KICAD_STOCK_DATA_HOME", str(SHARE))
for kind_ in ("symbol", "footprint", "template"):
    ENV.setdefault(f"KICAD10_{kind_.upper()}_DIR", str(SHARE / (kind_ if kind_ == "template" else kind_ + "s")))
TOKEN = re.compile(r'"((?:\\.|[^"\\])*)"|([()])|([^\s()"]+)')
sys.setrecursionlimit(10000)


def undated(text):
    return re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d", "", text, count=1)


def export(cli, fmt, sch, out):
    got = subprocess.run([cli, "sch", "export", "netlist", "--format", fmt, "-o", out, sch], capture_output=True, text=True, env=ENV, timeout=300)
    if got.returncode or not Path(out).exists():
        return None, f"exit {got.returncode}: {(got.stderr or got.stdout).strip()[:120]}"
    return undated(Path(out).read_text()), None


def tree(text, fmt):
    """(name, own texts, children), the same for both formats but for attributes."""
    if fmt == "kicadxml":
        def walk(e):
            kids = [("@" + k, [v], []) for k, v in e.attrib.items()] + [walk(x) for x in e]
            return e.tag, [e.text] if e.text and e.text.strip() else [], kids
        return walk(ET.fromstring(text))
    stack = [("", [], [])]
    for m in TOKEN.finditer(text):
        if m[2] == "(":
            stack.append([None, [], []])
        elif m[2] == ")":
            n = stack.pop()
            stack[-1][2].append(tuple(n))
        else:
            n = stack[-1]
            word = m[1] if m[1] is not None else m[3]
            if n[0] is None: n[0] = word
            else: n[1].append(word)
    return stack[0][2][0]


KEYS = ("ref", "name", "logical", "part", "num", "uuid", "pin")


def label(n):
    """A child is known by its reference, name or number, not by its place."""
    own = {k[0].lstrip("@"): k[1][0] if k[1] else "" for k in n[2]}
    if n[0] == "node": return f"node {own.get('ref')}.{own.get('pin')}"
    for k in KEYS:
        if k in own: return f"{n[0]} {own[k]}"
    return n[0]


def compare(a, b, at, out):
    if a == b: return
    ids = at.endswith("/tstamps") and "/comp " in at and sorted(" ".join(a[1]).split()) == sorted(" ".join(b[1]).split())
    if ids: out.append((at, "order", "")) if a[1] != b[1] else None
    elif a[1] != b[1]: out.append((at, "text", f"{a[1]} -> {b[1]}"))
    ka, kb = {}, {}
    for side, all_ in ((a[2], ka), (b[2], kb)):
        for n in side:
            k = label(n)
            while k in all_: k += "'"
            all_[k] = n
    for k in ka:
        if k not in kb: out.append((f"{at}/{k}", "missing", ""))
        else: compare(ka[k], kb[k], f"{at}/{k}", out)
    out += [(f"{at}/{k}", "extra", "") for k in kb if k not in ka]
    if list(ka) != list(kb) and sorted(ka) == sorted(kb): out.append((at, "order", ""))


def kind(at, how):
    """`components/comp C1/units/unit A` without the names."""
    return " ".join([re.sub(r" [^/]*", "", re.sub(r"(property|field) (?=[A-Za-z_. ]+(/|$))", r"\1=", at)), how])


def check(cli, sch, cache):
    rows = []
    with tempfile.TemporaryDirectory(prefix="netlist-") as tmp:
        for fmt in ("kicadsexpr", "kicadxml"):
            kept = (cache or Path(tmp)) / f"{sch.stem}-{hashlib.md5(str(sch).encode()).hexdigest()[:10]}.{fmt}"
            if kept.exists():
                ref, why = undated(kept.read_text()), None
            else:
                ref, why = export(ORACLE, fmt, sch, kept)
            if ref is None:
                rows.append((fmt, "skipped", why, []))
                continue
            mine, why = export(cli, fmt, sch, Path(tmp) / "mine")
            if mine is None:
                rows.append((fmt, "refused", why, []))
                continue
            if mine == ref:
                rows.append((fmt, "same", "", []))
                continue
            found = []
            compare(tree(ref, fmt), tree(mine, fmt), "", found)
            loose = [f for f in found if not (f[1] == "order" and re.search(r"/(pins|members|groups|tstamps)$", f[0]))]
            state = "wrong" if loose else "order" if found else "layout"
            if state == "layout":
                found = [("", "layout", l) for l in list(difflib.unified_diff(ref.splitlines(), mine.splitlines(), n=0, lineterm=""))[3:9]]
            rows.append((fmt, state, "", loose or found))
    return sch, rows


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cli")
    ap.add_argument("files", nargs="*", type=Path)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--show", type=int, default=2, help="examples of each kind of difference")
    ap.add_argument("--cache", type=Path)
    ap.add_argument("--allow", type=int, default=0, help="schematics per format that may be wrong; none may be refused")
    a = ap.parse_args()
    source = next((p / ".ref/Backplane_KiCad" for p in (ROOT, *ROOT.parents) if (p / ".ref/Backplane_KiCad").exists()), None)
    given = a.files or [source / "qa", source / "demos"]
    files = [f for g in given for f in (sorted(p for p in g.rglob("*.kicad_sch") if p.with_suffix(".kicad_pro").exists()) if g.is_dir() else [g])]
    if a.cache: a.cache.mkdir(parents=True, exist_ok=True)
    states, kinds, boards, shown = Counter(), Counter(), Counter(), {}
    with ThreadPoolExecutor(a.jobs) as pool:
        for sch, rows in pool.map(lambda f: check(a.cli, f.resolve(), a.cache), files):
            for fmt, state, why, found in rows:
                states[f"{fmt} {state}"] += 1
                if state in ("refused", "skipped"): print(f"{state} {fmt} {sch.name}: {why}")
                for k in {kind(f[0], f[1]) for f in found}: boards[f"{fmt}{k}"] += 1
                for f in found:
                    k = f"{fmt}{kind(f[0], f[1])}"
                    kinds[k] += 1
                    if len(shown.setdefault(k, [])) < a.show: shown[k].append(f"{sch.name} {f[0]} {f[2][:160]}")
    for k, n in kinds.most_common(60):
        print(f"{n:6} in {boards[k]:3}  {k}")
        for e in shown[k]: print(f"          {e}")
    print(f"{len(files)} schematics: " + ", ".join(f"{k} {n}" for k, n in sorted(states.items())))
    bad = lambda fmt: states[f"{fmt} wrong"] + states[f"{fmt} layout"]
    return 1 if any(k.endswith("refused") for k in states) or max(map(bad, ("kicadsexpr", "kicadxml"))) > a.allow else 0


if __name__ == "__main__":
    sys.exit(main())
