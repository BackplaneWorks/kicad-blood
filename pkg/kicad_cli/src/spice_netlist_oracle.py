"""spice_netlist_oracle.py OURS KICAD SHARD/OF: `sch export netlist` of copies of real projects by both programs: the file,
the exit code and what is printed on each stream.

ROOTS names a file that lists the root schematics, one to a line; DROP=1 leaves the model files out. FMT is another format than
spice, of which only the exit code and the streams are compared. Both programs must see the same libraries, as for
real_erc_oracle.py. KiCad's lines on replaced fonts carry the time of day and are left out."""
import hashlib,os,shutil,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
O,K,SH=sys.argv[1:4]; k,of=map(int,SH.split('/')); DROP=os.environ.get('DROP')
M={'.lib','.mod','.spice','.sub','.cir','.ibs','.sp','.inc'}
seen=set(); roots=[]
for r in Path(os.environ['ROOTS']).read_text().split('\n'):
    p=Path(r)
    if not r or not p.is_file() or p.stat().st_size>6e6: continue
    h=hashlib.sha1(p.read_bytes()).digest()
    if h not in seen: seen.add(h); roots.append(p)
def one(r):
    with tempfile.TemporaryDirectory() as t:
        t=Path(t); n=0
        for f in r.parent.rglob('*'):
            if len(f.relative_to(r.parent).parts)>3 or f.suffix not in M|{'.kicad_sch','.kicad_pro','.kicad_sym'} or not f.is_file(): continue
            if DROP and f.suffix in M: continue
            n+=1
            if n>300: break
            to=t/'p'/f.relative_to(r.parent); to.parent.mkdir(parents=True,exist_ok=True); shutil.copyfile(f,to)
        res=[]
        for n,e in (('k',K),('o',O)):
            out=t/'x.cir'; out.unlink(missing_ok=True)
            try: p=subprocess.run([e,'sch','export','netlist','--format',os.environ.get('FMT','spice'),'-o',str(out),str(t/'p'/r.name)],capture_output=True,text=True,errors='replace',timeout=60); log=(p.returncode,(p.stdout,'\n'.join(l for l in p.stderr.split('\n') if 'not found; substituting' not in l)))
            except subprocess.TimeoutExpired: log=('timeout','')
            res.append((out.read_text(errors='replace') if out.is_file() else None,log))
        return r,res
same=diff=logd=0
with ThreadPoolExecutor(2) as ex:
    for r,(a,b) in ex.map(one,roots[k::of]):
        if a[0]==b[0] or os.environ.get('FMT'): same+=1
        else:
            diff+=1; A=(a[0] or 'NONE').splitlines(); B=(b[0] or 'NONE').splitlines()
            print('DECK',r,[x for x in A if x not in B][:3],[x for x in B if x not in A][:3])
        if a[1]!=b[1]: logd+=1; print('LOG',r,'\n   K',repr(a[1])[:700],'\n   O',repr(b[1])[:700])
print(same,'same',diff,'differ',logd,'logs differ')
