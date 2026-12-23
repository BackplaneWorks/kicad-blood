"""Compare simple solid F.Cu pours to KiCad's checked Gerber regions.

Requires sexpdata and shapely. Build with blood build zone_probe.fill.main -o PATH.
Only unique net-to-region matches qualify. This isolates the outline opening
stage. Missing board obstacles, thermal connections etc. count as differences.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import tempfile
from time import perf_counter

import sexpdata
from shapely.geometry import Polygon


def children(node, key):
    return [e for e in node[1:] if isinstance(e, list) and e and str(e[0]) == key]


def value(node, key):
    return next((e[1] for e in children(node, key)), None)


def gerber_regions(text):
    for net, region in re.findall(
        r'%TA.AperFunction,Conductor\*%\s*%TO.N,([^*]+)\*%\s*G36\*(.*?)G37\*',
        text, re.S
    ):
        if region.count('D02*') != 1 or 'G02*' in region or 'G03*' in region:
            continue
        points = [(int(x), -int(y)) for x, y in re.findall(r'X(-?\d+)Y(-?\d+)D0[12]\*', region)]
        if len(points) >= 3:
            yield net, Polygon(points).buffer(0)


def compare(board, args):
    start = perf_counter()
    with tempfile.TemporaryDirectory() as temp:
        subprocess.run([args.cli, 'pcb', 'export', 'gerbers', '--check-zones',
                        '--precision', '6', '--no-protel-ext', '-l', 'F.Cu',
                        '-o', temp + '/', board], check=True, stdout=subprocess.DEVNULL)
        export_ms = (perf_counter() - start) * 1000
        text = next(Path(temp).glob('*.gbr')).read_text()
    assert '%FSLAX46Y46*%' in text and '%MOMM*%' in text
    regions = list(gerber_regions(text))
    counts = Counter(n for n, _ in regions)
    reference = dict(regions)
    zones = children(sexpdata.loads(board.read_text()), 'zone')
    front = [z for z in zones if value(z, 'layer') == 'F.Cu']
    nets = Counter(value(z, 'net') for z in front)
    cases = []
    for z in front:
        net = value(z, 'net')
        outlines = children(z, 'polygon')
        if counts[net] != 1 or nets[net] != 1 or len(outlines) != 1:
            continue
        if children(z, 'keepout') or not children(z, 'fill') or value(children(z, 'fill')[0], 'mode'):
            continue
        points = children(children(outlines[0], 'pts')[0], 'xy')
        if not 3 <= len(points) <= 12:
            continue
        ring = [dict(x=round(x*1e6), y=round(y*1e6)) for _, x, y in points]
        cases.append((net, dict(outline=[ring], minimum=round(value(z, 'min_thickness')*1e6))))
    if not cases:
        print(board.name, 'no eligible regions', len(front), 'single-layer F.Cu zones')
        return
    start = perf_counter()
    run = subprocess.run([args.engine], input=''.join(json.dumps(z)+'\n' for _, z in cases),
                         capture_output=True, text=True, check=True)
    engine_ms = (perf_counter() - start) * 1000
    print(f"KiCad full F.Cu export {export_ms:.1f} ms, Blood selected outline batch {engine_ms:.1f} ms")
    errors = []
    for (net, _), output in zip(cases, run.stdout.splitlines(), strict=True):
        copper = Polygon()
        for ring in json.loads(output):
            shape = Polygon([(p['x'], p['y']) for p in ring]).buffer(0)
            copper = copper.symmetric_difference(shape)
        ref = reference[net]
        errors.append(copper.symmetric_difference(ref).area / max(1, ref.area))
    print(board.name, 'single-layer F.Cu zones', len(front), 'eligible', len(errors),
          'exact', errors.count(0), 'within 1% symmetric difference', sum(e <= .01 for e in errors),
          'max relative error', max(errors))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='kicad-cli')
    parser.add_argument('engine', type=Path)
    parser.add_argument('boards', type=Path, nargs='+')
    args = parser.parse_args()
    args.engine = args.engine.resolve()
    for board in args.boards:
        compare(board, args)
