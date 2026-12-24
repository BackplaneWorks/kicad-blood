"""Exercise the native build driver's FFI choices without cross-linking."""
import ctypes
import io
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/build-native.py"


class NativeBuildTest(unittest.TestCase):
    def build(self, platform, *flags, archive=b"!<arch>\n"):
        outputs = []

        def compiler(cmd, **kwargs):
            self.assertTrue(kwargs["check"])
            target = Path(cmd[cmd.index("-o") + 1])
            kind = cmd[cmd.index("--emit") + 1]
            outputs.append((kind, target.name))
            if kind == "cdylib":
                header = Path(cmd[cmd.index("--emit-header") + 1])
                header.write_bytes((ROOT / "ffi/kicad_blood.h").read_bytes())
                target.write_bytes(b"shared")
            else:
                target.write_bytes(archive)

        with tempfile.TemporaryDirectory() as out:
            argv = [str(SCRIPT), "--only", "ffi", "--out", out, "--blood", "blood", *flags]
            with patch.dict(os.environ, BLOOD="blood"), patch.object(sys, "stdout", io.StringIO()), \
                    patch.object(sys, "platform", platform), patch.object(sys, "argv", argv), \
                    patch.object(subprocess, "run", compiler), patch.object(ctypes, "CDLL") as load:
                load.return_value.kb_abi_version.return_value = 1
                runpy.run_path(str(SCRIPT), run_name="__main__")
                load.assert_called_once_with(str(Path(out).resolve() / outputs[0][1]))
                load.return_value.kb_abi_version.assert_called_once()
        return outputs

    def test_windows(self):
        dll = ("cdylib", "kicad_blood.dll")
        self.assertEqual(self.build("win32"), [dll])
        self.assertEqual(self.build("win32", "--static"),
                         [dll, ("staticlib", "kicad_blood_static.lib")])

    def test_unix(self):
        for platform, ext in (("linux", "so"), ("darwin", "dylib")):
            shared = ("cdylib", "libkicad_blood." + ext)
            self.assertEqual(self.build(platform), [shared, ("staticlib", "libkicad_blood.a")])
            self.assertEqual(self.build(platform, "--no-static"), [shared])

    def test_requested_archive_is_checked(self):
        with self.assertRaisesRegex(RuntimeError, "invalid static library"):
            self.build("win32", "--static", archive=b"bad")


if __name__ == "__main__":
    unittest.main()
