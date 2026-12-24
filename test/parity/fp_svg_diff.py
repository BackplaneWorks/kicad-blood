#!/usr/bin/env python3
"""Differential parity checker for `fp export svg` against KiCad 17.4."""

import argparse
import os
import re
import subprocess
import sys
import tempfile
import time


def norm_svg(text: str) -> str:
    # Strip timestamp in <title>...</title>
    return re.sub(r"<title>.*?</title>", "<title>TITLE</title>", text, flags=re.S)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("blood_cli")
    ap.add_argument("libs", nargs="+")
    ap.add_argument("--extra", nargs="*", default=[])
    ap.add_argument(
        "--kicad-cli",
        default=os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
    )
    args = ap.parse_args()

    ok = 0
    total = 0
    with tempfile.TemporaryDirectory(prefix="fp-svg-diff-") as tmp:
        for idx, lib in enumerate(args.libs):
            kd = os.path.join(tmp, f"k_{idx}")
            bd = os.path.join(tmp, f"b_{idx}")
            os.makedirs(kd, exist_ok=True)
            os.makedirs(bd, exist_ok=True)
            t0 = time.monotonic()
            kr = subprocess.run([args.kicad_cli, "fp", "export", "svg", *args.extra, "-o", kd, lib], capture_output=True, text=True)
            kt = (time.monotonic() - t0) * 1000
            t0 = time.monotonic()
            br = subprocess.run([args.blood_cli, "fp", "export", "svg", *args.extra, "-o", bd, lib], capture_output=True, text=True, env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"})
            bt = (time.monotonic() - t0) * 1000
            if kr.returncode != 0 or br.returncode != 0:
                print(f"ERR  {lib}: k_rc={kr.returncode} b_rc={br.returncode} b_err={br.stderr.strip()[:120]}")
                total += 1
                continue
            kfiles = sorted(f for f in os.listdir(kd) if f.endswith(".svg"))
            bfiles = sorted(f for f in os.listdir(bd) if f.endswith(".svg"))
            if kfiles != bfiles:
                print(f"FAIL {os.path.basename(lib)}: file list k={kfiles} b={bfiles}")
                total += len(kfiles)
                continue
            lib_ok = 0
            for f in kfiles:
                total += 1
                ks = norm_svg(open(os.path.join(kd, f)).read())
                bs = norm_svg(open(os.path.join(bd, f)).read())
                if ks == bs:
                    ok += 1
                    lib_ok += 1
                else:
                    kvb = re.search(r'viewBox="([^"]+)"', ks)
                    bvb = re.search(r'viewBox="([^"]+)"', bs)
                    print(f"  DIFF {f}: len k={len(ks)} b={len(bs)} vb k={kvb.group(1) if kvb else None} b={bvb.group(1) if bvb else None}")
            print(f"{'PASS' if lib_ok == len(kfiles) else 'PART'} {os.path.basename(lib)}: {lib_ok}/{len(kfiles)} exact ({bt:.0f}ms vs {kt:.0f}ms)")
    print(f"Summary: {ok}/{total} exact")
    return 0 if ok == total else 1


if __name__ == "__main__":
    sys.exit(main())
