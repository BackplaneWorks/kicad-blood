"""sliver_fuzz.py KICAD_CLI SEED SCRATCH PROBE...: boards of clusters of copper that meets at small angles; slivers of KiCad against ours"""
import random,sys,os,json,math,subprocess
from collections import Counter,defaultdict
K,seed,D=sys.argv[1],int(sys.argv[2]),sys.argv[3]; rnd=random.Random(seed); n=0
def U():
    global n; n+=1; return f'(uuid "00000000-0000-0000-0000-{n:012x}")'
f=lambda v:f'{v:.6f}'
def item(x,y,a,kind):
    w=rnd.choice([.1,.15,.2,.25,.4]); L=rnd.uniform(.6,1.8); t=math.radians(a+rnd.uniform(-22,22)); dx,dy=math.cos(t)*L,math.sin(t)*L; ox,oy=x+rnd.uniform(-.35,.35),y+rnd.uniform(-.35,.35)
    p=(ox-dx,oy-dy); q=(ox+dx,oy+dy); s=lambda v:f'{f(v[0])} {f(v[1])}'
    b=rnd.uniform(-.5,.5); m=(ox-math.sin(t)*b,oy+math.cos(t)*b); fx=rnd.choice(['(effects (font (size 1 1) (thickness 0.15)))','(effects (font (size 0.7 1.2) (thickness 0.1)))'])
    st=f'(stroke (width {rnd.choice([0,w,w])}) (type solid))'; F=lambda k,at:f'(footprint "t:X" (layer "F.Cu") {U()} (at {s((ox,oy))} {at}) {k})'
    deg=round(-math.degrees(t),rnd.choice([0,3]))
    if kind=='track': return f'(segment (start {s(p)}) (end {s(q)}) (width {w}) (layer "F.Cu") (net 1) {U()})'
    if kind=='arc': return f'(arc (start {s(p)}) (mid {s(m)}) (end {s(q)}) (width {w}) (layer "F.Cu") (net 1) {U()})'
    if kind=='pad':
        sh=rnd.choice(['rect','oval','roundrect','trapezoid','circle','custom','cham']); e=''; g=sh
        if sh=='roundrect': e=f'(roundrect_rratio {rnd.choice([.1,.25,.5])})'
        if sh=='cham': g='roundrect'; e='(roundrect_rratio 0) (chamfer_ratio 0.2) (chamfer top_left bottom_right)'
        if sh=='trapezoid': e='(rect_delta 0.2 0)'
        if sh=='custom': e='(options (clearance outline) (anchor rect)) (primitives (gr_poly (pts (xy 0 0) (xy 0.9 0.1) (xy 0.8 0.6) (xy -0.2 0.5)) (width 0) (fill yes)))'
        return F(f'(attr smd) (pad "1" smd {g} (at 0 0 {deg}) (size {f(rnd.uniform(.6,2))} {f(rnd.uniform(.4,.9))}) {e} (layers "F.Cu") (net 1 "A") {U()})',deg)
    if kind=='text': return f'(gr_text "{rnd.choice(["I I","ab","R12","X"])}" (at {s((ox,oy))} {deg}) (layer "F.Cu"{rnd.choice([""," knockout"])}) {U()} {fx})'
    if kind=='field': return F(f'(attr smd) (property "Reference" "{rnd.choice(["U1","R12"])}" (at 0 0 {deg}) (layer "F.Cu") {rnd.choice(["","(hide yes)"])} {U()} {fx})',0)
    if kind=='line': return f'(gr_line (start {s(p)}) (end {s(q)}) (stroke (width {w}) (type solid)) (layer "F.Cu") {U()})'
    if kind=='garc': return f'(gr_arc (start {s(p)}) (mid {s(m)}) (end {s(q)}) (stroke (width {w}) (type solid)) (layer "F.Cu") {U()})'
    if kind=='poly': return f'(gr_poly (pts (xy {s(p)}) (xy {s(q)}) (xy {s((q[0]-dy*.4,q[1]+dx*.4))}) (xy {s((p[0]-dy*.3,p[1]+dx*.3))})) {st} (fill {rnd.choice(["yes","no"])}) (layer "F.Cu") {U()})'
    if kind=='spike':
        h=L*rnd.uniform(.12,.5); return f'(gr_poly (pts (xy {s(p)}) (xy {s(q)}) (xy {s((q[0]-dy*h/L,q[1]+dx*h/L))})) {st} (fill yes) (layer "F.Cu") {U()})'
    if kind=='circle': return f'(gr_circle (center {s((ox,oy))}) (end {s((ox+L*.5,oy))}) {st} (fill {rnd.choice(["yes","no"])}) (layer "F.Cu") {U()})'
    if kind=='rect': return f'(gr_rect (start {s((ox-L*.5,oy-.3))}) (end {s((ox+L*.5,oy+.3))}) {st} (fill {rnd.choice(["yes","no"])}) (layer "F.Cu") {U()})'
    if kind=='via': return f'(via (at {s((ox,oy))}) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net 1) {U()})'
KS=['track','track','arc','arc','pad','pad','text','field','line','garc','poly','circle','rect','via']+['spike']*4
o=['(kicad_pcb (version 20241229) (generator "t") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (25 "Edge.Cuts" user))\n(net 0 "") (net 1 "A")']; C={}
for c in range(150):
    x,y=10+(c%15)*9,10+c//15*9; a=rnd.uniform(0,180); ks=[rnd.choice(KS) for _ in range(rnd.choice([2,3,4,5,7,9]))]; C[c]=ks
    for k in ks: o.append(item(x,y,a,k))
d=f'{D}/{seed}'; os.makedirs(d,exist_ok=True); open(d+'/x.kicad_pcb','w').write('\n'.join(o)+')'); open(d+'/x.kicad_pro','w').write('{"board":{"design_settings":{"rule_severities":{"copper_sliver":"warning"}}}}')
subprocess.run([K,'pcb','drc','--format','json','--severity-all','-o',d+'/drc.json',d+'/x.kicad_pcb'],capture_output=True)
k=Counter((round(v['pos']['x']*1e6),round(v['pos']['y']*1e6)) for v in json.load(open(d+'/drc.json'))['violations'] if v['type']=='copper_sliver')
cl=lambda p:round((p[1]/1e6-10)/9)*15+round((p[0]/1e6-10)/9)
for P in sys.argv[4:]:
    O=Counter((int(l.split()[2]),int(l.split()[3])) for l in subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True).stdout.split('\n') if l.startswith('copper_sliver'))
    print(seed,P,'same',sum((k&O).values()),'only KiCad',sum((k-O).values()),'only ours',sum((O-k).values()))
for t,z in(('K',k-O),('ours',O-k)):
    for p in list(z)[:int(os.environ.get('SHOW',12))]: print('  ',t,p,cl(p),C.get(cl(p)))
