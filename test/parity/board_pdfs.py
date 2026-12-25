#!/usr/bin/env python3
"""Compares `pcb export pdf` with KiCad's own, by what the pages draw.

    board_pdfs.py CLI [BOARD...]

One page of nine layers for each board: every shape and word with its colour, width and font,
the bookmarks, links and property menus. The order of drawing does not count. Without boards it
takes those of svg_bytes.py and some of KiCad's QA boards. None may be declined.
"""
import concurrent.futures
import multiprocessing
import os
import pathlib
import subprocess
import sys
import tempfile

import plot_diff
import svg_bytes

# A text turned to minus zero degrees and a table in a turned part.
QA = ('issue12609', 'embedded_table_rotated_legacy_v10')
# Text in a font of the board's own, where this corpus is on the computer.
FONTS = 'kicad_monkey/tests/corpus/.unpacked/kicad/pcb_foundation/case030__text_ttf_arial/input/complex_font.kicad_pcb'
KICAD = svg_bytes.KICAD


def default_boards():
    boards = svg_bytes.default_boards()
    mine = os.environ.get('KICAD_BOARDS') or os.path.expanduser('~/Documents/kicad-boards')
    folder = next((os.path.dirname(b) for b in boards if '/qa/data/pcbnew/issue14549' in b), '')
    boards += [p for p in [f'{folder}/{f}.kicad_pcb' for f in QA] + [f'{mine}/{FONTS}'] if os.path.exists(p)]
    return boards


def plot(cli, board, out):
    env = {k: v for k, v in os.environ.items() if k != 'BLOOD_KICAD_BRIDGE'}
    # Links to KiCad's own files name the folder it is in.
    env.setdefault('KICAD_RUNTIME', os.path.dirname(os.path.dirname(KICAD)))
    os.mkdir(os.path.dirname(out))
    r = subprocess.run([cli, 'pcb', 'export', 'pdf', '--mode-single', '-l', svg_bytes.LAYERS, '-o', out, board],
                       capture_output=True, env=env, timeout=300)
    if r.returncode or not os.path.exists(out):
        return None, r.stderr.decode(errors='replace').strip()[-160:]
    return plot_diff.pdf_shapes(pathlib.Path(out)), ''


def one(cli, board):
    with tempfile.TemporaryDirectory(dir=os.environ.get('BP_TMP') or None) as d:
        want, why = plot(KICAD, board, f'{d}/kicad/board.pdf')
        if want is None:
            return board, False, f'KiCad: {why}'
        got, why = plot(cli, board, f'{d}/ours/board.pdf')
    if got is None:
        return board, False, why
    missing, extra = want - got, got - want
    if not missing and not extra:
        return board, True, ''
    first = ' '.join(str(next(iter(missing or extra))).split())
    return board, False, f'{missing.total()} missing, {extra.total()} extra of {want.total()}: {first[:200]}'


def main():
    cli = os.path.abspath(sys.argv[1])
    boards = sys.argv[2:] or default_boards()
    good = 0
    fork = multiprocessing.get_context('fork')
    with concurrent.futures.ProcessPoolExecutor(4, mp_context=fork) as pool:
        for board, same, why in pool.map(one, [cli] * len(boards), boards):
            good += same
            if not same:
                print(f'{os.path.basename(board)}: {why}')
    passed = good == len(boards) and good > 0
    print(f'{"PASS" if passed else "FAIL"} board pdfs: {good} of {len(boards)} boards')
    return 0 if passed else 1


if __name__ == '__main__':
    sys.exit(main())
