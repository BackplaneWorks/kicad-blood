"""3D part files of every kind KiCad reads, and at any size, in kicad-cli and in ours.

    model_files.py --cli BLOOD_KICAD_CLI [--format step|stl] [--work DIR] [FILTER]
    model_files.py --cli BLOOD_KICAD_CLI --library SEED:BOARDS     parts of KiCad's library at random sizes, as STEP

Compares exit codes, messages and every solid (STEP) or the whole mesh (STL). Meshes need BACKPLANE_STEP2GLB.
KiCad crashes on VRML shapes such as those here when it has to mesh them: bad2.wrl, none.wrl, nosubst in STL."""
import argparse,subprocess,os,re,sys,gzip,zipfile,pathlib,random,concurrent.futures as cf
HERE=pathlib.Path(__file__).resolve().parent
ap=argparse.ArgumentParser(); ap.add_argument('--cli',required=True); ap.add_argument('--format',default='step'); ap.add_argument('--work',default=os.path.join(os.environ.get('TMPDIR','/tmp'),'model_files'))
ap.add_argument('--kicad-cli',default=os.environ.get('KICAD_CLI','kicad-cli')); ap.add_argument('--library'); ap.add_argument('--jobs',type=int,default=4); ap.add_argument('filter',nargs='?',default='')
arg=ap.parse_args(); K,B,FMT=arg.kicad_cli,arg.cli,arg.format
W=pathlib.Path(arg.work).resolve(); M=W/'m'; M.mkdir(parents=True,exist_ok=True); V=str(W/'verify')
env=dict(os.environ,LC_ALL='C')
def tool(src,out,*libs):
    if not pathlib.Path(out).exists():
        subprocess.run([os.getenv('CXX','c++'),'-std=c++17','-isystem',os.getenv('OCCT_INCLUDE','/usr/include/opencascade'),str(HERE.parent/'step'/src),'-o',str(out),*['-l'+l for l in libs]],check=True)
base=['TKDESTEP','TKXSBase','TKTopAlgo','TKBRep','TKG3d','TKMath','TKernel']
tool('verify.cpp',V,*base); tool('make_model.cpp',W/'mk','TKDEIGES','TKFillet','TKBO','TKPrim',*base)
LIB=os.environ.get('KICAD10_3DMODEL_DIR') or str(pathlib.Path(K).resolve().parent.parent/'share/kicad/3dmodels')
def mk(name,x,y,z,kind='box',br=0):
    p=M/name
    if not p.exists(): subprocess.run([str(W/'mk'),str(p),str(x),str(y),str(z),kind,str(br)],check=True,capture_output=True)
    return p
a=mk('a.step',2,1,.5,'hole'); b=mk('b.step',3,1,.5); f=mk('fil.step',4,2,1,'fil')
i=mk('i.igs',2,3,.5,'hole'); ib=mk('ib.igs',2,3,.7,'hole',1); iff=mk('if.igs',4,3,1,'fil',1)
def w(n,d):
    p=M/n; p.parent.mkdir(exist_ok=True)
    if isinstance(d,str): d=d.encode()
    if not p.exists(): p.write_bytes(d)
    return p
raw=a.read_bytes()
w('g.stpz',gzip.compress(raw)); w('g.step.gz',gzip.compress(raw)); w('two.stpz',gzip.compress(raw[:9000])+gzip.compress(raw[9000:])); w('plain.stpz',raw); w('junk.stpz',b'hello'); w('trunc.stpz',gzip.compress(raw)[:-900]); w('igz.stpz',gzip.compress(i.read_bytes())); w('gzgz.stpz',gzip.compress(gzip.compress(raw)))
def z(n,*files,m=zipfile.ZIP_DEFLATED):
    p=M/n
    if not p.exists():
        with zipfile.ZipFile(p,'w',m) as q:
            for k,d in files: q.writestr(k,d)
z('z.stpz',('a.step',raw)); z('z2.stpz',('a.step',raw),('b.step',b.read_bytes())); z('zs.stpz',('a.step',raw),m=0); z('zdir.stpz',('d/',''),('a.step',raw))
w('odd.xyz',raw); w('noext',raw); w('s.igs',raw); w('t.step',i.read_bytes()); w('c.step',b'/* hi */\n'+raw); w('c4.step',b'/* hi */\n'*4+raw); w('bl.step',b'\n'+raw); w('up.STEP',raw)
vr='#VRML V2.0 utf8\nShape { appearance Appearance { material Material { diffuseColor 1 0 0 } } geometry IndexedFaceSet { coord Coordinate { point [0 0 0, 1 0 0, 0 1 0, 0 0 1] } coordIndex [0 2 1 -1 0 1 3 -1 1 2 3 -1 0 3 2 -1] } }\n'
sz={'stp':3.1,'step':3.2,'STP':3.3,'STEP':3.4,'Stp':3.5,'Step':3.6}
def sib(name,exts,ext='wrl',body=vr):
    w(f'{name}.{ext}',body)
    for n,e in enumerate(exts):
        t=mk(f'src{n}.step',5+n,1,1)
        d=t.read_bytes()
        if e.lower() in('stpz','step.gz','stp.gz'): d=gzip.compress(d)
        if e.lower() in('igs','iges'): d=mk(f'src{n}.igs',5+n,1,1).read_bytes()
        w(f'{name}.{e}',d)
sib('s1',['step','stp']); sib('s2',['STEP','step.gz','STP']); sib('s3',['Step','Stp']); sib('s4',['stp.gz','step.gz']); sib('s5',['stpz','stpZ','igs']); sib('s6',['igs','iges']); sib('s7',['step'],'wrz'); sib('s8',['step'],'WRL'); sib('s9',['stpz'])
sib('bad1',['STP']); w('bad1.stp','nothing'); sib('bad2',[]); w('bad2.step','nothing'); sib('s10',['step'],'vrml'); sib('none',[])
S=lambda x,y,z:f'(scale (xyz {x} {y} {z}))'
def part(n,model,x=10,y=10,side='F',scale='(scale (xyz 1 1 1))',extra='',rot=(0,0,0)):
    return f'(footprint "x:part" (layer "{side}.Cu") (uuid "00000000-0000-4000-8000-0000000001{n:02d}") (at {x} {y} 30)(property "Reference" "P{n}" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-0000000002{n:02d}")) (attr smd) {extra}(model "{model}" (offset (xyz 0.3 0.2 0.1)) {scale} (rotate (xyz {rot[0]} {rot[1]} {rot[2]}))))'
HEAD='(kicad_pcb (version 20241229) (generator "x") (general (thickness 1.6)) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (gr_rect (start 1 1) (end 40 30) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-4000-8000-000000000001"))'
C={}
for n in 'a.step fil.step i.igs ib.igs if.igs g.stpz g.step.gz two.stpz plain.stpz junk.stpz trunc.stpz igz.stpz gzgz.stpz z.stpz z2.stpz zs.stpz zdir.stpz odd.xyz noext s.igs t.step c.step c4.step bl.step up.STEP s1.wrl s2.wrl s3.wrl s4.wrl s5.wrl s6.wrl s7.wrz s8.WRL s9.wrl s10.vrml bad1.wrl bad2.wrl none.wrl'.split(): C[n]=(part(1,M/n),[])
C['nosubst']=(part(1,M/'s1.wrl'),['--NO-SUBST'])
for n,s,m in (('sc2',(2,2,2),'a.step'),('scxyz',(2,1,.5),'a.step'),('scneg',(-1,1,1),'a.step'),('scneg3',(-1,-1,-1),'a.step'),('sc0',(0,1,1),'a.step'),('scfil',(1,2,3),'fil.step'),('scfil2',(25.4,25.4,25.4),'fil.step'),('scgz',(2,2,2),'g.stpz'),('scwrl',(2,2,2),'s1.wrl'),('scigs',(2,2,2),'i.igs')):
    C[n]=(part(1,M/m,scale=S(*s),rot=(10,20,30)),[])
C['scmix']=(part(1,M/'a.step',scale=S(2,2,2))+part(2,M/'a.step',20)+part(3,M/'a.step',30,side='B',scale=S(1,2,1)),[])
C['order']=(part(1,M/'junk.stpz')+part(2,M/'a.step',20)+part(3,M/'junk.stpz',30),[])
KB=LIB+'/'
C['kisc']=(part(1,KB+'Resistor_SMD.3dshapes/R_Cat16-4.step',scale=S(1.5,1,2),rot=(0,0,45)),[])
def meas(p):
    if not p.exists(): return None
    if FMT in('step','brep','xao'):
        o=subprocess.run([V,'--solids',str(p)],capture_output=True,text=True)
        return sorted([[float(x) for x in l.split()[1:]] for l in o.stdout.splitlines() if l.startswith('SOLID')],key=lambda r:[round(v,3) for v in r[1:]]), o.stderr.strip()[:80]
    import numpy as np
    d=p.read_bytes()
    if d[:5]==b'solid' and b'facet' in d[:300]: v=np.array([[float(x) for x in l.split()[1:]] for l in d.decode().splitlines() if l.strip().startswith('vertex')]).reshape(-1,3,3)
    else:
        n=int.from_bytes(d[80:84],'little'); v=np.frombuffer(d[84:84+50*n],dtype=np.dtype([('n','<f4',3),('v','<f4',(3,3)),('a','<u2')]))['v'].astype(float)
    if not len(v): return [],''
    return [[float(np.einsum('ij,ij->i',v[:,0],np.cross(v[:,1],v[:,2])).sum()/6)]+v.min((0,1)).tolist()+v.max((0,1)).tolist()],''
def one(cli,name,tag):
    body,fl=C[name]; d=W/'out'/tag/name; d.mkdir(parents=True,exist_ok=True); pcb=W/'out'/(name+'.kicad_pcb'); pcb.write_text(HEAD+body+')\n')
    o=d/('x.'+FMT)
    if o.exists(): o.rename(d/('old.'+FMT))
    fl=(['--subst-models'] if '--NO-SUBST' not in fl else [])
    try: g=subprocess.run([cli,'pcb','export',FMT,'-f','--no-board-body',*fl,'-o',str(o),str(pcb)],capture_output=True,text=True,env=env,timeout=120)
    except subprocess.TimeoutExpired: return 'TIMEOUT',False,[],None
    t=[re.sub(r'^\d\d:\d\d:\d\d: |/\S*kicad_stepz\w*','',l) for l in (g.stdout+'\n'+g.stderr).splitlines() if l.strip() and not re.search(r'for \w+\.$|file .* created|^Export time|done\.|^Create|^Build|^Writ|^STEP|^Meshing|^Load|^Transf|ERR StepFile',l)]
    t=[re.sub(r"(type for|on filename) '.*'",r'\1',l).replace('/out/'+tag+'/','/out/') for l in t]
    return g.returncode,o.exists(),t,meas(o)
def close(a,b):
    if a is None or b is None: return a is b
    if len(a[0])!=len(b[0]): return False
    return all(abs(x[0]-y[0])<=max(2e-5,abs(x[0])*TOLV) and max(abs(p-q) for p,q in zip(x[1:],y[1:]))<TOL for x,y in zip(a[0],b[0]))
TOLV,TOL=(1e-5,2e-4) if FMT in('step','brep','xao') else (5e-3,2e-2)
def by_hand():
    names=[n for n in C if re.search(arg.filter,n)]
    with cf.ThreadPoolExecutor(arg.jobs) as ex:
        k={n:ex.submit(one,K,n,'k') for n in names}; q={n:ex.submit(one,B,n,'b') for n in names}
        bad=0
        for n in names:
            x,y=k[n].result(),q[n].result(); same=x[:2]==y[:2] and sorted(x[2])==sorted(y[2]); g=close(x[3],y[3]); bad+=not(same and g)
            print(n,'SAME' if same and g else 'DIFF'); 
            if not same: print('   K',x[:3],'\n   B',y[:3])
            if not g: print('   K',x[3],'\n   B',y[3])
    print(len(names)-bad,'of',len(names),'same'); return bad
def library():
    import glob
    seed,n=map(int,arg.library.split(':')); per=6
    idx=W/'lib.txt'
    if not idx.exists():
        pat=[('hyp',b'HYPERBOLA('),('par',b'=PARABOLA('),('rev',b'SURFACE_OF_REVOLUTION'),('tor',b'TOROIDAL'),('sph',b'SPHERICAL'),('con',b'CONICAL'),('bsp',b'B_SPLINE_SURFACE'),('ext',b'SURFACE_OF_LINEAR'),('nau',b'NEXT_ASSEMBLY'),('pcu',b'PCURVE'),('ell',b'ELLIPSE'),('any',b'DATA;')]
        with open(idx,'w') as o:
            for f in sorted(glob.glob(LIB+'/*/*.step')):
                if os.path.getsize(f)>1500000: continue
                b=open(f,'rb').read(); o.write(f+'\t'+','.join(k for k,p in pat if p in b)+'\n')
    files=[l.rstrip('\n').split('\t') for l in open(idx)]; kinds={}
    for f,k in files:
        for x in k.split(','): kinds.setdefault(x,[]).append(f)
    def solids(p): 
        o=subprocess.run([V,'--solids',str(p)],capture_output=True,text=True)
        return [[float(x) for x in l.split()[1:]] for l in o.stdout.splitlines() if l.startswith('SOLID')],o.stderr.count('invalid')
    def board(b):
        r=random.Random(seed*1000+b); ps=[]; body=''
        for j in range(per):
            f=r.choice(kinds[r.choice(list(kinds))]); c=r.choice(['u','n','n','c','m','1','um'])
            s={'u':lambda:[round(r.uniform(.3,3),3)]*3,'n':lambda:[round(r.uniform(.3,3),3) for _ in'xyz'],'c':lambda:[1.3,1.3,.7],'m':lambda:r.choice([[-1,1,1],[1,-1,1],[1,1,-1],[1,-1.5,.8]]),'1':lambda:[1,1,1],'um':lambda:[-1.2]*3}[c]()
            ps.append((f,s)); body+=part(j+1,f,x=300*j,y=0,side=r.choice('FB'),scale=S(*s),rot=r.choice([(0,0,0),(90,0,0),(12,34,56)]))
        pcb=W/'fz'/f'{seed}_{b}.kicad_pcb'; pcb.parent.mkdir(exist_ok=True); pcb.write_text(HEAD+body+')\n'); got=[]
        for t,cli in(('k',K),('b',B)):
            o=W/'fz'/f'{seed}_{b}_{t}'/'x.step'; o.parent.mkdir(exist_ok=True)
            g=subprocess.run([cli,'pcb','export','step','-f','--no-board-body','--subst-models','-o',str(o),str(pcb)],capture_output=True,text=True,env=env)
            got.append((g.returncode,g.stderr[-300:] if g.returncode else '',*solids(o)))
        out=[]
        if got[0][0]!=got[1][0]: out.append(('rc',got[0][:2],got[1][:2]))
        for j,(f,s) in enumerate(ps):
            near=lambda l:sorted([x for x in l if x[1]-300*j<150 and x[4]-300*j>-150 and abs((x[1]+x[4])/2-300*j)<150],key=lambda q:[round(v,2) for v in q[1:]]+[q[0]])
            k,q=near(got[0][2]),near(got[1][2]); bad=[]
            if len(k)!=len(q): bad=['count',len(k),len(q)]
            else:
                left=list(q)
                for x in k:
                    m=min(left,key=lambda y:abs(x[0]-y[0])/max(abs(x[0]),1e-6)+max(abs(a-c) for a,c in zip(x[1:],y[1:])))
                    left.remove(m); dv=abs(x[0]-m[0]); db=max(abs(a-c) for a,c in zip(x[1:],m[1:]))
                    if dv>1e-4*abs(x[0])+1e-6 or db>1e-2: bad.append((round(x[0],6),round(m[0],6),round(db,5)))
            if bad and len(k)==len(q):
                z=sum(abs(v[0]) for v in solids(f)[0])*abs(s[0]*s[1]*s[2]); ours=sum(abs(v[0]) for v in q); ks=sum(abs(v[0]) for v in k)
                bad.insert(0,('OURS RIGHT' if abs(ours-z)<=2e-4*z and max(t[2] for t in bad)<2e-2 else 'CHECK',round(z,4),'K',round(ks,4),'B',round(ours,4)))
            if bad: out.append((os.path.basename(f),s,len(k),bad[:4]))
        return b,out,got[0][3],got[1][3],len(got[0][2])
    with cf.ThreadPoolExecutor(arg.jobs) as ex:
        nb=ns=ik=ib=0
        for b,out,i0,i1,c in ex.map(board,range(n)):
            ns+=c; ik+=i0; ib+=i1; nb+=len(out)
            for o in out: print(b,*o)
        print('parts',n*per,'solids',ns,'different parts',nb,'invalid K',ik,'ours',ib)
        return nb
if __name__=='__main__': sys.exit(1 if (library() if arg.library else by_hand()) else 0)
