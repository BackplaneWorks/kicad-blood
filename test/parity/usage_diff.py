#!/usr/bin/env python3
"""Compare what KiCad says about how its commands are used: help, unknown options, wrong numbers, missing and extra files.

    usage_diff.py BLOOD_CLI            through the whole command line
    usage_diff.py ... --all             every option of every command, not only once by its name (6,500 calls of KiCad)
    usage_diff.py ... --keep FILE       saves KiCad's answers in FILE and uses those that are there
    usage_diff.py --probe PROBE        PROBE FILE answers every line of FILE (tab between words) at once

No case names a file that is there, so nothing is written.
"""
import concurrent.futures as cf, json, os, re, subprocess, sys, tempfile
from pathlib import Path

ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
ENV = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
TMP = tempfile.mkdtemp(prefix="usage_")


def key(args):
    return "".join("\t" + a for a in args)


def ask(cli, args):
    try:
        r = subprocess.run([cli, *args], cwd=TMP, capture_output=True, text=True, env=ENV, timeout=15)
    except subprocess.TimeoutExpired:
        return "timeout", "", ""
    return r.returncode, r.stdout, r.stderr


def commands():
    """Every command and its help, found by asking for it."""
    out, level = {}, [()]
    with cf.ThreadPoolExecutor(6) as pool:
        while level:
            below = []
            for c, (_, text, _) in zip(level, pool.map(lambda c: ask(ORACLE, [*c, "--help"]), level)):
                out[c] = text
                if "\nSubcommands:\n" in text:
                    below += [(*c, m) for m in re.findall(r"^  (\S+)", text.split("\nSubcommands:\n")[1], re.M)]
            level = below
    return out


NUMBERS = ["", "0", "5", "-5", "5x", "x", "1.5", "010", "08", "0x1f", "0xz", "0b11", "0b2", "99999999999", "-2147483648", "+5", " 5", "1e3", "1e999", ".5", "5.", "-.5e-3", "-x", "inf", "nan", "--", "-"]


def cases(all, every):
    out, known = [], set()

    def new(o):
        fresh = every or o not in known
        known.add(o)
        return fresh

    for c, text in all.items():
        c = list(c)
        leaf = "\nSubcommands:\n" not in text
        out += [c, [*c, "--help"], [*c, "nofile", "b", "c", "d", "e"]]
        if every or not leaf or c[-1] in ("svg", "render", "version", "mergetool"):
            out += [[*c, "-h"], [*c, "--nope"], [*c, "-z"], [*c, "--nope", "--help"], [*c, "--help=1"], [*c, "expor"], [*c, "-hh"], [*c, ""]]
            if leaf:
                out += [[*c, "nofile", "--nope=3"], [*c, "nofile", "-xh"], [*c, "--", "nofile"]]
        if not leaf or c == ["api-server"]:
            continue
        flags = re.findall(r"\[(--[\w-]+)\]", text.splitlines()[0])
        takes = re.findall(r"\[?(--[\w-]+) [A-Z]", text.splitlines()[0].split("[--help]")[1])
        for o in filter(new, flags):
            out += [[*c, o, o, "nofile"], [*c, f"{o}=1", "nofile", "--zz"]]
        for o in filter(new, takes):
            out += [[*c, o], [*c, o, "x", "y", "z", "w", "--zz"], [*c, o, "a", o, "b", "--zz"], [*c, f"{o}=a=b", "--zz"], [*c, o, "--zz"], [*c, f"{o}=", "--zz"]]
            if o in ("--dpi", "--scale", "--width", "--zoom", "--origin", "--precision", "--margin-mm", "--units", "--net-names", "--version", "--fold-percent"):
                out += [[*c, o, n, "--zz"] for n in NUMBERS]
        for s in filter(new, re.findall(r"^  (-\w), --", text, re.M)):
            out += [[*c, s, s, "nofile"], [*c, s + "q", "nofile"], [*c, s, "1", "--zz"]]
        if "--define-var" in text and every:
            out += [[*c, "-D", v, "nofile", "nofile2", "nofile3"] for v in ("a", "a=b")]
    out += [["pcb", "export", "svg", "-D", v, "nofile"] for v in ("a", "a=", "=b", "a=b=c", "", "==", "a=b")]
    out += [["pcb", "export", "svg", "--variant", "a", "--variant", "b", "-o", o, "nofile"] for o in ("x", "${VARIANT}", "")]
    out += [["pcb", "render", "--rotate", v, "--zz"] for v in ("-45,0,45", "-x,1", "-4", "1,2,3")]
    out += [[w] for w in ("bogus", "p", "sc", "versio", "PCB", "export")] + [["-v", "x"], ["--version", "--nope"], ["-vh"], ["pcb", "--version"], ["--help", "pcb", "drc"], ["pcb", "--help", "export", "svg", "nofile"], ["pcb", "--help", "export"]]
    out += [["pcb", "export", w] for w in ("sgv", "gerber", "ste", "jpg", "odb++")] + [[k, "export", "hpgl", "nofile"] for k in ("pcb", "sch")]
    seen, some = set(), []
    for a in out:
        # It would start and wait for calls.
        if a[:1] == ["api-server"] and not {"-h", "--help", "--nope", "--zz"} & set(a):
            a = [*a, "--zz"]
        if tuple(a) not in seen:
            seen.add(tuple(a))
            some.append(a)
    return some


def main():
    keep = None
    if "--keep" in sys.argv:
        i = sys.argv.index("--keep")
        keep = Path(sys.argv[i + 1])
        del sys.argv[i:i + 2]
    every = "--all" in sys.argv
    if every:
        sys.argv.remove("--all")
    probe = sys.argv[1] == "--probe"
    cli = str(Path(sys.argv[2 if probe else 1]).resolve())
    todo = cases(commands(), every)
    with cf.ThreadPoolExecutor(int(os.environ.get("P", "6"))) as pool:
        kept = json.loads(keep.read_text()) if keep and keep.exists() else {}
        new = [a for a in todo if key(a) not in kept]
        for i in range(0, len(new), 200):
            kept.update(zip((key(a) for a in new[i:]), pool.map(lambda a: ask(ORACLE, a), new[i:i + 200])))
            if keep:
                keep.write_text(json.dumps(kept))
        want = [tuple(kept[key(a)]) for a in todo]
        if probe:
            Path(TMP, "cases").write_text("\n".join("=" + key(a) for a in todo) + "\n")
            got = subprocess.run([cli, "cases"], cwd=TMP, capture_output=True, text=True).stdout.split("\x1d")[:-1]
            got = [None if g == "runs" else (int(g.split("\x1e")[0]), g.split("\x1e")[1], g.split("\x1e")[2] + ("\n" if g.split("\x1e")[2] else "")) for g in got]
        else:
            got = list(pool.map(lambda a: ask(cli, a), todo))
    assert len(got) == len(todo), (len(got), len(todo))
    bad = answered = 0
    for a, w, g in zip(todo, want, got):
        usage = "\nUsage: " in "\n" + w[1]
        answered += usage
        # What a command itself says about a file that isn't there is not looked at here.
        fine = not usage if g is None else g == w if usage or probe else "Usage: " not in g[1]
        if not fine:
            bad += 1
            if bad <= 25:
                show = lambda r: "runs" if r is None else f"{r[0]} {r[1].splitlines()[:1]} {r[2][:90]!r}"
                print(f"DIFF {a}\n     KiCad {show(w)}\n     ours  {show(g)}")
    print(f"{'PASS' if not bad else 'FAIL'}: {len(todo) - bad} of {len(todo)} alike, {answered} of them answered with the usage")
    sys.exit(bad != 0)


main()
