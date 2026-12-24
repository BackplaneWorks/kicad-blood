#!/usr/bin/env python3
"""Compares creepage findings, places and distances, with KiCad.
creepage_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Every board has a creepage rule and pairs of nets on pads, vias, tracks and drawings with slots of lines, arcs, circles and rectangles between them. DUMP=dir keeps the boards."""
import collections,json,math,os,random,re,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user)) (setup) (net 0 "")'+''.join(f' (net {i+1} "{n}{k}")' for i,(n,k) in enumerate((n,k) for k in range(6) for n in 'AB'))+'\n'
def board(r):
    ids={}; out=[]
    def U(k): u=str(uuid.UUID(int=r.getrandbits(128),version=4)); ids[u]=k; return u
    n=lambda a,b:round(r.uniform(a,b),r.choice([1,2,3]))
    line=lambda a,b,c,d:out.append(f'(gr_line (start {a:.4f} {b:.4f}) (end {c:.4f} {d:.4f}) (stroke (width .05) (type solid)) (layer "Edge.Cuts") (uuid "{U("edge line")}"))')
    arc=lambda *v:out.append('(gr_arc (start %.4f %.4f) (mid %.4f %.4f) (end %.4f %.4f) (stroke (width .05) (type solid)) (layer "Edge.Cuts") (uuid "%s"))'%(*v,U('edge arc')))
    def copper(net,x,y):
        k=r.choice(['circle','rect','oval','roundrect','via','track','thru','arc'])
        if k=='via': out.append(f'(via (at {x} {y}) (size {r.choice([.6,1])}) (drill .3) (layers "F.Cu" "B.Cu") (net "{net}") (uuid "{U("via")}"))')
        elif k=='track': out.append(f'(segment (start {x} {y}) (end {x+n(-.8,.8):.4f} {y+n(-1.5,1.5):.4f}) (width {r.choice([.2,.5])}) (layer "F.Cu") (net "{net}") (uuid "{U("track")}"))')
        elif k=='arc': out.append(f'(arc (start {x} {y-1:.4f}) (mid {x+r.choice([-.5,.5]):.4f} {y}) (end {x} {y+1:.4f}) (width .3) (layer "F.Cu") (net "{net}") (uuid "{U("arc")}"))')
        else:
            t='thru_hole' if k=='thru' else 'smd'; f='circle' if k=='thru' else k; w=n(.5,1.6); h=w if f=='circle' else n(.5,2); a=r.choice([0,0,90,45,30])
            out.append(f'(footprint "t:X" (layer "F.Cu") (uuid "{U("footprint")}") (at {x} {y} {a}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) (pad "1" {t} {f} (at 0 0 {a}) (size {w} {h}) {"(roundrect_rratio .25)" if f=="roundrect" else ""} {"(drill .4)" if k=="thru" else ""} (layers {chr(34)+"*.Cu"+chr(34) if k=="thru" else chr(34)+"F.Cu"+chr(34)}) (net "{net}") (uuid "{U("pad "+k)}")))')
    out.append(f'(gr_rect (start 0 0) (end 90 60) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("frame")}"))')
    for i in range(6):
        x,y=15+i%3*30,15+i//3*30
        copper(f'A{i}',x-n(2.2,4),y+n(-2,2)); copper(f'B{i}',x+n(2.2,4),y+n(-2,2))
        if r.random()<.2: copper(f'A{i}',x-n(2.2,4),y+n(3,5))
        k=r.choice(['none','rect','slot','circle','two','ring','round','npth','soft','poly','wave','cross','track','zone','mix','chain','chain'])
        if k=='rect': w,h=n(.2,1),n(1,5); out.append(f'(gr_rect (start {x-w:.4f} {y-h:.4f}) (end {x+w:.4f} {y+h:.4f}) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("edge rect")}"))')
        if k in('slot','two'):
            for d in ([-3,3] if k=='two' else [0]):
                w,h=r.choice([.4,.8]),n(1,4) if k=='slot' else n(.5,2)
                line(x-w,y+d-h,x-w,y+d+h); line(x+w,y+d-h,x+w,y+d+h); arc(x-w,y+d-h,x,y+d-h-w,x+w,y+d-h); arc(x-w,y+d+h,x,y+d+h+w,x+w,y+d+h)
        if k=='circle': out.append(f'(gr_circle (center {x} {y}) (end {x+n(.5,1.7):.4f} {y}) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("edge circle")}"))')
        if k=='ring':
            q=n(.8,1.6); arc(x-q,y,x,y-q,x+q,y); line(x+q,y,x-q,y)
        if k=='round':
            for _ in range(2): out.append(f'(gr_circle (center {x+n(-.4,.4):.4f} {y+_*3-1.5:.4f}) (end {x+n(-.4,.4)+1:.4f} {y+_*3-1.5:.4f}) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("edge circle")}"))')
        stroke='(stroke (width .05) (type solid))'
        if k in('npth','mix'):
            for d in r.choice([[0],[-2,2],[-1.2,1.5]]):
                w,h=n(.5,2),n(.5,5); oval=r.random()<.6; ring=r.choice([0,0,.6])
                out.append(f'(footprint "t:H" (layer "F.Cu") (uuid "{U("footprint")}") (at {x+n(-.5,.5):.4f} {y+d} {r.choice([0,0,90,30])}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) (pad "" np_thru_hole {"oval" if oval else "circle"} (at 0 0) (size {w+ring:.4f} {(h if oval else w)+ring:.4f}) (drill {"oval "+str(w)+" "+str(h) if oval else w}) (layers "*.Cu" "*.Mask") (uuid "{U("npth")}")))')
        if k=='soft':
            w,h=n(.4,1.2),n(1,4); q=r.choice([round(w*2*.25,4),round(w,4),.2])
            out.append(f'(gr_rect (start {x-w:.4f} {y-h:.4f}) (end {x+w:.4f} {y+h:.4f}) (radius {q}) {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("soft rect")}"))')
        if k=='poly':
            m=r.randint(3,8); pts=[(x+n(.6,2)*math.cos(6.2832*i/m),y+n(1,4)*math.sin(6.2832*i/m)) for i in range(m)]
            out.append('(gr_poly (pts '+' '.join('(xy %.4f %.4f)'%v for v in pts)+f') {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("edge poly")}"))')
        if k=='wave':
            a,c=n(.5,1),n(1,3)
            for s in(-1,1): out.append(f'(gr_curve (pts (xy {x} {y-c:.4f}) (xy {x+s*a*2:.4f} {y-c:.4f}) (xy {x+s*a*2:.4f} {y+c:.4f}) (xy {x} {y+c:.4f})) {stroke} (layer "Edge.Cuts") (uuid "{U("bezier")}"))')
        if k=='cross':
            for _ in range(2):
                w,h=(n(.3,.6),n(2,4)) if _ else (n(1,1.8),n(.3,1)); a,c=x+n(-.3,.3),y+n(-.5,.5)
                out.append(f'(gr_rect (start {a-w:.4f} {c-h:.4f}) (end {a+w:.4f} {c+h:.4f}) {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("edge rect")}"))')
        if k=='chain':
            q=n(.4,.9); c=r.randint(2,5); across=r.random()<.5; step=q*r.uniform(1.2,2.1)
            for i in range(c):
                o=(i-(c-1)/2)*step; a,b=(x+o,y) if across else (x+n(-.2,.2),y+o)
                if r.random()<.75: out.append(f'(gr_circle (center {a:.4f} {b:.4f}) (end {a+q:.4f} {b:.4f}) {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("edge circle")}"))')
                else: out.append(f'(gr_rect (start {a-q:.4f} {b-q:.4f}) (end {a+q:.4f} {b+q:.4f}) {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("edge rect")}"))')
            if r.random()<.3: out.append(f'(gr_circle (center {x} {y}) (end {x+.15:.4f} {y}) {stroke} (fill no) (layer "Edge.Cuts") (uuid "{U("edge circle")}"))')
        if k in('track','mix'):
            for _ in range(r.randint(1,3)): out.append(f'(segment (start {x+n(-1.5,1.5):.4f} {y+n(-3,0):.4f}) (end {x+n(-1.5,1.5):.4f} {y+n(0,3):.4f}) (width {r.choice([.2,.5,.8])}) (layer "F.Cu") (net "{r.choice(["A5","B5",f"A{i}"])}") (uuid "{U("track")}"))')
        if k in('zone','mix'):
            pts=[(x+3+n(0,1),y-3),(x+6,y-2),(x+6,y+3),(x+3+n(-1,1),y+2),(x+4,y+n(-.5,.5))]; p=' '.join('(xy %.4f %.4f)'%v for v in pts)
            out.append(f'(zone (net "B{i}") (net_name "B{i}") (layer "F.Cu") (uuid "{U("zone")}") (hatch edge .5) (connect_pads yes (clearance 0)) (min_thickness .1) (fill yes (thermal_gap .5) (thermal_bridge_width .5)) (polygon (pts {p})) (filled_polygon (layer "F.Cu") (pts {p})))')
    if r.random()<.08: line(80,50,81,50)
    return ids,out
RULES='(version 1)\n(rule c (condition "A.NetName != B.NetName") (constraint creepage (min %gmm)))\n'
def one(k):
    r=random.Random(S*100003+k); ids,out=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(out)+')'); open(d+'/x.kicad_pro','w').write('{}'); open(d+'/x.kicad_dru','w').write(RULES%r.choice([4,6,8,12]))
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','--all-track-errors','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,(p.stdout+p.stderr)[-300:],ids
    nm=lambda v:round(v*1e6); act=lambda v:float(re.search(r'actual (-?[\d.]+)',v['description']).group(1))
    want={tuple(sorted(i['uuid'] for i in v['items'])):(act(v),nm(v['pos']['x']),nm(v['pos']['y'])) for v in json.load(open(d+'/d.json'))['violations'] if v['type']=='creepage'}
    q=subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True)
    got={tuple(sorted(f[7:])):(round(int(f[5])/1e6,4),int(f[2]),int(f[3])) for f in (l.split() for l in q.stdout.splitlines()) if f and f[0]=='creepage'}
    return k,want,got,ids
if __name__=='__main__':
    c=collections.Counter(); shown=0; worst=0
    with ThreadPoolExecutor(6) as ex:
        for k,want,got,ids in ex.map(one,range(N)):
            if want is None: print('board',k,'refused',got); c['refused']+=1; continue
            for u in sorted(set(want)|set(got)):
                w,g=want.get(u),got.get(u)
                if not w or not g: why='missing' if w else 'extra'
                else:
                    e=abs(w[0]-g[0]); worst=max(worst,e); why='distance' if e>.00011 else 'place' if w[1:]!=g[1:] else 'same'
                c[why]+=1
                if why!='same' and shown<int(os.environ.get('SHOW',12)): shown+=1; print(f'{S}_{k}',why,'kicad',w,'blood',g,[ids.get(v,'?') for v in u],*[v[:8] for v in u])
    print(N,'boards',dict(c),'worst distance %.4f mm'%worst); sys.exit(len(c)>1)
