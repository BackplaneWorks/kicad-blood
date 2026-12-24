"""Compare Blood and KiMath segment oracles within one nm of tangency."""
import argparse
import json
import math
import random
import subprocess


def sample(rng, i):
    # One endpoint projects onto the first track. The other extends
    # outward along its normal. Cycle through all four width parities.
    x, y = rng.randint(-1000000, 1000000), rng.randint(-1000000, 1000000)
    if not (x or y):
        x = 1
    fraction = rng.random()
    first, second = 200000 + i % 2, 100000 + (i // 2) % 2
    gap = 100000
    radius = (first + second) / 2 + gap + rng.uniform(-1, 1)
    cx = round(fraction * x - radius * y / math.hypot(x, y))
    cy = round(fraction * y + radius * x / math.hypot(x, y))
    return [0, 0, x, y, first, cx, cy, cx - y, cy + x, second, gap]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('blood', help='router_probe.oracle.main executable')
    parser.add_argument('kimath', help='segment_oracle.cpp executable')
    parser.add_argument('--seed', type=int, default=42)
    args = parser.parse_args()
    rng = random.Random(args.seed)
    rows = [sample(rng, i) for i in range(10000)]
    text = ''.join(' '.join(map(str, row)) + '\n' for row in rows)
    ref = subprocess.check_output([args.kimath], input=text, text=True).strip()
    got = subprocess.check_output([args.blood], input=json.dumps(rows), text=True).strip()
    for result in (ref, got):
        if len(result) != len(rows) or set(result) - set('01'):
            raise ValueError('malformed segment oracle response')
    bad = [i for i in range(len(rows)) if ref[i] != got[i]]
    for i in bad[:5]:
        print(rows[i], 'KiMath', ref[i], 'Blood', got[i])
    print('seed', args.seed, 'pairs', len(rows), 'hits', ref.count('1'), 'differences', len(bad))
    return int(bool(bad))


if __name__ == '__main__':
    raise SystemExit(main())
