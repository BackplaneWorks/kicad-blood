"""Compares item properties in custom rules with KiCad.
property_oracle.py KICAD_CLI PROBE BOARDS SEED [names]. PROBE is drc_probe.check. Writes boards with random items of every kind and assertion rules on their properties to a temporary directory; DUMP=dir keeps them. Boards with 199 reports reached KiCad's limit and are left out."""
import collections,json,os,random,re,shutil,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from property_boards import Gen,PROPERTIES,HEAD,build
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ONLY=sys.argv[5].split(',') if len(sys.argv)>5 else None
ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
def rule(r,g,name,kind):
    f='A.'+name.replace(' ',r.choice('_ ') if False else '_')
    if kind=='bool': return f'{f} {r.choice(["==","!="])} {r.choice("01")}*1'
    if kind=='size':
        if r.random()<.1: return f'{f} {r.choice(["==","!="])} null'
        v=r.choice(g.nums+[0,0.1,0.5,1]); o=r.choice(['==','==','>','>=','<','!='])
        return f'{f} {o} {r.choice([v,v,v,round(v/2,4),-v])}mm'
    if kind=='number':
        if r.random()<.1: return f'{f} == null'
        return f'{f} {r.choice(["==",">",">=","<"])} {r.choice(g.nums+[0,1,2,7,45,90,180,270,-90,30.5,600,820,900,30,300,1000])}*1'
    v=r.choice(list(kind)+g.strs) if isinstance(kind,tuple) else r.choice(g.strs+['','*','?*'])
    if r.random()<.1: v=v[:2]+'*'
    return f"{f} {r.choice(['==','==','!='])} '{v}'"
def one(k):
    r=random.Random(S*100000+k); g=Gen(r); body=[]
    makers=[g.track,g.via,g.shape,g.text,g.box,g.table,g.dim,g.target,g.barcode,g.zone,g.fp,g.masked]
    for i in range(r.randint(2,4)): body.append(r.choice(makers)(20+i*40,30))
    flex=build(g) if r.random()<.4 or ONLY and set(ONLY)&{'Region','Regional Stack','Allowed Copper'} else ''
    names=ONLY or list(PROPERTIES); rules=[]
    for q in range(40):
        n=r.choice(names); rules.append((n,rule(r,g,n,PROPERTIES[n])))
    d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True)
    open(d+'/x.kicad_pcb','w').write(HEAD+'\n'.join(body)+')'); open(d+'/x.kicad_pro','w').write('{}')
    if flex: open(d+'/x.kicad_pcb.backplane.json','w').write(flex)
    open(d+'/x.kicad_dru','w').write('(version 1)\n'+''.join(f'(rule r{q} (constraint assertion "!({t})"))\n' for q,(n,t) in enumerate(rules)))
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,'unread',p.stdout+p.stderr,[],rules,g
    v=[x for x in json.load(open(d+'/d.json'))['violations'] if x['type']=='assertion_failure']
    if len(v)>=199: return k,'full','',[],rules,g
    a=collections.Counter((x['items'][0]['uuid'],int(re.search(r"r(\d+)",x['description'])[1])) for x in v if x['items'][0]['uuid'] in g.ids)
    o=subprocess.run([P,d+'/x.kicad_pcb','rules'],capture_output=True,text=True).stdout
    b=collections.Counter((l.split()[-2],int(l.split()[-1][1:])) for l in o.split('\n') if l.startswith('assertion_failure') and l.split()[-2] in g.ids)
    return k,'',[('missing',)+x for x in a-b]+[('extra',)+x for x in b-a],a,rules,g
if __name__=='__main__':
    kinds=collections.defaultdict(list); state=collections.Counter(); hit=collections.Counter(); bad=0
    with ThreadPoolExecutor(min(20,os.cpu_count())) as ex:
        for k,s,diff,a,rules,g in ex.map(one,range(N)):
            state[s]+=1
            if s=='unread' and state[s]<4: print(k,diff[:300])
            if s: continue
            bad+=bool(diff)
            for u,q in a: hit[rules[q][0]]+=1
            for w,u,q in diff: kinds[(rules[q][0],g.ids[u].split(' /')[0],w)].append((k,rules[q][1]))
    for x,l in sorted(kinds.items()): print(*x,len(l),*l[0])
    print(N,'boards',sum(hit.values()),'findings on',len(hit),'properties;',bad,'boards differ;',dict(state)); print('never seen:',[n for n in (ONLY or PROPERTIES) if not hit[n]])
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT,ignore_errors=True)
