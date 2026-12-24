"""ps_diff.py OURS KICAD: compares two folders of PostScript plots by what each file draws, in order.

Every painted thing is compared with the state that shows in it: colour, line width, dash and place. Numbers may
differ by one in the sixth digit. The header must be the same but for the date. KiCad picks colours again that are
already picked; that draws nothing and is not counted.
"""
import os
import re
import sys

PAINT = {'stroke', 'poly0', 'poly1', 'poly2', 'rect0', 'rect1', 'rect2', 'cir0', 'cir1', 'cir2', 'arc0', 'arc1', 'arc2'}


def drawn(text):
    head, body = text.split('%%EndPageSetup\n', 1)
    head = re.sub(r'%%CreationDate:.*\n', '', head)
    width = head.strip().split('\n')[-1]
    color, dash, path, out = None, 'solidline', [], []
    lines = iter(body.split('\n'))
    for line in lines:
        op = line.rsplit(' ', 1)[-1]
        if op == 'setrgbcolor': color = line
        elif op == 'setlinewidth': width = line
        elif op in ('setdash', 'solidline'): dash = line
        elif op == 'newpath': path = []
        elif op in ('moveto', 'lineto'): path.append(line)
        elif op in PAINT:
            # A filled rectangle has no outline.
            state = (color,) if op in ('rect1', 'rect2') else (color, width, dash)
            # The prologue draws both kinds of filled shape alike.
            kind = op[:-1] + '1' if op.endswith('2') else op
            out.append((kind, line[:-len(op)].strip(), tuple(path), state))
            path = []
        elif line == '/origstate save def':
            data = [line]
            for line in lines:
                data.append(line)
                if line == 'origstate restore': break
            out.append(('image', '\n'.join(data), (), ()))
        elif line: out.append((line, '', (), ()))
    return head, out


def near(a, b):
    if a == b: return True
    x, y = re.split(r'[ \n]', flat(a)), re.split(r'[ \n]', flat(b))
    if len(x) != len(y): return False
    for u, v in zip(x, y):
        if u == v: continue
        try: p, q = float(u), float(v)
        except ValueError: return False
        if abs(p - q) > 1.01e-5 * max(abs(p), abs(q)): return False
    return True


def flat(item):
    return ' '.join(str(p) if isinstance(p, str) else flat(p) for p in item if p is not None)


def compare(ours, kicad):
    """'' when both files draw the same, else what differs first."""
    a, b = (drawn(open(f, encoding='latin-1').read()) for f in (ours, kicad))
    if a[0] != b[0]:
        x, y = a[0].split('\n'), b[0].split('\n')
        return 'header: ' + next((f'{p!r} / {q!r}' for p, q in zip(x, y) if p != q), 'length')
    for i, (p, q) in enumerate(zip(a[1], b[1])):
        if not near(p, q): return f'item {i} of {len(a[1])}/{len(b[1])}: {str(p)[:170]} / {str(q)[:170]}'
    return '' if len(a[1]) == len(b[1]) else f'{len(a[1])} items / {len(b[1])}'


if __name__ == '__main__':
    bad = 0
    names = sorted(set(os.listdir(sys.argv[1])) | set(os.listdir(sys.argv[2])))
    for n in names:
        pair = [os.path.join(d, n) for d in sys.argv[1:3]]
        why = compare(*pair) if all(map(os.path.exists, pair)) else 'only one has it'
        if why:
            bad += 1
            print(n, why)
    print(f'{len(names) - bad} of {len(names)} the same')
    sys.exit(bad != 0)
