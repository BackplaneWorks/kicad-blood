#!/usr/bin/env python3
"""sch import against kicad-cli: exit status, messages, report, library, table and every sheet file.

    sch_import_diff.py BIN FILE_OR_FOLDER... [--format WORD] [--show N]

Ids are KiCad's own on every run, so they are left out: sheets are named by where they are, and items are
compared as sets. So are the warnings about PADS files, which KiCad takes out of a hash table. A look that a sheet keeps under several names counts as one. BIN runs without a way to KiCad;
what it leaves to KiCad is counted apart. BIN `kicad` compares KiCad with itself."""
import base64, concurrent.futures, json, os, re, subprocess, sys, tempfile
from collections import Counter
from pathlib import Path

ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
ENDINGS = {".sch", ".schdoc", ".csa", ".dch", ".dsn", ".json", ".zip", ".epro", ".epro2", ".asc", ".txt", ".prj", ".t3001"}
TOKEN = re.compile(r'\(|\)|"(?:[^"\\]|\\.)*"|[^\s()"]+')


def read(text):
    top = []
    stack = [top]
    for m in TOKEN.finditer(text):
        t = m.group()
        if t == "(":
            new = []
            stack[-1].append(new)
            stack.append(new)
        elif t == ")":
            stack.pop()
        else:
            stack[-1].append(t)
    return top[0] if top else []


def child(x, name):
    return next((c for c in x if isinstance(c, list) and c and c[0] == name), None)


def show(x):
    return x if isinstance(x, str) else "(" + " ".join(map(show, x)) + ")"


def look(x):
    full = x[1].strip('"')
    item = full.split(":", 1)[-1]
    out = ["symbol", "X"]
    for c in x[2:]:
        if isinstance(c, list) and c[0] == "symbol":
            c = ["symbol", c[1].strip('"').removeprefix(item)] + c[2:]
        out.append(c)
    return show(out)


def unpacked(x):
    """An embedded file with what is in it in place of how that is packed."""
    out = []
    for c in x:
        if isinstance(c, list) and c and c[0] == "data":
            packed = base64.b64decode("".join(w.strip("|") for w in c[1:]))
            c = ["data", subprocess.run(["zstd", "-dcq"], input=packed, capture_output=True, check=True).stdout.decode("utf-8", "replace")]
        elif isinstance(c, list):
            c = unpacked(c)
        out.append(c)
    return out


def sheets(folder):
    files = {f.name: read(f.read_text()) for f in sorted(folder.glob("*.kicad_sch"))}
    names = {}
    for name, t in files.items():
        for x in t[1:]:
            if isinstance(x, list) and x[0] == "sheet":
                label = next((c[2] for c in x if isinstance(c, list) and c[0] == "property" and c[1] == '"Sheetname"'), "?")
                names[child(x, "uuid")[1].strip('"')] = f"{name}>{label}{show(child(x, 'at'))}"

    def way(path):
        bits = path.strip('"').split("/")[1:]
        return "/".join(["top"] + [names.get(b, "?") for b in bits[1:]]) if bits != [""] else "/"

    out = {}
    for name, t in files.items():
        looks = {x[1]: look(x) for x in (child(t, "lib_symbols") or [])[1:]}

        def plain(x):
            if isinstance(x, str):
                return x
            if x[0] == "path":
                return ["path", way(x[1])] + [plain(c) for c in x[2:]]
            rest = [plain(c) for c in x if not (isinstance(c, list) and c and c[0] in ("uuid", "lib_name"))]
            if x[0] in ("wire", "bus"):
                pts = child(rest, "pts")
                pts[1:] = sorted(pts[1:], key=show)
            if x[0] == "instances":
                rest[1:] = sorted(([p[0], p[1]] + sorted(p[2:], key=show) for p in rest[1:]), key=show)
            return rest

        by_id = {}
        rows = []
        for x in t[1:]:
            if not isinstance(x, list) or x[0] in ("uuid", "lib_symbols", "group"):
                continue
            if x[0] == "embedded_files":
                x = unpacked(x)
            row = show(plain(x))
            if x[0] == "symbol":
                key = child(x, "lib_name") or child(x, "lib_id")
                row += " LOOK " + looks.get(key[1], "none")
            if child(x, "uuid"):
                by_id[child(x, "uuid")[1]] = row
            rows.append(row)
        for x in t[1:]:
            if isinstance(x, list) and x[0] == "group":
                rows.append("group " + x[1] + " ".join(sorted(by_id.get(m, "?") for m in (child(x, "members") or [])[1:])))
        out[name] = Counter(rows)
    return out


def run(cli, source, word, folder):
    env = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
    args = [cli, "sch", "import", "--format", word, "--report-format", "json", "--report-file", str(folder / "report.json"), "-o", str(folder / "out.kicad_sch"), str(source)]
    r = subprocess.run(args, capture_output=True, text=True, errors="replace", env=env, timeout=120)
    clean = lambda s: sorted(re.sub(r"^\d\d:\d\d:\d\d(?: [AP]M)?: ", "", l) for l in s.replace(str(folder), "OUT").splitlines())
    return r.returncode, clean(r.stdout), clean(r.stderr)


def told(path):
    """A file next to the sheets, without an order that means nothing."""
    raw = path.read_bytes()
    if path.name == "report.json" and b'"source_format": "PADS Logic"' in raw:
        report = json.loads(raw)
        report["warnings"].sort()
        return json.dumps(report)
    return raw


def one(source, bin, word):
    with tempfile.TemporaryDirectory() as t:
        a, b = Path(t, "a"), Path(t, "b")
        a.mkdir()
        b.mkdir()
        mine = run(bin, source, word, b)
        if mine[0] == 2 and not list(b.iterdir()):
            return source, None, []
        theirs = run(ORACLE, source, word, a)
        bad = [f"{what}: {x!r} / {y!r}"[:600] for what, x, y in zip(("status", "stdout", "stderr"), theirs, mine) if x != y]
        left, right = {f.name for f in a.iterdir()}, {f.name for f in b.iterdir()}
        bad += [f"only KiCad writes {n}" for n in sorted(left - right)] + [f"KiCad does not write {n}" for n in sorted(right - left)]
        for n in sorted(left & right):
            if not n.endswith(".kicad_sch") and told(a / n) != told(b / n):
                bad.append(f"{n} differs")
        x, y = sheets(a), sheets(b)
        for n in sorted(x.keys() & y.keys()):
            bad += [f"{n}: KiCad {k}" for k in (x[n] - y[n]).elements()] + [f"{n}: ours  {k}" for k in (y[n] - x[n]).elements()]
        return source, not bad, bad


def main():
    args = sys.argv[1:]
    take = lambda name, usual: (args.pop(args.index(name) + 1), args.remove(name))[0] if name in args else usual
    word, most = take("--format", "auto"), int(take("--show", "6"))
    bin = ORACLE if args[0] == "kicad" else os.path.abspath(args[0])
    files = []
    for p in map(Path, args[1:]):
        files += sorted(f for f in p.rglob("*") if f.suffix.lower() in ENDINGS and f.is_file()) if p.is_dir() else [p]
    counts = Counter()
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        for source, good, bad in pool.map(lambda f: one(f.resolve(), bin, word), files):
            counts["left to KiCad" if good is None else "same" if good else "differ"] += 1
            if bad:
                print(f"DIFFERS {source}")
                for line in bad[:most]:
                    print("   ", line[:400])
    print(", ".join(f"{n} {k}" for k, n in sorted(counts.items())), f"of {len(files)}")
    return 1 if counts["differ"] else 0


if __name__ == "__main__":
    sys.exit(main())
