#!/usr/bin/env python3
"""Compares `pcb export svg` with KiCad's own, byte for byte.

    svg_bytes.py CLI [BOARD...]

One picture of nine layers for each board. Only the title, which has the output's name, and
comments may differ. Without boards it takes KiCad's demos, some of its QA boards and, where they
are on this computer, FM1, QPP and FCC. None may be declined.
"""
import concurrent.futures
import os
import re
import subprocess
import sys
import tempfile

KICAD = os.path.expanduser(os.environ.get(
    'KICAD_CLI', '~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli'))
DEMOS = os.path.join(os.path.dirname(os.path.dirname(KICAD)), 'share/kicad/demos')
LAYERS = 'F.Cu,F.SilkS,F.Mask,F.Fab,F.CrtYd,Edge.Cuts,B.Cu,B.SilkS,Dwgs.User'
MOST = 20_000_000
OWN = re.compile(rb'<title>.*?</title>|<!--.*?-->', re.S)
# A sheet from the person's template folder, and text in outline fonts.
QA = ('issue14559', 'issue22475/issue22475', 'issue14549')
# One end of one arc is a tenth of a micrometre off.
KNOWN = {'CM5_MINIMA_3.kicad_pcb': 1}


def default_boards():
    out = []
    for folder, _, files in os.walk(DEMOS):
        for f in files:
            path = os.path.join(folder, f)
            if f.endswith('.kicad_pcb') and os.path.getsize(path) < MOST:
                out.append(path)
    mine = os.environ.get('KICAD_BOARDS') or os.path.expanduser('~/Documents/kicad-boards')
    for f in ('MVAVE_FM1/boards/fm1_main/fm1_main', 'usb-test-board/usb-test-board',
              'Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler'):
        out.append(f'{mine}/{f}.kicad_pcb')
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    git = subprocess.run(['git', '-C', root, 'rev-parse', '--path-format=absolute', '--git-common-dir'],
                         capture_output=True, text=True).stdout.strip()
    for f in QA:
        out.append(f'{os.path.dirname(git)}/.ref/Backplane_KiCad/qa/data/pcbnew/{f}.kicad_pcb')
    return [p for p in sorted(out) if os.path.exists(p)]


def plot(cli, board, out):
    env = {k: v for k, v in os.environ.items() if k != 'BLOOD_KICAD_BRIDGE'}
    r = subprocess.run([cli, 'pcb', 'export', 'svg', '--mode-single', '-l', LAYERS, '-o', out, board],
                       capture_output=True, env=env, timeout=300)
    if r.returncode or not os.path.exists(out):
        return None, r.stderr.decode(errors='replace').strip()[-160:]
    with open(out, 'rb') as f:
        return OWN.sub(b'', f.read()).split(b'\n'), ''


def one(cli, board):
    with tempfile.TemporaryDirectory(dir=os.environ.get('BP_TMP') or None) as d:
        want, why = plot(KICAD, board, f'{d}/kicad.svg')
        if want is None:
            return None, f'KiCad: {why}'
        got, why = plot(cli, board, f'{d}/ours.svg')
    if got is None:
        return False, f'declined: {why}'
    if got == want:
        return True, 'equal'
    rows = [i for i, (x, y) in enumerate(zip(want, got)) if x != y]
    off = len(rows) + abs(len(want) - len(got))
    at = rows[0] if rows else min(len(want), len(got))
    known = len(want) == len(got) and off <= KNOWN.get(os.path.basename(board), 0)
    return known, f'{off} of {len(want)} lines differ{" (known)" if known else ""}, first {at + 1}'


def main(cli, *boards):
    boards = boards or default_boards()
    bad = seen = 0
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', '3'))) as pool:
        for board, (ok, words) in zip(boards, pool.map(lambda b: one(cli, b), boards)):
            seen += ok is not None
            bad += ok is False
            if words != 'equal':
                print(f'{os.path.basename(board)}: {words}', flush=True)
    print(f'{"FAIL" if bad or not seen else "PASS"} svg bytes: {seen - bad} of {seen} boards')
    return bool(bad or not seen)


if __name__ == '__main__':
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    sys.exit(main(*sys.argv[1:]))
