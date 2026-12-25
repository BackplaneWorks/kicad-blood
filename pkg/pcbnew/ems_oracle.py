"""KiCad's field simulator against ours: the same boards, the same random requests to its api-server.

  ems_oracle.py PROBE BOARD.kicad_pcb ... [--seed N] [--rounds N] [--runs N] [--jobs N] [--steps N] [--budget SECONDS] [--card] [--sabotage]

PROBE is `blood build drc_probe.check.main`. Boards are copied, never written. Drawings, settings,
ports, refusals and the file beside the board have to be equal; solved numbers may differ by
rounding before they are written to Touchstone, and the worst difference is printed. Runs are on the processor (backend cpu); with --card
they are on a graphics card if both programs find one, the processor otherwise.
--sabotage spoils our answers and counts how many of them are noticed."""
import argparse, json, math, os, random, re, struct, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor, as_completed
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../kicad_ipc/test"))
from kipc import fields, ld, one, varint
from zone_test import ORACLE, session

N = "kiapi.backplane.openems."
dbl = lambda n, v: varint(n << 3 | 1) + struct.pack("<d", v)
num = lambda n, v: varint(n << 3) + varint(int(v))
PORT = [("name", ld), ("x_mm", dbl), ("y_mm", dbl), ("width_mm", dbl), ("length_mm", dbl), ("z0_ohm", dbl),
        ("signal_layer", num), ("reference_layer", num), ("active", num), ("microstrip", num), ("net", ld), ("source_uuid", ld)]
SETTINGS = [("backend", ld), ("gpu_index", num), ("gpu_name", ld), ("cpu_threads", num), ("start_ghz", dbl), ("stop_ghz", dbl),
            ("points", num), ("cell_mm", dbl), ("padding_mm", dbl), ("graded_ratio", dbl), ("max_timesteps", num),
            ("end_criteria_db", dbl), ("boundary", ld), ("excitation", ld), ("density", ld), ("auto_ports", num)]
OUTCOME = {3: "backend", 4: "device_name", 5: "fallback", 6: "cell_count", 7: "timesteps", 16: "nx", 17: "ny", 18: "nz",
           19: "field_z_mm", 20: "field_samples", 21: "threads_used", 23: "dt_seconds", 24: "final_energy_db"}
BOOLS = {"selected", "active", "microstrip", "auto_ports", "fallback"}


DEVICE = [("backend", ld), ("name", ld), ("vendor", ld), ("compute_units", num), ("memory_bytes", num), ("selected", num), ("index", num)]


def packed(rows, patch):
    return b"".join(w(i + 1, patch[k]) for i, (k, w) in enumerate(rows) if k in patch)


def settings_bytes(p):
    return packed(SETTINGS, p) + b"".join(ld(17, packed(PORT, q)) for q in p.get("ports", []))


def value(w, v):
    if w == 1: return struct.unpack("<d", v)[0]
    if w == 0: return v - (1 << 64) if v >> 63 else v
    return v.decode()


def named(rows, b, unset):
    """A message as a dict; a number, text or flag that is not there is zero, except those in `unset`."""
    out = {k: ("" if w is ld else False if k in BOOLS else 0) for k, w in rows if k not in unset}
    for n, w, v in fields(b):
        if n <= len(rows):
            k = rows[n - 1][0]
            out[k] = bool(v) if k in BOOLS else value(w, v)
    return out


def theirs(b):
    out = {"settings": None, "ports": [], "s": [], "zin": [], "frequency_ghz": [], "devices": []}
    head = {n: 0.0 if n in (19, 23, 24) else 0 for n in OUTCOME}
    head.update({3: "", 4: "", 5: False})
    for n, w, v in fields(b):
        if n == 1:
            out["settings"] = named(SETTINGS, v, {"gpu_name"})
            out["settings"]["ports"] = [named(PORT, x, ()) for m, _, x in fields(v) if m == 17]
        elif n == 2: out["devices"].append(named(DEVICE, v, ()))
        elif n == 11: out["ports"].append(named(PORT, v, ()))
        elif n in (12, 13):
            q = [0.0] * (4 if n == 12 else 3)
            for m, t, x in fields(v): q[m - 1] = value(t, x)
            out["s" if n == 12 else "zin"].append(q)
        elif n == 10: out["frequency_ghz"] += list(struct.unpack("<%dd" % (len(v) // 8), v))
        elif n in OUTCOME: head[n] = bool(v) if n == 5 else value(w, v)
    out["head"] = {OUTCOME[n]: v for n, v in head.items()}
    return out


def ours(a):
    r = a["result"]
    s = dict(a["settings"])
    if s["gpu_name"] is None: s.pop("gpu_name")
    return {"settings": s, "devices": a["devices"], "ports": r["ports"], "frequency_ghz": r["frequency_ghz"], "head": {k: r[k] for k in OUTCOME.values()},
            "s": [[x["real"], x["imag"], x["db"], x["phase_deg"]] for x in r["s"]],
            "zin": [[x["real_ohm"], x["imag_ohm"], float(x["singular"])] for x in r["zin"]]}


def request(r, solve, steps, card=False):
    """A random patch. Now and then something in it is refused."""
    p = {"backend": "cpu", "cpu_threads": r.choice([1, 2, 3])}
    some = lambda q: r.random() < q
    if card: p.update(backend=r.choice(["auto", "gpu", "gpu"]), **r.choice([{}] * 9 + [{"gpu_index": 7}]))
    if some(.5): p["start_ghz"] = r.choice([0, .1, 1, 2.4, round(r.uniform(0, 8), 3)])
    if some(.5): p["stop_ghz"] = r.choice([10, 6, 20, round(r.uniform(.5, 40), 3)])
    if some(.3): p["cell_mm"] = r.choice([.25, .5, round(r.uniform(.1, 3), 3)])
    if some(.4): p["padding_mm"] = r.choice([3, 1, round(r.uniform(.2, 30), 2)])
    if some(.4): p["graded_ratio"] = r.choice([1.4, 1.05, 2.5, round(r.uniform(1.05, 3), 2)])
    if some(.6): p["density"] = r.choice(["coarse", "coarse", "medium", "fine", "custom"])
    if some(.5): p["boundary"] = r.choice(["pml_8", "mur", "pec", "pmc"])
    if some(.5): p["excitation"] = r.choice(["gaussian", "sinusoidal", "dirac"])
    if some(.3): p["end_criteria_db"] = r.choice([-40, -20, -6, -60.5])
    if solve or some(.3): p["max_timesteps"] = r.choice([100, 200, steps])
    if solve or some(.3): p["points"] = r.choice([5, 11, 21])
    if solve and "density" not in p and "cell_mm" not in p: p["density"] = "coarse"
    if some(.3): p["auto_ports"] = some(.7)
    if some(.4) and not p.get("auto_ports"):
        ohm = r.choice([50, 50, 75, .5])
        x, y = r.uniform(20, 160), -r.uniform(20, 120)
        p["ports"] = [{k: v for k, v in {
            "name": r.choice(["", "in <&>", "Ü"]), "x_mm": round(x + r.uniform(-9, 9), 3), "y_mm": round(y + r.uniform(-9, 9), 3),
            "width_mm": round(r.uniform(.05, 3), 2), "length_mm": round(r.uniform(.05, 3), 2), "signal_layer": r.choice([0] * 8 + [2, 4, 6]),
            "reference_layer": r.choice([2] * 8 + [4, 40, 0]), "z0_ohm": ohm if some(.95) else 100, "active": some(.5), "microstrip": some(.3),
            "net": r.choice(["", "GND"]), "source_uuid": ""}.items() if some(.8) or k in ("x_mm", "y_mm", "z0_ohm")} for _ in range(r.randint(1, 3))]
    if some(.04 if solve else .12):
        k, v = r.choice([("backend", "fpga"), ("points", 4), ("max_timesteps", 99), ("stop_ghz", 0), ("stop_ghz", 301), ("start_ghz", -1), ("cell_mm", .001),
                         ("padding_mm", .1), ("graded_ratio", 4), ("end_criteria_db", -1), ("boundary", "open"), ("excitation", "x"), ("density", ""),
                         ("cpu_threads", -1), ("cpu_threads", 5000), ("gpu_name", "no such"), ("start_ghz", math.nan), ("gpu_index", -1),
                         ("ports", [{"x_mm": 1, "y_mm": 1, "signal_layer": 3}]), ("ports", [{"x_mm": 3000, "y_mm": 1}]), ("ports", [{"x_mm": 1, "y_mm": 1}] * 65)])
        if not (isinstance(v, float) and math.isnan(v)): p[k] = v
    return p


def asks(r, a):
    """What to ask, in order: rounds of settings and drawings, then runs."""
    out = [{"op": "get"}]
    for i in range(a.rounds + a.runs):
        solve = i >= a.rounds
        op = "run" if solve else r.choice(["export", "export", "export", "set", "get"])
        # Touchstone needs a run too.
        lines = solve or op == "export" and a.runs > 0 and r.random() < .1
        q = {"op": op, "patch": request(r, lines, a.steps, a.card)}
        if q["op"] == "get": q.pop("patch")
        if q["op"] in ("run", "export"):
            q["xml"] = r.choice(["m.xml"] * 40 + ["m.txt", ".xml", ""])
            if lines: q["touchstone"] = r.choice(["m.s%dp" % (len(q["patch"].get("ports", [])) or 2)] * 8 + ["m.s1p", ""])
        out.append(q)
    return out


def side_file(r, text):
    """A file beside the board as somebody might have written it: chosen nets or items, some values of the wrong kind."""
    nets = sorted(set(re.findall(r'\(net (?:\d+ )?"([^"\\]+)"', text))) or [""]
    ids = re.findall(r'\(uuid "([^"]+)"', text) or [""]
    v = {"scope": r.choice([0, 1, 1, 2, 2, 7]), "selected_net_names": r.sample(nets, min(len(nets), r.randint(0, 3))),
         "selected_item_uuids": r.sample(ids, min(len(ids), r.randint(0, 40))), "use_global_solver_settings": r.random() < .3,
         "solver": {"f_stop_ghz": r.choice([5, 7.25]), "mesh_density": r.choice([0, 1, 3, 9]), "boundary_type": r.choice([0, 1, -4]), "backend": r.choice([0, 1, 2, 3]),
                    "airbox_padding_mm": 2, "output_field_dump": r.random() < .5}}
    if r.random() < .3: v["ports"] = [{"id": 4, "x_mm": 30, "y_mm": -30.5, "type": r.choice([0, 1, 2])}, 5, {"active": True, "reference_layer": 4}]
    for _ in range(r.random() < .3):
        at = r.choice([v, v["solver"]] + [q for q in v.get("ports", []) if isinstance(q, dict)])
        at[r.choice(list(at))] = r.choice([None, "x", [], {}, True, 1.5])
    s = json.dumps(v, indent=r.choice([None, 4]), ensure_ascii=False)
    if r.random() < .3:
        i = r.randrange(len(s))
        s = s[:i] + r.choice(["", "", ",", "}", "\\x", "tru", "\n", "1e999"]) + s[i + r.randint(0, 2):]
    return s


def close(a, b):
    """Greatest difference between two lists of samples."""
    return max((abs(x - y) for p, q in zip(a, b) for x, y in zip(p[:2], q[:2])), default=0.0)


def spoil(r, a):
    """One small change in our answer; gives its place."""
    if "error" in a:
        a["error"] += "."
        return "error"
    ways = ["points"] + [k for k in ("xml", "touchstone") if a["result"][k]] + (["s"] if a["result"]["s"] else []) + (["sidecar"] if a["sidecar"] else [])
    k = r.choice(ways)
    if k == "points": a["settings"]["points"] += 1
    elif k == "s": a["result"]["s"][r.randrange(len(a["result"]["s"]))]["real"] += 1e-5
    else:
        t = a if k == "sidecar" else a["result"]
        at = r.choice([i for i, c in enumerate(t[k]) if c.isdigit()])
        t[k] = t[k][:at] + str((int(t[k][at]) + 1) % 10) + t[k][at + 1:]
    return k


reasons, devices = {}, {}


def board(path, a):
    r = random.Random("%s %s" % (a.seed, "/".join(path.split("/")[-2:])))
    todo, answers, sides = asks(r, a), [], []
    with session(ORACLE, path) as (c, doc, copy):
        root, side = os.path.dirname(copy), os.path.splitext(copy)[0] + ".kicad_ems"
        text = open(copy).read()
        for q in todo:
            if r.random() < .15: open(side, "w").write(side_file(r, text))
            sides.append(open(side).read() if os.path.exists(side) else "")
            files = {k: os.path.join(root, q[k]) if q.get(k) else "" for k in ("xml", "touchstone")}
            for f in files.values():
                if f and os.path.exists(f): os.unlink(f)
            name = {"get": "GetOpenEmsSettings", "set": "SetOpenEmsSettings", "run": "RunOpenEmsSim", "export": "ExportOpenEms"}[q["op"]]
            body = ld(1, doc)
            if "patch" in q: body += ld(2, settings_bytes(q["patch"]))
            for i, k in ((3, "xml"), (4, "touchstone")):
                if files[k]: body += ld(i, files[k])
            t0 = time.monotonic()
            st, words, _, b = c.send(N + name, body)
            took = time.monotonic() - t0
            got = theirs(b) if st == "AS_OK" else {"error": words}
            for k, f in files.items(): got[k] = open(f).read() if f and st == "AS_OK" else ""
            got["sidecar"] = open(side).read() if q["op"] == "set" and st == "AS_OK" else ""
            got["took"] = took
            answers.append(got)
            q.update(files, path=copy, sidecar=sides[-1], cores=os.cpu_count())
        with tempfile.NamedTemporaryFile("w", suffix=".jsonl") as f:
            f.write("".join(json.dumps(q) + "\n" for q in todo))
            f.flush()
            p = subprocess.run([a.probe, "ems", copy, f.name], capture_output=True, text=True)
        if p.returncode: return path, len(todo), 0, 0, ["probe ended with %s %s" % (p.returncode, p.stderr[-200:])], 0.0, 0, (0, 0)
    bad, worst, caught, refused, solved, spent = [], 0.0, 0, 0, 0, [0.0, 0.0]
    for i, (q, t, line) in enumerate(zip(todo, answers, p.stdout.splitlines())):
        m, wrong, what = json.loads(line), [], ""
        if a.sabotage: what = spoil(r, m)
        if "error" in t or "error" in m:
            refused += 1
            reasons[t.get("error")] = reasons.get(t.get("error"), 0) + (q["op"] == "run")
            if t.get("error") != m.get("error"): wrong.append("refusal %r, KiCad %r" % (m.get("error"), t.get("error")))
        else:
            o = ours(m)
            o.update(xml=m["result"]["xml"], touchstone=m["result"]["touchstone"], sidecar=m["sidecar"])
            # KiCad makes up an id for what the file gives none.
            for x, y in zip(o["ports"] + o["settings"]["ports"], t["ports"] + t["settings"]["ports"]):
                if not x["source_uuid"]: y["source_uuid"] = ""
            for k in ("settings", "devices", "ports", "frequency_ghz", "head"):
                x, y = o[k], t[k]
                if isinstance(x, dict): wrong += ["%s.%s %r, KiCad %r" % (k, j, x.get(j), y.get(j)) for j in y if x.get(j) != y[j]]
                elif x != y: wrong.append("%s %.300r, KiCad %.300r" % (k, x, y))
            for k in ("xml", "sidecar"):
                if o[k] != t[k]:
                    x, y = o[k].split("\n"), t[k].split("\n")
                    at = next((j for j, (u, v) in enumerate(zip(x, y)) if u != v), min(len(x), len(y)))
                    wrong.append("%s line %d %.200r, KiCad %.200r" % (k, at + 1, x[at:at + 1], y[at:at + 1]))
            if o["touchstone"] != t["touchstone"]:
                x, y = o["touchstone"].split("\n"), t["touchstone"].split("\n")
                at = next((j for j, (u, v) in enumerate(zip(x, y)) if u != v), min(len(x), len(y)))
                wrong.append("touchstone line %d %.200r, KiCad %.200r" % (at + 1, x[at:at + 1], y[at:at + 1]))
            if len(o["s"]) != len(t["s"]) or len(o["zin"]) != len(t["zin"]): wrong.append("%d samples, KiCad %d" % (len(o["s"]), len(t["s"])))
            else:
                solved += bool(o["s"])
                devices[(o["head"]["device_name"] or "") if o["s"] else ""] = devices.get(o["head"]["device_name"] if o["s"] else "", 0) + 1
                if o["s"]: spent = [spent[0] + m["ms"] / 1000, spent[1] + t["took"]]
                d = close(o["s"], t["s"])
                if what == "": worst = max(worst, d)
                if d > a.slack: wrong.append("samples differ by %g" % d)
                for x, y in zip(o["zin"], t["zin"]):
                    if x[2] != y[2] or abs(x[0] - y[0]) + abs(x[1] - y[1]) > 1e-4 * (1 + abs(y[0]) + abs(y[1])) ** 2: wrong.append("impedance %s, KiCad %s" % (x, y)); break
        if a.sabotage:
            caught += bool(wrong)
            if not wrong: bad.append("#%d %s: spoiled %s went unnoticed" % (i, q["op"], what))
        elif wrong: bad.append("#%d %s %s: %s" % (i, q["op"], json.dumps(q.get("patch", {}))[:400], "; ".join(wrong)[:900]))
    return path, len(todo), refused, solved, bad, worst, caught, spent


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("probe"); ap.add_argument("boards", nargs="+")
    for k, v in (("seed", 1), ("rounds", 20), ("runs", 4), ("jobs", 2), ("steps", 700), ("budget", 3600)): ap.add_argument("--" + k, type=int, default=v)
    ap.add_argument("--slack", type=float, default=1e-6)
    ap.add_argument("--card", action="store_true")
    ap.add_argument("--sabotage", action="store_true")
    a = ap.parse_args()
    total, refused, solved, failed, worst, caught = 0, 0, 0, 0, 0.0, 0
    end, late, mine, kicad = time.monotonic() + a.budget, 0, 0.0, 0.0
    def safe(p):
        if time.monotonic() > end: return None
        try: return board(p, a)
        except Exception as e: return p, 0, 0, 0, ["%s: %s" % (type(e).__name__, e)], 0.0, 0, (0, 0)
    with ThreadPoolExecutor(a.jobs) as pool:
        for f in as_completed([pool.submit(safe, os.path.abspath(p)) for p in a.boards]):
            if f.result() is None:
                late += 1
                continue
            path, n, ref, sol, bad, w, c, spent = f.result()
            mine += spent[0]; kicad += spent[1]
            total += n; refused += ref; solved += sol; failed += len(bad); worst = max(worst, w); caught += c
            for b in bad[:4]: print("/".join(path.split("/")[-2:]), b, flush=True)
    print("%d boards, %d answers (%d refused alike or not, %d solved), %d differ, samples at most %.2g apart" % (len(a.boards) - late, total, refused, solved, failed, worst)
          + (", %d of %d spoiled answers noticed" % (caught, total) if a.sabotage else ""))
    print("solves took %.1f s, KiCad's %.1f s" % (mine, kicad) + ("; %d boards left out for time" % late if late else ""))
    print("solved on:", ", ".join("%d %s" % (n, w) for w, n in sorted(devices.items()) if w))
    print("runs refused:", ", ".join("%d %s" % (n, w) for w, n in sorted(reasons.items(), key=lambda x: -x[1]) if n))
    sys.exit(bool(failed) or (a.sabotage and caught != total))
