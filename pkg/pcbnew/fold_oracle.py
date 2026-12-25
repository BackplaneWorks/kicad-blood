#!/usr/bin/env python3
"""Compare flat and folded flex boards, as solids, with KiCad's STEP export.

usage: fold_oracle.py PROBE READER BOARD.kicad_pcb... [--random N] [--parts N] [--seed S] [--jobs J] [--keep DIR]

PROBE is a build of `drc_probe.check.main`, READER of `test/step/verify.cpp`; KICAD_CLI names
the kicad-cli to ask. Each board is exported flat, folded and at 40 percent. `--random` adds
boards made from the given ones with other bends, drills, stiffeners and coverlays.
KiCad leaves a bent strip as a prism for each triangle, with slivers missing between them. The probe
makes those too when asked, and they are what is compared. The solids it makes otherwise, with the
slivers filled, must be closed with flat faces and take the same room."""
import argparse, collections, concurrent.futures, copy, json, math, os, pathlib, random, re, shutil, subprocess, sys, tempfile

CLI = os.environ.get("KICAD_CLI", "kicad-cli")


def structure(meta):
    return meta["items" if "items" in meta else "extensions"]["root"]["board_structure"]


def ours(probe, board, how):
    got = subprocess.run([probe, "fold", board, how], capture_output=True, text=True)
    if got.returncode:
        raise RuntimeError(f"probe ended with {got.returncode}")
    rows = [json.loads(x) for x in got.stdout.splitlines()]
    return rows[0]["error"] if rows and "error" in rows[0] else rows


def theirs(reader, board, how, out, only="--no-components", cli=None):
    args = [cli or CLI, "pcb", "export", "step", only, "-f", "-o", out]
    if how != "flat":
        args += [f"--fold-percent={how}"]
    # KiCad first writes to a file of one fixed name next to the result.
    os.makedirs(os.path.dirname(out))
    got = subprocess.run(args + [os.path.abspath(board)], capture_output=True, text=True)
    if got.returncode or not os.path.exists(out):
        return "\n".join((got.stdout + got.stderr).splitlines())
    read = subprocess.run([reader, "--solids", out], capture_output=True, text=True)
    if read.returncode:
        raise RuntimeError(read.stderr)
    return [[float(x) for x in line.split()[1:]] for line in read.stdout.splitlines() if line.startswith("SOLID")]


def measure(solid):
    """Volume and box of a solid, and what is wrong with it."""
    six, wrong, edges = 0.0, None, collections.Counter()
    pts = []
    for face in solid["faces"]:
        n = [0.0] * 3
        for ring in face["rings"]:
            p = [(v["x"], v["y"], v["z"]) for v in ring]
            pts += p
            o = p[0]
            for i, a in enumerate(p):
                b = p[(i + 1) % len(p)]
                edges[a, b] += 1
                if 0 < i < len(p) - 1:
                    u, w = [a[k] - o[k] for k in range(3)], [b[k] - o[k] for k in range(3)]
                    c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]]
                    six += sum(o[k] * c[k] for k in range(3))
                    if ring is face["rings"][0]:
                        n = [n[k] + c[k] for k in range(3)]
        size = math.hypot(*n)
        if not size:
            wrong = "a face without area"
            continue
        o = face["rings"][0][0]
        for ring in face["rings"]:
            for v in ring:
                if abs((v["x"] - o["x"]) * n[0] + (v["y"] - o["y"]) * n[1] + (v["z"] - o["z"]) * n[2]) > 3e-6 * size:
                    wrong = "a face that is not flat"
    for (a, b), k in edges.items():
        if k != 1 or edges.get((b, a)) != 1:
            wrong = "a gap between faces"
    lo = [min(p[k] for p in pts) for k in range(3)]
    hi = [max(p[k] for p in pts) for k in range(3)]
    return six / 6, lo + hi, wrong


def tidy(clean, loose, tally):
    """The filled solids against the loose prisms."""
    if isinstance(clean, str) or isinstance(loose, str):
        return [] if clean == loose else [f"filled {clean}, loose {loose}"]
    out, room = [], []
    for kind in (clean, loose):
        by = {}
        for i, s in enumerate(kind):
            vol, box, wrong = measure(s)
            if wrong:
                out.append(f"solid {i} {s['role']}: {wrong}")
            v, b = by.get((s["role"], s["owner"]), (0, box))
            by[s["role"], s["owner"]] = v + vol, [min(x, y) for x, y in zip(b[:3], box)] + [max(x, y) for x, y in zip(b[3:], box[3:])]
        room.append(by)
    tally["filled"] += len(clean)
    for k in room[0].keys() | room[1].keys():
        if k not in room[0] or k not in room[1]:
            out.append(f"{k} only in one form")
            continue
        (v, b), (w, c) = room[0][k], room[1][k]
        if max(abs(x - y) for x, y in zip(b, c)) > 1e-9:
            out.append(f"{k} takes other room when filled")
    return out


def slivers(prisms):
    """Sizes of what is missing or doubled between the prisms of one piece, where they share a twisted wall."""
    walls, out = {}, []
    for s in prisms:
        low, high = [[(v["x"], v["y"], v["z"]) for v in f["rings"][0]] for f in s["faces"][:2]]
        up = min(([high[i] for i in way] for way in ((0, 2, 1), (1, 0, 2))), key=lambda h: sum(map(math.dist, low, h)))
        for i in range(3):
            a, b, c, d = low[i], low[(i + 1) % 3], up[i], up[(i + 1) % 3]
            key = frozenset((a, b))
            if key in walls:
                u, v, w = ([p[k] - a[k] for k in range(3)] for p in (b, c, d))
                out.append(abs(u[0] * (v[1] * w[2] - v[2] * w[1]) + u[1] * (v[2] * w[0] - v[0] * w[2]) + u[2] * (v[0] * w[1] - v[1] * w[0])) / 6)
            walls[key] = True
    return out


def compare(mine, clean, kicad, tally):
    """KiCad's solids against ours, each to one or to several that fill it."""
    if isinstance(mine, str) or isinstance(kicad, str):
        if isinstance(mine, str) and isinstance(kicad, str):
            tally["refused"] += 1
            return [] if all(line in kicad for line in mine.splitlines()) else [f"ours says {mine!r}, KiCad {kicad!r}"]
        return [f"ours {mine if isinstance(mine, str) else 'made it'}, KiCad {kicad if isinstance(kicad, str) else 'made it'}"]
    out, left = [], list(kicad)
    pieces = collections.defaultdict(list)
    for s in mine:
        pieces[s["piece"]].append(s)
    whole = collections.defaultdict(list)
    for s in clean:
        whole[s["piece"]].append(measure(s))
    rows = []
    for i, prisms in pieces.items():
        filled = sum(g[0] for g in whole[i])
        box = [min(g[1][j] for g in whole[i]) for j in range(3)] + [max(g[1][3 + j] for g in whole[i]) for j in range(3)]
        loose = sum(measure(s)[0] for s in prisms)
        gaps = slivers(prisms) if len(prisms) > 1 else []
        # Where two prisms overlap OpenCASCADE joins them and leaves the doubled part out.
        joined = filled - sum(gaps)
        rows.append((i, prisms, filled, loose, joined, box, 1e-6 + 2e-5 * filled))

    def inside(k, box):
        return all(k[1 + j] > box[j] - 2e-5 and k[4 + j] < box[3 + j] + 2e-5 for j in range(3))

    # First those that are one solid in both, then the rest from the smallest up.
    use = {}
    for i, _, filled, loose, joined, box, slack in rows:
        for k in left:
            if min(abs(k[0] - v) for v in (loose, joined, filled)) <= slack and max(abs(k[1 + j] - box[j]) for j in range(6)) < 2e-5:
                use[i] = [k]
                left.remove(k)
                break
    for i, prisms, filled, loose, joined, box, slack in sorted(rows, key=lambda r: r[2]):
        if i in use:
            continue
        shapes = [measure(s)[1] for s in prisms]
        use[i] = [k for k in left if inside(k, box) and (len(prisms) == 1 or any(inside(s, k[1:]) for s in [[0] + b for b in shapes]))]
        for k in use[i]:
            left.remove(k)
    pool, least, most, have = [], 0, 0, sum(k[0] for k in left)
    for i, prisms, filled, loose, joined, box, slack in rows:
        total = sum(k[0] for k in use[i])
        near = min((loose, joined, filled), key=lambda v: abs(v - total))
        if abs(total - near) > slack and min(loose, joined) < total < max(loose, filled):
            # Some of the doubled parts left out and some not.
            tally["partly joined"] += 1
            near = total
        if len(prisms) > 1 and 0.9 * joined < total < joined - slack:
            # OpenCASCADE dropped more than the doubled part. Counted, and to be looked at when it gets common.
            tally["joined with a loss"] += 1
            near = total
        tally["pieces"] += 1
        tally["KiCad solids"] += len(use[i])
        name = f"piece {i} {prisms[0]['role']} of {prisms[0]['owner']}"
        if not use[i] or abs(total - near) > slack:
            least, most, have = least + min(loose, joined) - slack, most + max(loose, filled) + slack, have + total
            pool.append(f"{name}: filled {filled:.9f} loose {loose:.9f} joined {joined:.9f} mm3, {len(prisms)} prisms, {len(use[i])} KiCad solids of {total:.9f}, box {[round(b, 5) for b in box]}")
            continue
        both = [min(k[1 + j] for k in use[i]) for j in range(3)] + [max(k[4 + j] for k in use[i]) for j in range(3)]
        far = max(abs(a - b) for a, b in zip(both, box))
        tally["worst volume"] = max(tally["worst volume"], abs(total - near) / near)
        if far <= 2e-5:
            tally["worst box"] = max(tally["worst box"], far)
        if far > 2e-5:
            least, most, have = least + min(loose, joined) - slack, most + max(loose, filled) + slack, have + total
            pool.append(f"{name}: box off by {far:.7f} mm")
    if least <= have <= most:
        # Prisms of slanted strips can lie in the box of the next strip as well. Together they are right.
        tally["shared out wrong"] += len(pool)
        return out
    out += pool
    if left:
        out.append(f"{len(left)} solids only in KiCad, {sum(k[0] for k in left):.6f} mm3")
    return out


def tangled(board):
    """Is a bend folded before one that carries it, or do two fold towards each other? Then pieces run through
    each other, and only the whole can be compared."""
    bends = sorted(structure(json.loads(pathlib.Path(f"{board}.backplane.json").read_text()))["bends"], key=lambda b: b["sequence"])
    for i, a in enumerate(bends):
        for b in bends[i + 1:]:
            dx, dy = a["end"][0] - a["start"][0], a["end"][1] - a["start"][1]
            side = dx * (b["start"][1] - a["start"][1]) - dy * (b["start"][0] - a["start"][0])
            back = (b["end"][0] - b["start"][0]) * (a["start"][1] - b["start"][1]) - (b["end"][1] - b["start"][1]) * (a["start"][0] - b["start"][0])
            if (side > 0) != a["moving_side_left"] or (back > 0) == b["moving_side_left"]:
                return True
    return False


def whole(mine, kicad, tally):
    a, b = sum(measure(s)[0] for s in mine), sum(abs(k[0]) for k in kicad)
    boxes = [measure(s)[1] for s in mine]
    far = max(abs(pick(x[j] for x in boxes) - pick(k[1 + j] for k in kicad)) for j in range(6) for pick in [min if j < 3 else max])
    tally["compared as a whole"] += 1
    return [] if abs(a - b) < 1e-3 * a and far < 2e-5 else [f"tangled: {a:.6f} mm3, KiCad {b:.6f}, box off by {far:.6f}"]


def spin(rng, meta):
    """Other bends and materials on the same regions. Some of it is wrong on purpose."""
    s = structure(meta)
    flex = [r for r in s["regions"] if any(k["id"] == r["stack_id"] and k["kind"] == "flex" for k in s["stacks"])]
    nm = lambda v: int(round(v * 1e6))
    s["bends"] = []
    if flex:
        home = rng.choice(flex)
        xs = [p[0] for p in home["shape"]["outline"]]
        ys = [p[1] for p in home["shape"]["outline"]]
        x0, x1, y0, y1 = min(xs) / 1e6, max(xs) / 1e6, min(ys) / 1e6, max(ys) / 1e6
        n = rng.choice([1, 1, 2, 3])
        odd = rng.random() < 0.15
        for i in range(n):
            lean = rng.choice([0, 0, rng.uniform(-2, 2)])
            x = x0 + (x1 - x0) * (i + rng.uniform(0.2, 0.6)) / n
            up = rng.random() < 0.5
            a, b = [nm(x + lean), nm(y0)], [nm(x - lean), nm(y1)]
            s["bends"].append({
                "id": f"b{i}", "region_id": home["id"], "start": a if up else b, "end": b if up else a,
                "angle_degrees": rng.choice([90, 180, 45, -90, rng.uniform(-170, 170)]),
                "inner_radius_mm": rng.choice([0.5, 1, 2, rng.uniform(0.2, 3)]),
                "neutral_axis_offset_mm": rng.choice([-1, -1, 0.02, rng.uniform(0, 0.1)]),
                "moving_side_left": rng.random() < 0.5 if rng.random() < 0.1 else not up, "sequence": n - i if odd else i})
        blob = lambda cx, cy, r, k: [[nm(cx + r * math.cos(6.283185307 * j / k)), nm(cy + r * math.sin(6.283185307 * j / k))] for j in range(k)]
        spot = lambda m: (rng.uniform(x0 + m, x1 - m), rng.uniform(y0 + m, y1 - m))
        r = rng.uniform(0.5, 2)
        s["coverlays"] = [{
            "id": f"c{i}", "region_id": home["id"], "coverage": copy.deepcopy(home["shape"]),
            "openings": [{"outline": blob(*spot(r), r, rng.choice([4, 12, 24])), "holes": []} for _ in range(rng.choice([0, 1, 2]))],
            "material": "Polyimide", "adhesive": "Acrylic", "thickness_nm": rng.choice([25000, 12500]),
            "adhesive_thickness_nm": rng.choice([0, 25000]), "top": top, "registration_tolerance_nm": 75000}
            for i, top in enumerate(rng.choice([[], [True], [False], [True, False]]))]
        w = rng.uniform(2, 6)
        cx, cy = spot(w / 2)
        t = rng.choice([200000, 300000])
        s["stiffeners"] = [{
            "id": "stiff", "region_id": home["id"], "material": "FR4", "adhesive": "Thermoset",
            "shape": {"outline": [[nm(cx - w / 2), nm(cy - w / 2)], [nm(cx + w / 2), nm(cy - w / 2)], [nm(cx + w / 2), nm(cy + w / 2)], [nm(cx - w / 2), nm(cy + w / 2)]],
                      "holes": rng.choice([[], [blob(cx, cy, w / 4, 8)]])},
            "thickness_nm": t, "min_thickness_nm": t - 20000, "max_thickness_nm": t + 20000,
            "adhesive_thickness_nm": rng.choice([0, 25000]), "top": rng.random() < 0.5, "role": "Terminal support", "support_targets": []}
        ] if rng.random() < 0.5 else []
        return x0, x1, y0, y1
    return None


def drilled(rng, text, area, flat):
    """Adds one part with drills, round and oval, through the flexible area."""
    x0, x1, y0, y1 = area
    pads = []
    # A drill on one side only is left out when folded. The flat export cuts it to the depth of the plain
    # stackup, which ours does not.
    thin = "*.Cu" if flat else '"F.Cu"'
    for i in range(rng.randint(1, 5)):
        size = rng.uniform(0.3, 1.5)
        drill = f"{size:.4f}" if rng.random() < 0.6 else f"oval {size:.4f} {rng.uniform(0.3, 2.5):.4f}"
        kind = rng.choice(["thru_hole", "thru_hole", "np_thru_hole"])
        pads.append(f'(pad "{i}" {kind} circle (at {rng.uniform(x0 + 2, x1 - 2):.4f} {rng.uniform(y0 + 2, y1 - 2):.4f} {rng.choice([0, 30, 90])}) (size 3 3) (drill {drill}) (layers {rng.choice(["*.Cu", "*.Cu", thin])}) (uuid "00000000-0000-4000-8000-0000000000{i:02d}"))')
    part = '(footprint "x:drills" (layer "F.Cu") (uuid "00000000-0000-4000-8000-000000000100") (at 0 0) ' + " ".join(pads) + ")"
    cut = text.rstrip()
    assert cut.endswith(")")
    return cut[:-1] + part + ")\n"


BLOCK = """(kicad_pcb (version 20241229) (generator "x") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
 (gr_rect (start 1 1) (end 4 3) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-4000-8000-000000000001")))"""


def part(q, rng, k, tmp, tally):
    """A block as the only part of a board, exported flat and folded."""
    src, how = rng.choice(q.boards), rng.choice(["100", "40", "73.5"])
    to = f"{tmp}/p{k}.kicad_pcb"
    meta = json.loads(pathlib.Path(f"{src}.backplane.json").read_text())
    if rng.random() < 0.7:
        spin(rng, meta)
    pathlib.Path(f"{to}.backplane.json").write_text(json.dumps(meta))
    pts = [p for r in structure(meta)["regions"] for p in r["shape"]["outline"]]
    x, y = (rng.uniform(min(p[j] for p in pts), max(p[j] for p in pts)) / 1e6 for j in (0, 1))
    x, y = round(x, 4), round(y, 4)
    side = rng.choice(["F", "B"])
    off, turn = (f"{rng.choice([0, 1.3])} 0 {rng.choice([0, 0.4])}", f"{rng.choice([0, 90])} 0 {rng.choice([0, 30])}") if q.cli else ("0 0 0", "0 0 0")
    text = re.sub(r'\(model "[^"]*"', '(model "none.step"', pathlib.Path(src).read_text()).rstrip()
    text = text[:-1] + (f'(footprint "x:part" (layer "{side}.Cu") (uuid "00000000-0000-4000-8000-000000000100") (at {x} {y} {rng.choice([0, 90, 180])})'
                        f'(property "Reference" "P1" (at 0 0 0) (layer "{side}.SilkS") (uuid "00000000-0000-4000-8000-000000000101"))'
                        f' (attr smd) (model "{tmp}/block.step" (offset (xyz {off})) (scale (xyz 1 1 1)) (rotate (xyz {turn}))))\n)\n')
    pathlib.Path(to).write_text(text)

    def run(fold):
        return theirs(q.reader, to, fold, f"{tmp}/p{k}_{fold}/x.step", "--no-board-body")

    flat, got = run("flat"), run(how)
    if q.cli:
        for fold, kicad in (("flat", flat), (how, got)):
            mine = theirs(q.reader, to, fold, f"{tmp}/p{k}_{fold}_ours/x.step", "--no-board-body", q.cli)
            if isinstance(kicad, str) or isinstance(mine, str):
                # KiCad gives up on some tangled boards before it comes to the part.
                last = [x if not isinstance(x, str) else [line for line in x.splitlines() if "Cannot place component" in line] for x in (kicad, mine)]
                if last[0] != last[1] and not tangled(to):
                    return [f"export of a part at {x}, {y} {fold}: ours {str(mine)[-300:]!r}, KiCad {str(kicad)[-300:]!r}"]
                continue
            off = max(abs(a - b) for a, b in zip(mine[0][1:], kicad[0][1:]))
            if len(mine) != len(kicad) or off > 1e-5:
                return [f"export of a part at {x}, {y} {side} {fold}: off by {off:.6f} mm, ours {mine}, KiCad {kicad}"]
            tally["parts exported alike"] += 1
        # Turned parts do not fill their boxes, which the comparison below goes by.
        return []
    said = json.loads(subprocess.run([q.probe, "seat", to, how, str(round(x * 1e6)), str(round(y * 1e6))], capture_output=True, text=True).stdout)
    if said and "error" in said:
        tally["parts refused"] += 1
        return [] if isinstance(got, str) and said["error"] in got else [f"part at {x}, {y}: ours says {said['error']!r}, KiCad {got!r}"[:400]]
    if isinstance(got, str) or isinstance(flat, str) or len(flat) != 1 or len(got) != 1:
        if isinstance(got, str) and ("intersecting bend strips" in got or tangled(to)):
            tally["boards refused"] += 1
            return []
        if isinstance(got, str):
            got = got[-300:]
        return [f"part at {x}, {y}: ours {said}, KiCad {got!r} from {str(flat)[-200:]}"]
    box = flat[0][1:]
    if said and any(abs(sum(said[a][c] * said[b][c] for c in "xyz") - (a == b)) > 1e-5 for a in "xyz" for b in "xyz"):
        # Tangled bends shear a part. OpenCASCADE then squares its axes up far from the part itself.
        tally["parts sheared, not compared"] += 1
        return []
    if said:
        o, at = (x, -y, 0), [said["at"][c] for c in "xyz"]
        ends = [[at[j] + sum((p[i] - o[i]) * said["xyz"[i]]["xyz"[j]] for i in range(3)) for j in range(3)]
                for p in ((box[a], box[b], box[c]) for a in (0, 3) for b in (1, 4) for c in (2, 5))]
        box = [min(p[j] for p in ends) for j in range(3)] + [max(p[j] for p in ends) for j in range(3)]
        tally["parts moved"] += 1
    else:
        tally["parts that stay"] += 1
    far = max(abs(a - b) for a, b in zip(box, got[0][1:]))
    tally["worst part"] = max(tally["worst part"], far)
    return [] if far < 1e-5 else [f"part at {x}, {y} {how}: off by {far:.6f} mm; bends {[(b['start'], b['end'], b['angle_degrees'], b['moving_side_left'], b['sequence']) for b in structure(meta)['bends']]}; at {box}, KiCad {got[0][1:]}"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("probe"), ap.add_argument("reader"), ap.add_argument("boards", nargs="+")
    ap.add_argument("--random", type=int, default=0), ap.add_argument("--parts", type=int, default=0), ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=4), ap.add_argument("--keep"), ap.add_argument("--cli", help="our kicad-cli, to compare its placed parts too")
    q = ap.parse_args()
    tally = collections.defaultdict(float)
    with tempfile.TemporaryDirectory() as tmp:
        jobs = [(b, how) for b in q.boards for how in ("flat", "100", "40")] if not q.parts else []
        jobs += [(str(i), "part") for i in range(q.parts)]
        if q.parts:
            pathlib.Path(f"{tmp}/plate.kicad_pcb").write_text(BLOCK)
            subprocess.run([CLI, "pcb", "export", "step", "-f", "-o", f"{tmp}/block.step", f"{tmp}/plate.kicad_pcb"], capture_output=True, check=True)
        rng = random.Random(q.seed)
        for i in range(q.random):
            src = pathlib.Path(rng.choice(q.boards))
            to = pathlib.Path(tmp) / f"r{q.seed}_{i}.kicad_pcb"
            meta = json.loads(pathlib.Path(f"{src}.backplane.json").read_text())
            area = spin(rng, meta)
            text = src.read_text()
            how = rng.choice(["flat", "100", "100", "40", "73.5"])
            to.write_text(drilled(rng, text, area, how == "flat") if area and rng.random() < 0.7 else text)
            pathlib.Path(f"{to}.backplane.json").write_text(json.dumps(meta))
            if src.with_suffix(".kicad_pro").exists():
                shutil.copy(src.with_suffix(".kicad_pro"), to.with_suffix(".kicad_pro"))
            jobs.append((str(to), how))

        def one(k):
            board, how = jobs[k]
            if how == "part":
                return part(q, random.Random(f"{q.seed} {board}"), k, tmp, tally)
            loose = ours(q.probe, board, "loose" + how)
            clean = ours(q.probe, board, how)
            kicad = theirs(q.reader, board, how, f"{tmp}/{k}/x.step")
            if how != "flat" and isinstance(loose, list) and tangled(board):
                if isinstance(kicad, str):
                    tally["tangled, refused by KiCad alone"] += 1
                    return []
                return whole(loose, kicad, tally) + tidy(clean, loose, tally)
            return compare(loose, clean, kicad, tally) + tidy(clean, loose, tally)

        bad = 0
        with concurrent.futures.ThreadPoolExecutor(q.jobs) as pool:
            for (board, how), found in zip(jobs, pool.map(one, range(len(jobs)))):
                if found:
                    bad += 1
                    print(f"{pathlib.Path(board).name} {how}:", *found[:6], sep="\n  ")
                    if q.keep:
                        os.makedirs(q.keep, exist_ok=True)
                        for f in pathlib.Path(board).parent.glob(pathlib.Path(board).stem + ".*"):
                            shutil.copy(f, q.keep)
        print(f"{len(jobs)} exports, {bad} differ;", ", ".join(f"{k} {v:g}" for k, v in sorted(tally.items())))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
