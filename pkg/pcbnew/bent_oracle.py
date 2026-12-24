"""Runs another oracle on boards whose polygons have arcs for some of their sides.
bent_oracle.py SCRIPT_oracle.py ARGUMENTS OF THAT SCRIPT... Every gr_poly, fp_poly and zone outline the script writes is bent, the same way for the same text."""
import builtins, io, math, pathlib, random, re, runpy, sys, zlib
SIDES = re.compile(r'(\((?:gr_poly|fp_poly|polygon)\s*\(pts)((?:\s*\(xy [-\d.e]+ [-\d.e]+\))+)\s*\)')
num = lambda v: '%.6f' % v
def bend(m):
    r = random.Random(zlib.crc32(m[2].encode())); p = [(float(a), float(b)) for a, b in re.findall(r'\(xy (\S+) (\S+?)\)', m[2])]; out = []; k = 0
    while k < len(p):
        a, b = p[k], p[(k + 1) % len(p)]
        if k + 1 < len(p) + (r.random() < .5) and math.dist(a, b) > .02 and r.random() < .5:
            w = r.choice([.02, .2, .5, .8]) * r.choice([-1, 1]); c = ((a[0] + b[0]) / 2 - (b[1] - a[1]) * w, (a[1] + b[1]) / 2 + (b[0] - a[0]) * w)
            out.append('(arc (start %s %s) (mid %s %s) (end %s %s))' % tuple(map(num, (*a, *c, *b)))); k += r.choice([1, 2])
        else: out.append('(xy %s %s)' % (num(a[0]), num(a[1]))); k += 1
    return m[1] + ' ' + ' '.join(out) + ')'
plain = pathlib.Path.write_text
def write(self, text, *a, **k): return plain(self, SIDES.sub(bend, text) if self.suffix == '.kicad_pcb' else text, *a, **k)
class Bent(io.StringIO):
    def __init__(self, path): super().__init__(); self.path = pathlib.Path(path)
    def write(self, text): write(self.path, text); return len(text)
real = open
def opened(name, mode='r', *a, **k): return Bent(name) if 'w' in mode and str(name).endswith('.kicad_pcb') else real(name, mode, *a, **k)
if __name__ == '__main__':
    pathlib.Path.write_text = write; builtins.open = opened
    sys.argv = sys.argv[1:]; sys.path.insert(0, str(pathlib.Path(sys.argv[0]).resolve().parent)); runpy.run_path(sys.argv[0], run_name='__main__')
