"""Flex and rigid-flex boards as GLB, STL, PLY, BREP and XAO against KiCad's: flex_formats.py BLOOD_CLI BOARD...

Each board gets a part of KiCad's library on its first region and one on the back of its last. It is exported flat, 40 percent
and fully folded, with and without the parts; BREP and XAO without them only. In GLB files every layer of the construction and
every part has to have the same volume and box, in the others the whole. KiCad leaves gaps in bent strips, so volumes are held
to 0.3 percent, boxes to a micrometre. Needs numpy, BACKPLANE_STEP2GLB, a C++ compiler and OCCT's headers.
"""
import concurrent.futures as cf, json, os, re, shutil, struct, subprocess, sys, tempfile
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
RUNTIME = os.environ.get("KICAD_RUNTIME", os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4"))
KICAD = RUNTIME + "/bin/kicad-cli"
MODEL = RUNTIME + "/share/kicad/3dmodels/Resistor_SMD.3dshapes/R_0603_1608Metric.step"


def glb(p):
    b=p.read_bytes(); n=struct.unpack('<I',b[12:16])[0]; j=json.loads(b[20:20+n]); bin_=b[28+n:]
    def acc(i):
        a=j['accessors'][i]; v=j['bufferViews'][a['bufferView']]; o=v.get('byteOffset',0)+a.get('byteOffset',0)
        ty={5126:'<f4',5125:'<u4',5123:'<u2',5121:'u1'}[a['componentType']]; w={'SCALAR':1,'VEC3':3}[a['type']]
        if v.get('byteStride') and v['byteStride']!=np.dtype(ty).itemsize*w:
            s=v['byteStride']; return np.stack([np.frombuffer(bin_,ty,w,o+k*s) for k in range(a['count'])])
        return np.frombuffer(bin_,ty,a['count']*w,o).reshape(-1,w)
    out={}
    def mat(d):
        if 'matrix' in d: return np.array(d['matrix'],float).reshape(4,4).T
        m=np.eye(4); 
        if 'rotation' in d:
            x,y,z,w=d['rotation']; m[:3,:3]=[[1-2*(y*y+z*z),2*(x*y-z*w),2*(x*z+y*w)],[2*(x*y+z*w),1-2*(x*x+z*z),2*(y*z-x*w)],[2*(x*z-y*w),2*(y*z+x*w),1-2*(x*x+y*y)]]
        if 'scale' in d: m[:3,:3]=m[:3,:3]*d['scale']
        if 'translation' in d: m[:3,3]=d['translation']
        return m
    def go(i,m,name):
        d=j['nodes'][i]; m=m@mat(d); nm=d.get('name','')
        name=name or (nm if nm and not nm.startswith('=>') else None)
        if 'mesh' in d:
            me=j['meshes'][d['mesh']]
            for pr in me['primitives']:
                if pr.get('mode',4)!=4: continue
                v=acc(pr['attributes']['POSITION'])@m[:3,:3].T+m[:3,3]; t=v[acc(pr['indices']).ravel()].reshape(-1,3,3)
                key=(me.get('name','') if re.search('_(PCB|Flex|Stiffener|Adhesive|Coverlay)(_\\d+)?$',me.get('name','')) else (name if name and name!='PCB' else nm)) or '?'
                key=re.sub(r'^.*_(PCB|Flex|Stiffener|Adhesive|Coverlay)(_\d+)?$',r'\1',key)
                out.setdefault(key,[]).append(t*1000)
        for c in d.get('children',[]): go(c,m,name)
    for r in j['scenes'][0]['nodes']: go(r,np.eye(4),None)
    return {k:np.concatenate(v)[:,:,[0,2,1]]*[1,-1,1] for k,v in out.items()}


def stl(p):
    b=p.read_bytes()
    if b[:5]==b'solid' and b'facet' in b[:400]:
        return {'all':np.array(re.findall(rb'vertex\s+(\S+)\s+(\S+)\s+(\S+)',b),float).reshape(-1,3,3)}
    n=struct.unpack('<I',b[80:84])[0]; return {'all':np.frombuffer(b,np.dtype([('n','<f4',3),('v','<f4',(3,3)),('a','<u2')]),n,84)['v'].astype(float)}


def ply(p):
    b=p.read_bytes(); h,_,r=b.partition(b'end_header\n'); 
    if b'ascii' in h:
        nv=int(re.search(rb'element vertex (\d+)',h)[1]); L=r.split(b'\n'); v=np.array([l.split()[:3] for l in L[:nv]],float); nf=int(re.search(rb'element face (\d+)',h)[1])
        return {'all':v[np.array([l.split()[1:4] for l in L[nv:nv+nf]],int)]}
    raise SystemExit(h.decode())


def meas(d,signed):
    out={}
    for k,t in d.items():
        vol=np.einsum('ij,ij->i',t[:,0]-t[0,0],np.cross(t[:,1]-t[0,0],t[:,2]-t[0,0])).sum()/6
        area=np.linalg.norm(np.cross(t[:,1]-t[:,0],t[:,2]-t[:,0]),axis=1).sum()/2
        out[k]=(abs(vol),area,t.min((0,1)),t.max((0,1)))
    return out


def part(n, at, side):
    return (f'(footprint "x:part" (layer "{side}.Cu") (uuid "00000000-0000-4000-8000-0000000001{n:02d}") (at {at[0]} {at[1]} 0)'
            f'(property "Reference" "P{n}" (at 0 0 0) (layer "{side}.SilkS") (uuid "00000000-0000-4000-8000-0000000002{n:02d}")) (attr smd)'
            f'(model "{MODEL}" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))\n')


def with_parts(board, to):
    """A copy whose own models are gone."""
    text = re.sub(r'\(model "[^"]*"', '(model "none.step"', board.read_text()).rstrip()
    meta = json.loads(Path(f"{board}.backplane.json").read_text())
    regions = [r["shape"]["outline"] for r in (meta.get("items") or meta["extensions"])["root"]["board_structure"]["regions"]]
    middles = sorted(tuple(sum(p[j] for p in o) / len(o) / 1e6 for j in (0, 1)) for o in regions)
    to.write_text(text[:-1] + part(1, middles[0], "F") + part(2, middles[-1], "B") + ")\n")
    shutil.copy(f"{board}.backplane.json", f"{to}.backplane.json")
    return to


def build(reader):
    subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"),
                    str(HERE.parent / "step/verify.cpp"), "-o", str(reader), "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d",
                    "-lTKMath", "-lTKernel"], check=True)


def solids(reader, path):
    got = subprocess.run([reader, "--solids", str(path)], capture_output=True, text=True, check=True)
    rows = [[float(x) for x in line.split()[1:]] for line in got.stdout.splitlines() if line.startswith("SOLID")]
    v = np.array(rows)
    return {"all": (abs(v[:, 0]).sum(), 0, v[:, 1:4].min(0), v[:, 4:].max(0))}, "invalid" in got.stderr


def apart(a, b):
    """What differs between KiCad's measures and ours."""
    if set(a) != set(b):
        return f"one side only {sorted(set(a) ^ set(b))}"
    for k in a:
        far = max(abs(a[k][2] - b[k][2]).max(), abs(a[k][3] - b[k][3]).max())
        if far > 1e-3 or abs(a[k][0] - b[k][0]) > max(3e-3 * a[k][0], 1e-3):
            return f"{k} KiCad {a[k][0]:.4f} mm3, ours {b[k][0]:.4f}, box off by {far:.5f} mm"
    return ""


def compare(root, ours, reader, board, form, fold, parts):
    flags = ([] if fold == "flat" else [f"--fold-percent={fold}"]) + ([] if parts else ["--no-components"])
    name = f"{board.stem} {fold}{' with parts' if parts else ''} {form}"
    seen = []
    for who, cli in (("kicad", KICAD), ("ours", ours)):
        out = root / who / name.replace(" ", "_") / f"x.{form}"
        out.parent.mkdir(parents=True)
        got = subprocess.run([cli, "pcb", "export", form, "-f", "-o", str(out), *flags, str(board)], capture_output=True, text=True)
        if not out.exists():
            return False, f"{name}: {who} exits {got.returncode}: {(got.stdout + got.stderr)[-300:]}"
        if form in ("brep", "xao"):
            m, broken = solids(reader, out)
            if broken and who == "ours":
                return False, f"{name}: a solid is not valid"
            seen.append(m)
        else:
            seen.append(meas({"glb": glb, "stl": stl, "ply": ply}[form](out), True))
    wrong = apart(*seen)
    return (False, f"{name}: {wrong}") if wrong else (True, name)


def main(ours, *boards):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        build(root / "verify")
        copies = [with_parts(Path(b), root / Path(b).name) for b in boards]
        jobs = [(b, form, fold, parts) for form in ("glb", "stl", "ply", "brep", "xao") for b in copies for fold in ("flat", "40", "100")
                for parts in ((True, False) if form not in ("brep", "xao") else (False,))]
        with cf.ThreadPoolExecutor(8) as pool:
            got = list(pool.map(lambda j: compare(root, ours, str(root / "verify"), *j), jobs))
        for fine, line in got:
            if not fine:
                print("DIFF", line)
        good = sum(fine for fine, _ in got)
        print(f"{good} of {len(got)} exports the same")
        return good != len(got)


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
