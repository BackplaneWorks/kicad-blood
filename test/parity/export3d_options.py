"""Options of `pcb export step|glb|...` in kicad-cli and in ours: which parts, which origin, the model report, required parts.

    export3d_options.py --cli BLOOD_KICAD_CLI [--work DIR] [--format step] [FILTER]

Compares exit codes, the report letter for letter, messages about parts, and every solid of a STEP file.
Of a mesh only the box around it is compared (stl), or that there is one (glb, ply). Meshes need BACKPLANE_STEP2GLB."""
import argparse,subprocess,os,re,sys,pathlib,concurrent.futures as cf
HERE=pathlib.Path(__file__).resolve().parent
ap=argparse.ArgumentParser(); ap.add_argument('--cli',required=True); ap.add_argument('--work',default=os.path.join(os.environ.get('TMPDIR','/tmp'),'export3d_options'))
ap.add_argument('--kicad-cli',default=os.environ.get('KICAD_CLI','kicad-cli')); ap.add_argument('--format',default='step'); ap.add_argument('--jobs',type=int,default=6); ap.add_argument('filter',nargs='?',default='')
arg=ap.parse_args(); W=pathlib.Path(arg.work).resolve(); W.mkdir(parents=True,exist_ok=True); V=W/'verify'
if not V.exists(): subprocess.run([os.getenv('CXX','c++'),'-std=c++17','-isystem',os.getenv('OCCT_INCLUDE','/usr/include/opencascade'),str(HERE.parent/'step/verify.cpp'),'-o',str(V),*['-l'+l for l in ['TKDESTEP','TKXSBase','TKTopAlgo','TKBRep','TKG3d','TKMath','TKernel']]],check=True)
LIB=os.environ.get('KICAD10_3DMODEL_DIR') or str(pathlib.Path(arg.kicad_cli).resolve().parent.parent/'share/kicad/3dmodels')
env=dict(os.environ,LC_ALL='C.UTF-8',KICAD10_3DMODEL_DIR=LIB)
R='${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step'; C='${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0603_1608Metric.step'
(W/'m').mkdir(exist_ok=True); (W/'m/junk.step').write_text('nothing\n'); (W/'m/v.wrl').write_text('#VRML V2.0 utf8\n'); (W/'m/v.step').write_bytes(open(R.replace('${KICAD10_3DMODEL_DIR}',LIB),'rb').read())
def model(p,more=''): return f'(model "{p}" {more} (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))'
n=0
def fp(ref,x,y,models,attr='smd',extra=''):
    global n; n+=1
    return f'''(footprint "x:p" (layer "F.Cu") (uuid "00000000-0000-4000-8000-0000000001{n:02d}") (at {x} {y})
 (property "Reference" "{ref}" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-0000000002{n:02d}")) (property "Value" "v" (at 0 1 0) (layer "F.Fab") (uuid "00000000-0000-4000-8000-0000000003{n:02d}"))
 {f'(attr {attr})' if attr else ''}
 (pad "1" thru_hole circle (at 0 0) (size 1.5 1.5) (drill 0.8) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-4000-8000-0000000004{n:02d}")) {models} {extra})'''
DR='(model (type extruded) (overall_height 2) (body_pcb_gap 0.2) (layer "pad_bbox") (material plastic) (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))'
BOARD='''(kicad_pcb (version 20260101) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (35 "F.Fab" user) (31 "F.CrtYd" user))
 (setup (pad_to_mask_clearance 0) (aux_axis_origin 12 7) (grid_origin 3.5 -2.25)) (net 0 "")
 (variants (variant (name "Lite") (description "small")))
 (gr_rect (start 1 1) (end 60 30) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-4000-8000-000000000001"))
'''+'\n'.join([
 fp('R1',5,5,model(R)),fp('R2',10,5,model(R),'smd dnp'),fp('R3',15,5,model(R),extra='(variant (name "Lite") (dnp yes))'),fp('R4',20,5,model(R)+model(C,'(hide yes)')),
 fp('C1',25,5,model(C)),fp('C2',30,5,model(C),'through_hole'),fp('U1',35,5,model('${KIPRJMOD}/m/none.step')),fp('U2',40,5,model('${KIPRJMOD}/m/junk.step')),
 fp('U3',45,5,model('${KIPRJMOD}/m/v.wrl')),fp('H1',50,5,'',''),fp('H2',55,5,model(R),''),fp('X1',5,20,DR),fp('X ä',15,20,model('')),fp('V1',25,20,model('${PLACE}/m/v.step'))])+')\n'
(W/'b').mkdir(exist_ok=True)
for q in 'kb': (W/q).mkdir(exist_ok=True); (W/q/'o.kicad_pcb').write_text(BOARD); (W/q/'m').is_dir() or os.symlink(W/'m',W/q/'m')
rep=['--model-report','REP']
CASES={
 'plain':rep,'subst':rep+['--subst-models'],'filter':['--component-filter','R*']+rep,'filterblank':['--component-filter','C? R1\tU2,,H*']+rep,'filternone':['--component-filter',' , ']+rep,
 'nodnp':['--no-dnp']+rep,'nospec':['--no-unspecified']+rep,'bothno':['--no-dnp','--no-unspecified','--component-filter','R*,H*']+rep,'variant':['--variant','Lite','--no-dnp']+rep,'variant2':['--variant','lite','--no-dnp','--component-filter','R*'],
 'variantx':['--variant','Other','--no-dnp','--component-filter','R*']+rep,'bare':['--board-only']+rep,'nocomp':['--no-components','--no-dnp']+rep,'nobody':['--no-board-body','--component-filter','R*']+rep,
 'req':['--require-refs','R1, R2,U1,Q*,R*','--component-filter','R*']+rep,'req2':['--require-refs','R1','--component-filter','R*'],'reqsub':['--require-refs','U3','--subst-models','--component-filter','U3'],'reqbare':['--require-refs','X*','--board-only'],'reqx':['--require-refs','X1','--component-filter','X1']+rep,
 'define':['-D','PLACE='+str(W),'--component-filter','V1']+rep,'define2':['--define-var','PLACE='+str(W),'--component-filter','V1','--require-refs','V1'],
 'eq':['--component-filter=R*','--user-origin=1x2mm'],
 'grid':['--grid-origin','--component-filter','R1'],'drill':['--drill-origin','--grid-origin','--user-origin','1x1mm','--component-filter','R1'],'gridx':['--grid-origin','--component-filter','X1,R1'],
 'mind':['--board-only','--min-distance','1in'],'mindbad':['--board-only','--min-distance','1MM'],'mind0':['--board-only','--min-distance','3'],'curves':['--no-optimize-step','--component-filter','R1,X1'],'curvesb':['--no-optimize-step','--board-only'],
}
for k,o in enumerate(['10x20mm','1x2in','10x20','10 x 20mm','abc-1.5x-2.5inch','1x2MM','+1.x.5mm','xmm',' x1mm','1.5X2.25mm','1x2 mm','1x2x3mm','0x0mm','1.23456789x2in']): CASES[f'user{k}']=['--user-origin',o,'--component-filter','R1']
FMT=arg.format
if FMT!='step': CASES={k:v for k,v in CASES.items() if '--no-optimize-step' not in v}
def solids(p):
    if not p.exists(): return None
    if FMT=='stl':
        import numpy as np
        d=p.read_bytes()
        v=np.array([l.split()[1:] for l in d.decode().splitlines() if 'vertex' in l],float).reshape(-1,3,3) if d[:5]==b'solid' else np.frombuffer(d[84:],dtype=np.dtype([('n','<f4',3),('v','<f4',(3,3)),('a','<u2')]))['v']
        if not len(v): return [],''
        return [[0,*[float(x) for x in np.concatenate([v.min((0,1)),v.max((0,1))]).round(2)]]],''
    if FMT not in('step','stpz','brep','xao'): return [],''
    o=subprocess.run([str(V),'--solids',str(p)],capture_output=True,text=True)
    return sorted([[float(x) for x in l.split()[1:]] for l in o.stdout.splitlines() if l.startswith('SOLID')],key=lambda r:[round(v,3) for v in r[1:]]),o.stderr.strip()
def one(cli,tag,name):
    d=W/tag; out=f'{name}/x.{FMT}'; r=d/name/'r/m.json'
    for p in (d/out,r):
        if p.exists(): p.rename(str(p)+'.old')
    g=subprocess.run([cli,'pcb','export',FMT,'-f','-o',out,*[f'{name}/r/m.json' if a=='REP' else a for a in CASES[name]],'o.kicad_pcb'],capture_output=True,text=True,env=env,cwd=d)
    t=re.sub(r'\d\d:\d\d:\d\d: ','',g.stdout+'\n'+g.stderr); said=sorted(re.findall(r'^(?:Required|Could not add|File not found|readSTEP|No model|Cannot use).*',t,re.M)) if g.returncode!=1 else []
    here=lambda t:t.replace(str(d)+'/','/')
    return g.returncode,[here(l) for l in said],here(r.read_text()) if r.exists() else None,solids(d/out),t
def close(a,b): return a is b or (a is not None and b is not None and a[1]==b[1] and len(a[0])==len(b[0]) and all(abs(x[0]-y[0])<=max(2e-5,abs(x[0])*1e-5) and max(abs(p-q) for p,q in zip(x[1:],y[1:]))<(2e-4 if FMT!='stl' else .03) for x,y in zip(a[0],b[0])))
names=[k for k in CASES if re.search(arg.filter,k)]; bad=0
with cf.ThreadPoolExecutor(arg.jobs) as ex:
    k={x:ex.submit(one,arg.kicad_cli,'k',x) for x in names}; b={x:ex.submit(one,arg.cli,'b',x) for x in names}
    for x in names:
        p,q=k[x].result(),b[x].result(); no=[w for w,i in (('rc',0),('said',1),('report',2)) if p[i]!=q[i]]
        if not close(p[3],q[3]): no.append('solids')
        bad+=bool(no); print(x,'DIFF '+' '.join(no) if no else 'SAME')
        for w,i in (('rc',0),('said',1),('solids',3)):
            if w in no: print('   K',str(p[i])[:600],'\n   B',str(q[i])[:600])
        if 'rc' in no: print('   B says',q[4].strip()[-300:])
        if 'report' in no:
            import difflib; print('\n'.join(list(difflib.unified_diff((p[2] or '').splitlines(),(q[2] or '').splitlines(),lineterm='',n=2))[:24]))
print(len(names)-bad,'of',len(names),'same'); sys.exit(bool(bad))
