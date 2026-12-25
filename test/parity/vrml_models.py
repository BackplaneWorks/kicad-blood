#!/usr/bin/env python3
"""pcb export vrml with a folder for the models, and the jobset setting for it, against KiCad.

usage: vrml_models.py CLI BOARD...
Compares the exit code, the files, the links in the VRML, and the box each linked model fills on the board.
"""
import math, os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
import jobset_settings as S

TOK=re.compile(rb'"[^"]*"|[{}\[\]]|[^\s,{}\[\]"]+|#[^\n]*')
def toks(p): return [t for t in TOK.findall(re.sub(rb'(?m)^#.*$',b'',open(p,'rb').read()))]
def mul(a,b): return [[sum(a[i][k]*b[k][j] for k in range(4)) for j in range(4)] for i in range(4)]
I=[[float(i==j) for j in range(4)] for i in range(4)]
def mat(t,r,s):
    x,y,z,a=r; n=math.sqrt(x*x+y*y+z*z) or 1; x,y,z=x/n,y/n,z/n; c,q=math.cos(a),math.sin(a); C=1-c
    R=[[c+x*x*C,x*y*C-z*q,x*z*C+y*q],[y*x*C+z*q,c+y*y*C,y*z*C-x*q],[z*x*C-y*q,z*y*C+x*q,c+z*z*C]]
    return [[R[i][j]*s[j] for j in range(3)]+[t[i]] for i in range(3)]+[[0,0,0,1]]
def walk(p, inline):
    """The links of a file, or its points, each with the matrix of every Transform above it."""
    T=toks(p); out=[]; i=0; cur=I; kind=[]
    while i<len(T):
        t=T[i]
        if t==b'{':
            name=T[i-1]; kind.append((name,cur))
            if name==b'Transform':
                tr,ro,sc=[0,0,0],[0,0,1,0],[1,1,1]; j=i+1; d=0
                while j<len(T):
                    if T[j] in(b'{',b'['): d+=1
                    elif T[j] in(b'}',b']'):
                        d-=1
                        if d<0: break
                    elif d==0 and T[j]==b'translation': tr=[float(v) for v in T[j+1:j+4]]
                    elif d==0 and T[j]==b'rotation': ro=[float(v) for v in T[j+1:j+5]]
                    elif d==0 and T[j]==b'scale': sc=[float(v) for v in T[j+1:j+4]]
                    elif d==0 and T[j]==b'children': break
                    j+=1
                cur=mul(cur,mat(tr,ro,sc))
        elif t==b'}': _,cur=kind.pop()
        elif t==b'url' and kind and kind[-1][0]==b'Inline': out.append((T[i+1].strip(b'"').decode(),cur,None))
        elif t==b'point' and T[i+1]==b'[' and not inline:
            j=T.index(b']',i); v=[float(x) for x in T[i+2:j]]; out.append((None,cur,list(zip(v[::3],v[1::3],v[2::3])))); i=j
        i+=1
    return out
def box(ps): return [min(q[k] for q in ps) for k in range(3)]+[max(q[k] for q in ps) for k in range(3)]
def app(m,q): return tuple(sum(m[i][k]*q[k] for k in range(3))+m[i][3] for i in range(3))
def places(wrl, files):
    """The box of every linked model. KiCad's relative links lead nowhere from a folder elsewhere, so the files are looked up by name."""
    cache={}; out=[]
    for url,m,_ in walk(wrl,True):
        f=next(p for p in files if os.path.basename(p)==os.path.basename(url))
        if f not in cache:
            cache[f]=list({app(n,q) for _,n,pts in walk(f,False) for q in pts})
        out.append((os.path.basename(f),box([app(m,q) for q in cache[f]])))
    return sorted(out)

def command(cli, board, args, d):
    os.makedirs(d + "/out")
    p = subprocess.run([cli, "pcb", "export", "vrml", "-f", "-o", d + "/out/b.wrl", *[a.replace("@", d) for a in args], board], cwd=d, capture_output=True,
                       env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"})
    return p.returncode, d + "/out/b.wrl"

def job(cli, board, settings, d):
    rc, files, _ = S.run(cli, os.path.splitext(board)[0] + ".kicad_pro", "pcb_export_3d", {"format": "vrml", **settings})
    for n, data in files.items():
        os.makedirs(os.path.dirname(os.path.join(d, n)), exist_ok=True)
        open(os.path.join(d, n), "wb").write(data)
    return rc, os.path.join(d, settings.get("output_filename", os.path.splitext(os.path.basename(board))[0] + ".wrl"))

M, R = "--models-dir", "--models-relative"
WAYS = [(command, a) for a in ([M, "m", R], [M, "m"], [M, "m", R, "--units", "mm"], [M, "m", R, "--units", "m", "--user-origin", "10x20mm"], [M, "a/m", R], [M, "../m/", R], [M, "@/abs", R], [M, "@/abs"])]
WAYS += [(job, {"vrml_model_dir": "m", "vrml_relative_paths": True, **c}) for c in ({}, {"output_filename": "x/b.wrl"}, {"vrml_units": "tenths"})] + [(job, {"vrml_model_dir": "a/m"})]

def one(t):
    cli, board, (how, args) = t
    with tempfile.TemporaryDirectory(dir=S.TMP) as d:
        got = []
        for who, exe in (("k", S.KICAD), ("b", cli)):
            w = os.path.join(d, who); os.makedirs(w)
            rc, wrl = how(exe, board, args, w)
            files = sorted(os.path.relpath(os.path.join(r, f), w) for r, _, fs in os.walk(w) for f in fs)
            urls = sorted(u.replace(w, "@") for u, _, _ in walk(wrl, True)) if os.path.exists(wrl) else []
            got.append((rc, files, urls, places(wrl, [os.path.join(w, f) for f in files]) if urls else []))
    name = f"{os.path.basename(board)} {how.__name__} {args}"
    k, b = got
    for what, i in (("exit", 0), ("files", 1), ("links", 2)):
        if k[i] != b[i]: return "DIFF", f"{name}: {what} {str(k[i])[:200]} != {str(b[i])[:200]}"
    size = max([v for _, x in k[3] for v in map(abs, x)], default=1)
    worst, rest = 0, list(b[3])
    for n, x in k[3]:
        at, off = min(((i, max(abs(p - q) for p, q in zip(x, y))) for i, (m, y) in enumerate(rest) if m == n), key=lambda c: c[1])
        rest.pop(at); worst = max(worst, off)
    return ("SAME" if worst <= size * 1e-3 else "DIFF"), f"{name}: exit {k[0]}, {len(k[2])} links, models within {worst / size:.1e} of the board's size"

if __name__ == "__main__":
    cli = os.path.abspath(sys.argv[1])
    with ThreadPoolExecutor(int(os.environ.get("P", "4"))) as pool: got = list(pool.map(one, [(cli, os.path.abspath(b), w) for b in sys.argv[2:] for w in WAYS]))
    for g in got: print(*g)
    sys.exit(any(g[0] != "SAME" for g in got))
