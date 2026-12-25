#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
unset BLOOD_KICAD_BRIDGE
oracle=${KICAD_ORACLE_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}
scratch=${BP_TMP:-$HOME/.cache/bp-tmp}
mkdir -p "$scratch"
work=$(mktemp -d "$scratch/cli-erc.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
if [[ -n ${BLOOD_CLI:-} ]]; then
    bin=$BLOOD_CLI
else
    bin="$work/cli"
    blood --db "$work/db" build kicad_cli.main.main --release -o "$bin"
fi
export KICAD_RUNTIME="${oracle%/bin/kicad-cli}"
python3 - "$bin" "$oracle" "$work" <<'PY'
import json, os, subprocess, sys
from pathlib import Path
native, oracle, work = sys.argv[1:]
root = Path(os.getenv("KICAD_TEST_PROJECTS", Path.home()/"Documents/kicad-boards"))
projects = ["Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_sch",
            "MVAVE_FM1/boards/fm1_main/fm1_main.kicad_sch",
            "usb-test-board/usb-test-board.kicad_sch"]
def run(cli, project, fmt, flags):
    out = Path(work)/"report"
    out.unlink(missing_ok=True)
    cmd = [cli, "sch", "erc", "--format", fmt, "-o", out, "--exit-code-violations", *flags, root/project]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    assert proc.returncode in (0, 5), (cmd, proc.stderr)
    if fmt == "json":
        data = json.loads(out.read_text())
        assert data.pop("date")
    else:
        data = out.read_text().splitlines()
        assert data.pop(0).startswith("ERC report (")
    return proc.returncode, proc.stdout, data

def compare(project, fmt, *flags):
    a, b = [run(cli, project, fmt, flags) for cli in (oracle, native)]
    print(Path(project).stem, fmt, *flags, a[0], b[0], flush=True)
    assert a[:2] == b[:2], (a[:2], b[:2])
    if a[2] != b[2]:
        x,y = (json.dumps(v,sort_keys=True,indent=1).splitlines() for v in (a[2], b[2]))
        raise AssertionError(next(((n,i,j) for n,(i,j) in enumerate(zip(x,y)) if i!=j), (len(x),len(y))))
for project in projects:
    compare(project, "json", "--severity-all")
    compare(project, "report")
compare(project, "json", "--severity-error")
compare(project, "json", "--severity-exclusions")
compare(project, "json", "--units", "in", "--severity-warning")
compare(project, "report", "--units", "mils", "-D", "BUILD=TEST")
compare(project, "report", "--units", "in", "--severity-warning")
PY
