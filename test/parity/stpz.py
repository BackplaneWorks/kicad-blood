"""Check STEPZ framing, lossless native payload and KiCad substrate geometry."""
from datetime import datetime
import gzip
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from compare_parity import BOARDS, ORACLE_CLI


def check(cli, board, tmp):
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    for exe in (cli, ORACLE_CLI):
        result = subprocess.run([exe, "pcb", "export", "stpz", "--board-only", board],
                                env=env, cwd=tmp, capture_output=True)
        assert result.returncode == 2, result
    for flags in (["--board-only"], ["--board-only", "--drill-origin"]):
        payloads = []
        for exe, name, fmt in [(cli, "plain", "step"), (cli, "mine", "stpz"),
                               (ORACLE_CLI, "oracle", "stpz")]:
            output = tmp / f"{name}.{fmt}"
            start = datetime.now().replace(microsecond=0)
            subprocess.run([exe, "pcb", "export", fmt, *flags, "--force", "-o", output, board],
                           check=True, env=env, stdout=subprocess.DEVNULL)
            if fmt == "stpz":
                output.with_suffix(".step").write_bytes(gzip.decompress(output.read_bytes()))
            data = output.with_suffix(".step").read_bytes()
            prefix = b"FILE_NAME('" + output.name.encode() + b"','"
            pos = data.index(prefix) + len(prefix)
            stamp = datetime.fromisoformat(data[pos:pos + 19].decode())
            assert start <= stamp <= datetime.now(), stamp
            payloads.append(data[:pos - len(prefix)] + data[pos + 19:])
        assert payloads[0] == payloads[1]
        report = subprocess.check_output([tmp / "verify", tmp / "mine.step", tmp / "oracle.step"],
                                         text=True)
        volume = float(re.search(r"oracle.step volume_mm3=(\S+)", report)[1])
        delta = float(re.search(r"volume_delta_mm3=(\S+)", report)[1])
        assert abs(delta) <= 1e-5 * volume, report
        print(board.stem, flags, "volume delta", delta, "mm³")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP", Path.home()/".cache/bp-tmp")) as scratch:
        tmp = Path(scratch)
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem",
                        os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"),
                        Path(__file__).resolve().parents[1]/"step/verify.cpp", "-o", tmp/"verify",
                        "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d",
                        "-lTKMath", "-lTKernel"], check=True)
        for pcb in sys.argv[2:] or [path for _, path, _ in BOARDS]:
            check(Path(sys.argv[1]).resolve(), Path(pcb).resolve(), tmp)
