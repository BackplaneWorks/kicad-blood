"""Compare every option of `pcb export odb` with KiCad 17.4: the answer, the messages and the files.

    odb_options.py CLI [board ...]       KICAD_INTERCHANGE_JOBS=8 runs that many cases at once

Files are compared byte for byte, apart from dates and the program's name. A case whose files differ
says whether interchange_diff.py, which allows 2 nm and any order, still finds the same content.
"""
import collections
import concurrent.futures
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from interchange_diff import BOARDS, ORACLE, leftovers, odb

SHEET = Path(ORACLE).parents[1] / "share/kicad/template/pagelayout_logo.kicad_wks"
NONE = ["--compression", "none"]
CASES = {
    "plain": NONE,
    "zip": [],
    "zip named": ["--compression", "zip"],
    "tgz": ["--compression", "tgz"],
    "inch": NONE + ["--units", "in"],
    "inch 4": NONE + ["--units", "in", "--precision", "4"],
    "inch 2": NONE + ["--units", "in", "--precision", "2"],
    "mm 3": NONE + ["--precision", "3"],
    "mm 1": NONE + ["--precision", "1"],
    "mm 10": NONE + ["--precision", "10"],
    "mm 20": NONE + ["--precision", "20"],
    "aux": NONE + ["--origin", "aux"],
    "grid": NONE + ["--origin", "grid"],
    "anonymous": NONE + ["--net-names", "anonymize"],
    "product": NONE + ["--product-name", "My Product 1"],
    "field": NONE + ["--bom-col-mfg-pn", "MPN"],
    "variable": NONE + ["-D", "REVISION=Z9", "--define-var", "TITLE=Other"],
    "zones": NONE + ["--check-zones"],
    "stackup": NONE + ["--data-set", "stackup"],
    "fabrication": NONE + ["--data-set", "fabrication"],
    "assembly": NONE + ["--data-set", "assembly"],
    "test": NONE + ["--data-set", "test"],
    "sections A": NONE + ["--data-set", "fabrication", "--sections", "A"],
    "sections CE": NONE + ["--data-set", "assembly", "--sections", "CE"],
    "mixed": ["--compression", "tgz", "--units", "in", "--precision", "5", "--origin", "aux", "--net-names", "anonymize", "--product-name", "A b"],
    "sheet": NONE + ["--drawing-sheet", str(SHEET)],
    "no sheet": NONE + ["--drawing-sheet", "missing.kicad_wks"],
    "wrong units": NONE + ["--units", "mil"],
    "wrong set": NONE + ["--data-set", "nothing"],
    "wrong section": NONE + ["--data-set", "fabrication", "--sections", "?"],
    "wrong packing": ["--compression", "rar"],
    "wrong origin": NONE + ["--origin", "moon"],
    "wrong names": NONE + ["--net-names", "maybe"],
    "wrong variant": NONE + ["--variant", "no such one"],
}


def plain(data):
    text = re.sub(rb"\d{8}\.\d{6}|\d{4}-\d\d-\d\dT[\d:]+", b"DATE", data)
    return re.sub(rb"(?m)^(SAVE_APP|ODB_SOURCE)=.*$", rb"\1=", text)


def unpacked(archive, work):
    """The one folder in an archive, unpacked beside the folder it was written to."""
    dest = work.with_name(f"{work.name}-{archive.name}")
    shutil.unpack_archive(archive, dest, "zip" if zipfile.is_zipfile(archive) else "gztar", **({} if zipfile.is_zipfile(archive) else {"filter": "data"}))
    return next(dest.iterdir())


def run(cli, flags, board, work):
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    if cli != ORACLE: env |= {"BLOOD_KICAD_UNVERIFIED": "1", "BLOOD_KICAD_NO_BRIDGE": "1"}
    dest = "out ${VARIANT}" if flags.count("--variant") > 1 and "combined" not in flags else "out"
    r = subprocess.run([cli, "pcb", "export", "odb", *flags, "-o", dest, str(board)], cwd=work, env=env, capture_output=True, text=True)
    files, trees = {}, []
    for top in sorted(work.iterdir()):
        names = lambda n: f"{top.name}/{n}"
        if top.is_dir():
            trees.append(top)
            for f in top.rglob("*"): files[names(f.relative_to(top))] = b"" if f.is_dir() else plain(f.read_bytes())
        elif zipfile.is_zipfile(top):
            trees.append(unpacked(top, work))
            with zipfile.ZipFile(top) as z: files |= {names(i.filename.rstrip("/")): plain(z.read(i)) for i in z.infolist()}
        elif tarfile.is_tarfile(top):
            trees.append(unpacked(top, work))
            with tarfile.open(top) as t:
                files |= {names(m.name.rstrip("/")): plain(t.extractfile(m).read()) if m.isfile() else b"" for m in t.getmembers()}
        else: files[top.name] = plain(top.read_bytes())
    return r, files, trees


def compare(job):
    cli, name, flags, board = job
    with tempfile.TemporaryDirectory(prefix="odb-options-", dir=os.environ.get("BP_TMP")) as t:
        a, b = Path(t, "a"), Path(t, "b")
        a.mkdir(); b.mkdir()
        (want, wf, wt), (have, hf, ht) = run(ORACLE, flags, board, a), run(cli, flags, board, b)
        notes, bad = [], False
        if want.returncode != have.returncode:
            bad = True; notes.append(f"status {want.returncode}, ours {have.returncode}: {have.stderr.strip()[:200]}")
        # Loading a board can warn too, with the time of day; that is the same for every command and not looked at here.
        said = [re.sub(r"(?m)^\d\d:\d\d:\d\d [AP]M: Warning: .*\n(?:file|line|offset): .*\n(?:(?:file|line|offset): .*\n)*", "", r.stdout + r.stderr).strip() for r in (want, have)]
        if said[0] != said[1]: notes.append(f"KiCad says {said[0][:160]!r}, we say {said[1][:160]!r}")
        if set(wf) != set(hf): bad = True; notes.append(f"only KiCad's {sorted(set(wf) - set(hf))[:4]}, only ours {sorted(set(hf) - set(wf))[:4]}")
        other = [f for f in sorted(set(wf) & set(hf)) if wf[f] != hf[f]]
        if other:
            notes.append(f"{len(other)} of {len(wf)} files differ in bytes: {other[:3]}")
            lines = [(x, y) for x, y in zip(wf[other[0]].split(b"\n"), hf[other[0]].split(b"\n")) if x != y][:1]
            notes += [f"  {x[:120]!r}, ours {y[:120]!r}" for x, y in lines]
        for x, y in zip(wt, ht):
            p, q = odb(x), odb(y)
            off = [k for k in sorted(set(p) | set(q)) if any(leftovers(p.get(k, []), q.get(k, []))[:2])]
            if off: bad = True; notes.append(f"content differs: {off[:6]}")
    return name, board.stem, bad, bool(other), notes


def variants(board):
    names = re.findall(r'\(variants?\s+\(name "([^"]+)"|\(variant\s+\(name "([^"]+)"', board.read_text(errors="replace"))
    out = []
    for n in (a or b for a, b in names):
        if n not in out: out.append(n)
    return out


STEP_MODEL = r'\(model "\$\{KICAD[^"]*\.(step|stp)"'


def without_tools(cli, board):
    """What is said when the 3D models or the program that reads them are missing: heights are left out, so never nothing."""
    bad = []
    cases = [("no models", {"KICAD10_3DMODEL_DIR": "/missing/3dmodels"}, "KICAD10_3DMODEL_DIR"),
             ("no helper", {"BACKPLANE_STEP2GLB": "/missing/step2glb"}, "BACKPLANE_STEP2GLB"), ("all there", {}, "")]
    # IDF reads only the very file named, and KiCad ships no VRML.
    steps = re.search(STEP_MODEL, board.read_text(errors="replace"))
    for fmt, flags in (("odb", NONE), ("idf", [])):
        for name, other, word in cases:
            if fmt == "idf" and not steps: word = ""
            with tempfile.TemporaryDirectory(prefix="odb-options-", dir=os.environ.get("BP_TMP")) as t:
                env = {**os.environ, "BLOOD_KICAD_UNVERIFIED": "1", "BLOOD_KICAD_NO_BRIDGE": "1", **other}
                r = subprocess.run([cli, "pcb", "export", fmt, *flags, "-o", t + "/out", str(board)], env=env, capture_output=True, text=True)
            told = [l for l in r.stderr.splitlines() if l.startswith("warning: ") and "3D model" in l]
            if r.returncode or len(told) != bool(word) or word not in "".join(told): bad.append(f"{fmt}, {name}: status {r.returncode}, {r.stderr!r}")
    print(f"FAIL {board.stem}, missing tools", *("    " + b for b in bad), sep="\n") if bad else print(f"ok {board.stem}: missing models and helper are told of")
    return not bad


def main():
    cli, boards = os.path.abspath(sys.argv[1]), [Path(a).resolve() for a in sys.argv[2:]] or BOARDS
    jobs = []
    for b in boards:
        jobs += [(cli, n, f, b) for n, f in CASES.items()]
        v = variants(b)
        if v: jobs += [(cli, "variant", NONE + ["--variant", v[0]], b), (cli, "variant zip", ["--variant", v[0]], b)]
        if v:
            both = ["--variant", v[0], "--variant", v[1] if len(v) > 1 else v[0]]
            jobs += [(cli, "variants zip", both, b), (cli, "variants tgz", ["--compression", "tgz"] + both, b)]
            jobs += [(cli, "variants", NONE + both, b), (cli, "variants together", NONE + both + ["--variant-packaging", "combined"], b)]
    tally = collections.Counter()
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("KICAD_INTERCHANGE_JOBS", "4"))) as pool:
        for name, board, bad, bytes_off, notes in pool.map(compare, jobs):
            # Zones are filled anew before any exporter sees them, so that is counted by itself.
            word = "ZONES" if name == "zones" and bytes_off else "FAIL" if bad else "near" if bytes_off else "said" if notes else "ok"
            tally[word] += 1
            if notes: print(f"{word} {board}, {name}", *("    " + n for n in notes), sep="\n", flush=True)
    print(f"{len(jobs)} cases: {tally['ok']} the same, {tally['said']} with other messages only, {tally['near']} the same content in other bytes, {tally['FAIL']} different, {tally['ZONES']} with zones refilled another way")
    named = [next((b for b in boards if re.search(p, b.read_text(errors="replace"))), None) for p in (r'\(model "\$\{KICAD[^"]*\.wrl"', STEP_MODEL)]
    told = all([without_tools(cli, b) for b in dict.fromkeys(named) if b])
    sys.exit(bool(not told or tally["FAIL"] or tally["ZONES"]))


if __name__ == "__main__": main()
