#!/usr/bin/env python3
"""Compares the geometry of scaled footprints with KiCad.
scaled_oracle.py KICAD_CLI PROBE BOARDS SEED [kinds]. PROBE is drc_probe.check. Every board holds footprints with a scale, turned any way and on either side, with one pad or drawing each and small circles around it. Rules ask for more room than there is, so both sides report the distance from every circle to the scaled item; distances may differ by 0.5 um. DUMP=dir keeps the boards."""
import collections,json,os,random,re,shutil,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
PADS=['circle','rect','oval','trapezoid','roundrect','chamfer','custom']; SHAPES=['line','rect','rect_round','circle','arc','poly','curve','ellipse','ellipse_arc','text','text_box']
KINDS=sys.argv[5].split(',') if len(sys.argv)>5 else ['pad '+k for k in PADS]*2+SHAPES
SCALES=os.environ['SCALE'].split(',') if 'SCALE' in os.environ else ['2 2','1.5 0.5','0.7 1.3','1 2','0.5 0.5','-1 1','1.5 -1.5','3 1']
def board(r):
    ids={}; out=[]
    def U(k): u=str(uuid.UUID(int=r.getrandbits(128),version=4)); ids[u]=k; return u
    n=lambda a,b:round(r.uniform(a,b),r.choice([1,2,3])); ang=lambda:r.choice([0,0,90,180,270,45,30,-20.5])
    for i in range(6):
        x,y=30+i%3*40,30+i//3*40; k=r.choice(KINDS); sc=r.choice(SCALES); back=r.random()<.3; sd='B' if back else 'F'; deg=ang(); cu=True
        if k.startswith('pad '):
            f=k[4:]; w,h=n(.6,2.5),n(.6,2.5); extra=''
            if f=='circle': h=w
            if f=='trapezoid': extra=r.choice([f'(rect_delta {round(h*.3,3)} 0)',f'(rect_delta 0 {round(w*.3,3)})'])
            if f=='roundrect': extra=f'(roundrect_rratio {n(.05,.5)})'
            if f=='chamfer': extra=f'(roundrect_rratio {r.choice([0,.1,.2])}) (chamfer_ratio {n(.1,.45)}) (chamfer {" ".join(r.sample(["top_left","top_right","bottom_left","bottom_right"],r.randint(1,4)))})'
            if f=='custom': extra=f'(options (clearance outline) (anchor {r.choice(["rect","circle"])})) (primitives '+' '.join(r.sample([f'(gr_circle (center {n(-1,1)} {n(-1,1)}) (end {n(1.2,2)} 0) (width .1) (fill yes))',f'(gr_poly (pts (xy 0 0) (xy {n(1,2)} {n(-1,1)}) (xy {n(0,1)} {n(1,2)})) (width {r.choice([0,.1])}) (fill yes))',f'(gr_line (start 0 0) (end {n(1,2)} {n(1,2)}) (width .3))',f'(gr_arc (start 0 0) (mid {n(.5,1)} {n(-1,-.5)}) (end {n(1.5,2)} 0) (width .2))',f'(gr_rect (start 0 0) (end {n(.5,2)} {n(.5,2)}) (width .1) (fill yes))'],r.randint(1,3)))+')'; w=h=max(min(w,h),.5) 
            t=r.choice(['smd','smd','thru_hole','np_thru_hole']) if f in('circle','oval') else r.choice(['smd','smd','thru_hole'])
            dr=''
            if t!='smd':
                dr=r.choice([f'(drill {round(min(w,h)*.5,3)})',f'(drill oval {round(w*.5,3)} {round(h*.4,3)})']); 
            if t!='np_thru_hole' and r.random()<.3: dr=(dr[:-1] if dr else '(drill')+f' (offset {n(-.4,.4)} {n(-.4,.4)}))'
            sh={'chamfer':'roundrect'}.get(f,f)
            l=f'"{sd}.Cu"' if t=='smd' else '"*.Cu"'
            item=f'(pad "1" {t} {sh} (at {n(-1,1)} {n(-1,1)} {ang()}) (size {w} {h}) {extra} {dr} (layers {l}) {"" if t=="np_thru_hole" else "(net "+chr(34)+"T"+chr(34)+")"} (uuid "{U(k+" "+t)}"))'
            if t=='thru_hole' and r.random()<.25: # a pad of the same number that may overlap: KiCad joins their copper for the ring
                item+=f'(pad "1" smd {r.choice(["rect","circle","oval"])} (at {n(-1.5,1.5)} {n(-1.5,1.5)} {ang()}) (size {n(.8,2.5)} {n(.8,2.5)}) (layers "{sd}.Cu") (net "T") (uuid "{U("twin")}"))'
        else:
            pt=lambda a=3:f'{n(-a,a)} {n(-a,a)}'; st=f'(stroke (width {r.choice([0,.1,.2,.5]) if k in ("rect","circle","poly","ellipse") else r.choice([.1,.2,.5])}) (type solid))'; fl=f'(fill {r.choice(["yes","no"])})'
            cu=k not in('text','text_box') or r.random()<.5; l=sd+('.Cu' if cu else '.SilkS'); e=f'(effects (font (size {n(.8,2)} {n(.8,2)}) (thickness {r.choice([.1,.15,.3])}){r.choice(["","","(bold yes)"])}) {r.choice(["","(justify left)","(justify right top)","(justify mirror)"])})'
            if k=='rect_round': body=f'fp_rect (start {n(-3,-1)} {n(-3,-1)}) (end {n(1,3)} {n(1,3)}) (radius {n(.1,.9)}) {st} {fl}'
            elif k=='rect': body=f'fp_rect (start {n(-3,-1)} {n(-3,-1)}) (end {n(1,3)} {n(1,3)}) {st} {fl}'
            elif k=='line': body=f'fp_line (start {pt()}) (end {pt()}) {st}'
            elif k=='circle': body=f'fp_circle (center {pt(1)}) (end {n(1.5,3)} 0) {st} {fl}'
            elif k=='arc': body=f'fp_arc (start {n(-3,-1)} 0) (mid 0 {r.choice([-1,1])*n(.5,3)}) (end {n(1,3)} {n(-1,1)}) {st}'
            elif k=='poly': body=f'fp_poly (pts (xy -2 {n(-1,1)}) (xy {n(1,3)} -2) (xy {n(0,2)} 2)) {st} {fl}'
            elif k=='curve': body=f'fp_curve (pts (xy -2 0) (xy {pt()}) (xy {pt()}) (xy 2 0)) {st}'
            elif k=='ellipse': body=f'fp_ellipse (center {pt(1)}) (major_radius {n(2,3)}) (minor_radius {n(.5,1.9)}) (rotation_angle {ang()}) {st} {fl}'
            elif k=='ellipse_arc': a=r.randint(-180,180); body=f'fp_ellipse_arc (center {pt(1)}) (major_radius {n(2,3)}) (minor_radius {n(.5,1.9)}) (rotation_angle {ang()}) (start_angle {a}) (end_angle {a+r.randint(20,330)}) {st}'
            elif k=='text': body=f'fp_text user "{r.choice(["ab","Hi 12","X"])}" (at {pt(1)} {ang()}) {r.choice(["","(unlocked yes)"])}'
            else: body=f'fp_text_box "{r.choice(["ab","Hi 12"])}" (start -3 -2) (end {n(2,4)} {n(1,3)}) (margins .3 .3 .3 .3) {r.choice(["","(angle 90)"])}'
            u=U(k); item=f'({body} (layer "{l}") (uuid "{u}") {r.choice([e]*8+[re.sub(r"[(]thickness [0-9.]+[)]","",e),re.sub(r"[(]size [0-9. ]+[)]","",e),"(effects (justify left))",""]) if "text" in k else ""} {"(border "+r.choice(["yes","no"])+") (stroke (width .15) (type solid))" if k=="text_box" else ""})'
        out.append(f'(footprint "t:X" (layer "{sd}.Cu") (uuid "{U("footprint")}") (transform (translate {x} {y}) (rotate {deg}) (scale {sc})) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) {item})')
        for q in range(7):
            a=x+r.uniform(-8,8); b=y+r.uniform(-8,8); l=sd+('.Cu' if cu else '.SilkS')
            out.append(f'(gr_circle (center {a:.4f} {b:.4f}) (end {a+.1:.4f} {b:.4f}) (stroke (width 0) (type solid)) (fill yes) (layer "{l}") {"(net "+chr(34)+"P"+chr(34)+")" if cu else ""} (uuid "{U("probe")}"))')
    return ids,out
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user)) (setup)\n'
RULES='(version 1)(rule c (constraint clearance (min 9mm)))(rule h (constraint hole_clearance (min 9mm)))(rule s (constraint physical_clearance (min 9mm)) (condition "A.Layer == \'F.SilkS\' || A.Layer == \'B.SilkS\'"))'
TYPES=('clearance','hole_clearance','physical_clearance','shorting_items','footprint_scaled_with_pads','padstack','items_not_allowed','annular_width')
def one(k):
    r=random.Random(S*100003+k); ids,out=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(out)+')'); open(d+'/x.kicad_pro','w').write('{}'); open(d+'/x.kicad_dru','w').write(RULES+('(rule a (constraint annular_width (min 9mm)))' if k%3 else ''))
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','--all-track-errors','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,(p.stdout+p.stderr)[-300:],ids
    a=collections.defaultdict(list); b=collections.defaultdict(list)
    for v in json.load(open(d+'/d.json'))['violations']:
        if v['type'] not in TYPES: continue
        m=re.search(r'actual (-?[\d.]+) mm',v['description']); a[v['type'],tuple(sorted(i['uuid'] for i in v['items']))].append(float(m[1]) if m else 0)
    for l in subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True).stdout.split('\n'):
        f=l.split(' ')
        if f[0] in TYPES: b[f[0],tuple(sorted(x for x in f[7:9] if x))].append(int(f[5])/1e6)
    return k,a,b,ids
if __name__=='__main__':
    tot=collections.Counter(); kinds=collections.defaultdict(list); bad=0
    with ThreadPoolExecutor(min(20,os.cpu_count())) as ex:
        for k,a,b,ids in ex.map(one,range(N)):
            if a is None: print(k,'unread',b); bad+=1; continue
            full=collections.Counter(q[0] for q in a for _ in a[q]); d=0
            for q in set(a)|set(b):
                name=next((ids[u] for u in q[1] if ids.get(u,'probe') not in('probe','footprint')),'footprint')+(' +twin' if q[0]=='annular_width' and 'twin' in ids.values() else ''); x,y=sorted(a.get(q,[])),sorted(b.get(q,[])); tot[name]+=len(x)
                w='missing' if len(x)>len(y) else 'extra' if len(y)>len(x) else 'distance' if any(abs(i-j)>.00051 for i,j in zip(x,y)) and q[0]!='shorting_items' else ''
                if w=='extra' and full[q[0]]>=199: w=''
                if w: kinds[name,q[0],w].append((k,x,y,q[1])); d=1
            bad+=d
    for x,l in sorted(kinds.items()): print(*x,len(l),*l[0])
    print(N,'boards',sum(tot.values()),'findings',bad,'boards differ'); print(dict(tot))
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT,ignore_errors=True)
