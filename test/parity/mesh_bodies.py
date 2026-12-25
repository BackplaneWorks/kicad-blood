"""STL and PLY of whole boards with their parts, KiCad's and ours: volume, area and box of the whole mesh, and each body's box.

    KICAD_CLI=kicad-cli python3 mesh_bodies.py BLOOD_KICAD_CLI WORKDIR BOARD.kicad_pcb...

Give KiCad's old library variables (KICAD6_3DMODEL_DIR and so on) for boards that use them."""
import sys,subprocess,pathlib,os,tempfile,numpy as np,concurrent.futures as cf
K=os.environ['KICAD_CLI']; O=str(pathlib.Path(sys.argv[1]).resolve()); W=pathlib.Path(sys.argv[2]).resolve(); W.mkdir(exist_ok=True)
def tris(p):
    d=p.read_bytes()
    if d[:3]==b'ply':
        i=d.index(b'end_header\n')+11; h=d[:i].decode()
        nv=int(h.split('element vertex ')[1].split()[0]); nf=int(h.split('element face ')[1].split()[0])
        if 'ascii' in h:
            t=d[i:].split(); props=h.split('element face')[0].count('property'); a=np.array(t[:nv*props],float).reshape(nv,props)[:,:3]
            f=[];k=nv*props
            r=np.array(t[k:],float); q=0
            for _ in range(nf):
                n=int(r[q]); f+= [(int(r[q+1]),int(r[q+1+j]),int(r[q+2+j])) for j in range(1,n-1)]; q+=0
                q=q+1+n+ (h.split('element face')[1].count('property')-1)
            return a[np.array(f)]
        sz={'float':'<f4','float32':'<f4','double':'<f8','uchar':'u1','uint8':'u1','int':'<i4','uint':'<u4','int32':'<i4','uint32':'<u4'}
        vd=[];
        for l in h.split('element vertex')[1].split('element face')[0].splitlines()[1:]:
            l=l.split()
            if l and l[0]=='property': vd.append((l[2],sz[l[1]]))
        v=np.frombuffer(d,np.dtype(vd),nv,i); a=np.stack([v['x'],v['y'],v['z']],1).astype(float); i+=v.nbytes
        fd=[]
        for l in h.split('element face')[1].splitlines()[1:]:
            l=l.split()
            if l and l[0]=='property': fd+= [('n',sz[l[2]]),('i',sz[l[3]],(3,))] if l[1]=='list' else [(l[2],sz[l[1]])]
        f=np.frombuffer(d,np.dtype(fd),nf,i); assert (f['n']==3).all()
        return a[f['i']]
    if d[:5]==b'solid' and b'facet' in d[:400]:
        return np.array([l.split()[1:] for l in d.decode().splitlines() if 'vertex' in l],float).reshape(-1,3,3)
    return np.frombuffer(d[84:],np.dtype([('n','<f4',3),('v','<f4',(3,3)),('a','<u2')]))['v'].astype(float)
def bodies(t):
    from scipy.sparse import coo_matrix; from scipy.sparse.csgraph import connected_components
    q=np.round(t.reshape(-1,3)*2e3).astype(np.int64); u,ix=np.unique(q,axis=0,return_inverse=True); ix=ix.reshape(-1,3); n=len(u)
    e=np.concatenate([ix[:,[0,1]],ix[:,[1,2]]]); c,l=connected_components(coo_matrix((np.ones(len(e)),(e[:,0],e[:,1])),(n,n)),directed=False)
    lab=l[ix[:,0]]; cr=np.cross(t[:,1]-t[:,0],t[:,2]-t[:,0]); ar=np.linalg.norm(cr,axis=1)/2; vo=np.einsum('ij,ij->i',t[:,0],cr)/6
    lo=np.full((c,3),1e9); hi=-lo; 
    for k in range(3): np.minimum.at(lo,lab,t[:,k]); np.maximum.at(hi,lab,t[:,k])
    return np.concatenate([lo,hi,np.bincount(lab,vo,c)[:,None],np.bincount(lab,ar,c)[:,None]],1)
def one(b,fmt):
    out=[]
    for tag,cli in (('k',K),('o',O)):
        p=W/f'{b.stem}.{tag}.{fmt}'
        # KiCad writes $tempfile$.ply where it is started.
        with tempfile.TemporaryDirectory(dir=W) as at: r=subprocess.run([cli,'pcb','export',fmt,'-f','-o',str(p),str(b)],capture_output=True,text=True,timeout=300,cwd=at)
        if not p.exists(): return f'{b.stem} {fmt}: {tag} exit {r.returncode} {r.stderr.strip()[-200:]}'
        out.append(tris(p)); p.unlink()
    a,o=out
    def tot(t): cr=np.cross(t[:,1]-t[:,0],t[:,2]-t[:,0]); return np.einsum('ij,ij->i',t[:,0],cr).sum()/6, np.linalg.norm(cr,axis=1).sum()/2, t.min((0,1)), t.max((0,1))
    va,aa,l1,h1=tot(a); vo,ao,l2,h2=tot(o)
    x,y=bodies(a),bodies(o)
    from scipy.spatial import cKDTree
    d,i=cKDTree(y[:,:6]).query(x[:,:6]); far=int((d>0.05).sum())
    return f'{b.stem} {fmt}: volume {va:.3f} {vo:.3f} ({abs(va-vo)/abs(va):.1e}) area {aa:.2f} {ao:.2f} ({abs(aa-ao)/aa:.1e}) box {max(abs(l1-l2).max(),abs(h1-h2).max()):.4f} bodies {len(x)} {len(y)}, {far} of KiCad\'s without ours within 0.05 mm; triangles {len(a)} {len(o)}'
with cf.ThreadPoolExecutor(3) as ex:
    fs=[ex.submit(one,pathlib.Path(b).resolve(),f) for b in sys.argv[3:] for f in ('stl','ply')]
    for f in fs:
        try: print(f.result(),flush=True)
        except Exception as e: print('ERR',repr(e)[:300],flush=True)
