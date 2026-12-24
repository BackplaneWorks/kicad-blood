#!/usr/bin/env python3
"""Compares `sch export svg` and `sch export pdf` with KiCad's own, in the order things are drawn.

    sch_pages.py CLI SCHEMATIC...      roots, with or without .kicad_sch

An SVG page must have the same bytes, but for its title and how embedded PNGs are packed: their
pixels are compared. A PDF page must draw the same items in the same order, each with the same
colours, width, dashes and font; KiCad repeats settings that change nothing, which do not count.
"""
import base64
import concurrent.futures
import os
import re
import struct
import subprocess
import sys
import tempfile
import zlib

KICAD = os.path.expanduser(os.environ.get(
    'KICAD_CLI', '~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli'))
TITLE = re.compile(r'<title>.*?</title>', re.S)
IMAGE = re.compile(r'base64,([^"]*)"', re.S)
TOKEN = re.compile(rb'\((?:\\.|[^\\()])*\)|<[0-9A-Fa-f\s]*>|\[[^\]]*\]|/[^\s/<>\[\]()]+|[^\s/<>\[\]()]+')
STATE = {b'w': 'w', b'd': 'd', b'J': 'J', b'j': 'j', b'M': 'M', b'gs': 'gs', b'rg': 'fill', b'g': 'fill',
         b'RG': 'line', b'G': 'line', b'Tf': 'Tf', b'Tr': 'Tr', b'Tz': 'Tz', b'cm': 'cm'}


def pixels(png):
    """What a PNG without interlacing holds: its header, palette and unfiltered rows."""
    at, data, rest = 8, b'', []
    while at < len(png):
        size, = struct.unpack('>I', png[at:at + 4])
        kind, body = png[at + 4:at + 8], png[at + 8:at + 8 + size]
        if kind == b'IDAT':
            data += body
        elif kind in (b'IHDR', b'PLTE', b'tRNS'):
            # Colours past the end of a list of transparencies are solid.
            rest.append((kind, body.rstrip(b'\xff') if kind == b'tRNS' else body))
        at += 12 + size
    wide, high, depth, colour = struct.unpack('>IIBB', rest[0][1][:10])
    bits = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[colour] * depth
    step, row = max(bits // 8, 1), (wide * bits + 7) // 8
    raw, out, above = zlib.decompress(data), bytearray(), bytearray(row)
    for y in range(high):
        how, line = raw[y * (row + 1)], bytearray(raw[y * (row + 1) + 1:(y + 1) * (row + 1)])
        for x in range(row if how else 0):
            left = line[x - step] if x >= step else 0
            corner = above[x - step] if x >= step else 0
            guess = left + above[x] - corner
            near = min((left, above[x], corner), key=lambda v: abs(guess - v))
            line[x] = (line[x] + (0, left, above[x], (left + above[x]) // 2, near)[how]) & 255
        out += line
        above = line
    return rest, bytes(out)


def same_image(a, b):
    raw = [base64.b64decode(s + '=' * (-len(s) % 4)) for s in (re.sub(r'\s', '', a), re.sub(r'\s', '', b))]
    return raw[0] == raw[1] or pixels(raw[0]) == pixels(raw[1])


def same_svg(a, b, known):
    a, b = TITLE.sub('', a), TITLE.sub('', b)
    if a == b:
        return True
    if IMAGE.sub('', a) != IMAGE.sub('', b):
        return False
    for pair in zip(IMAGE.findall(a), IMAGE.findall(b)):
        if pair not in known:
            known[pair] = same_image(*pair)
        if not known[pair]:
            return False
    return True


def pages(path):
    """The streams of a PDF that draw something, in the order of the file."""
    data, out = open(path, 'rb').read(), []
    for m in re.finditer(rb'<<([^>]*(?:>(?!>)[^>]*)*)>>\s*stream\r?\n', data):
        if b'/Subtype' in m[1] or b'/Length1' in m[1]:
            continue
        text = data[m.end():data.find(b'endstream', m.end())]
        if b'Flate' in m[1]:
            try:
                text = zlib.decompressobj().decompress(text)
            except zlib.error:
                continue
        if b' m\n' in text or b' l\n' in text or b' w\n' in text:
            out.append(text)
    return out


def drawn(page):
    """What is painted, each with the settings that show in it."""
    out, args, path, names, kept = [], [], [], {}, []
    now = {'d': (b'[]', b'0')}
    for t in TOKEN.findall(page):
        if re.match(rb'/(GS|Im)\d+$', t):
            t = names.setdefault(t, b'/%s#%d' % (t[1:3], len(names)))
        if t in STATE:
            key = STATE[t]
            now[key] = (now.get(key, ()) if key == 'cm' else ()) + tuple(args)
        elif t == b'q':
            kept.append(dict(now))
        elif t == b'Q':
            now = kept.pop()
        elif t in (b'S', b's', b'f', b'F', b'f*', b'B', b'B*', b'b', b'b*', b'n', b'Tj', b'TJ', b'Do'):
            keys = ['cm', 'gs']
            if t[:1] in b'fFBbT':
                keys.append('fill')
            if t[:1] in b'SsBb':
                keys += ['line', 'w', 'd', 'J', 'j']
            if t[:1] == b'T':
                keys += ['Tf', 'Tr', 'Tz']
            out.append((t, tuple(args), tuple(path), tuple((k, now.get(k)) for k in keys)))
            path = []
        elif re.match(rb'[-+.\d(<\[/]', t):
            args.append(t)
            continue
        else:
            path.append((t, *args))
        args = []
    return out


def check(cli, root):
    root = root.removesuffix('.kicad_sch')
    name, faults, known = os.path.basename(root), [], {}
    env = dict(os.environ, KICAD_RUNTIME=os.path.dirname(os.path.dirname(KICAD)))
    env.pop('BLOOD_KICAD_BRIDGE', None)
    with tempfile.TemporaryDirectory(dir=os.environ.get('BP_TMP')) as tmp:
        jobs = []
        for who, tool in (('kicad', KICAD), ('ours', cli)):
            for kind in ('svg', 'pdf'):
                out = f'{tmp}/{who}' + ('.pdf' if kind == 'pdf' else '')
                jobs.append((who, kind, subprocess.Popen(
                    [tool, 'sch', 'export', kind, '-o', out, root + '.kicad_sch'], env=env,
                    stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)))
        for who, kind, job in jobs:
            said = job.communicate(timeout=300)[1].decode(errors='replace')
            if job.returncode:
                faults.append(f'{who} {kind} exit {job.returncode}: {said.strip()[-160:]}')
        if faults:
            return name, 0, 0, faults
        svgs = [sorted(os.listdir(f'{tmp}/{who}')) for who in ('kicad', 'ours')]
        if svgs[0] != svgs[1]:
            faults.append(f'SVG files {svgs[0]} against {svgs[1]}')
        for f in svgs[0] if svgs[0] == svgs[1] else []:
            a, b = (open(f'{tmp}/{who}/{f}', encoding='utf8').read() for who in ('kicad', 'ours'))
            if not same_svg(a, b, known):
                faults.append(f'SVG {f}')
        a, b = pages(f'{tmp}/kicad.pdf'), pages(f'{tmp}/ours.pdf')
        if len(a) != len(b) or not a:
            faults.append(f'PDF has {len(b)} pages, KiCad {len(a)}')
        for n, (x, y) in enumerate(zip(a, b)):
            if drawn(x) != drawn(y):
                faults.append(f'PDF page {n + 1}')
        return name, len(svgs[0]), len(a), faults


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    cli, bad, svg, pdf = os.path.abspath(sys.argv[1]), 0, 0, 0
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        for name, s, p, faults in pool.map(lambda r: check(cli, r), sys.argv[2:]):
            svg, pdf = svg + s, pdf + p
            for f in faults[:6]:
                print(f'FAIL {name}: {f}')
            bad += bool(faults)
    print(f'{"FAIL" if bad else "PASS"} schematics drawn as KiCad does, in its order: '
          f'{len(sys.argv) - 2 - bad} of {len(sys.argv) - 2} ({svg} SVG and {pdf} PDF pages)')
    sys.exit(bool(bad))


if __name__ == '__main__':
    main()
