#!/usr/bin/env python3
"""Compares what KiCad and Blood find wrong with a board outline: which graphics, how often and where.
outline_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. The outlines have small gaps, branches, doubled lines, cutouts that cross or touch, and cutouts in footprints. DUMP=dir keeps the boards."""
import collections,json,math,os,random,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A2") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (setup) (net 0 "")\n'
def board(r):
    ids={}; out=[]; fp=[None]
    def U(k): u=str(uuid.UUID(int=r.getrandbits(128),version=4)); ids[u]=k; return u
    W=r.choice([0,.05,.05,.1,.15]); st=f'(stroke (width {W}) (type solid))'
    def add(kind,body,fill=False):
        s=f'({"fp" if fp[0] is not None else "gr"}_{kind} {body} {st} {"(fill no)" if fill else ""} (layer "Edge.Cuts") (uuid "{U(kind)}"))'
        (out if fp[0] is None else fp[0]).append(s)
    p=lambda x,y:f'{x:.6f} {y:.6f}'
    def ring(pts,arcs):
        """Closed by lines and arcs in mixed order and direction, with a small gap here and there."""
        parts=[]; m=len(pts)
        for i in range(m):
            a,b=pts[i],pts[(i+1)%m]
            if r.random()<.2: e=r.choice([1e-6,.003,.0099,.01,.0101,.015,.03,.4]); t=r.random()*6.3; a=(a[0]+e*math.cos(t),a[1]+e*math.sin(t))
            k=r.random()
            if r.random()<.5: a,b=b,a
            if k<arcs:
                d=math.hypot(b[0]-a[0],b[1]-a[1]); h=r.uniform(-.4,.4)*d; c=((a[0]+b[0])/2-(b[1]-a[1])/d*h,(a[1]+b[1])/2+(b[0]-a[0])/d*h); parts.append(('arc',f'(start {p(*a)}) (mid {p(*c)}) (end {p(*b)})'))
            elif k<arcs+.07: q=lambda f:(a[0]+(b[0]-a[0])*f+r.uniform(-.5,.5),a[1]+(b[1]-a[1])*f+r.uniform(-.5,.5)); parts.append(('curve',f'(pts (xy {p(*a)}) (xy {p(*q(.33))}) (xy {p(*q(.66))}) (xy {p(*b)}))'))
            else: parts.append(('line',f'(start {p(*a)}) (end {p(*b)})'))
        if r.random()<.12: parts.append(r.choice(parts))
        if r.random()<.1: parts.pop()
        r.shuffle(parts)
        for q in parts: add(*q)
    ox=r.choice([0,0,10])
    if r.random()<.5: add('rect',f'(start {p(ox,ox)}) (end {p(ox+60,ox+40)})',True)
    else: ring([(ox,ox),(ox+60,ox),(ox+60,ox+40),(ox+25,ox+44),(ox,ox+40)],.2)
    for _ in range(r.randint(1,8)):
        x,y=ox+r.uniform(4,56),ox+r.uniform(4,36); own=r.random()<.25
        if own: fx,fy,fa=x,y,r.choice([0,0,90,30]); fp[0]=[]; x=y=0
        for _ in range(r.choice([1,1,2,3])):
            k=r.random(); s=r.choice([.5,1,2.5]); a,b=x+r.choice([0,0,.5,1,r.uniform(-2,2)]),y+r.choice([0,0,r.uniform(-2,2)])
            if k<.3: add('circle',f'(center {p(a,b)}) (end {p(a+s,b)})',True)
            elif k<.55: add('rect',f'(start {p(a-s,b-s)}) (end {p(a+s,b+s)})'+(f' (radius {s/2:.3f})' if r.random()<.25 and not own else ''),True)
            elif k<.65: add('poly','(pts '+' '.join(f'(xy {p(a+s*math.cos(i*1.2566),b+s*r.uniform(.6,1.4)*math.sin(i*1.2566))})' for i in range(5))+')',True)
            elif k<.9: m=r.randint(2,6); ring([(a+s*math.cos(6.2832*i/m),b+s*math.sin(6.2832*i/m)) for i in range(m)],.35)
            else: add('line',f'(start {p(a,b)}) (end {p(a+s,b)})')
        if own:
            for _ in range(r.randint(0,2)): fp[0].append(f'(pad "1" smd {r.choice(["rect","oval","circle"])} (at {r.uniform(-4,4):.3f} {r.uniform(-4,4):.3f} {r.choice([fa,fa+45,fa+20])}) (size {r.choice([".5 .8","2 .4","1.5 1.5"])}) (layers "F.Cu") (uuid "{U("pad")}"))')
            out.append(f'(footprint "t:C" (layer "F.Cu") (uuid "{U("footprint")}") (at {p(fx,fy)} {fa}) (attr board_only exclude_from_pos_files exclude_from_bom allow_missing_courtyard)\n'+'\n'.join(fp[0])+')'); fp[0]=None
    if r.random()<.5: out.sort(key=lambda s:s.startswith('(foot'))
    return ids,out
def one(k):
    r=random.Random(S*100003+k); ids,out=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(out)+')'); open(d+'/x.kicad_pro','w').write('{}')
    q=subprocess.run([K,'pcb','drc','--severity-all','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,(q.stdout+q.stderr)[-300:],ids
    nm=lambda v:round(v*1e6)
    read=lambda f:collections.Counter((tuple(sorted(i['uuid'] for i in v['items'] if i['uuid'] in ids)),nm(v['pos']['x']),nm(v['pos']['y'])) for v in json.load(open(d+f))['violations'] if v['type']=='invalid_outline')
    want=read('/d.json')
    # KiCad walks open shapes by their address, so some of its answers change from run to run.
    for i in range(3):
        subprocess.run([K,'pcb','drc','--severity-all','--format','json','-o',d+f'/e{i}.json',d+'/x.kicad_pcb'],capture_output=True)
        if read(f'/e{i}.json')!=want: return k,'unsteady','',ids
    q=subprocess.run([P,d+'/x.kicad_pcb'],capture_output=True,text=True)
    got=collections.Counter((tuple(sorted(f[7:])),int(f[2]),int(f[3])) for f in (l.split() for l in q.stdout.splitlines()) if f and f[0]=='invalid_outline')
    return k,want,got,ids
if __name__=='__main__':
    c=collections.Counter(); shown=0
    with ThreadPoolExecutor(6) as ex:
        for k,want,got,ids in ex.map(one,range(N)):
            if want is None: print('board',k,'refused',got); c['refused']+=1; continue
            if want=='unsteady': c['boards KiCad changes its mind on']+=1; continue
            c['same boards' if want==got else 'boards that differ']+=1; c['same']+=sum((want&got).values())
            for side,left in(('kicad',want-got),('blood',got-want)):
                c['only '+side]+=sum(left.values())
                for v,m in left.items():
                    if shown<int(os.environ.get('SHOW',12)): shown+=1; print(f'{S}_{k} only {side} x{m}',[(ids.get(u,'?'),u[:8]) for u in v[0]],v[1:])
    print(N,'boards',dict(c)); sys.exit(c['boards that differ']>0)
