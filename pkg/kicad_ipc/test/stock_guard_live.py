"""Saves never reach the installed package, even when its folder can be written and the person has no tables of their own.

python3 stock_guard_live.py SERVER
Set KICAD_DEMOS to the directory containing ecc83/ if the runtime omits demos.
"""
import os, shutil, subprocess, sys, tempfile
from pathlib import Path
from kipc import RUNTIME, Client, fields, ld, one, varint

C = "kiapi.common.commands."
MOD = '(footprint "%s" (version 20260206) (generator "pcbnew") (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))\n'


def files(folder):
    return {str(p.relative_to(folder)): p.read_bytes() for p in sorted(folder.rglob("*")) if p.is_file()}


def run(server, tables):
    """`tables`: whether the person has a table of their own, as KiCad copies it from the template."""
    with tempfile.TemporaryDirectory(prefix="guard-") as td:
        td = Path(td)
        share, cfg, prj = td / "share/kicad", td / "home/config/kicad", td / "prj"
        for d in (share / "template", share / "footprints/Stock.pretty", share / "symbols", cfg / "10.99", prj):
            d.mkdir(parents=True)
        (share / "footprints/Stock.pretty/Old.kicad_mod").write_text(MOD % "Old")
        (share / "symbols/Stock.kicad_sym").write_text('(kicad_symbol_lib (version 20251024) (generator "x") (symbol "Old" (property "Reference" "U" (at 0 0 0)) (property "Value" "Old" (at 0 0 0))))\n')
        fp = '(fp_lib_table (version 7) (lib (name "Stock")(type "KiCad")(uri "${KICAD10_FOOTPRINT_DIR}/Stock.pretty")(options "")(descr "")))\n'
        sym = '(sym_lib_table (version 7) (lib (name "Stock")(type "KiCad")(uri "${KICAD10_SYMBOL_DIR}/Stock.kicad_sym")(options "")(descr "")))\n'
        for name, text in (("fp-lib-table", fp), ("sym-lib-table", sym)):
            (share / "template" / name).write_text(text)
            if tables:
                (cfg / "10.99" / name).write_text(text)
        demo = Path(os.environ.get("KICAD_DEMOS", Path(RUNTIME) / "share/kicad/demos")) / "ecc83"
        for e in (".kicad_pcb", ".kicad_pro"):
            shutil.copyfile(demo / ("ecc83-pp" + e), prj / ("b" + e))
        env = {k: v for k, v in os.environ.items() if not k.startswith(("KICAD", "BACKPLANE_KICAD"))}
        env.update(HOME=str(td / "home"), XDG_CONFIG_HOME=str(td / "home/config"), KICAD_CONFIG_HOME=str(cfg), KICAD_STOCK_DATA_HOME=str(share))
        link = td / "link"
        try:
            link.symlink_to(share / "footprints", target_is_directory=True)
        except OSError as exc:
            if os.name != "nt" or exc.winerror != 1314:
                raise
            # Windows without the symlink privilege can create a local directory junction.
            subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", "link", r"share\kicad\footprints"],
                           cwd=td, check=True)
        old = link / "Stock.pretty/Old.kicad_mod"
        assert old.read_text() == MOD % "Old", f"Invalid linked footprint fixture: {old}"
        before = files(share)
        proc = subprocess.Popen([server, "--socket", str(td / "s"), "--parent-pid", str(os.getpid())], env=env, stderr=subprocess.DEVNULL)
        bad = []
        try:
            c = Client(str(td / "s"))
            st, why, _, b = c.send(C + "OpenDocument", b"\x08\x03" + ld(2, str(prj / "b.kicad_pcb")))
            assert st == "AS_OK", why
            doc = one(b, 1)
            st, why, _, b = c.send(C + "GetItems", ld(1, ld(1, doc)) + b"\x10\x01")
            uid = one(one(one(next(v for n, _, v in fields(b) if n == 3), 2), 1), 1)
            for spec in ("Stock", "${KICAD10_FOOTPRINT_DIR}/Stock.pretty", str(share / "footprints/Stock.pretty"), str(share / "footprints/New.pretty"),
                         str(prj / "../share/kicad/footprints/Stock.pretty"), str(td / "link/Stock.pretty"), str(td / "link/New.pretty")):
                for name in ("New", "Old"):
                    body = ld(1, doc) + ld(2, ld(1, uid)) + ld(3, spec) + ld(4, name) + b"\x28\x01\x30\x01"
                    st, why, _, _ = c.send("kiapi.backplane.SaveFootprintToLibrary", body)
                    if st == "AS_OK" or files(share) != before:
                        bad.append((spec.replace(str(td), ""), name, st))
                        if files(share) != before:
                            shutil.rmtree(share / "footprints")
                            for f, data in before.items():
                                (share / f).parent.mkdir(parents=True, exist_ok=True)
                                (share / f).write_bytes(data)
                    else:
                        words = why
            for typ in (1, 2):
                st, why, _, _ = c.send(C + "DeleteLibraryItems", varint(1 << 3) + varint(typ) + ld(2, "Stock") + ld(3, "Old"))
                if st == "AS_OK" or files(share) != before:
                    bad.append(("delete type %d" % typ, "Old", st))
            stray = [str(p.relative_to(prj)) for p in prj.rglob("*") if p.is_dir()]
            if stray: bad.append(("stray folders in the project", stray, ""))
            st, why2, _, _ = c.send("kiapi.backplane.SaveFootprintToLibrary", ld(1, doc) + ld(2, ld(1, uid)) + ld(3, str(prj / "Own.pretty")) + ld(4, "New") + b"\x28\x01\x30\x01")
            if st != "AS_OK" or not (prj / "Own.pretty/New.kicad_mod").exists():
                bad.append(("own library", st, why2))
            # Same import payloads must work for project libraries. Check the
            # exact refusal too, so a broken source or missing nickname fails.
            for typ, table, src, target in [
                (1, "sym-lib-table", share / "symbols/Stock.kicad_sym", prj / "Own.kicad_sym"),
                (2, "fp-lib-table", share / "footprints/Stock.pretty/Old.kicad_mod", prj / "Own.pretty/Imported.kicad_mod"),
            ]:
                uri = "Own.kicad_sym" if typ == 1 else "Own.pretty"
                root = "sym_lib_table" if typ == 1 else "fp_lib_table"
                (prj / table).write_text(f'({root} (version 7) (lib (name "Own")(type "KiCad")'
                                         f'(uri "${{KIPRJMOD}}/{uri}")(options "")(descr "")))\n')
                source = src.read_text().replace('"Old"', '"Imported"')
                for nickname in ("Stock", "Own"):
                    body = b"\x08" + varint(typ) + ld(3, source) + ld(7, nickname)
                    st, why, _, _ = c.send("kiapi.backplane.ImportLibraryItems", body)
                    if nickname == "Stock":
                        assert st == "AS_BAD_REQUEST" and "installed KiCad" in why, (typ, st, why)
                    else:
                        assert st == "AS_OK" and '"Imported"' in target.read_text(), (typ, st, why)
                    assert files(share) == before, (typ, nickname)
        finally:
            proc.kill()
            proc.wait(timeout=10)
        print("own tables" if tables else "no tables ", "ok: " + words if not bad else "BAD %s" % bad)
        return bool(bad)


if __name__ == "__main__":
    sys.exit(any([run(sys.argv[1], False), run(sys.argv[1], True)]))
