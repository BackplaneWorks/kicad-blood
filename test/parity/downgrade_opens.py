"""Projects written by ours for KiCad 10.0, opened and saved again by a regular KiCad 10.0: every item must still be there.

    python3 downgrade_opens.py BLOOD_KICAD_CLI KICAD10_CLI WORKDIR PROJECT.kicad_pro..."""
from collections import Counter
import sys,subprocess,pathlib,re,json,shutil,os,concurrent.futures as cf
O,K,W=str(pathlib.Path(sys.argv[1]).resolve()),sys.argv[2],pathlib.Path(sys.argv[3]).resolve(); W.mkdir(parents=True,exist_ok=True)
env=dict(os.environ,KICAD_CONFIG_HOME=str(W/'config'),LC_ALL='C.UTF-8',HOME=str(W/'home')); (W/'config').mkdir(exist_ok=True); (W/'home').mkdir(exist_ok=True)
def run(*a): return subprocess.run(a,capture_output=True,text=True,timeout=200,env=env)
ids=lambda t:set(re.findall(r'\((?:uuid|tstamp) "?([0-9a-f-]{36})"?\)',t))
KINDS='footprint segment arc via zone pad property image group dimension table symbol wire bus label global_label hierarchical_label junction no_connect sheet pin text text_box rule_area netclass_flag bus_entry fp_line fp_text fp_arc fp_circle fp_poly fp_rect gr_line gr_text gr_arc gr_circle gr_poly gr_rect gr_curve barcode constraint point generated target polyline model'.split()
def kinds(t): c=Counter(re.findall(r'\n\s*\((\w+)',t)); return {k:c[k] for k in KINDS if c[k]}
def less(a,b): return {k:(n,b.get(k,0)) for k,n in a.items() if b.get(k,0)<n}
def one(pro):
    d=W/pro.stem; n=0
    while d.exists(): n+=1; d=W/f'{pro.stem}.{n}'
    rep=W/(d.name+'.json')
    r=run(O,'project','downgrade','--target','10.0','--force','--report-json',str(rep),'-o',str(d),str(pro))
    if r.returncode or not d.exists(): return 'no export',f'exit {r.returncode} {(r.stderr+r.stdout).strip()[-160:]}'
    told=json.loads(rep.read_text()) if rep.exists() else {}
    note=[]
    for f in sorted([*d.rglob('*.kicad_pcb'),*d.rglob('*.kicad_sch')]):
        src=pro.parent/f.relative_to(d); a=f.read_text(errors='replace'); s=src.read_text(errors='replace') if src.exists() else ''
        cut=less(kinds(s),kinds(a))
        r=run(K,'pcb' if f.suffix=='.kicad_pcb' else 'sch','upgrade','--force',str(f))
        b=f.read_text(errors='replace')
        if r.returncode or '(generator_version "10.0")' not in b: note.append(f'{f.name}: KiCad 10 exit {r.returncode} {(r.stderr+r.stdout).strip()[-120:]}'); continue
        lost=ids(a)-ids(b); fewer=less(kinds(a),kinds(b))
        if fewer: note.append(f'{f.name}: KiCad 10 keeps fewer {fewer}')
        if lost: note.append(f'{f.name}: KiCad 10 drops {len(lost)} of {len(ids(a))}')
        if cut: note.append(f'{f.name}: export has fewer {cut}')
    return ('same' if not note else 'NOTE'),'; '.join(note)+(' | report: '+'; '.join(e['category']+' '+e['feature']+' '+str(e['count']) for e in told.get('entries',[]) if e['category']!='keep')[:300] if note else '')
c=Counter()
with cf.ThreadPoolExecutor(6) as ex:
    P=[pathlib.Path(p).resolve() for p in sys.argv[4:]]
    for p,(s,t) in zip(P,ex.map(one,P)):
        c[s]+=1
        if s!='same': print(s,p.stem,t[:700],flush=True)
print(dict(c))
