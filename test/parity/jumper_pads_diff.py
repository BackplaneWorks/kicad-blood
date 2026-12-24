"""Pads a footprint connects itself (jumper groups, equal pad numbers): our DRC against KiCad's.

  jumper_pads_diff.py KICAD_CLI BLOOD_CLI jumpers.kicad_pcb N SEED

Makes N variants of KiCad's qa/data/eeschema/netlists/jumpers board with other jumper settings, pad numbers and
nets and with tracks removed, and compares each finding's type and items. BP_TMP is where the copies go."""
import json,os,random,re,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
from collections import Counter
K,cli,board,n,seed=*sys.argv[1:4],int(sys.argv[4]),int(sys.argv[5]); src=open(board).read()
D=tempfile.mkdtemp(prefix='jumpers-',dir=os.environ.get('BP_TMP'))
def blocks(t,tag): 
    out=[]
    for m in re.finditer(r'\n\t\(%s\n'%tag,t):
        e=t.index('\n\t)',m.end())+3; out.append((m.start(),e))
    return out
def make(r):
    t=src
    for a,z in reversed(blocks(t,'footprint')):
        f=t[a:z]
        nums=re.findall(r'\(pad "([^"]*)"',f)
        if r.random()<.5: f=re.sub(r'(duplicate_pad_numbers_are_jumpers) \w+',lambda m:m[1]+' '+r.choice(['yes','no']),f)
        if r.random()<.5:
            f=re.sub(r'\n\t\t\(jumper_pad_groups.*?\n\t\t\)','',f,flags=re.S)
            if nums and r.random()<.8:
                g=''.join('\n\t\t\t(%s)'%' '.join('"%s"'%x for x in r.choices(nums+['','9'],k=r.randint(1,3))) for _ in range(r.randint(1,3)))
                f=re.sub(r'(\(duplicate_pad_numbers_are_jumpers \w+\))',lambda m:m[1]+'\n\t\t(jumper_pad_groups'+g+'\n\t\t)',f)
        if r.random()<.3: f=re.sub(r'\(pad "([^"]*)"',lambda m:'(pad "%s"'%(r.choice(nums+['']) if r.random()<.4 else m[1]),f)
        t=t[:a]+f+t[z:]
    nets=sorted(set(re.findall(r'\(net "([^"]*)"\)',t)))
    for a,z in reversed(blocks(t,'segment')):
        q=r.random()
        if q<.15: t=t[:a]+t[z:]
        elif q<.35: t=t[:a]+re.sub(r'\(net "[^"]*"\)','(net "%s")'%r.choice(nets+['']),t[a:z])+t[z:]
    return t
def run(i):
    b=f'{D}/{seed}_{i}.kicad_pcb'; open(b,'w').write(make(random.Random(seed*1000+i)))
    pro=board[:-3]+'pro'
    if os.path.exists(pro): open(b[:-3]+'pro','w').write(open(pro).read())
    res=[]
    for c,o in((K,'k'),(cli,'b')):
        j=b[:-9]+o+'.json'; p=subprocess.run([c,'pcb','drc','--format','json','--severity-all','-o',j,b],capture_output=True,text=True)
        if not os.path.exists(j): return i,o+' failed '+p.stderr[-200:],0
        d=json.load(open(j)); res.append(Counter((v['type'],tuple(sorted((x['uuid'],x['description']) for x in v['items']))) for v in d['violations']+d['unconnected_items']))
    k,o=res; return i,[('missed',list((k-o).elements())[:3]),('extra',list((o-k).elements())[:3])] if k!=o else None,sum(x[0]=='unconnected_items' for x in k.elements())
with ThreadPoolExecutor(3) as ex: R=list(ex.map(run,range(n)))
bad=[r for r in R if r[1]]
for b in bad[:5]: print(b)
print(n,'boards',len(bad),'differ; unconnected in KiCad',sum(r[2] for r in R))
sys.exit(bool(bad))
