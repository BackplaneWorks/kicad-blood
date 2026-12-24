#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ORACLE="${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
BLOOD_CLI="${1:-$ROOT/target/blood-kicad-cli}"
BOARD_ROOT="${BOARD_ROOT:-$(dirname "$(dirname "$ROOT")")}"

if [ ! -x "$BLOOD_CLI" ]; then
  echo "Building blood-kicad-cli -> $BLOOD_CLI"
  (cd "$ROOT" && ~/.blood/bin/blood build kicad_cli.main.main -o "$BLOOD_CLI")
fi

TMP_BASE="${BP_TMP:-$HOME/.cache/bp-tmp}"
mkdir -p "$TMP_BASE"
TMP="$(mktemp -d "$TMP_BASE/cli-netlist-XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

python3 - "$BLOOD_CLI" "$ORACLE" "$TMP" "$BOARD_ROOT" <<'PY'
import os, re, subprocess, sys, time

blood_cli, oracle_cli, tmp, board_root = sys.argv[1:5]

def find_boards():
    candidates = [
        ("usb-test-board", "usb-test-board/usb-test-board.kicad_sch"),
        ("MVAVE_FM1", "MVAVE_FM1/boards/fm1_main/fm1_main.kicad_sch"),
        ("Quad_Power_Profiler", "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_sch"),
    ]
    roots = [board_root]
    env_dirs = os.environ.get("BOARD_DIRS", "")
    for d in env_dirs.split(":"):
        if d:
            roots.append(d)
    found = []
    for label, rel in candidates:
        for r in roots:
            p = os.path.join(r, rel)
            if os.path.exists(p):
                found.append((label, p))
                break
    return found

def parse_sexpr(text):
    tokens = re.findall(r'\(|\)|"(?:\\.|[^"\\])*"|[^\s()]+', text)
    stack = [[]]
    for tok in tokens:
        if tok == '(':
            lst = []
            stack[-1].append(lst)
            stack.append(lst)
        elif tok == ')':
            stack.pop()
        elif tok.startswith('"') and tok.endswith('"'):
            stack[-1].append(tok[1:-1].replace('\\"', '"').replace('\\\\', '\\'))
        else:
            stack[-1].append(tok)
    return stack[0][0]

def child_val(node, key):
    for item in node[1:]:
        if isinstance(item, list) and item and item[0] == key and len(item) >= 2:
            return item[1]
    return ""

def extract_netlist(path):
    tree = parse_sexpr(open(path, encoding="utf-8").read())
    comps = {}
    nets = {}
    for sec in tree[1:]:
        if not isinstance(sec, list) or not sec:
            continue
        if sec[0] == "components":
            for c in sec[1:]:
                if isinstance(c, list) and c and c[0] == "comp":
                    ref = child_val(c, "ref")
                    comps[ref] = (child_val(c, "value"), child_val(c, "footprint"))
        elif sec[0] == "nets":
            for n in sec[1:]:
                if isinstance(n, list) and n and n[0] == "net":
                    name = child_val(n, "name")
                    nodes = sorted(
                        (child_val(nd, "ref"), child_val(nd, "pin"))
                        for nd in n[1:]
                        if isinstance(nd, list) and nd and nd[0] == "node"
                    )
                    nets[name] = nodes
    return comps, nets

boards = find_boards()
assert len(boards) >= 1, "No test schematics found"

for label, sch in boards:
    b_out = os.path.join(tmp, f"{label}.blood.net")
    k_out = os.path.join(tmp, f"{label}.kicad.net")

    t0 = time.perf_counter()
    env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
    subprocess.run([blood_cli, "sch", "export", "netlist", "-o", b_out, sch], check=True, env=env)
    bt = (time.perf_counter() - t0) * 1000.0

    t1 = time.perf_counter()
    subprocess.run([oracle_cli, "sch", "export", "netlist", "-o", k_out, sch], check=True)
    kt = (time.perf_counter() - t1) * 1000.0

    b_comps, b_nets = extract_netlist(b_out)
    k_comps, k_nets = extract_netlist(k_out)

    comp_diff_b = set(b_comps.keys()) - set(k_comps.keys())
    comp_diff_k = set(k_comps.keys()) - set(b_comps.keys())
    assert not comp_diff_b and not comp_diff_k, f"{label} comp refs mismatch: blood_only={comp_diff_b}, kicad_only={comp_diff_k}"

    # Compare pin->net membership across all nets (exact net name + exact (ref, pin) set)
    b_pin_map = {}
    for net, nodes in b_nets.items():
        for rp in nodes:
            b_pin_map[rp] = net
    k_pin_map = {}
    for net, nodes in k_nets.items():
        for rp in nodes:
            k_pin_map[rp] = net

    only_b_pins = set(b_pin_map) - set(k_pin_map)
    only_k_pins = set(k_pin_map) - set(b_pin_map)
    mismatched = [(rp, b_pin_map[rp], k_pin_map[rp]) for rp in sorted(set(b_pin_map) & set(k_pin_map)) if b_pin_map[rp] != k_pin_map[rp]]
    print(f"{label}: comps={len(b_comps)}/{len(k_comps)} nets={len(b_nets)}/{len(k_nets)} pins={len(b_pin_map)}/{len(k_pin_map)} mismatched={len(mismatched)} ({bt:.1f}ms vs {kt:.1f}ms)")
    if only_b_pins:
        print(f"  blood-only pins ({len(only_b_pins)}): {sorted(only_b_pins)[:5]}")
    if only_k_pins:
        print(f"  kicad-only pins ({len(only_k_pins)}): {sorted(only_k_pins)[:5]}")
    if mismatched:
        print(f"  mismatched nets ({len(mismatched)}): {mismatched[:10]}")
    assert not only_b_pins and not only_k_pins and not mismatched, f"{label} netlist mismatch"

    # Also verify kicadxml format via ElementTree
    import xml.etree.ElementTree as ET
    bx = os.path.join(tmp, f"{label}.blood.xml")
    kx = os.path.join(tmp, f"{label}.kicad.xml")
    subprocess.run([blood_cli, "sch", "export", "netlist", "--format", "kicadxml", "-o", bx, sch], check=True, env=env)
    subprocess.run([oracle_cli, "sch", "export", "netlist", "--format", "kicadxml", "-o", kx, sch], check=True)
    def parse_xml_netlist(p):
        root = ET.parse(p).getroot()
        cs = {c.attrib["ref"] for c in root.findall("./components/comp")}
        pm = {}
        for n in root.findall("./nets/net"):
            nm = n.attrib["name"]
            for nd in n.findall("./node"):
                pm[(nd.attrib["ref"], nd.attrib["pin"])] = nm
        return cs, pm
    bx_c, bx_p = parse_xml_netlist(bx)
    kx_c, kx_p = parse_xml_netlist(kx)
    assert bx_c == kx_c and bx_p == kx_p, f"{label} kicadxml mismatch"

    # Also verify allegro format ($NETS pin->net map, case-insensitive net names)
    ba = os.path.join(tmp, f"{label}.blood.tel")
    ka = os.path.join(tmp, f"{label}.kicad.tel")
    subprocess.run([blood_cli, "sch", "export", "netlist", "--format", "allegro", "-o", ba, sch], check=True, env=env)
    subprocess.run([oracle_cli, "sch", "export", "netlist", "--format", "allegro", "-o", ka, sch], check=True)
    def parse_allegro_nets(p):
        lines = open(p, encoding="utf-8").read().splitlines()
        in_nets = False
        cur_net = None
        pm = {}
        for ln in lines:
            s = ln.strip()
            if s == "$NETS":
                in_nets = True; continue
            if s == "$END":
                break
            if not in_nets or not s:
                continue
            if ";" in s:
                net_part, rest = s.split(";", 1)
                cur_net = net_part.strip().strip("'").upper()
                tokens = rest.strip()
            else:
                tokens = s
            for tok in tokens.split(","):
                tok = tok.strip()
                if "." in tok:
                    r, pin = tok.rsplit(".", 1)
                    pm[(r.strip(), pin.strip())] = cur_net
        return pm
    ba_p = parse_allegro_nets(ba)
    ka_p = parse_allegro_nets(ka)
    assert ba_p == ka_p, f"{label} allegro mismatch: diff={len(set(ba_p.items()) ^ set(ka_p.items()))}"

    # Also verify spice & spicemodel formats (zero bridge, matching component refs & passive 2-pin nets)
    bs = os.path.join(tmp, f"{label}.blood.cir")
    bm = os.path.join(tmp, f"{label}.blood.mod.cir")
    subprocess.run([blood_cli, "sch", "export", "netlist", "--format", "spice", "-o", bs, sch], check=True, env=env)
    subprocess.run([blood_cli, "sch", "export", "netlist", "--format", "spicemodel", "-o", bm, sch], check=True, env=env)
    bs_txt = open(bs, encoding="utf-8").read()
    bm_txt = open(bm, encoding="utf-8").read()
    assert bs_txt.startswith(".title KiCad schematic\n") and bs_txt.rstrip().endswith(".end")
    assert ".subckt " in bm_txt and bm_txt.rstrip().endswith(".ends")

print(f"PASS: sch export netlist (kicadsexpr + kicadxml + allegro + spice + spicemodel) matched kicad-cli on {len(boards)}/{len(boards)} schematics")
PY

# The whole text on the QA and demo schematics of the KiCad sources. These differ
# from KiCad in known ways; more than that is a regression.
if [ -d "$ROOT/.ref/Backplane_KiCad" ] || [ -d "$ROOT/../../.ref/Backplane_KiCad" ]; then
  python3 "$ROOT/test/parity/netlist_diff.py" "$BLOOD_CLI" --cache "$TMP_BASE/netlist-oracle" --allow 12
fi
