"""Compare simple solid F.Cu pours to KiCad's checked Gerber regions.

Requires sexpdata and shapely. Build with blood build zone_probe.fill.main -o PATH.
Only nets with one F.Cu zone qualify. Add --board-engine PROBE
(blood build zone_probe.board.main -o PROBE) for board-derived obstacles.
Without it the comparison isolates the outline opening stage.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import re
import subprocess
import tempfile
from time import perf_counter

import sexpdata
from shapely.geometry import Polygon
from shapely.ops import unary_union


def children(node, key):
    return [e for e in node[1:] if isinstance(e, list) and e and str(e[0]) == key]


def value(node, key):
    return next((e[1] for e in children(node, key)), None)


def gerber_regions(text):
    # TO.N is modal. TD.AperFunction only clears the aperture attribute,
    # so following G36 regions still belong to the last assigned net.
    net = None
    conductor = False
    tokens = re.compile(r'%TO\.N,([^*]*)\*%|%TA\.AperFunction,([^*]*)\*%|'
                        r'%TD(.*?)\*%|G36\*(.*?)G37\*', re.S)
    for name, function, clear, region in (m.groups() for m in tokens.finditer(text)):
        if name is not None:
            net = name
        elif function is not None:
            conductor = function == 'Conductor'
        elif clear is not None:
            if clear in ('', '.N'):
                net = None
            if clear in ('', '.AperFunction'):
                conductor = False
        elif conductor and net:
            if region.count('D02*') != 1 or 'G02*' in region or 'G03*' in region:
                raise ValueError('unsupported Gerber contour')
            points = [(int(x), -int(y)) for x, y in re.findall(r'X(-?\d+)Y(-?\d+)D0[12]\*', region)]
            if len(points) < 3:
                raise ValueError('missing Gerber points')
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
    regions = defaultdict(list)
    for name, shape in gerber_regions(text):
        regions[name].append(shape)
    zones = children(sexpdata.loads(board.read_text()), 'zone')
    front = [z for z in zones if value(z, 'layer') == 'F.Cu']
    nets = Counter(value(z, 'net') for z in front)
    for z in zones:
        for layers in children(z, 'layers'):
            if set(layers[1:]) & {'F.Cu', '*.Cu', 'F&B.Cu'}:
                nets[value(z, 'net')] += 1
    cases = []
    ids = []
    for z in front:
        net = value(z, 'net')
        outlines = children(z, 'polygon')
        if net not in regions or nets[net] != 1 or len(outlines) != 1:
            continue
        if children(z, 'keepout') or not children(z, 'fill') or value(children(z, 'fill')[0], 'mode'):
            continue
        points = children(children(outlines[0], 'pts')[0], 'xy')
        if not 3 <= len(points) <= 12:
            continue
        ring = [dict(x=round(x*1e6), y=round(y*1e6)) for _, x, y in points]
        ids.append(value(z, "uuid"))
        cases.append((net, dict(outline=[ring], minimum=round(value(z, 'min_thickness')*1e6))))
    if not cases:
        print(board.name, 'no eligible regions', len(front), 'single-layer F.Cu zones')
        return
    start = perf_counter()
    if args.board_engine:
        jobs = subprocess.check_output([args.board_engine.resolve(), board,
                                        board.with_suffix('.kicad_pro'), *ids], text=True)
    else:
        jobs = ''.join(json.dumps(z)+'\n' for _, z in cases)
    run = subprocess.run([args.engine], input=jobs,
                         capture_output=True, text=True, check=True)
    engine_ms = (perf_counter() - start) * 1000
    print(f"KiCad full F.Cu export {export_ms:.1f} ms, Blood selected batch {engine_ms:.1f} ms")
    errors = []
    for (net, _), output in zip(cases, run.stdout.splitlines(), strict=True):
        copper = Polygon()
        for ring in json.loads(output):
            shape = Polygon([(p['x'], p['y']) for p in ring]).buffer(0)
            copper = copper.symmetric_difference(shape)
        ref = unary_union(regions[net])
        errors.append(copper.symmetric_difference(ref).area / max(1, ref.area))
        if args.details and errors[-1] > .01:
            print(f"{net}: error {errors[-1]:.3%}, missing {(ref-copper).area/1e12:.5f} mm²,"
                  f" excess {(copper-ref).area/1e12:.5f} mm²")
    print(board.name, 'single-layer F.Cu zones', len(front), 'eligible', len(errors),
          'regions', sum(len(regions[net]) for net, _ in cases), 'exact', errors.count(0), 'within 1% symmetric difference', sum(e <= .01 for e in errors),
          'max relative error', max(errors))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', default='kicad-cli')
    parser.add_argument('--details', action='store_true')
    parser.add_argument('--board-engine', type=Path)
    parser.add_argument('engine', type=Path)
    parser.add_argument('boards', type=Path, nargs='+')
    args = parser.parse_args()
    args.engine = args.engine.resolve()
    for board in args.boards:
        compare(board, args)
