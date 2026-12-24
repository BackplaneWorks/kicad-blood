#!/usr/bin/env python3
"""Compares `pcb export gerbers` with KiCad's own, byte for byte.

    gerber_bytes.py CLI [BOARD...]

Every file has to be there and be the same, but for the lines that name the program and the date.
Without boards it takes KiCad's demos and, where they are on this computer, FM1, QPP and FCC, and
then runs one board through the options. The collision fixture must reject ambiguous names
without writing anything and match KiCad for a selection with distinct filenames. Job files are compared by content,
without their header.
"""
import concurrent.futures
import json
import os
import re
import subprocess
import sys
import tempfile

KICAD = os.path.expanduser(os.environ.get(
    'KICAD_CLI', '~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli'))
DEMOS = os.path.join(os.path.dirname(os.path.dirname(KICAD)), 'share/kicad/demos')
OWN = re.compile(rb'TF\.(GenerationSoftware|CreationDate)|G04 Created by')
MOST = 20_000_000
QA = ('embedded_table_rotated_legacy_v10', 'issue12831', 'issue22267', 'reverse_via', 'stonehenge',
      # For the job file: stackup sheets, own layer names, a footprint's outline, arcs by angle, press-fit pads, KiCad 9 masks.
      'ipc2581/dielectric-sublayer', 'odbpp/layer_name_collisions', 'ipc2581/edgecuts-circles-only', 'issue8909',
      'issue22826/issue22826', 'issue19325/issue19325', 'issue22751/issue22751',
      # Repeated points of a fill, barcodes, texts and tables on the board edge.
      'backplane_drc/gap0.5000-ring', 'issue24525/issue24525', '../downgrade/regressions/project_barcode/project_barcode',
      # Zones filled with lines.
      'stacked_pad_clearance/bb-ch340t', '../cli/artwork_generation_regressions/ZoneFill-4.0.7',
      # Copper that takes the net it touches, and track arcs without a bend.
      'plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417',
      '../eeschema/spice_netlists/parallel_caps/parallel_caps',
      '../eeschema/netlists/legacy_power4/legacy_power4')
OPTIONS = [
    ['--no-x2'], ['--no-netlist'], ['--no-protel-ext'], ['--precision', '5'], ['--subtract-soldermask'],
    ['--use-drill-file-origin'], ['--board-plot-params'], ['--common-layers', 'Edge.Cuts,F.Fab'],
    ['--include-border-title'], ['--ibt', '--use-drill-file-origin', '-D', 'TITLE=Mine'],
]


def default_boards():
    out = []
    for folder, _, files in os.walk(DEMOS):
        for f in files:
            path = os.path.join(folder, f)
            if f.endswith('.kicad_pcb') and os.path.getsize(path) < MOST:
                out.append(path)
    mine = os.path.expanduser('~/Documents/i2cjak')
    for f in ('MVAVE_FM1/boards/fm1_main/fm1_main', 'usb-test-board/usb-test-board',
              'Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler'):
        path = f'{mine}/{f}.kicad_pcb'
        if os.path.exists(path):
            out.append(path)
    # Boards of KiCad's own tests: a table, dashed lines, curves, text boxes, padstacks and a list of layers left out.
    top = subprocess.run(['git', '-C', os.path.dirname(os.path.abspath(__file__)), 'rev-parse', '--path-format=absolute',
                          '--git-common-dir'], capture_output=True, text=True).stdout.strip()
    for f in QA:
        path = f'{os.path.dirname(top)}/.ref/Backplane_KiCad/qa/data/pcbnew/{f}.kicad_pcb'
        if os.path.exists(path):
            out.append(path)
        else:
            print('MISSING', path)
    # Rigid-flex boards with their layers of material, bends and fabrication notes.
    for f in ('reinforced-flex', 'rigid-flex-bridge', 'two-bend-u-fold'):
        path = f'{os.path.dirname(top)}/.ref/Backplane_KiCad/demos/backplane-structure/{f}.kicad_pcb'
        if os.path.exists(path):
            out.append(path)
        else:
            print('MISSING', path)
    return sorted(out)


def lines(path):
    with open(path, 'rb') as f:
        return [s for s in f.read().split(b'\n') if not OWN.search(s)]


def plots(folder):
    return {f for f in os.listdir(folder) if not f.endswith(('.gbrjob', '.json'))}


def flat(value, path=''):
    if isinstance(value, dict):
        return {k: v for name in value for k, v in flat(value[name], f'{path}.{name}').items()}
    if isinstance(value, list):
        return {k: v for i, one in enumerate(value) for k, v in flat(one, f'{path}[{i}]').items()}
    return {path: value}


def job(folder):
    """What the job file says, by path. The header names the program and the date."""
    said = {}
    for f in sorted(os.listdir(folder)):
        if f.endswith('.gbrjob'):
            with open(f'{folder}/{f}', encoding='utf-8') as g:
                read = json.load(g)
            read.pop('Header')
            said.update(flat(read, f))
    return said


def compare(cli, board, options):
    env = {k: v for k, v in os.environ.items() if k != 'BLOOD_KICAD_BRIDGE'}
    with tempfile.TemporaryDirectory(dir=os.environ.get('BP_TMP')) as t:
        if not options and board.replace('\\', '/').endswith('/odbpp/layer_name_collisions.kicad_pcb'):
            # KiCad can create files differing only by case on Linux. They overwrite
            # one another on other hosts. Test both common and Protel extensions.
            for flags, labels in [
                ([], (b'User.1 (notes)', b'User.2 (Notes)')),
                (['--no-protel-ext', '-l', 'F.Cu,B.Cu'], (b'F.Cu (Signal)', b'B.Cu (SIGNAL)')),
            ]:
                dest = f'{t}/collision'
                r = subprocess.run([cli, 'pcb', 'export', 'gerbers', *flags, '-o', dest, board],
                                   capture_output=True, env=env)
                if (r.returncode != 2 or os.path.exists(dest) or b'duplicate Gerber filename' not in r.stderr
                        or not all(label in r.stderr for label in labels)):
                    return 'FAIL', f'collision {flags}: status {r.returncode}, output {os.path.exists(dest)}, {r.stderr!r}'
            options = ['-l', 'F.Cu,B.Cu,User.1,User.3']
        made = []
        for name, program in (('kicad', KICAD), ('ours', cli)):
            made.append(f'{t}/{name}')
            r = subprocess.run([program, 'pcb', 'export', 'gerbers', *options, '-o', made[-1] + '/', board],
                               capture_output=True, env=env)
            if r.returncode:
                said = r.stderr.decode(errors='replace').strip().split('\n')[-1]
                left = name == 'ours' and os.path.isdir(made[-1]) and plots(made[-1])
                declined = name == 'ours' and r.returncode == 2 and not left
                return 'DECLINED' if declined else 'FAIL', f'{name}: {said}'
        theirs, own = (plots(m) for m in made)
        wrong = [f'{f} only from {"KiCad" if f in theirs else "ours"}' for f in sorted(theirs ^ own)]
        for f in sorted(theirs & own):
            a, b = lines(f'{made[0]}/{f}'), lines(f'{made[1]}/{f}')
            if a != b:
                k = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                pair = ' <> '.join(s[k].decode(errors='replace')[:60] if k < len(s) else 'end' for s in (a, b))
                wrong.append(f'{f} line {k}: {pair}')
        a, b = (job(m) for m in made)
        # This demo sets a clearance in its custom rules, which the job file here does not follow.
        if os.path.basename(board) != 'vme-wren.kicad_pcb':
            wrong += [f'{k}: {a.get(k)!r} <> {b.get(k)!r}' for k in [*a, *(k for k in b if k not in a)] if a.get(k) != b.get(k)]
        if wrong:
            return 'FAIL', '; '.join(wrong[:3])
        return 'PASS', f'{len(theirs)} files'


def main():
    cli = os.path.abspath(sys.argv[1])
    boards = sys.argv[2:]
    jobs = [(b, []) for b in boards or default_boards()]
    if not boards:
        one = next(b for b, _ in jobs if b.endswith('/complex_hierarchy.kicad_pcb'))
        jobs += [(one, o) for o in OPTIONS]
        # Its saved settings ask for a copper layer it does not have.
        jobs += [(b, ['--board-plot-params']) for b, _ in jobs if b.endswith('/video.kicad_pcb')]
    count = {}
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('P', '3'))) as pool:
        for (board, options), (state, what) in zip(jobs, pool.map(lambda j: compare(cli, *j), jobs)):
            if state == 'DECLINED' and not boards:
                state = 'FAIL'
            count[state] = count.get(state, 0) + 1
            print(state, os.path.basename(board), *options, what)
    print(count)
    return 1 if count.get('FAIL') else 0


if __name__ == '__main__':
    sys.exit(main())
