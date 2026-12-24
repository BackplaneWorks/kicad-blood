"""GetPlan's derived data (audit warnings, bus lengths, progress, stackup text)
against KiCad's own api-server, on made-up plans over real boards.

  plan_audit_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written

Each board is asked as it is, and again with other layer kinds, without its
stackup, with a dielectric in two parts and with one net's tracks gone."""
import json, random, re, shutil, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from kipc import ld, one
from plan_route_test import PLAN, nets_of, without_tracks
from zone_test import ORACLE, session

PLANS = 60
# KiCad's server keeps some 26 MB of every reopened board, so it is started again after so many.
SESSION = 8


def plan_of(rng, nets, layers):
    """A plan on a coarse grid, so that paths also touch, overlap and repeat points."""
    step = rng.choice([1, 2.5, 0.731])
    spot = lambda: [round(100 + rng.randrange(9) * step, 6), round(60 + rng.randrange(7) * step, 6)]
    loose = lambda: [round(rng.uniform(90, 130), 6), round(rng.uniform(50, 80), 6)]
    path = lambda: [rng.choice([spot, spot, loose])() for _ in range(rng.randint(2, 5))]
    groups = [dict(id=f"g{i}", name=rng.choice(["", f"bus {i}", "Ünï"]), status=rng.choice(["proposed", "approved"]),
                   nets=[rng.choice(nets + ["/gone", "/also gone"]) for _ in range(rng.randint(0, 9))]) for i in range(rng.randint(0, 4))]
    for g in groups:
        if rng.random() < 0.3:
            del g["name"]
    state = lambda: rng.choice(["proposed", "approved", "approved", "rejected", "routed", "verified", "failed", "routing"])
    corridors = []
    for i in range(rng.randint(0, 6)):
        c = dict(id=f"c{i}", group=f"g{rng.randrange(5)}", layer=rng.choice(layers), path=path(), order=i, status=state())
        if rng.random() < 0.8:
            c["width"] = round(rng.choice([0, 0.3, 0.6, 1.2, 2.4]) * rng.choice([1, 0.98, 0.985]), 6)
        if rng.random() < 0.2:
            c["edited"] = True
        if rng.random() < 0.3:
            c["progress"] = dict(routed=1, total=3)
        corridors.append(c)
    square = [[100, 60], [104, 60], [104, 64], [100, 64]]
    planes = [dict(id=f"p{i}", layer=rng.choice(layers), net=rng.choice(nets), outline=[square], status=state(), edited=rng.random() < 0.3)
              for i in range(rng.randint(0, 2))]
    splits = [dict(id=f"s{i}", layer=rng.choice(layers), path=path(), gap=0.3) for i in range(rng.randint(0, 2))]
    return dict(format=1, revision=1, groups=groups, corridors=corridors, planes=planes, splits=splits)


def variants(board, root, rng):
    text = Path(board).read_text()
    names = re.findall(r'\n\t\t\(\d+ "([^"]+\.Cu)" \w+', text)
    kinds = lambda t: re.sub(r'(\n\t\t\(\d+ "[^"]+\.Cu") \w+', lambda m: m[1] + " " + rng.choice(["signal", "power", "power", "mixed"]), t)
    bare = lambda t: re.sub(r"\n\t\t\(stackup\n.*?\n\t\t\)", "", t, flags=re.S)
    split = lambda t: re.sub(r'(\(type "(?:prepreg|core)"\)(?:\n\t\t\t\t\(color [^\n]*)?\n\t\t\t\t\(thickness [\d.]+\)(?:\n\t\t\t\t\((?!thick)[^\n]*)*)',
                             r"\1\n\t\t\t\taddsublayer\n\t\t\t\t(thickness 0.0506)", t, count=1)
    made = {"as it is": text, "kinds": kinds(text), "kinds, no stackup": kinds(bare(text)), "kinds, two parts": kinds(split(text)),
            "tracks gone": without_tracks(board, root)[0].read_text()}
    for i, (what, t) in enumerate(made.items()):
        folder = Path(root) / str(i)
        folder.mkdir()
        copy = folder / Path(board).name
        copy.write_text(t)
        for ext in (".kicad_pro", ".kicad_dru"):
            if Path(board).with_suffix(ext).exists():
                shutil.copy(Path(board).with_suffix(ext), folder)
        yield what, copy, sorted(nets_of(text)), names


def answers(argv, board, plans):
    if len(plans) > SESSION:
        return answers(argv, board, plans[:SESSION]) + answers(argv, board, plans[SESSION:])
    out = []
    with session(argv, board) as (c, doc, path):
        for p in plans:
            Path(path).with_suffix(".kicad_plan").write_text(json.dumps(p))
            assert c.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
            st, why, _, b = c.send(PLAN + "GetPlan", ld(1, doc) + b"\x10\x01")
            assert st == "AS_OK", (st, why)
            out.append(json.loads(one(b, 1))["derived"])
    return out


def unlike(a, b, at=""):
    """Paths where two answers differ."""
    if isinstance(a, dict) and isinstance(b, dict):
        return [x for k in sorted(a.keys() | b.keys()) for x in unlike(a.get(k), b.get(k), f"{at}/{k}")]
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        return [x for i, (p, q) in enumerate(zip(a, b)) for x in unlike(p, q, f"{at}/{i}")]
    return [] if a == b else [(at, a, b)]


def compare(server, board):
    bad, seen, count = [], {}, 0
    rng = random.Random(Path(board).stem)
    with tempfile.TemporaryDirectory(prefix="audit-") as root, ThreadPoolExecutor(2) as pool:
        for what, copy, nets, layers in variants(board, root, rng):
            many = PLANS if len(nets) < 150 else PLANS // 4
            plans = [plan_of(rng, nets, layers) for _ in range(many if what == "as it is" else 2)]
            count += len(plans)
            mine, ref = pool.submit(answers, [server], copy, plans), pool.submit(answers, ORACLE, copy, plans)
            for p, a, b in zip(plans, mine.result(), ref.result()):
                bad += [(what, *x) for x in unlike(a, b)]
                for w in b["audit"]["warnings"]:
                    seen[w["kind"]] = seen.get(w["kind"], 0) + 1
    print(f"{Path(board).stem}: {count} plans, KiCad warns of {json.dumps(seen)};", "all equal" if not bad else f"{len(bad)} DIFFER")
    for what, at, a, b in bad[:8]:
        print("  ", what, at, "\n     ours ", str(a)[:300], "\n     KiCad", str(b)[:300])
    return len(bad)


if __name__ == "__main__":
    with ThreadPoolExecutor(3) as pool:
        sys.exit(1 if sum(pool.map(lambda b: compare(sys.argv[1], b), sys.argv[2:])) else 0)
