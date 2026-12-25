"""Silkscreen over the joined solder mask, against live kicad-cli: thin mask drawings (thin), texts beside mask lines
(texts) and rounded pads (pads). Usage: silk_mask_oracle.py KICAD_CLI OUR_CLI [BOARDS=60] [SEED=0] [KINDS=thin,texts,pads]"""
import subprocess,json,os,random,collections,math,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
K,P=sys.argv[1:3]; N=int((sys.argv+['60'])[3]) if len(sys.argv)>3 else 60; S=int(sys.argv[4]) if len(sys.argv)>4 else 0
KINDS=(sys.argv[5] if len(sys.argv)>5 else 'thin,texts,pads').split(','); R=tempfile.mkdtemp(prefix='silkmask')
U='%08d-0000-4000-8000-00000000000%d'
def thin(seed):
    r=random.Random(seed);o=[];n=[1,1,3,30][seed%4]; margin=r.choice([-.03,-.03,-.02,-.04]); web=r.choice([.1,.25,.05]); I=[]
    for k in range(n):
        X,Y=20+(k%6)*12,20+k//6*12; w=r.choice([.05,.1,.15]); kind=r.choice(['arc','arc','line','curve','circle'])
        p=lambda:(X+r.uniform(-2,2),Y+r.uniform(-2,2)); f=lambda n,q:'(%s %.6f %.6f)'%(n,*q)
        a,b,c,d=p(),p(),p(),p(); t=f'(stroke (width {w}) (type solid)) (layer "F.Mask") (uuid "{U%(k,3)}"))'
        o.append({'arc':f'(gr_arc {f("start",a)} {f("mid",b)} {f("end",c)} ','line':f'(gr_line {f("start",a)} {f("end",c)} ','curve':f'(gr_curve (pts {f("xy",a)} {f("xy",b)} {f("xy",c)} {f("xy",d)}) ','circle':f'(gr_circle {f("center",a)} {f("end",b)} (fill no) '}[kind]+t)
        if r.random()<.5: o.append(f'(gr_line {f("start",p())} {f("end",p())} (stroke (width .1) (type solid)) (layer "F.SilkS") (uuid "{U%(k,1)}"))'); s='line'
        else: o.append(f'(gr_text "X_y" (at {X} {Y} {r.randint(0,359)}) (layer "F.SilkS") (uuid "{U%(k,1)}") (effects (font (size 1.4 1.1) (thickness .2))))'); s='text'
        I.append((kind,w,margin,web,s))
    return I,f'(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))\n(setup (pad_to_mask_clearance {margin}) (solder_mask_min_width {web}))\n'+'\n'.join(o)+')'
def texts(seed):
    r=random.Random(seed);o=[];I=[]
    for k in range(150):
        X,Y=20+(k%15)*12,20+k//15*12
        t=r.choice(['X_y','X_y','Xy','XH','_','g','I I']); ko=r.random()<.4; it=r.random()<.3; bo=r.random()<.3; sq=r.random()<.4
        h=round(r.uniform(.6,1.6),6); w=h if sq else round(r.uniform(.6,1.6),6); th=r.choice([.08,.15,.3]); a=r.choice([0,30,45,90,180,r.randint(1,359)])
        ju=r.choice(['','(justify bottom)','(justify left top)'])
        L=3.0
        g=r.uniform(0,2*math.pi); d=r.uniform(.2,1.6); cx,cy=X+d*math.cos(g),Y+d*math.sin(g); ux,uy=-math.sin(g)*L/2,math.cos(g)*L/2
        o.append(f'(gr_line (start {cx-ux:.6f} {cy-uy:.6f}) (end {cx+ux:.6f} {cy+uy:.6f}) (stroke (width 0.1) (type solid)) (layer "F.Mask") (uuid "{k:08d}-0000-4000-8000-000000000003"))')
        o.append(f'(gr_text "{t}" (at {X} {Y} {a}) (layer "F.SilkS" {"knockout" if ko else ""}) (uuid "{k:08d}-0000-4000-8000-000000000001") (effects (font (size {h} {w}) (thickness {th}) {"(bold yes)" if bo else ""} {"(italic yes)" if it else ""}) {ju}))')
        I.append(dict(text=t,knockout=ko,italic=it,bold=bo,square=sq,just=ju,cardinal=a%90==0,thick=th))
    return I,f'(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))\n(setup (pad_to_mask_clearance 0) (solder_mask_min_width {[0.1,0.25][seed%2]}))\n'+'\n'.join(o)+')'
def pads(seed):
    r=random.Random(seed);o=[];margin=[-.03,0,.05][seed%3];web=[.1,.25][seed//3%2];shape='roundrect';ang=['0','odd'][seed//6%2];onsilk=False
    for k in range(150):
        X,Y=10+(k%30)*6,10+k//30*6
        w,h=round(r.uniform(.8,2),6),round(r.uniform(.8,2),6)
        a={'0':0,'90':90,'odd':round(r.uniform(0,360),3)}[ang]
        lay='"*.Cu" "*.Mask"' if not onsilk else '"*.Cu" "*.Mask" "F.SilkS"'
        ox,oy=round(r.uniform(-.9,.9),6),round(r.uniform(-.9,.9),6)
        o.append(f'(footprint "t:X" (layer "F.Cu") (uuid "{k:08d}-0000-4000-8000-000000000001") (at {X} {Y} {a}) (attr smd) (pad "1" thru_hole {shape} (at 0 0 {a}) (size {w} {h}) (drill 0.3) {"(roundrect_rratio %.2f)"%r.uniform(.1,.5) if shape=="roundrect" else ""} (layers {lay}) (uuid "{k:08d}-0000-4000-8000-000000000002")))')
        o.append(f'(gr_line (start {X+ox} {Y+oy}) (end {X+ox+2.2} {Y+oy+r.uniform(-1,1):.6f}) (stroke (width 0.05) (type solid)) (layer "F.SilkS") (uuid "{k:08d}-0000-4000-8000-000000000003"))')
    return [()]*150,f'''(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
(setup (pad_to_mask_clearance {margin}) (solder_mask_min_width {web}))
{chr(10).join(o)})'''

def found(e,d,n):
    f=f'{d}/{n}.json'; subprocess.run([e,'pcb','drc','--severity-all','--format','json','-o',f,d+'/b.kicad_pcb'],capture_output=True,check=False)
    m={}
    for v in json.load(open(f))['violations']:
        if v['type']=='silk_over_copper': q=v['pos']; m[int(v['items'][0]['uuid'][:8])]=(round(q['x']*1e6),round(q['y']*1e6))
    return m
def one(c):
    kind,s=c; d=f'{R}/{kind}{s}'; os.makedirs(d); I,t=globals()[kind](s); open(d+'/b.kicad_pcb','w').write(t)
    return c,I,found(K,d,'kicad'),found(P,d,'ours')
C=collections.defaultdict(lambda:[0]*5); bad=0
with ThreadPoolExecutor(8) as ex:
    for (kind,s),I,k,o in ex.map(one,[(k,S+n) for k in KINDS for n in range(N)]):
        for i in range(len(I)):
            j=0 if k.get(i)==o.get(i) else 1 if i not in o else 2 if i not in k else 3
            C[kind][j]+=1; C[kind][4]+=i in k
            if j: bad+=1; print(kind,s,i,['','kicad only','ours only','other place'][j],I[i],k.get(i),o.get(i))
for q in KINDS: print(q,'same %d, kicad only %d, ours only %d, other place %d; %d found by KiCad'%tuple(C[q]))
print('boards in',R); sys.exit(bad>0)
