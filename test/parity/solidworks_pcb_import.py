#!/usr/bin/env python3
"""pcb import of SolidWorks PCB (.SWPcbDoc) boards against KiCad:
   python3 test/parity/solidworks_pcb_import.py BLOOD_CLI KICAD_CLI
Converts real Altium QA .PcbDoc OLE2 compound files to SolidWorks PCB GUID
directory layout and compares native Blood import against live KiCad.
"""
import os, shutil, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
QA_CANDIDATES = [
    os.path.join(os.environ.get('KICAD_SRC', ''), 'qa', 'data', 'pcbnew', 'plugins', 'altium'),
    os.path.join(REPO, '.ref', 'Backplane_KiCad', 'qa', 'data', 'pcbnew', 'plugins', 'altium'),
    os.path.join(os.path.dirname(os.path.dirname(REPO)), '.ref', 'Backplane_KiCad', 'qa', 'data', 'pcbnew', 'plugins', 'altium'),
]
QA = next((p for p in QA_CANDIDATES if os.path.isdir(p)), QA_CANDIDATES[1])
T = f"{os.environ.get('BP_TMP', '/data/bp-tmp')}/sw-pcb-{os.getpid()}/"
os.makedirs(T, exist_ok=True)

RENAME = {
    "Arcs6": "D2864697BB2D411B857EBD69D74447",
    "Board6": "21CE7E3D9BFF41679BACA1184CAF54",
    "BoardRegions": "67075A4119214CE4AB174F9B1A9A41",
    "Classes6": "1122D4F14A924F9CA5C2060AF370E0",
    "Components6": "208CAE8E44BD43D5B3CCA426D9331B",
    "ComponentBodies6": "6DDF94E6CB364893BED31C189F9AF3",
    "Dimensions6": "6148AE8C77B042798B46830E96BB24",
    "Fills6": "5944DE0E258C41E2B0B382AC964048",
    "Models": "874F98A7E25A48EDAD394EB891E503",
    "Nets6": "0201837ACD434D55B34BBC68B75BAB",
    "Pads6": "E4D0C33E25824886ABC7FEEAE7B521",
    "Polygons6": "7ABD4252549749DD8DB16804819AC3",
    "Regions6": "6B3892541AB94CD999291D590B5C86",
    "Rules6": "7009830ADF65423FA6CCB73A77E710",
    "ShapeBasedRegions6": "91241C66300E4490965070BA56F6F7",
    "Texts6": "4AF3D139533041489C2A57BBF9890D",
    "Tracks6": "5D0C6E18E16A4BBFAA256C24B79EAE",
    "Vias6": "2AF5387F097242D3A1095B6FAC3397",
    "WideStrings6": "9B378679AF85466C8673A41EE46393",
}

NOSTREAM = 0xFFFFFFFF

def convert_to_swpcbdoc(src: str, dst: str) -> None:
    data = bytearray(open(src, 'rb').read())
    sector_shift = struct.unpack_from('<H', data, 30)[0]
    sec_size = 1 << sector_shift
    first_dir = struct.unpack_from('<I', data, 48)[0]

    # Build FAT from DIFAT in header (109 entries) + any chained DIFAT sectors
    difat = [s for s in struct.unpack_from('<109I', data, 76) if s < 0xFFFFFFFC]
    difat_sec = struct.unpack_from('<I', data, 68)[0]
    while difat_sec < 0xFFFFFFFC:
        off = (difat_sec + 1) * sec_size
        vals = struct.unpack_from(f'<{sec_size // 4}I', data, off)
        difat.extend(s for s in vals[:-1] if s < 0xFFFFFFFC)
        difat_sec = vals[-1]
    fat = []
    for s in difat:
        off = (s + 1) * sec_size
        fat.extend(struct.unpack_from(f'<{sec_size // 4}I', data, off))

    # Follow directory sector chain
    dir_secs = []
    cur = first_dir
    while cur < 0xFFFFFFFC:
        dir_secs.append(cur)
        cur = fat[cur]

    entries_per_sec = sec_size // 128

    def entry_off(idx: int) -> int:
        return (dir_secs[idx // entries_per_sec] + 1) * sec_size + (idx % entries_per_sec) * 128

    def read_name(idx: int) -> str:
        off = entry_off(idx)
        nlen = struct.unpack_from('<H', data, off + 64)[0]
        if nlen < 2:
            return ''
        return data[off:off + nlen - 2].decode('utf-16-le', errors='replace')

    def write_name(idx: int, name: str) -> None:
        off = entry_off(idx)
        raw = name.encode('utf-16-le') + b'\x00\x00'
        assert len(raw) <= 64
        data[off:off + 64] = raw + b'\x00' * (64 - len(raw))
        struct.pack_into('<H', data, off + 64, len(raw))

    # Collect direct children of root (entry 0) via BST traversal
    root_child = struct.unpack_from('<I', data, entry_off(0) + 76)[0]
    kids = []
    stack = [root_child]
    seen = set()
    while stack:
        i = stack.pop()
        if i == NOSTREAM or i in seen:
            continue
        seen.add(i)
        kids.append(i)
        off = entry_off(i)
        l, r = struct.unpack_from('<II', data, off + 68)
        stack.append(l)
        stack.append(r)

    # Rename top-level Altium storages to SolidWorks GUIDs
    for idx in kids:
        old = read_name(idx)
        if old in RENAME:
            write_name(idx, RENAME[old])

    # Rebuild balanced BST over root's children using CFB sort order (len, upper)
    kids.sort(key=lambda i: (len(read_name(i)), read_name(i).upper()))

    def build_bst(arr):
        if not arr:
            return NOSTREAM
        mid = len(arr) // 2
        node = arr[mid]
        l = build_bst(arr[:mid])
        r = build_bst(arr[mid + 1:])
        off = entry_off(node)
        struct.pack_into('<II', data, off + 68, l, r)
        data[off + 67] = 1  # black
        return node

    new_root_child = build_bst(kids)
    struct.pack_into('<I', data, entry_off(0) + 76, new_root_child)

    with open(dst, 'wb') as f:
        f.write(data)

SOURCES = [
    ("issue24847_PCB1.SWPcbDoc", os.path.join(QA, "issue24847", "PCB1.PcbDoc")),
    ("issue24654_PCB1.SWPcbDoc", os.path.join(QA, "issue24654", "PCB1.PcbDoc")),
    ("region_mask.SWPcbDoc", os.path.join(QA, "issue13750", "altium2kicad_region_soldermask_expansion.PcbDoc")),
    ("Fastino.SWPcbDoc", os.path.join(QA, "issue24456", "Fastino_Ground_Isolator.PcbDoc")),
]

if __name__ == '__main__':
    files = []
    for out_name, src in SOURCES:
        if os.path.exists(src):
            dst = os.path.join(T, out_name)
            convert_to_swpcbdoc(src, dst)
            files.append(dst)

    if not files:
        print("No Altium QA .PcbDoc fixtures found")
        sys.exit(1)

    bad = subprocess.run([sys.executable, os.path.join(HERE, 'pads_import.py'), *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode

    # Also verify explicit --format solidworks on a non-.SWPcbDoc filename
    if not bad:
        fmt_dir = os.path.join(T, 'fmt-explicit')
        os.makedirs(fmt_dir, exist_ok=True)
        bin_in = os.path.join(fmt_dir, 'board.bin')
        shutil.copy(files[2], bin_in)
        k_out = os.path.join(fmt_dir, 'k.kicad_pcb')
        b_out = os.path.join(fmt_dir, 'b.kicad_pcb')
        rk = subprocess.run([sys.argv[2], 'pcb', 'import', '--format', 'solidworks', '-o', k_out, bin_in], capture_output=True, text=True)
        rb = subprocess.run([sys.argv[1], 'pcb', 'import', '--format', 'solidworks', '-o', b_out, bin_in], capture_output=True, text=True, env=dict(os.environ, BLOOD_KICAD_NO_BRIDGE='1'))
        if rk.returncode != rb.returncode or rk.stdout.replace(k_out, 'OUT') != rb.stdout.replace(b_out, 'OUT') or rk.stderr != rb.stderr:
            print('explicit --format solidworks: DIFFERS')
            print('  KiCad:', rk.returncode, repr(rk.stdout), repr(rk.stderr))
            print('  Blood:', rb.returncode, repr(rb.stdout), repr(rb.stderr))
            bad = 1
        else:
            rd = subprocess.run([sys.executable, os.path.join(HERE, 'import_diff.py'), b_out, k_out], capture_output=True, text=True)
            if rd.returncode != 0:
                print('explicit --format solidworks board: DIFFERS')
                print(rd.stdout, rd.stderr)
                bad = 1
            else:
                print('explicit --format solidworks (board.bin): same')

    if not bad:
        shutil.rmtree(T)
    sys.exit(bad)
