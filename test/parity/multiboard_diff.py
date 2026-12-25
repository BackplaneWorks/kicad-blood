#!/usr/bin/env python3
"""`kicad-cli multiboard` against KiCad: what is printed, what is refused, the exit code and every file written.

    multiboard_diff.py BLOOD_CLI [PROJECT_DIR]     default: KiCad's demo multiboard-mezzanine

Each case runs in its own copy of the project, one for each program, under paths of one length. The engine itself is
compared on damaged projects by pkg/pcbnew/mb_oracle.py; this is the command line around it.
"""
import concurrent.futures as cf, itertools, os, shutil, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
DEMO = "demos/multiboard-mezzanine"
# No bridge: what we cannot do ourselves has to fail here.
ENV = {**{k: v for k, v in os.environ.items() if k not in ("KICAD_CLI", "BLOOD_KICAD_BRIDGE")}, "BLOOD_KICAD_BRIDGE": "/nonexistent"}


def cases():
    sheets = ["system.kicad_mbsch", "system_conflicts.kicad_mbsch"]
    asked = [["erc"], ["erc", "--format", "json"], ["erc", "--format", "text"], ["erc", "--format=text"], ["erc", "--format", "odd"], ["erc", "--exit-code-violations"],
             ["erc", "--format", "text", "--exit-code-violations"], ["export-netlist"], ["export-bom"], ["export-bom", "--format", "csv"], ["export-bom", "--format", "json"],
             ["export-bom", "--format", "odd"], ["eco"], ["eco", "--direction", "import"], ["eco", "--direction", "push"], ["eco", "--direction", "odd"],
             ["eco", "--apply"], ["eco", "--direction", "push", "--apply"], ["eco", "--direction=push", "--apply"]]
    for a, s in itertools.product(asked, sheets):
        yield [[*a, s]]
        yield [[*a, "-o", "out.txt", s]]
        yield [[a[0], s, *a[1:], "--output=out.txt"]]
    for s in sheets:
        # What one change leaves behind is what the next command sees.
        push, take = ["eco", "--direction", "push", "--apply", s], ["eco", "--apply", s]
        yield [take, push, ["erc", s], ["eco", s], ["eco", "--direction", "push", s], ["export-netlist", s], ["export-bom", s]]
        yield [push, take, ["erc", s], push, take]
    asm = "system.kicad_mbasm"
    yield [["export-step", asm]]
    for f in ["gone.kicad_mbasm", "motherboard", sheets[0], "multiboard_system.kicad_pro", "empty.kicad_mbsch", "bytes.kicad_mbsch"]:
        yield [["export-step", f]]
        yield [["export-step", "-o", "out.step", f]]
        yield [["export-step", "--check-collisions", f]]
    yield [["export-step", "-o", "gone/out.step", asm]]
    yield [["export-step", "-o", "motherboard", asm]]
    for c in ["erc", "export-netlist", "export-bom", "eco"]:
        for f in ["gone.kicad_mbsch", "motherboard", "system.kicad_mbasm", "multiboard_system.kicad_pro", "motherboard/motherboard.kicad_pcb", "empty.kicad_mbsch", "bytes.kicad_mbsch"]:
            yield [[c, f]]
        yield [[c, "-o", "gone/out.txt", sheets[0]]]
        yield [[c, "-o", "motherboard", sheets[0]]]
        yield [[c, "ABS/" + sheets[0]]]
        yield [[c, "motherboard/../" + sheets[0]]]


def files(root):
    return {str(f.relative_to(root)): f.read_bytes() for f in sorted(root.rglob("*")) if f.is_file()}


def run(cli, name, project, commands, top):
    root = Path(top, name)
    shutil.copytree(project, root)
    (root / "empty.kicad_mbsch").write_bytes(b"")
    (root / "bytes.kicad_mbsch").write_bytes(b"\xff\x00(")
    said = []
    for c in commands:
        r = subprocess.run([cli, "multiboard", *[x.replace("ABS", str(root)) for x in c]], cwd=root, capture_output=True, env=ENV, timeout=60)
        said.append([x.replace(str(root).encode(), b"ROOT") for x in (r.stdout, r.stderr)] + [r.returncode])
    return said, {k: v.replace(str(root).encode(), b"ROOT") for k, v in files(root).items()}


def compare(mine, project, commands):
    with tempfile.TemporaryDirectory(prefix="mbcli-") as top:
        a, fa = run(ORACLE, "kicad", project, commands, top)
        b, fb = run(mine, "blood", project, commands, top)
    wrong = []
    for c, x, y in zip(commands, a, b):
        wrong += [f"{' '.join(c)}: {w}: KiCad {str(p)[:300]} | ours {str(q)[:300]}" for w, p, q in zip(("stdout", "stderr", "exit"), x, y) if p != q]
    wrong += [f"{commands}: file {k}: " + ("missing" if k not in fb else "extra" if k not in fa else "differs") for k in sorted(fa.keys() | fb.keys()) if fa.get(k) != fb.get(k)]
    codes = [x[2] for x in a]
    return wrong, codes


def main():
    mine = str(Path(sys.argv[1]).resolve())
    project = Path(sys.argv[2]) if len(sys.argv) > 2 else next(p / DEMO for p in (ROOT / ".ref/Backplane_KiCad", ROOT.parents[1] / ".ref/Backplane_KiCad", Path(os.environ.get("KICAD_REF", "/nonexistent"))) if (p / DEMO).is_dir())
    todo, bad, codes = list(cases()), 0, {}
    with cf.ThreadPoolExecutor(int(os.environ.get("P", 4))) as pool:
        for wrong, seen in pool.map(lambda c: compare(mine, project, c), todo):
            bad += bool(wrong)
            for c in seen:
                codes[c] = codes.get(c, 0) + 1
            for w in wrong:
                print("DIFF", w)
    print(f"{len(todo) - bad} of {len(todo)} multiboard cases the same; KiCad's exit codes {dict(sorted(codes.items()))}")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
