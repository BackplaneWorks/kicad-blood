#!/usr/bin/env python3
"""Compares KiCad's findings on round copper, silk and mask lying in or near rectangles, ovals and rounded pads.
disc_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check."""
import os,sys,subprocess,json,tempfile,random,re
K,W,N,S=sys.argv[1],os.path.abspath(sys.argv[2]),int(sys.argv[3]),int(sys.argv[4]); ROOT=tempfile.mkdtemp()
from concurrent.futures import ThreadPoolExecutor
def go(k):
    r=random.Random(k); n=lambda a,b:round(r.uniform(a,b),3); out=[]; ids={}; c=[0]
    def U(s): c[0]+=1; u='%08x-0000-4000-8000-%012x'%(r.getrandbits(32),c[0]); ids[u]=s; return '(uuid "%s")'%u
    for q in range(30):
        x,y=6*(q%6),6*(q//6); layer=r.choice(['F.Cu','F.Cu','F.SilkS','F.Mask'])
        cu='"F.Cu" "F.Mask"' if layer!='F.SilkS' else '"F.Cu" "F.SilkS"'
        form=r.choice(['rect','rect','roundrect','oval','circle'])
        big=r.choice(['pad','pad','pad','rect'])
        if big=='pad': out.append('(footprint "l:p" (layer "F.Cu") %s (at %s %s) (attr smd) (pad "1" smd %s (at 0 0 %s) (size %s %s) %s (layers %s) (net "A") %s))'%(U('fp'),x,y,form,r.choice([0,90,30]),n(1.5,4),n(1.5,4),'(roundrect_rratio 0.2)' if form=='roundrect' else '',cu,U('pad '+form)))
        else: out.append('(gr_rect (start %s %s) (end %s %s) (stroke (width %s) (type solid)) (fill yes) (layer "%s") %s %s)'%(x-1.5,y-1.5,x+1.5,y+1.4,r.choice([0,.1]),layer,'(net "A")' if layer=='F.Cu' else '',U('rect '+layer)))
        a,b=x+n(-1.2,1.2),y+n(-1.2,1.2); t=r.choice(['via','via','circle','pad','npth'])
        if t=='via': out.append('(via (at %s %s) (size %s) (drill .2) (layers "F.Cu" "B.Cu") (net "%s") %s)'%(a,b,n(.3,.8),r.choice('ABB'),U('via')))
        if t=='circle': out.append('(gr_circle (center %s %s) (end %s %s) (stroke (width %s) (type solid)) (fill %s) (layer "%s") %s %s)'%(a,b,a+n(.1,.4),b,r.choice([0,.1]),r.choice(['yes','no']),layer,'(net "B")' if layer=='F.Cu' else '',U('circle '+layer)))
        if t in('pad','npth'): out.append('(footprint "l:q" (layer "F.Cu") %s (at %s %s) (attr smd) (pad "%s" %s circle (at 0 0) (size .5 .5) (drill .3) (layers "*.Cu" "*.Mask") %s %s))'%(U('fp'),a,b,'1' if t=='pad' else '','thru_hole' if t=='pad' else 'np_thru_hole','(net "B")' if t=='pad' else '',U(t)))
    out.append('(gr_rect (start -5 -5) (end 40 40) (stroke (width .05) (type solid)) (fill no) (layer "Edge.Cuts") %s)'%U('edge'))
    d=tempfile.mkdtemp(dir=ROOT); open(d+'/x.kicad_pcb','w').write('(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0) (solder_mask_min_width %s))\n'%r.choice([0,.1])+'\n'.join(out)+')')
    open(d+'/x.kicad_pro','w').write(json.dumps({'board':{'design_settings':{'rules':{'min_clearance':.2,'min_hole_clearance':r.choice([0,.2]),'min_silk_clearance':r.choice([0,.1])},'meta':{'version':2}}}}))
    if k%3==0: open(d+'/x.kicad_dru','w').write('(version 1)(rule p (constraint physical_clearance (min 0.15mm)))(rule q (constraint physical_hole_clearance (min 0.15mm)))')
    subprocess.run([K,'pcb','drc','--severity-all','--all-track-errors','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True)
    A=set();B=set(); T=('clearance','shorting_items','hole_clearance','solder_mask_bridge','silk_overlap','silk_over_copper')
    for v in json.load(open(d+'/d.json'))['violations']:
        if v['type'] in T:
            q=v.get('pos') or v['items'][0]['pos']; m=re.search(r'actual (-?[\d.]+) mm',v['description']); A.add((v['type'],tuple(sorted(i['uuid'] for i in v['items'])),round(q['x']*1e6),round(q['y']*1e6),m and v['type'] in T[:3] and round(float(m[1])*1e3)))
    for l in subprocess.run([W,d+'/x.kicad_pcb'],capture_output=True,text=True).stdout.split('\n'):
        q=l.split(' ')
        if q[0] in T: B.add((q[0],tuple(sorted(q[7:9])),int(q[2]),int(q[3]),q[0] in T[:3] and int(q[5])>=0 and round(int(q[5])/1e6*1e3)))
    f=lambda S:[(z[0],[ids[u] for u in z[1]],z[2:]) for z in S if z[4] is None or True]
    ka={z[:4] for z in A}; kb={z[:4] for z in B}
    return k,d,f([z for z in A if z[:4] not in kb]),f([z for z in B if z[:4] not in ka]),len(ka&kb)
tot=bad=0
with ThreadPoolExecutor(6) as ex:
    for k,d,m,o,s in ex.map(go,range(S,S+N)):
        tot+=s
        if m or o: bad+=1; print(k,d,'KICAD',m[:3],'OURS',o[:3])
print(N,'boards',tot,'findings the same;',bad,'boards differ')
