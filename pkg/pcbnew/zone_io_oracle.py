"""Read-only comparison of cached copper zone boundaries against KiCad Gerbers.

Build blood build zone_probe.cache.main -o PROBE and pass PROBE BOARD...
This checks stored copper geometry. It deliberately does not run a zone refill.
"""
from collections import Counter
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile
from time import perf_counter


def edges(path):
    # Retain multiplicity of bridge edges. Ignore winding and starting point.
    return tuple(sorted((min(a, b), max(a, b))
                        for a, b in zip(path, path[1:] + path[:1]) if a != b))


def gerber(text):
    assert '%FSLAX46Y46*%' in text and '%MOMM*%' in text
    for region in re.findall(
        r'%TA\.AperFunction,Conductor\*%\s*(?:%TO\.N,[^*]*\*%\s*)?G36\*(.*?)G37\*',
        text, re.S
    ):
        if region.count('D02*') != 1 or 'G02*' in region or 'G03*' in region:
            raise ValueError('nonlinear or compound region')
        yield edges([(int(x), -int(y)) for x, y in
                     re.findall(r'X(-?\d+)Y(-?\d+)D0[12]\*', region)])


def compare(board, layer, args, temp):
    start = perf_counter()
    raw = subprocess.check_output([args.probe.resolve(), board, layer])
    elapsed = (perf_counter() - start) * 1000
    rows = json.loads(raw)
    stored = Counter(edges([(p['x'], p['y']) for p in pour['points']])
                     for row in rows for pour in row['pours'])
    text = next(Path(temp).glob('*-' + layer.replace('.', '_') + '.gbr')).read_text()
    plotted = Counter(gerber(text))
    print(board.name, layer, f'{elapsed:.1f} ms including startup, parse and JSON',
          'zones', len(rows), 'stored', stored.total(), 'Gerber', plotted.total(),
          'matched', (stored & plotted).total(),
          'stored only', (stored - plotted).total(), 'Gerber only', (plotted - stored).total())
    return stored == plotted


def compare_board(board, args):
    layers = re.findall(r'^\s*\(\d+ "((?:F|B|In\d+)\.Cu)" ', board.read_text(), re.M)
    if not layers:
        raise ValueError('no copper layer definitions')
    with tempfile.TemporaryDirectory() as temp:
        subprocess.run([args.cli, 'pcb', 'export', 'gerbers', '--precision', '6',
                        '--no-protel-ext', '-l', ','.join(layers), '-o', temp + '/', board],
                       check=True, stdout=subprocess.DEVNULL)
        results = [compare(board, layer, args, temp) for layer in layers]
        return all(results)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='kicad-cli')
    parser.add_argument('probe', type=Path)
    parser.add_argument('boards', type=Path, nargs='+')
    args = parser.parse_args()
    results = [compare_board(board, args) for board in args.boards]
    raise SystemExit(0 if all(results) else 1)
