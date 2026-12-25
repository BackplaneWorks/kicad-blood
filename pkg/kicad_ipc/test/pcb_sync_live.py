"""The pcb-sync-3d commands against KiCad's own api-server on a board made here.

  pcb_sync_live.py SERVER"""
import base64, hashlib, os, re, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from kipc import Client, RUNTIME, ld, varint

ORACLE = [RUNTIME + "/bin/kicad-cli", "api-server"]
SHARE = RUNTIME + "/share/kicad"
PRETTY = SHARE + "/footprints/Resistor_SMD.pretty"
PART = "R_0201_0603Metric"
STEP = "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/%s.step" % PART
NS = "kiapi.backplane."


def footprint(i, ref, model, extra="", attr="smd"):
    """A part with less in it than the library's, so an update has work to do."""
    u = lambda k: "%08x-0000-4000-8000-%012x" % (i, k)
    shape = '(model "%s" (offset (xyz 0 0 0.1)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90)))' % model if model else ""
    return f'''(footprint "Resistor_SMD:{PART}" {extra} (layer "F.Cu") (uuid "{u(1)}") (at {10 * i} 20 {90 * (i % 2)})
 (property "Reference" "{ref}" (at 0 -2 0) (layer "F.SilkS") (uuid "{u(2)}") (effects (font (size 1 1) (thickness 0.15))))
 (property "Value" "10k" (at 0 2 0) (layer "F.Fab") (uuid "{u(3)}") (effects (font (size 1 1) (thickness 0.15))))
 (attr {attr})
 (pad "1" smd rect (at -0.5 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "{u(4)}"))
 (pad "2" smd rect (at 0.5 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (uuid "{u(5)}"))
 {shape})'''


def board():
    parts = [footprint(1, "R1", STEP), footprint(2, "R2", "${KIPRJMOD}/none.step"), footprint(3, "R3", ""),
             footprint(4, "R4", STEP, "(locked yes)"), footprint(5, "R5", STEP, attr="smd dnp"),
             footprint(6, "R6", "${NOWHERE}/x.step"), footprint(7, "R7", "/nowhere/x.wrl"),
             footprint(8, "R8", "${KIPRJMOD}/here.step")]
    return '''(kicad_pcb (version 20241229) (generator "pcbnew") (general (thickness 1.6)) (paper "A4")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (7 "B.SilkS" user)
  (13 "F.Paste" user) (15 "B.Paste" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (35 "F.Fab" user))
 (net 0 "") (net 1 "A") (net 2 "B")
 ''' + "\n".join(parts) + ")\n"


ID = '{value: "%08x-0000-4000-8000-000000000001"}'
MODEL = '{filename: "%s" scale: {x_nm: 1 y_nm: 1 z_nm: 2} rotation: {x_nm: 0 y_nm: 0 z_nm: 45} offset: {x_nm: 0.5 y_nm: 0 z_nm: 0} visible: true opacity: 0.5}'
SAVE = ("SAVE", "")


def several(ref, *models):
    """Sets models on a part; a leading "-" hides one."""
    return ("SetFootprint3DModels", f'reference: "{ref}" ' + " ".join(
        "models: " + (MODEL % m.lstrip("-")).replace("visible: true", "visible: %s" % str(m[0] != "-").lower()) for m in models))


MIXED = [several("R1", STEP, "/nowhere/z.step"), several("R2", "/nowhere/z.step", "${NOWHERE}/z.step"), several("R3", "-" + STEP),
         several("R4", STEP, "-" + STEP), several("R8", "-" + STEP, "/nowhere/z.step")]
# Each list runs on a fresh board.
CASES = {
    "verify all": [("VerifyBoard3DModels", "")],
    "verify with dnp": [("VerifyBoard3DModels", "include_dnp: true")],
    "verify problems only": [("VerifyBoard3DModels", "only_problems: true include_dnp: true")],
    "verify by reference": [("VerifyBoard3DModels", 'references: "R2" references: "R1"')],
    "verify by id": [("VerifyBoard3DModels", "footprint_ids: " + ID % 3)],
    "verify an unknown part": [("VerifyBoard3DModels", 'references: "R99"')],
    "set replaces": [("SetFootprint3DModels", 'reference: "R1" models: ' + MODEL % STEP), SAVE],
    "set appends": [("SetFootprint3DModels", f"footprint_id: {ID % 1} mode: 1 models: " + MODEL % STEP), SAVE],
    "set clears": [("SetFootprint3DModels", 'reference: "R1" mode: 2'), SAVE],
    "set refuses a missing file": [("SetFootprint3DModels", 'reference: "R1" verify_paths: true models: ' + MODEL % "/nowhere/y.step"), SAVE],
    "set without a part": [("SetFootprint3DModels", "mode: 2")],
    "set on an unknown part": [("SetFootprint3DModels", 'reference: "R99" mode: 2')],
    "set a path with a variable": [("SetFootprint3DModels", 'reference: "R1" models: ' + MODEL % "${KIPRJMOD}/none.step"), SAVE],
    "embed dry run": [("EmbedBoard3DModels", "dry_run: true"), SAVE],
    "embed one": [("EmbedBoard3DModels", 'references: "R1"'), ("VerifyBoard3DModels", ""), SAVE],
    "embed all twice": [("EmbedBoard3DModels", ""), ("EmbedBoard3DModels", ""), ("VerifyBoard3DModels", ""), SAVE],
    "embed a missing file": [("EmbedBoard3DModels", 'references: "R7"'), SAVE],
    "only a path": [("SetFootprint3DModels", 'reference: "R1" models: {filename: "%s"}' % STEP), SAVE],
    "a scale in part": [("SetFootprint3DModels", 'reference: "R1" models: {filename: "%s" visible: true scale: {x_nm: 2} offset: {z_nm: 1.25}}' % STEP), SAVE],
    "mixed models": MIXED + [("VerifyBoard3DModels", "include_dnp: true"), SAVE],
    "mixed models, problems only": MIXED + [("VerifyBoard3DModels", "only_problems: true")],
    "set two": [("SetFootprint3DModels", 'reference: "R3" models: ' + MODEL % STEP + " models: " + MODEL % "/nowhere/z.step"), ("VerifyBoard3DModels", ""), SAVE],
    "update one by reference": [("UpdateFootprintsFromLibrary", 'references: "R1"'), SAVE],
    "update dry run": [("UpdateFootprintsFromLibrary", 'references: "R1" dry_run: true'), SAVE],
    "update by id": [("UpdateFootprintsFromLibrary", "footprint_ids: " + ID % 2), SAVE],
    "update locked skipped": [("UpdateFootprintsFromLibrary", 'references: "R4"'), SAVE],
    "update locked override": [("UpdateFootprintsFromLibrary", 'references: "R4" override_locks: true'), SAVE],
    "update all": [("UpdateFootprintsFromLibrary", "all: true"), SAVE],
    "update swap fpid": [("UpdateFootprintsFromLibrary", 'references: "R1" new_fpid: {library_nickname: "Resistor_SMD" entry_name: "R_0603_1608Metric"}'), SAVE],
    "update keep 3d models": [("UpdateFootprintsFromLibrary", 'references: "R1" reset_3d_models: false'), SAVE],
    "update no selector": [("UpdateFootprintsFromLibrary", "")],
    "update unknown ref": [("UpdateFootprintsFromLibrary", 'references: "R99"'), SAVE],
}


def settled():
    """The board as KiCad itself saves it, so only the commands change it."""
    with tempfile.TemporaryDirectory(prefix="pcbsync-", dir=os.environ.get("BP_TMP") or None) as root:
        path = root + "/b.kicad_pcb"
        open(path, "w").write(board())
        subprocess.run([ORACLE[0], "pcb", "upgrade", "--force", path], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return open(path).read()


def unpacked(m):
    """File data as what it holds: KiCad packs it smaller and breaks its lines elsewhere."""
    raw = subprocess.run(["zstd", "-dcq"], input=base64.b64decode(re.sub(r"\s", "", m[1])), capture_output=True, check=True).stdout
    return "(data %d %s)" % (len(raw), hashlib.sha256(raw).hexdigest())


def norm_words(t):
    """Text whose random ids and temporary folders are named by first use."""
    seen = {}
    t = re.sub(r"\(data\s+\|(.*?)\|\s*\)", unpacked, t, flags=re.S)
    # Ours leaves an empty line before a part's first model and says 0.5 for 0.5000.
    t = re.sub(r"(?m)^\s*\n", "", re.sub(r"\(opacity 0\.5000\)", "(opacity 0.5)", t))
    t = re.sub(r"/[^\s\"]*pcbsync-[^/\"]*", "<dir>", t)
    return re.sub(r"[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}",
                  lambda m: m[0] if m[0][8:24] == "-0000-4000-8000-" else seen.setdefault(m[0], "new-id"), t)


def run(argv, steps):
    out = []
    with tempfile.TemporaryDirectory(prefix="pcbsync-", dir=os.environ.get("BP_TMP") or None) as root:
        path, sock = root + "/b.kicad_pcb", root + "/s"
        open(path, "w").write(BOARD)
        shutil.copy(SHARE + "/3dmodels/Resistor_SMD.3dshapes/%s.step" % PART, root + "/here.step")
        open(root + "/b.kicad_pro", "w").write("{}")
        open(root + "/fp-lib-table", "w").write(f'(fp_lib_table (version 7) (lib (name "Resistor_SMD") (type "KiCad") (uri "{PRETTY}") (options "") (descr "")))')
        env = dict(os.environ, KICAD10_3DMODEL_DIR=SHARE + "/3dmodels", KICAD10_FOOTPRINT_DIR=SHARE + "/footprints")
        proc = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())], env=env,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c, end = Client(sock, "agent:sync"), time.monotonic() + 15
            while True:
                r = c.send("kiapi.common.commands.OpenDocument", varint(8) + varint(3) + ld(2, path))
                if r[0] != "AS_NOT_READY" or time.monotonic() > end:
                    break
                time.sleep(0.025)
            assert r[0] == "AS_OK", (argv[0], r[:2])
            # KiCad 17.4 api-server loads project footprint tables lazily on first library query.
            c.call("kiapi.common.commands.GetLibraryItems", 'type: LT_FOOTPRINT nickname: "Resistor_SMD"')
            doc = 'board: {type: DOCTYPE_PCB board_filename: "b.kicad_pcb"} '
            for name, words in steps:
                if name == "SAVE":
                    st, why, _, _ = c.send("kiapi.common.commands.SaveDocument", ld(1, varint(8) + varint(3) + ld(4, "b.kicad_pcb")))
                    out.append((name, st, open(path).read()))
                else:
                    st, why, _, shown = c.call(NS + name, doc + words)
                    out.append((name, st, shown if st == "AS_OK" else why))
        finally:
            proc.terminate()
            proc.wait(timeout=10)
    return out


def kept_by_kicad(text):
    """KiCad saves our embedded model again unchanged, and draws it with no library about."""
    with tempfile.TemporaryDirectory(prefix="pcbsync-", dir=os.environ.get("BP_TMP") or None) as root:
        path = root + "/b.kicad_pcb"
        open(path, "w").write(text)
        r = subprocess.run([ORACLE[0], "pcb", "export", "step", "--force", "-o", root + "/b.step", path], capture_output=True, text=True,
                           env=dict(os.environ, KICAD10_3DMODEL_DIR="/none"))
        lost = re.findall(r"Could not add 3D model for (\w+)", r.stdout + r.stderr)
        subprocess.run([ORACLE[0], "pcb", "upgrade", "--force", path], check=True, capture_output=True)
        data = lambda t: re.findall(r"\(data \d+ \w+\)|\(checksum [^)]*\)", norm_words(t))
        good = "R1" not in lost and "R4" in lost and data(text) == data(open(path).read()) != []
        if not good:
            print("KiCad loses the embedded model", lost, data(text))
        return good


BOARD = settled()


def canon_board(text):
    """Re-save through KiCad 17.4 so library formatting/property order match while preserving every semantic field."""
    with tempfile.TemporaryDirectory(prefix="pcbsync-", dir=os.environ.get("BP_TMP") or None) as root:
        path = root + "/b.kicad_pcb"
        open(path, "w").write(text)
        subprocess.run([ORACLE[0], "pcb", "upgrade", "--force", path], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return open(path).read()


def check_kicad9_keepout(server):
    """KiCad 9 board (version 20241229): UpdateFootprintsFromLibrary keeps ESP32 antenna keepout on the rotated part."""
    rf_pretty = SHARE + "/footprints/RF_Module.pretty"
    if not os.path.isdir(rf_pretty):
        return True
    board9 = '''(kicad_pcb (version 20241229) (generator "pcbnew") (general (thickness 1.6)) (paper "A4")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (7 "B.SilkS" user)
  (13 "F.Paste" user) (15 "B.Paste" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (35 "F.Fab" user))
 (net 0 "") (net 1 "GND")
 (footprint "RF_Module:ESP32-WROOM-32" (layer "F.Cu") (uuid "00000010-0000-4000-8000-000000000001") (at 80 60 90)
  (property "Reference" "U1" (at 0 -10 0) (layer "F.SilkS") (uuid "00000010-0000-4000-8000-000000000002") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "ESP32-WROOM-32" (at 0 10 0) (layer "F.Fab") (uuid "00000010-0000-4000-8000-000000000003") (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (pad "1" smd rect (at -8 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net 1 "GND") (uuid "00000010-0000-4000-8000-000000000004"))
 ))\n'''

    def run_k9(argv):
        with tempfile.TemporaryDirectory(prefix="pcbsync-k9-", dir=os.environ.get("BP_TMP") or None) as root:
            path, sock = root + "/b.kicad_pcb", root + "/s"
            open(path, "w").write(board9)
            open(root + "/b.kicad_pro", "w").write("{}")
            open(root + "/fp-lib-table", "w").write(
                f'(fp_lib_table (version 7) (lib (name "RF_Module") (type "KiCad") (uri "{rf_pretty}") (options "") (descr "")))')
            env = dict(os.environ, KICAD10_3DMODEL_DIR=SHARE + "/3dmodels", KICAD10_FOOTPRINT_DIR=SHARE + "/footprints")
            proc = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())], env=env,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                c, end = Client(sock, "agent:k9z"), time.monotonic() + 15
                while True:
                    r = c.send("kiapi.common.commands.OpenDocument", varint(8) + varint(3) + ld(2, path))
                    if r[0] != "AS_NOT_READY" or time.monotonic() > end:
                        break
                    time.sleep(0.025)
                assert r[0] == "AS_OK", (argv[0], r[:2])
                c.call("kiapi.common.commands.GetLibraryItems", 'type: LT_FOOTPRINT nickname: "RF_Module"')
                st, _, _, _ = c.call(NS + "UpdateFootprintsFromLibrary",
                                     'board: {type: DOCTYPE_PCB board_filename: "b.kicad_pcb"} references: "U1"')
                assert st == "AS_OK", (argv[0], st)
                st2, _, _, _ = c.send("kiapi.common.commands.SaveDocument",
                                      ld(1, varint(8) + varint(3) + ld(4, "b.kicad_pcb")))
                assert st2 == "AS_OK", (argv[0], st2)
                return canon_board(open(path).read())
            finally:
                proc.terminate()
                proc.wait(timeout=10)

    ours, theirs = run_k9([server]), run_k9(ORACLE)
    zone_pts = lambda t: re.findall(r"\(zone[\s\S]*?\(pts\s+([\s\S]*?)\)", t)
    op, tp = zone_pts(ours), zone_pts(theirs)
    good = bool(op) and op == tp
    if not good:
        print("KiCad 9 keepout zone mismatch:\n  ours :", op, "\n  KiCad:", tp)
    return good


def main(server):
    with ThreadPoolExecutor(6) as pool:
        jobs = {k: (pool.submit(run, [server], v), pool.submit(run, ORACLE, v)) for k, v in CASES.items()}
    bad = 0
    for k, (a, b) in jobs.items():
        mine, theirs = a.result(), b.result()
        for (name, st, t), (_, st2, t2) in zip(mine, theirs):
            if name == "SAVE" and k.startswith("update ") and st == st2 == "AS_OK":
                t, t2 = canon_board(t), canon_board(t2)
            x, y = norm_words(t).splitlines(), norm_words(t2).splitlines()
            # KiCad's wording of a refusal is not part of the contract.
            if st == st2 and (st != "AS_OK" or x == y):
                continue
            bad += 1
            at = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
            cut = lambda l: " ".join(s.strip()[:110] for s in l[max(0, at - 3):at + 4])
            print(f"{k}: {name}: {st} / KiCad {st2}\n   ours : {cut(x)}\n   KiCad: {cut(y)}")
    bad += not kept_by_kicad(run([server], CASES["embed one"])[-1][2])
    bad += not check_kicad9_keepout(server)
    print(f"pcb-sync-3d: {len(CASES)} cases + kicad9 keepout, {bad} answers differ from KiCad")
    return bad


if __name__ == "__main__":
    sys.exit(1 if main(sys.argv[1]) else 0)
