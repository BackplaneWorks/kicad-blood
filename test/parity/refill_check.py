"""refill_check.py KICAD_CLI OUR_CLI SCRATCH BOARD...: refill and save copies of boards with both, let KiCad check both, compare the copper."""
import os,re,sys,json,shutil,subprocess,collections
KC,OURS,S,*BO=sys.argv[1:]
def area(f):
    A=collections.defaultdict(float); N=collections.Counter(); C={}
    for z in re.split(r'\n\t(?=\()',open(f).read()):
        if not z.startswith('(zone'): continue
        u=re.search(r'uuid "([^"]+)',z)[1]
        for l,p in re.findall(r'\(filled_polygon\s+\(layer "([^"]+)"\)(.*?\)\s*\)\s*\))',z,re.S):
            q=[(round(float(a)*1e6),round(float(b)*1e6)) for a,b in re.findall(r'\(xy (\S+) ([^\s)]+)\)',p)]
            A[u,l]+=abs(sum(a[0]*b[1]-b[0]*a[1] for a,b in zip(q,q[1:]+q[:1])))/2e12; N[u,l]+=1; C.setdefault((u,l),set()).update(q)
    return A,N,C
def one(p):
    p=os.path.splitext(p)[0]; n=os.path.basename(p); R={}
    for t,x in(('KC',KC),('cur',OURS)):
        d=f'{S}/{t}_{n}'; os.makedirs(d,exist_ok=True)
        for e in('.kicad_pcb','.kicad_pro','.kicad_dru'):
            if os.path.exists(p+e): shutil.copy(p+e,d)
        g=f'{d}/{n}.kicad_pcb'
        subprocess.run([x,'pcb','drc','--refill-zones','--save-board','-o',d+'/a.rpt',g],capture_output=True)
        subprocess.run([KC,'pcb','drc','--format','json','--severity-all','--all-track-errors','-o',d+'/k.json',g],capture_output=True)
        j=json.load(open(d+'/k.json')); R[t]=(collections.Counter(v['type'] for v in j['violations']+j['unconnected_items']),area(g))
    a,b=R['KC'],R['cur']; keys=set(a[1][0])|set(b[1][0]); w=max(((abs(a[1][0][k]-b[1][0][k]),a[1][0][k])+k for k in keys),default=None)
    return f"{n}: KiCad DRC after each refill same={a[0]==b[0]} {sum(a[0].values())}/{sum(b[0].values())} {dict((b[0]-a[0]))}; fills {len(keys)}, same corners {sum(a[1][2].get(k)==b[1][2].get(k) for k in keys)}, same piece count {sum(a[1][1][k]==b[1][1][k] for k in keys)}, total mm2 {sum(a[1][0].values()):.4f}/{sum(b[1][0].values()):.4f}, worst mm2 {w}"
for p in BO: print(one(p),flush=True)
