#!/usr/bin/env python3
"""Compares keepout findings, markers to the nanometre, with KiCad.
keepout_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Every board holds rule areas of any outline, some with holes, some in turned footprints, some on both layers, each forbidding a random set of things, with pads of every shape, vias, tracks, arcs and footprints strewn over them. DUMP=dir keeps the boards."""
import collections,json,math,os,random,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user)) (setup)\n'
def board(r):
    ids={}; out=[]
    def U(k): u=str(uuid.UUID(int=r.getrandbits(128),version=4)); ids[u]=k; return u
    n=lambda a,b:round(r.uniform(a,b),r.choice([0,1,2,3,4])); ang=lambda:r.choice([0,0,90,180,270,45,30,-20.5])
    def ring(cx,cy,q,k):
        a0=r.random()*6.28; g=r.choice([.05,.5,1])
        return [(round((cx+q*r.uniform(.5,1)*math.cos(a0+6.28318*i/k))/g)*g,round((cy+q*r.uniform(.5,1)*math.sin(a0+6.28318*i/k))/g)*g) for i in range(k)]
    def area(cx,cy):
        if r.random()<.35: w,h=n(1,6),n(1,6); o=[(cx-w,cy-h),(cx+w,cy-h),(cx+w,cy+h),(cx-w,cy+h)]
        else: o=ring(cx,cy,8,r.choice([3,4,5,7,12,40]))
        polys=[o]
        if len(o)>=7 and r.random()<.5: polys.append(ring(cx,cy,1.6,r.randint(3,6)))
        f=lambda k:f'({k} {r.choice(["not_allowed","not_allowed","allowed"])})'
        return f'(zone (layers {r.choice([chr(34)+"F.Cu"+chr(34),chr(34)+"B.Cu"+chr(34),chr(34)+"F.Cu"+chr(34)+" "+chr(34)+"B.Cu"+chr(34)])}) (uuid "{U("area"+str(len(polys)))}") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout {f("tracks")} {f("vias")} {f("pads")} (copperpour allowed) {f("footprints")}) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) '+' '.join('(polygon (pts '+' '.join(f'(xy {round(x,4)} {round(y,4)})' for x,y in p)+'))' for p in polys)+')'
    def pad(x,y,at):
        f=r.choice(['circle','rect','oval','trapezoid','roundrect','chamfer','custom']); w,h=n(.6,3)or 1,n(.6,3)or 1; e=''
        if f=='circle': h=w
        if f=='trapezoid': e=f'(rect_delta {round(h*.3,3)} 0)'
        if f=='roundrect': e=f'(roundrect_rratio {r.choice([.5,r.uniform(.05,.5)]):.3f})'
        if f=='chamfer': e=f'(roundrect_rratio {r.choice([0,.1,.2])}) (chamfer_ratio {r.uniform(.1,.45):.3f}) (chamfer {" ".join(r.sample(["top_left","top_right","bottom_left","bottom_right"],r.randint(1,4)))})'
        if f=='custom': w=h=max(min(w,h),.5); e=f'(options (clearance outline) (anchor {r.choice(["rect","circle"])})) (primitives (gr_poly (pts (xy 0 0) (xy {n(1,2)} {n(-1,1)}) (xy {n(0,1)} {n(1,2)})) (width {r.choice([0,.1])}) (fill yes)) (gr_line (start 0 0) (end {n(1,2)} {n(-2,-1)}) (width .3)))'
        t=r.choice(['smd','thru_hole']); d='' if t=='smd' else f'(drill {round(min(w,h)*.5,3)})'
        return f'(pad "{r.randint(1,9999)}" {t} {({"chamfer":"roundrect"}).get(f,f)} (at {x} {y} {at}) (size {w} {h}) {e} {d} (layers {chr(34)+r.choice("FB")+".Cu"+chr(34) if t=="smd" else chr(34)+"*.Cu"+chr(34)}) (uuid "{U(f+" "+t)}"))'
    for i in range(6):
        x,y=30+i%3*40,30+i//3*40
        if r.random()<.4:
            sd=r.choice('FB')
            out.append(f'(footprint "t:K" (layer "{sd}.Cu") (uuid "{U("fp area")}") (at {x} {y} {ang()}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) {area(0,0)})')
        else: out.append(area(x,y))
        for _ in range(8):
            a,b=x+n(-9,9),y+n(-9,9); k=r.choice(['pad','pad','pad','via','track','arc','fp'])
            if k in('pad','fp'):
                g=ang(); body=pad(0,0,g) if k=='pad' else pad(-1,0,g)+pad(1.5,1,g)+f'(fp_line (start -2 -2) (end 2 {n(-2,2)}) (stroke (width .2) (type solid)) (layer "{r.choice(["F.Cu","F.SilkS","B.Cu"])}") (uuid "{U("fp line")}"))'
                out.append(f'(footprint "t:X" (layer "{r.choice("FB")}.Cu") (uuid "{U("footprint")}") (at {a:.4f} {b:.4f} {g}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) {body})')
            elif k=='via': out.append(f'(via (at {a:.4f} {b:.4f}) (size {r.choice([.6,1,2])}) (drill .3) (layers "F.Cu" "B.Cu") (uuid "{U("via")}"))')
            elif k=='track': out.append(f'(segment (start {a:.4f} {b:.4f}) (end {a+n(-6,6):.4f} {b+n(-6,6):.4f}) (width {r.choice([.2,.5,1])}) (layer "{r.choice("FB")}.Cu") (uuid "{U("track")}"))')
            else: out.append(f'(arc (start {a:.4f} {b:.4f}) (mid {a+2:.4f} {b+n(.5,2):.4f}) (end {a+4:.4f} {b:.4f}) (width {r.choice([.2,.5,1])}) (layer "{r.choice("FB")}.Cu") (uuid "{U("arc")}"))')
    return ids,out
def one(k):
    r=random.Random(S*100003+k); ids,out=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(out)+')'); open(d+'/x.kicad_pro','w').write('{}')
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','--all-track-errors','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,(p.stdout+p.stderr)[-300:],ids
    nm=lambda v:round(v*1e6)
    want=collections.Counter((v['items'][0]['uuid'],nm(v['pos']['x']),nm(v['pos']['y'])) for v in json.load(open(d+'/d.json'))['violations'] if v['type']=='items_not_allowed')
    q=subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True)
    got=collections.Counter((f[7],int(f[2]),int(f[3])) for f in (l.split() for l in q.stdout.splitlines()) if f and f[0]=='items_not_allowed')
    return k,want,got,ids
same=miss=0; kinds=collections.Counter(); shown=0
with ThreadPoolExecutor(6) as ex:
    for k,want,got,ids in ex.map(one,range(N)):
        if want is None: print('board',k,'refused',got); miss+=1; continue
        same+=sum((want&got).values())
        for row in list((want-got))+list((got-want)):
            miss+=1; kinds[ids[row[0]]]+=1
            if shown<14: shown+=1; print(f'{S}_{k}','KiCad' if row in want else 'Blood',ids[row[0]],*row)
print(N,'boards; same',same,'differ',miss,dict(kinds)); sys.exit(miss>0)
