#!/usr/bin/env python3
"""Build and smoke-test the native Blood tools on Linux, macOS or Windows.

Run with Python 3.9+ on the target machine. Use --only cli, --only ipc or
--only ffi to limit the build. Output includes the generated ABI header.
Blood 0.0.20 cannot emit staticlib for Windows MSVC. Windows defaults to
the DLL alone. Use --static with a compiler supporting archives on Windows,
or --no-static to skip the archive on Linux and macOS.
No shell, KiCad installation or external fixture is required.
"""
import argparse
import ctypes
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
WIN = sys.platform == "win32"
EXE = ".exe" if WIN else ""
SHARED = {"win32": "kicad_blood.dll", "darwin": "libkicad_blood.dylib",
          "linux": "libkicad_blood.so"}
STATIC = "kicad_blood_static.lib" if WIN else "libkicad_blood.a"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "build")
    parser.add_argument("--only", choices=["cli", "ipc", "ffi"], action="append")
    parser.add_argument("--static", action=argparse.BooleanOptionalAction, default=not WIN,
                        help="also build and validate the FFI archive (default on Linux and macOS)")
    parser.add_argument("--blood", default=os.environ.get("BLOOD") or shutil.which("blood")
                        or str(Path.home() / ".blood" / "bin" / ("blood" + EXE)))
    args = parser.parse_args()
    if sys.platform not in SHARED:
        parser.error(f"unsupported host {sys.platform}")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    env.pop("BLOOD_KICAD_UNVERIFIED", None)

    def build(entry, filename, *flags):
        target = out / filename
        print(f"Building {target}", flush=True)
        subprocess.run([args.blood, "build", entry, *flags, "-o", target],
                       cwd=ROOT, env=env, check=True)
        if not target.stat().st_size:
            raise RuntimeError(f"empty build output {target}")
        return target

    def query(binary, option):
        return subprocess.check_output([binary, option], env=env, cwd=out,
                                       timeout=15, encoding="utf-8").strip()

    selected = args.only or ["cli", "ipc", "ffi"]
    if "cli" in selected:
        cli = build("kicad_cli.main.main", "blood-kicad-cli" + EXE, "--release")
        version = query(cli, "--version")
        if not version.startswith("10.99."):
            raise RuntimeError(f"unexpected CLI version {version!r}")
        print(f"CLI version {version}")
    if "ipc" in selected:
        ipc = build("kicad_ipc_server.main.main", "kicad-blood-ipc" + EXE, "--release")
        caps = json.loads(query(ipc, "--describe"))["capabilities"]
        if not {"api-server", "shutdown", "coedit"}.issubset(caps):
            raise RuntimeError(f"incomplete IPC manifest {caps}")
        print(f"IPC advertised {len(caps)} capabilities")
    if "ffi" in selected:
        header = out / "kicad_blood.h"
        lib = build("kicad_ffi", SHARED[sys.platform], "--emit", "cdylib",
                    "--emit-header", header)
        if args.static:
            static = build("kicad_ffi", STATIC, "--emit", "staticlib")
            with static.open("rb") as stream:
                if stream.read(8) != b"!<arch>\n":
                    raise RuntimeError(f"invalid static library {static}")
        if header.read_text(encoding="utf-8") != (ROOT / "ffi/kicad_blood.h").read_text(encoding="utf-8"):
            raise RuntimeError(f"{header} differs from the public ABI header")
        api = ctypes.CDLL(str(lib))
        api.kb_abi_version.argtypes = []
        api.kb_abi_version.restype = ctypes.c_uint32
        version = api.kb_abi_version()
        if not version or not api.kb_ipc_dispatch:
            raise RuntimeError("missing ABI version or IPC entry point")
        print(f"FFI ABI version {version}")
    print(f"Native smoke checks passed on {sys.platform}")


if __name__ == "__main__":
    main()
