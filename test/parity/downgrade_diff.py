#!/usr/bin/env python3
"""Compare `pcb downgrade` / `sch downgrade` with KiCad: exit code, messages, report and file.

usage: downgrade_diff.py OURS KICAD [--target 10.0,9.0] [--cache DIR] [--show N] [--options "--drop-approximations"] FILE|FOLDER|LIST.txt...

Ids that are not in the source file are made up by either program and are not compared. KiCad sorts
items by id, so where a made-up one is among them, items of that kind are compared in any order.
Generated board barcode polygons compare by closed outline, preserving winding and multiplicity.
Ignore clock prefixes on warnings, retaining their text and multiplicity.
A file the native command leaves to KiCad is counted as `bridged`. Exits 1 on any difference.
"""
import argparse, collections, difflib, hashlib, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

LOG = re.compile(r"^\d\d:\d\d:\d\d (?:[AP]M)?: .*\n?", re.M)
CLOCK = re.compile(r"^\d\d:\d\d:\d\d(?: [AP]M)?: (?=Warning: )", re.M)
ID = re.compile(r'"([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})"')


def messages(text):
    return LOG.sub("", CLOCK.sub("", text))


def files(args):
    for a in args:
        if a.endswith(".txt"):
            yield from files([x.strip() for x in open(a) if x.strip()])
        elif os.path.isdir(a):
            for root, _, names in os.walk(a):
                yield from (os.path.join(root, n) for n in sorted(names) if n.endswith((".kicad_pcb", ".kicad_sch")))
        else:
            yield a


def read(path):
    """The text of a file, or of all files in a folder (a schematic goes to one, sheet by sheet)."""
    if os.path.isdir(path):
        names = sorted(os.path.relpath(os.path.join(r, n), path) for r, _, ns in os.walk(path) for n in ns)
        return "".join(f"== {n}\n{read(os.path.join(path, n))}\n" for n in names)
    return open(path, errors="replace").read() if os.path.exists(path) else ""


def sources(src):
    """What the file and, for a schematic, the sheets beside and below it say."""
    if src.endswith(".kicad_pcb"):
        return read(src)
    return "".join(read(os.path.join(r, n)) for r, _, ns in os.walk(os.path.dirname(src)) for n in ns if n.endswith(".kicad_sch"))


def settled(lines):
    """The lines, with each run of sheet items of one kind sorted when one of them has a made-up id."""
    out, group, item, head = [], [], [], None

    def close():
        nonlocal group
        if any('\t\t(uuid "NEW")' in x for x in group):
            group.sort()
        for x in group:
            out.extend(x)
        group = []

    for line in lines:
        if item:
            item.append(line)
            if line == "\t)":
                group.append(item)
                item = []
        elif re.fullmatch(r"\t\([a-z_]+", line) or re.match(r"\t\((?:symbol|text|label|global_label|hierarchical_label|property)\b[^)]*$", line):
            # Wires, buses and lines are one kind to KiCad.
            kind = re.sub("bus$|polyline$", "wire", line.split()[0])
            if kind != head:
                close()
            head, item = kind, [line]
        else:
            close()
            head = None
            out.append(line)
    close()
    return out + item


def board_order(lines):
    """Sort whole generated records within the same parent, keeping known IDs in order."""
    out = []
    records = re.compile(r"^(\t{1,2})\((segment|via|arc|pad|fp_text|zone|gr_text|gr_line|gr_arc|gr_circle)\b")

    def key(line):
        match = records.match(line)
        if match:
            indent, kind = match.groups()
            # Lines, circles and arcs share a single drawing order.
            return indent, "shape" if kind in ("gr_line", "gr_arc", "gr_circle") else kind

    i = 0
    while i < len(lines):
        match = key(lines[i])
        if not match:
            out.append(lines[i])
            i += 1
            continue
        indent, _ = match
        known, new = [], []
        while i < len(lines) and key(lines[i]) == match:
            try:
                end = lines.index(indent + ")", i + 1) + 1
            except ValueError:
                return lines
            item = lines[i:end]
            (new if indent + '\t(uuid "NEW")' in item else known).append(item)
            i = end
        for item in known + sorted(new):
            out.extend(item)
    return out


def barcode_polygons(lines):
    """KiCad gives each new polygon a random id and sorts drawings by it."""
    ink = []
    def collect(match):
        shape = match.group()
        if '\n\t\t(uuid "NEW")' not in shape:
            return shape
        def ring(points):
            xy = re.findall(r'\(xy [^()]+\)', points[0])
            if not xy or re.sub(r'\(xy [^()]+\)', '', points[0]).strip():
                return points[0]
            # A cut may visit the same corner twice.
            first = min(xy)
            return ' '.join(min(xy[i:] + xy[:i] for i, p in enumerate(xy) if p == first))
        ink.append(re.sub(r'(?<=\(pts\n)(?:\s*\(xy [^()]+\))+', ring, shape))
        return ''
    rest = re.sub(r'^\t\(gr_poly\n.*?^\t\)\n', collect, '\n'.join(lines), flags=re.M | re.S)
    return rest.splitlines() + ''.join(sorted(ink)).splitlines()


def run(tool, src, target, options, folder, env):
    os.makedirs(folder, exist_ok=True)
    out, rep = (os.path.join(folder, n) for n in ("out" + os.path.splitext(src)[1], "report.txt"))
    kind = "pcb" if src.endswith(".kicad_pcb") else "sch"
    r = subprocess.run([tool, kind, "downgrade", "--force", "--target", target, "--report", rep, "-o", out, *options, src],
                       capture_output=True, timeout=300, env=env)
    text = (r.stdout + r.stderr).decode(errors="replace").replace(folder, "@")
    return r.returncode, messages(text), read(rep), read(out)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("ours"); p.add_argument("kicad"); p.add_argument("files", nargs="+")
    p.add_argument("--target", default="10.0,9.0"); p.add_argument("--cache"); p.add_argument("--options", default="")
    p.add_argument("--show", type=int, default=0); p.add_argument("--jobs", type=int, default=6)
    a = p.parse_args()
    env = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
    tmp = tempfile.mkdtemp(prefix="downgrade-")
    options = a.options.split()

    def one(job):
        src, target = job
        src = os.path.abspath(src)
        old = sources(src)
        key = hashlib.sha1(f"{src}{target}{a.options}{os.path.getmtime(src)}".encode()).hexdigest()
        ours_dir, theirs_dir = os.path.join(tmp, key), os.path.join(a.cache or tmp, key + "-kicad")
        try:
            mine = run(a.ours, src, target, options, ours_dir, env)
            if "unsupported" in mine[1] and mine[0] == 2:
                return job, "bridged", [mine[1].strip()]
            kept = os.path.join(theirs_dir, "answer")
            if os.path.exists(kept):
                code, text = open(kept).read().split("\n", 1)
                theirs = int(code), messages(text), read(os.path.join(theirs_dir, "report.txt")), read(os.path.join(theirs_dir, "out" + os.path.splitext(src)[1]))
            else:
                theirs = run(a.kicad, src, target, options, theirs_dir, os.environ)
                open(kept, "w").write(f"{theirs[0]}\n{theirs[1]}")
        except subprocess.TimeoutExpired:
            return job, "timeout", []
        finally:
            shutil.rmtree(ours_dir, ignore_errors=True)
        known = set(re.findall(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", old))
        same = lambda t: ID.sub(lambda m: m[0] if m[1] in known else '"NEW"', t).splitlines()
        rows, bad = [], []
        for name, x, y in zip(("code", "messages", "report", "file"), theirs, mine):
            x, y = same(str(x)), same(str(y))
            if x != y and name == "file" and not src.endswith(".kicad_pcb"):
                x, y = settled(x), settled(y)
            if x != y and name == "file" and src.endswith(".kicad_pcb") and target == "9.0" and "(barcode" in old:
                x, y = barcode_polygons(x), barcode_polygons(y)
            if x != y and name == "file" and src.endswith(".kicad_pcb"):
                x, y = board_order(x), board_order(y)
            if x == y:
                continue
            bad.append(name)
            # difflib is too slow for a whole big board: the common ends go first.
            n = 0
            while n < min(len(x), len(y)) and x[n] == y[n]:
                n += 1
            m = 0
            while m < min(len(x), len(y)) - n and x[-1 - m] == y[-1 - m]:
                m += 1
            x, y = x[max(n - 3, 0):len(x) - m][:4000], y[max(n - 3, 0):len(y) - m][:4000]
            rows += [f"{name}@{n + 1}"] + list(difflib.unified_diff(x, y, "kicad", "ours", n=2, lineterm=""))[2:]
        return job, "differ " + "+".join(bad) if bad else "same", rows

    jobs = [(f, t) for f in files(a.files) for t in a.target.split(",")]
    totals = collections.Counter()
    with ThreadPoolExecutor(a.jobs) as pool:
        for (src, target), verdict, rows in pool.map(one, jobs):
            totals[verdict.split()[0]] += 1
            if verdict != "same":
                print(f"{verdict}: {target} {src}" + (f"  {rows[0]}" if verdict == "bridged" else ""))
                if verdict != "bridged":
                    for r in rows[:a.show]:
                        print("    " + r[:160])
    shutil.rmtree(tmp, ignore_errors=True)
    print(", ".join(f"{n} {k}" for k, n in sorted(totals.items())))
    return 1 if set(totals) - {"same", "bridged"} else 0


if __name__ == "__main__":
    sys.exit(main())
