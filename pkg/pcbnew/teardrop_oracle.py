"""Compares the teardrops of a refill with KiCad's, point for point.

teardrop_oracle.py KICAD_CLI PROBE BOARDS SEED

PROBE is zone_probe.teardrops. Every net gets a random route from length_oracle.py whose pads and vias want teardrops.
PARTS=kinds limits what the routes have, DUMP=dir keeps the boards, SHOW=n sets how many differences to print.
"""
import collections, json, os, random, re, shutil, subprocess, sys, tempfile, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from length_oracle import LAYERS, num, route
K, P, N, S = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
ROOT = Path(os.environ.get('DUMP') or tempfile.mkdtemp())

def style(r):
    yes = lambda p: 'yes' if r.random() < p else 'no'
    return '(teardrops (best_length_ratio %s) (max_length %s) (best_width_ratio %s) (max_width %s) (curved_edges %s) (filter_ratio 0.9) (enabled yes) (allow_two_segments %s) (prefer_zone_connections no))' % (
        num(r.uniform(.3, 1)), num(r.uniform(.4, 2)), num(r.uniform(.5, 1)), num(r.uniform(.6, 2.5)), yes(.5), yes(.6))

def key(net, layer, pts):
    k = pts.index(min(pts))
    return net, layer, tuple(pts[k:] + pts[:k])

def one(k):
    r = random.Random(S * 100000 + k); d = ROOT / ('%d_%d' % (S, k)); d.mkdir(parents=True, exist_ok=True)
    parts = []
    for n in range(40):
        for t in route(r, 'n%d' % n, 20 + 30 * (n % 5), 20 + 20 * (n // 5), lambda: str(uuid.UUID(int=r.getrandbits(128), version=4))):
            if t.startswith(('(footprint', '(via')): t = re.sub(r'(.*)\(net ', lambda m: m[1] + style(r) + ' (net ', t)
            parts.append(t)
    b = d / 'x.kicad_pcb'; out = d / 'k.kicad_pcb'
    b.write_text('(kicad_pcb (version 20260513) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A2") %s (setup)\n%s)' % (LAYERS, '\n'.join(parts)))
    shutil.copy(b, out)
    o = subprocess.run([P, str(b)], capture_output=True, text=True)
    if o.returncode: raise SystemExit('ours %s %s' % (d, o.stderr[-300:]))
    mine = collections.Counter()
    for l in o.stdout.splitlines():
        net, layer, *pts = l.split(); mine[key(net, layer, [tuple(map(int, p.split(','))) for p in pts])] += 1
    p = subprocess.run([K, 'pcb', 'drc', '--refill-zones', '--save-board', '--format', 'json', '-o', str(d / 'd.json'), str(out)], capture_output=True, text=True)
    text = out.read_text(); theirs = collections.Counter()
    if text == b.read_text(): raise SystemExit('KiCad did not save %s %s' % (d, p.stdout + p.stderr))
    for z in re.split(r'\n\t\(zone\n', text)[1:]:
        z = z.split('\n\t)\n')[0]
        if '(teardrop' not in z: continue
        poly = z.split('(polygon')[1].split('(filled_polygon')[0]
        pts = [tuple(round(float(v) * 1e6) for v in q) for q in re.findall(r'\(xy ([-\d.]+) ([-\d.]+)\)', poly)]
        theirs[key(re.search(r'\(net "([^"]*)"\)', z)[1], re.search(r'\(layers? "([^"]*)"\)', z)[1], pts)] += 1
    return k, mine, theirs

if __name__ == '__main__':
    same = missing = extra = shown = 0
    with ThreadPoolExecutor(min(12, os.cpu_count())) as ex:
        for k, mine, theirs in ex.map(one, range(N)):
            same += sum((mine & theirs).values()); missing += sum((theirs - mine).values()); extra += sum((mine - theirs).values())
            for who, rest in ('KiCad', theirs - mine), ('ours', mine - theirs):
                for net, layer, pts in sorted(rest):
                    shown += 1
                    if shown <= int(os.environ.get('SHOW', 8)): print('board %d %s %s %s %s' % (k, who, net, layer, ' '.join('%d,%d' % p for p in pts[:8])))
    print('%d boards; same %d, missing %d, extra %d' % (N, same, missing, extra))
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT, ignore_errors=True)
