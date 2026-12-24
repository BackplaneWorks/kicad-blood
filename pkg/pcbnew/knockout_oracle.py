#!/usr/bin/env python3
"""Compares what KiCad finds on knockout texts, markers to the nanometre.
knockout_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Every board holds knockout texts on copper and silkscreen, turned, mirrored and set in all ways, with pads, vias, tracks, arcs, drawings, other texts, poured zones, keepouts and cutouts on them, large letters having some of these inside. Only findings on a knockout text count. DUMP=dir keeps the boards."""
import collections,json,math,os,random,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user)) (setup) (net 0 "") (net 1 "A") (net 2 "B")\n'
TYPES=('clearance','shorting_items','silk_overlap','silk_over_copper','silk_edge_clearance','copper_edge_clearance','items_not_allowed','hole_clearance')
def board(r):
    ids={}; out=[]
    def U(k): u=str(uuid.UUID(int=r.getrandbits(128),version=4)); ids[u]=k; return u
    n=lambda a,b:round(r.uniform(a,b),r.choice([0,1,2,3,4])); ang=lambda:r.choice([0,0,90,180,270,45,30,-20.5])
    net=lambda:r.choice(['(net "A")','(net "B")',''])
    def text(x,y,layer,k,near=True):
        h=r.choice([1,1.27,1.5,2,3,5,round(r.uniform(.6,4),6)]); w=round(h*r.choice([1,1,.8,1.3,r.uniform(.8,1.3)]),6); t=round(h*r.choice([.1,.15,.2]),4)
        j=[r.choice(['left','right','']),r.choice(['top','bottom','']),'mirror' if layer[0]=='B' and r.random()<.9 else '']; j=' '.join(v for v in j if v)
        return f'(gr_text "{r.choice(["AB","Oo8","O","W1","x_y","B","KiCad","Pt","a\\nQ0"])}" (at {x:.4f} {y:.4f} {ang()}) (layer "{layer}"{" knockout" if k else ""}) (uuid "{U("knockout" if k else "text")}") (effects (font (size {h} {w}) (thickness {t}){" (bold yes)" if r.random()<.2 else ""}{" (italic yes)" if r.random()<.2 else ""}) {"(justify "+j+")" if j else ""}))'
    def pad(x,y,at):
        f=r.choice(['circle','rect','oval','trapezoid','roundrect','custom']); w,h=n(.4,3)or 1,n(.4,3)or 1; e=''
        if f=='circle': h=w
        if f=='trapezoid': e=f'(rect_delta {round(h*.3,3)} 0)'
        if f=='roundrect': e=f'(roundrect_rratio {r.choice([.5,r.uniform(.05,.5)]):.3f})'
        if f=='custom': w=h=max(min(w,h),.5); e=f'(options (clearance outline) (anchor {r.choice(["rect","circle"])})) (primitives (gr_poly (pts (xy 0 0) (xy {n(1,2)} {n(-1,1)}) (xy {n(0,1)} {n(1,2)})) (width {r.choice([0,.1])}) (fill yes)))'
        t=r.choice(['smd','thru_hole']); s=r.choice('FB'); d='' if t=='smd' else f'(drill {round(min(w,h)*.5,3)})'
        return f'(footprint "t:X" (layer "F.Cu") (uuid "{U("footprint")}") (at {x:.4f} {y:.4f} {at}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard) (pad "{r.randint(1,9999)}" {t} {f} (at 0 0 {at}) (size {w} {h}) {e} {d} (layers {f"{chr(34)}{s}.Cu{chr(34)} {chr(34)}{s}.Mask{chr(34)}" if t=="smd" else chr(34)+"*.Cu"+chr(34)+" "+chr(34)+"*.Mask"+chr(34)}) {net()} (uuid "{U("pad "+f)}")))'
    for i in range(12):
        x,y=40+i%4*40,30+i//4*30; layer=r.choice(['F.Cu','F.Cu','B.Cu','F.SilkS','F.SilkS','B.SilkS'])
        out.append(text(x,y,layer,True)); s=layer[0]; q=lambda:(x+n(-5,5),y+n(-3,3))
        for _ in range(5):
            a,b=q(); k=r.choice(['pad','pad','via','track','track','arc','line','circle','rect','poly','text','knock','zone','area','edge'])
            g=r.choice([layer,layer,s+'.Cu',s+'.SilkS'])
            if k=='pad': out.append(pad(a,b,ang()))
            elif k=='via': out.append(f'(via (at {a:.4f} {b:.4f}) (size {r.choice([.3,.6,1])}) (drill .2) (layers "F.Cu" "B.Cu") {net()} (uuid "{U("via")}"))')
            elif k=='track': out.append(f'(segment (start {a:.4f} {b:.4f}) (end {a+n(-4,4):.4f} {b+n(-4,4):.4f}) (width {r.choice([.1,.2,.5])}) (layer "{s}.Cu") {net()} (uuid "{U("track")}"))')
            elif k=='arc': out.append(f'(arc (start {a:.4f} {b:.4f}) (mid {a+2:.4f} {b+n(.5,2):.4f}) (end {a+4:.4f} {b:.4f}) (width {r.choice([.1,.2,.5])}) (layer "{s}.Cu") {net()} (uuid "{U("arc")}"))')
            elif k=='line': out.append(f'(gr_line (start {a:.4f} {b:.4f}) (end {a+n(-4,4):.4f} {b+n(-4,4):.4f}) (stroke (width {r.choice([.1,.2,.5])}) (type solid)) (layer "{g}") (uuid "{U("line")}"))')
            elif k=='circle': out.append(f'(gr_circle (center {a:.4f} {b:.4f}) (end {a+r.choice([.2,.5,2]):.4f} {b:.4f}) (stroke (width {r.choice([.1,.2])}) (type solid)) (fill {r.choice(["yes","no"])}) (layer "{g}") (uuid "{U("circle")}"))')
            elif k=='rect': out.append(f'(gr_rect (start {a:.4f} {b:.4f}) (end {a+r.choice([.2,.5,2]):.4f} {b+r.choice([.2,.5,2]):.4f}) (stroke (width {r.choice([0,.1,.2])}) (type solid)) (fill {r.choice(["yes","no"])}) (layer "{g}") (uuid "{U("rect")}"))')
            elif k=='poly': out.append(f'(gr_poly (pts (xy {a:.4f} {b:.4f}) (xy {a+n(1,3):.4f} {b+n(-1,1):.4f}) (xy {a+n(0,1):.4f} {b+n(1,3):.4f})) (stroke (width {r.choice([0,.1])}) (type solid)) (fill yes) (layer "{g}") (uuid "{U("poly")}"))')
            elif k in('text','knock'): out.append(text(a,b,g,k=='knock'))
            elif k=='edge': out.append(f'(gr_circle (center {a:.4f} {b:.4f}) (end {a+.8:.4f} {b:.4f}) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("edge")}"))')
            else:
                w,h=n(1,4)or 1,n(1,3)or 1; c=[(a-w,b-h),(a+w,b-h+.3),(a+w,b+h),(a-w,b+h)]; pts=' '.join(f'(xy {u:.4f} {v:.4f})' for u,v in c)
                if k=='area': out.append(f'(zone (layers "{s}.Cu") (uuid "{U("area")}") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (keepout (tracks not_allowed) (vias not_allowed) (pads not_allowed) (copperpour allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts {pts})))')
                else: out.append(f'(zone (net "{r.choice("AB")}") (layer "{s}.Cu") (uuid "{U("zone")}") (hatch edge 0.5) (priority {len(out)}) (connect_pads (clearance {r.choice([0,.2])})) (min_thickness 0.1) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts {pts})) (filled_polygon (layer "{s}.Cu") (pts {pts})))')
    out.append(f'(gr_rect (start 10 10) (end 185 110) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U("frame")}"))')
    return ids,out
def one(k):
    r=random.Random(S*100003+k); ids,out=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(out)+')'); open(d+'/x.kicad_pro','w').write('{}')
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','--all-track-errors','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,(p.stdout+p.stderr)[-300:],ids
    nm=lambda v:round(v*1e6)
    ko=lambda u:any(ids.get(v,'')=='knockout' for v in u)
    want=collections.Counter(w for w in ((v['type'],*sorted(i['uuid'] for i in v['items']),nm(v['pos']['x']),nm(v['pos']['y'])) for v in json.load(open(d+'/d.json'))['violations'] if v['type'] in TYPES) if ko(w[1:-2]))
    q=subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True)
    got=collections.Counter(w for w in ((f[0],*sorted(f[7:]),int(f[2]),int(f[3])) for f in (l.split() for l in q.stdout.splitlines()) if f and f[0] in TYPES) if ko(w[1:-2]))
    return k,want,got,ids
same=miss=0; kinds=collections.Counter(); shown=0
with ThreadPoolExecutor(6) as ex:
    for k,want,got,ids in ex.map(one,range(N)):
        if want is None: print('board',k,'refused',got); miss+=1; continue
        same+=sum((want&got).values())
        for row in list((want-got))+list((got-want)):
            miss+=1; who=[ids.get(u,'?') for u in row[1:-2]]; kinds[row[0]+' '+'/'.join(sorted(who))]+=1
            if shown<14: shown+=1; print(f'{S}_{k}','KiCad' if row in want else 'Blood',who,*row)
print(N,'boards; same',same,'differ',miss,dict(kinds)); sys.exit(miss>0)
