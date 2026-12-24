"""Compares memberOfGroup, memberOfSheet and memberOfSheetOrChildren with KiCad.
membership_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Writes boards of random sheets and nested groups to a temporary directory; boards stay below KiCad's limit of 199 reports."""
import random,subprocess,json,sys,os,uuid,shutil
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4])
SH=['','/','/A/','/AB/','/A/B/','/A/BC/','/A/B/C/','/B/','/Amp 1/','/Amp 10/','/Amp 1/Out/']
AR=['/','/A','/A/','/AB','/A/B','/A/B/','/A/*','/A*','/*','/?','A','/Amp 1','/Amp 1/','/Amp ?/','/B/','/*/B','*']
GN=['g','ga','grp','x','xx','']
GA=['g','g*','grp','x','x?','*','?']
def one(k):
    r=random.Random(S*1000+k); U=lambda: str(uuid.UUID(int=r.getrandbits(128),version=4))
    items=[];txt=[];n=0
    for i in range(6):
        f=U(); ps=U(); l=U()
        sh=r.choice(SH); path=f'(sheetname "{sh}")' if r.random()<.9 else ''
        txt.append(f'(footprint "t:x" (layer "F.Cu") (uuid "{f}") (at {i*8} 0) (property "Reference" "U{i}" (at 0 -2 0) (layer "F.Fab") (uuid "{U()}") (effects (font (size 1 1) (thickness 0.15)))) {path} (fp_line (start -1 2) (end 1 2) (stroke (width 0.12) (type solid)) (layer "F.SilkS") (uuid "{l}")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (uuid "{ps}")))'); items+=[f]
        t=U(); txt.append(f'(gr_line (start {i*8} 10) (end {i*8+3} 10) (stroke (width 0.2) (type solid)) (layer "F.SilkS") (uuid "{t}"))'); items.append(t)
        t=U(); txt.append(f'(segment (start {i*8} 15) (end {i*8+3} 15) (width 0.2) (layer "F.Cu") (uuid "{t}"))'); items.append(t)
    free=items[:]; r.shuffle(free); gs=[]
    for g in range(5):
        u=U(); m=[free.pop() for _ in range(min(len(free),r.randint(1,3)))]
        for h in list(gs):
            if h[3] and r.random()<.35: m.append(h[0]); h[3]=False
        gs.append([u,r.choice(GN),m,True])
    r.shuffle(gs)
    for u,name,m,_ in gs: txt.append(f'(group "{name}" (uuid "{u}") (members {" ".join(chr(34)+x+chr(34) for x in m)}))')
    rules='(version 1)\n'
    fs=[('memberOfSheetOrChildren',r.choice(AR)),('memberOfSheet',r.choice(AR)),('memberOfGroup',r.choice(GA)),('memberOfGroup',r.choice(GA))]
    for q,(f,a) in enumerate(fs): rules+=f'(rule r{q} (constraint assertion "!A.{f}(\'{a}\')"))\n'
    d=f'{ROOT}/{S}_{k}'; os.makedirs(d)
    open(d+'/x.kicad_pcb','w').write('(kicad_pcb (version 20250926) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user)) (setup) '+'\n'.join(txt)+')')
    open(d+'/x.kicad_pro','w').write('{}'); open(d+'/x.kicad_dru','w').write(rules)
    ids=set(__import__('re').findall(r'uuid "([^"]+)',''.join(txt)))  # KiCad adds mandatory fields with ids of its own
    subprocess.run([K,'pcb','drc','--severity-all','--all-track-errors','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True)
    a=sorted((i['uuid'],v['description']) for v in json.load(open(d+'/d.json'))['violations'] if v['type']=='assertion_failure' for i in v['items'] if i['uuid'] in ids)
    o=subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True).stdout
    b=sorted(l.split()[-1] for l in o.split('\n') if l.startswith('assertion_failure'))
    return k,sorted(x[0] for x in a),b,a,fs
import tempfile; ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
bad=tot=0
with ThreadPoolExecutor(12) as ex:
    for k,a,b,full,fs in ex.map(one,range(N)):
        tot+=len(a)
        if a!=b:
            bad+=1
            if bad<4: print(k,fs,'kicad-only',[x for x in a if a.count(x)>b.count(x)][:3],'ours-only',[x for x in b if b.count(x)>a.count(x)][:3])
shutil.rmtree(ROOT,ignore_errors=True)
print(N,'boards',tot,'findings',bad,'differ')
