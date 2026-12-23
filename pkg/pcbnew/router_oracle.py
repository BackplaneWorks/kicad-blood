"""Compare named straight tracks on boards with a uniform net clearance."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from decimal import Decimal


def nm(x):
    return int(Decimal(x) * 1_000_000)


def tracks(board):
    for body in re.findall(r'^\t\(segment\n(.*?)^\t\)', board.read_text(), re.M | re.S):
        fields = dict(re.findall(r'\((\w+) (.*)\)', body))
        coords = fields['start'].split() + fields['end'].split() + [fields['width']]
        yield (fields['uuid'].strip('"'), fields['net'], fields['layer'], list(map(nm, coords)))


def nearby(items, gap):
    active = []
    for item in sorted(items, key=lambda t: min(t[3][0], t[3][2]) - t[3][4]):
        a = item[3]
        left = min(a[0], a[2]) - a[4] - gap - 100000
        active = [t for t in active if max(t[3][0], t[3][2]) + t[3][4] >= left]
        for other in active:
            yield other, item
        active.append(item)


def pair_gap(settings, net, other, default):
    # Explicit assignments and standard P/N and +/- suffixes. See
    # DRC_ENGINE::loadImplicitRules for coupled pair clearance overrides.
    a, b = net.strip('"'), other.strip('"')
    if not a or not b or a[:-1] != b[:-1] or {a[-1], b[-1]} not in (set('PN'), set('+-')):
        return default
    assignments = settings.get('netclass_assignments') or {}
    classes = sorted(settings['classes'], key=lambda c: c.get('priority', 2147483647))
    for c in classes:
        if c['name'] == 'Default' or c['name'] in assignments.get(a, []):
            if 'diff_pair_gap' in c:
                return min(default, nm(c['diff_pair_gap']))
    return default


def run(board):
    project = json.loads(board.with_suffix('.kicad_pro').read_text(), parse_float=Decimal)
    clearances = {nm(c['clearance']) for c in project['net_settings']['classes'] if 'clearance' in c}
    if len(clearances) != 1:
        raise ValueError('requires uniform clearance')
    gap = clearances.pop()
    items = list(tracks(board))
    ids = {s[0] for s in items}
    cli = os.environ.get('KICAD_CLI', 'kicad-cli')
    output = subprocess.check_output([cli, 'pcb', 'drc', '--format', 'json', '-o', '/dev/stdout', board])
    report, _ = json.JSONDecoder().raw_decode(output[output.index(b'{'):].decode())
    expected = set()
    for v in report['violations']:
        if v['type'] in ('clearance', 'shorting_items'):
            pair = frozenset(i['uuid'] for i in v['items'])
            if len(pair) == 2 and pair <= ids:
                expected.add(pair)
    rows, keys = [], []
    for (u, net, layer, a), (v, other, side, b) in nearby(items, gap):
        if net == other or layer != side:
            continue
        # Generous broad phase includes near misses as well as violations.
        reach = gap + (a[4] + b[4]) // 2 + 100000
        if any(max(a[i], a[i+2]) + reach < min(b[i], b[i+2]) or
               max(b[i], b[i+2]) + reach < min(a[i], a[i+2]) for i in (0, 1)):
            continue
        # KiCad default ADVANCED_CFG::m_DRCEpsilon = 0.0005 mm.
        minimum = pair_gap(project['net_settings'], net, other, gap)
        rows.append(a + b + [max(0, minimum - 500)])
        keys.append(frozenset((u, v)))
    result = subprocess.check_output(['blood', 'run', 'router_probe.oracle.main'],
                                     input=json.dumps(rows).encode()).decode().strip()
    if len(result) != len(keys) or set(result) - set('01'):
        raise ValueError(result[:100])
    actual = {k for k, bit in zip(keys, result) if bit == '1'}
    print(board.name, len(items), 'tracks', len(keys), 'pairs', len(expected), 'CLI',
          len(actual), 'Blood', len(expected - actual), 'missed', len(actual - expected), 'extra')
    return actual == expected


if __name__ == '__main__':
    sys.exit(int(not all([run(Path(p)) for p in sys.argv[1:]])))
