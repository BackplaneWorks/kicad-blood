"""Random boards with every kind of item and every property in the file, for property_oracle.py."""
import json,random,uuid
class Gen:
    def __init__(s,r): s.r=r; s.ids={}; s.nums=[]; s.strs=[]
    def U(s,kind): u=str(uuid.UUID(int=s.r.getrandbits(128),version=4)); s.ids[u]=kind; return u
    def n(s,a,b,d=2):
        v=round(s.r.uniform(a,b),d); s.nums.append(v); return f'{v:g}'
    def c(s,*a): return s.r.choice(a)
    def o(s,p,t): return t() if s.r.random()<p else ''
    def yn(s): return s.c('yes','no')
    def st(s,*a): v=s.c(*a); s.strs.append(v); return v
    def cp(s): return s.o(.3,lambda:f'(custom_property "{s.c("k","Key","a b")}" "{s.c("v","w","1.5","")}")')
    def lock(s): return s.o(.3,lambda:'(locked yes)')
    def td(s): return s.o(.6,lambda:f'(teardrops (best_length_ratio {s.n(.1,1)}) (max_length {s.n(.5,2)}) (best_width_ratio {s.n(.5,1)}) (max_width {s.n(1,3)}) (curved_edges {s.yn()}) (filter_ratio {s.n(.5,1)}) (enabled {s.yn()}) (allow_two_segments {s.yn()}) (prefer_zone_connections {s.yn()}))')
    def two(s,name): return s.o(.6,lambda:f'({name} {s.o(.7,lambda:"(front "+s.c("yes","no","none")+")")} {s.o(.7,lambda:"(back "+s.c("yes","no","none")+")")})')
    def drills(s):
        t=''
        if s.r.random()<.5: t+=f'(backdrill (size {s.n(.5,1)}) (layers "{s.c("F.Cu","B.Cu")}" "{s.c("In1.Cu","In2.Cu")}"))'
        if s.r.random()<.3: t+=f'(tertiary_drill (size {s.n(.5,1)}) (layers "{s.c("F.Cu","B.Cu")}" "{s.c("In1.Cu","In2.Cu")}"))'
        for k in ('front','back'):
            if s.r.random()<.4: t+=f'({k}_post_machining {s.c("counterbore","countersink")} {s.o(.8,lambda:"(size "+s.n(1,2)+")")} {s.o(.6,lambda:"(depth "+s.n(.1,.5)+")")} {s.o(.6,lambda:"(angle "+str(s.c(60,82,90))+")")})'
        return t
    def eff(s,hide=''):
        f=f'(font {s.o(.15,lambda:chr(40)+"face "+chr(34)+"DejaVu Sans"+chr(34)+")")} (size {s.n(.6,2)} {s.n(.6,2)}) {s.o(.7,lambda:"(thickness "+s.n(.05,.3)+")")} {s.o(.3,lambda:"(bold yes)")} {s.o(.3,lambda:"(italic yes)")})'
        j=s.o(.6,lambda:f'(justify {s.c("","left","right")} {s.c("","top","bottom")} {s.c("","mirror")})')
        return f'(effects {f} {j if any(w in j for w in ("left","right","top","bottom","mirror")) else ""}{hide})'
    def stroke(s,z=False): return f'(stroke (width {s.c("0",s.n(.05,.4)) if z else s.n(.05,.4)}) (type {s.c("solid","dash","dot","dash_dot","dash_dot_dot","default")}))'
    def ends(s):
        t=''
        for k in ('start','end'):
            if s.r.random()<.5: t+=f'({k}_shape {s.c("arrow","circle","square","arrow_open","none")} {s.o(.6,lambda:"(length "+s.n(.5,2)+")")} {s.o(.6,lambda:"(width "+s.n(.5,2)+")")} {s.o(.4,lambda:"(stroke (width "+s.n(.05,.2)+") (type solid))")})'
        return t
    def ang(s): return s.c('0','90','180','270','45','30.5','-90','200')
    def xy(s,x,y): 
        a,b=round(x+s.r.uniform(-2,2),2),round(y+s.r.uniform(-2,2),2); s.nums+=[a,b]; return f'{a:g} {b:g}'
    def layer(s,cu=.5): return s.c('F.Cu','B.Cu','In1.Cu') if s.r.random()<cu else s.c('F.SilkS','B.SilkS','Dwgs.User','F.Mask','F.Fab')
    def track(s,x,y):
        a='(mid '+s.xy(x+2,y-3)+')' if s.r.random()<.4 else ''
        return f'({"arc" if a else "segment"} (start {s.xy(x,y)}) {a} (end {s.xy(x+5,y)}) (width {s.n(.1,.6)}) {s.lock()} (layer "{s.c("F.Cu","B.Cu","In1.Cu")}") {s.o(.5,lambda:"(solder_mask_margin "+s.n(0,.2)+")")} {s.net()} (uuid "{s.U("arc" if a else "track")}") {s.cp()})'
    def masked(s,x,y):
        return f'(segment (start {s.xy(x,y)}) (end {s.xy(x+5,y)}) (width {s.n(.1,.6)}) (layers "F.Cu" "F.Mask") {s.o(.5,lambda:"(solder_mask_margin "+s.n(0,.2)+")")} {s.net()} (uuid "{s.U("masked track")}"))'
    def net(s): return s.o(.8,lambda:f'(net "{s.c("N1","N2","SIG_P","SIG_N")}")')
    def via(s,x,y):
        ty,l=s.c(('','"F.Cu" "B.Cu"'),('','"F.Cu" "B.Cu"'),('blind','"F.Cu" "In1.Cu"'),('buried','"In1.Cu" "In2.Cu"'),('micro','"F.Cu" "In1.Cu"'),('micro','"B.Cu" "In2.Cu"'))
        ps=s.o(.3,lambda:f'(padstack (mode {"front_inner_back"}) (layer "Inner" (size {s.n(.5,1)})) (layer "B.Cu" (size {s.n(.5,1)})))')
        un=s.c('','','(remove_unused_layers yes) (keep_end_layers no)','(remove_unused_layers yes) (keep_end_layers yes)','(start_end_only yes)')
        return f'(via {ty} (at {s.xy(x,y)}) (size {s.n(.6,1.5)}) (drill {s.n(.2,.5)}) {s.drills()} (layers {l}) {un} {s.lock()} {s.o(.4,lambda:"(free yes)")} {s.two("tenting")} {s.o(.5,lambda:"(capping "+s.c("yes","no","none")+")")} {s.two("covering")} {s.two("plugging")} {s.o(.5,lambda:"(filling "+s.c("yes","no","none")+")")} {ps} {s.td()} {s.net()} (uuid "{s.U("via")}") {s.cp()})'
    def shape(s,x,y,p='gr'):
        k=s.c('line','rect','circle','arc','poly','curve','ellipse','ellipse_arc')
        P=lambda dx,dy:s.xy(x+dx,y+dy)
        body={'line':lambda:f'(start {P(0,0)}) (end {P(5,3)})','rect':lambda:f'(start {P(0,0)}) (end {s.c(P(5,5),P(-5,5))}) {s.o(.5,lambda:"(radius "+s.n(.1,.5)+")")}','circle':lambda:f'(center {P(0,0)}) (end {P(5,0)})','arc':lambda:f'(start {P(0,0)}) (mid {P(5,-5)}) (end {P(10,0)})','poly':lambda:f'(pts (xy {P(0,0)}) (xy {P(6,0)}) (xy {P(3,6)}))','curve':lambda:f'(pts (xy {P(0,0)}) (xy {P(2,5)}) (xy {P(4,-5)}) (xy {P(8,0)}))','ellipse':lambda:f'(center {P(0,0)}) (major_radius {s.n(3,5)}) (minor_radius {s.n(1,3)}) (rotation_angle {s.c(0,30,90,-45,200)})','ellipse_arc':lambda:f'(center {P(0,0)}) (major_radius {s.n(3,5)}) (minor_radius {s.n(1,3)}) (rotation_angle {s.c(0,30,90,-45,200)}) (start_angle {s.c(0,20,-30)}) (end_angle {s.c(100,200,300)})'}[k]()
        l=s.layer(); fill=f'(fill {s.c("yes","no","hatch","reverse_hatch","cross_hatch")})' if k in('rect','circle','poly','ellipse') else ''
        return f'({p}_{k} {body} {s.stroke(True)} {s.ends() if k in ("line","arc","curve","ellipse_arc") else ""} {fill} {s.lock()} (layer "{l}") {s.o(.4,lambda:"(solder_mask_margin "+s.n(0,.2)+")") if l in("F.Cu","B.Cu") else ""} {s.net() if p=="gr" and l.endswith("Cu") else ""} (uuid "{s.U(p+" "+k)}") {s.cp()})'
    def text(s,x,y,p='gr'):
        l=s.layer(.3); u='user ' if p=='fp' else ''
        return f'({p}_text {u}"{s.st("abc","12","Hi there")}" {s.lock()} (at {s.xy(x,y)} {s.ang()}) {s.o(.5,lambda:"(unlocked yes)") if p=="fp" else ""} (layer "{l}"{s.c(""," knockout")}) (uuid "{s.U(p+" text")}") {s.eff()} {s.cp()})'
    def box(s,x,y,p='gr'):
        return f'({p}_text_box "{s.st("abc","12","Hi there")}" {s.lock()} (start {s.xy(x,y)}) (end {s.xy(x+10,y+8)}) {s.o(.6,lambda:"(margins "+" ".join(s.n(.2,1) for _ in range(4))+")")} {s.o(.5,lambda:"(angle "+s.c("90","180","45")+")")} (layer "{s.layer(.4)}") (uuid "{s.U(p+" textbox")}") {s.eff()} (border {s.yn()}) {s.stroke()} (knockout {s.yn()}) {s.cp()})'
    def table(s,x,y):
        w=[s.n(5,9) for _ in range(2)]; h=[s.n(3,6) for _ in range(2)]
        cells=''.join(f'(table_cell "{s.st("abc","12","")}" (start {x+i*8} {y+j*5}) (end {x+i*8+8} {y+j*5+5}) (margins {s.n(.2,1)} {s.n(.2,1)} {s.n(.2,1)} {s.n(.2,1)}) (span 1 1) (layer "F.SilkS") (uuid "{s.U("cell")}") {s.eff()} {s.o(.3,lambda:"(knockout "+s.yn()+")")})' for j in range(2) for i in range(2))
        return f'(table (uuid "{s.U("table")}") {s.lock()} (layer "F.SilkS") (column_count 2) (border (external {s.yn()}) (header {s.yn()}) {s.stroke()}) (separators (rows {s.yn()}) (cols {s.yn()}) {s.stroke()}) (column_widths {" ".join(w)}) (row_heights {" ".join(h)}) (cells {cells}) {s.cp()})'
    def dim(s,x,y):
        k=s.c('aligned','orthogonal','leader','radial','center')
        fmt='' if k=='center' else f'(format (prefix "{s.st("","pre")}") (suffix "{s.st(""," s")}") (units {s.c(0,1,2,3)}) (units_format {s.c(0,1,2)}) (precision {s.c(0,1,2,3,4,5,6,7,8,9)}) {s.o(.4,lambda:"(override_value "+chr(34)+s.st("ovr","7")+chr(34)+")")} {s.o(.4,lambda:"(suppress_zeroes yes)")})'
        ex={'aligned':lambda:f'(height {s.n(1,4)})','orthogonal':lambda:f'(height {s.n(1,4)}) (orientation {s.c(0,1)})','radial':lambda:f'(leader_length {s.n(1,4)})'}.get(k,lambda:'')()
        sty=f'(style (thickness {s.n(.1,.3)}) (arrow_length {s.n(1,2)}) (text_position_mode {s.c(0,1,2)}) {s.c("(arrow_direction outward)","(arrow_direction inward)") if k in("aligned","orthogonal") else ""} {"(extension_height "+s.n(.3,.8)+")" if k in ("aligned","orthogonal") else ""} {"(text_frame "+str(s.c(0,1,2))+")" if k=="leader" else ""} (extension_offset {s.n(.1,.6)}) {s.o(.5,lambda:"(keep_text_aligned yes)")})'
        u=s.U('dim '+k); l=s.layer(.2)
        tx='' if k=='center' else f'(gr_text "x" (at {s.xy(x,y+3)} {s.ang()}) (layer "{l}") (uuid "{u}") {s.eff()})'
        return f'(dimension (type {k}) {s.lock()} (layer "{l}") (uuid "{u}") (pts (xy {s.xy(x,y)}) (xy {s.xy(x+10,y)})) {ex} {fmt} {sty} {tx} {s.cp()})'+s.held(k,u)
    def held(s,k,u):
        # Now and then a constraint sets the length.
        if k not in ('aligned','orthogonal','radial') or s.r.random()<.7: return ''
        a=s.c('start end','start end','end start','start start').split()
        return f'(constraint (type {s.c("fixed_length","fixed_length","fixed_length","fixed_radius")}) (uuid "{uuid.UUID(int=s.r.getrandbits(128),version=4)}") (members (member "{u}" {a[0]}) (member "{u}" {a[1]})) (value {s.st("10","7","0.3","12.7")}) {s.o(.3,lambda:"(driving no)")})'
    def target(s,x,y): return f'(target {s.c("x","plus")} (at {s.xy(x,y)}) (size {s.n(2,5)}) {s.o(.7,lambda:"(width "+s.n(.1,.3)+")")} (layer "{s.layer(0)}") (uuid "{s.U("target")}"))'
    def barcode(s,x,y):
        k=s.c('code39','code128','datamatrix','qr','microqr')
        return f'(barcode {s.lock()} (at {s.xy(x,y)} {s.ang()}) (layer "{s.layer(.2)}") (size {s.n(6,9)} {s.n(6,9)}) (text "{s.st("ABC","12")}") (text_height {s.n(.8,1.5)}) (type {k}) {"(ecc_level "+s.c(*("LMQH" if k=="qr" else "LM"))+")" if "qr" in k else ""} (hide {s.yn()}) (knockout {s.yn()}) {s.o(.6,lambda:"(margins "+s.n(.2,1)+" "+s.n(.2,1)+")")} (uuid "{s.U("barcode")}") {s.cp()})'
    def zone(s,x,y,fp=False):
        k=s.c('copper','copper','hatch','thieve','rule','rule','silk')
        l={'silk':'(layer "F.SilkS")'}.get(k) or s.c('(layer "F.Cu")','(layer "B.Cu")','(layers "F.Cu" "In1.Cu")','(layers "B.Cu" "In2.Cu")')
        ko=''
        if k=='rule':
            al=lambda:s.c('allowed','not_allowed'); 
            ko=f'(keepout (tracks {al()}) (vias {al()}) (pads {al()}) (copperpour {al()}) (footprints {al()}))'+s.o(.7,lambda:f'(placement (enabled {s.yn()}) ({s.c("sheetname","component_class","group")} "{s.st("/A/","CC","g1")}"))')
        mode={'hatch':'(mode hatch)','thieve':'(mode thieving)'}.get(k,'')
        ex=''
        if k=='hatch': ex=f'(hatch_thickness {s.n(.3,1)}) (hatch_gap {s.n(.5,1.5)}) (hatch_orientation {s.c(0,45,30.5)}) {s.o(.6,lambda:"(hatch_smoothing_level "+str(s.c(1,2,3))+") (hatch_smoothing_value "+s.n(.1,1)+")")} (hatch_border_algorithm hatch_thickness) (hatch_min_hole_area {s.n(.1,.9)})'
        if k=='thieve': ex=f'(thieving (type {s.c("dots","squares","hatch")}) (size {s.n(.5,1)}) (gap {s.n(.5,1)}) (width {s.n(.2,.5)}) (stagger {s.yn()}) (orientation {s.c(0,45,30.5)}))'
        im=s.c(0,1,2)
        P=[(x,y),(x+8,y),(x+8,y+8),(x,y+8)]
        return f'(zone {s.net() if k in("copper","hatch") else ""} {s.lock()} {l} (uuid "{s.U(("fp " if fp else "")+"zone "+k)}") {s.o(.6,lambda:"(name "+chr(34)+s.st("Z1","zone b")+chr(34)+")")} (hatch edge 0.5) {s.o(.5,lambda:"(priority "+str(s.c(1,2,7))+")")} (connect_pads {s.c("","yes","no","thru_hole_only")} {s.o(.8,lambda:"(clearance "+s.n(.1,.6)+")")}) (min_thickness {s.n(.1,.4)}) {ko} (fill {mode} {s.o(.8,lambda:"(thermal_gap "+s.n(.2,.6)+")")} {s.o(.8,lambda:"(thermal_bridge_width "+s.n(.4,.8)+")")} {s.o(.4,lambda:"(smoothing "+s.c("chamfer","fillet")+") (radius "+s.n(.1,.5)+")")} (island_removal_mode {im}) {"(island_area_min "+s.n(5,20)+")" if im==2 else ""} {ex}) (polygon (pts {" ".join("(xy "+s.xy(*p)+")" for p in P)})) {s.cp()})'
    def pad(s,i,x):
        t=s.c('thru_hole','thru_hole','smd','connect','np_thru_hole','non_component'); sh=s.c('circle','rect','oval','trapezoid','roundrect','roundrect','custom')
        dr=''
        if t in('thru_hole','np_thru_hole'): dr=s.c(f'(drill {s.n(.3,.8)})',f'(drill oval {s.n(.3,.6)} {s.n(.7,1)})',f'(drill {s.n(.3,.8)} (offset {s.n(0,.3)} {s.n(0,.3)}))')+(s.drills() if t=='thru_hole' else '')
        l={'smd':s.c('"F.Cu" "F.Mask" "F.Paste"','"B.Cu" "B.Mask"','"F.Paste"'),'connect':'"F.Cu" "F.Mask"','non_component':'"F.Cu"'}.get(t,s.c('"*.Cu" "*.Mask"','"*.Cu"'))
        cr=''
        if sh=='roundrect': cr=f'(roundrect_rratio {s.n(0,.5)})'+s.o(.5,lambda:f'(chamfer_ratio {s.n(.1,.4)}) (chamfer top_left bottom_right)')
        if sh=='trapezoid': cr=f'(rect_delta 0.2 0)'
        cu=f'(options (clearance outline) (anchor {s.c("rect","circle")})) (primitives (gr_circle (center 0 0) (end 0.8 0) (width 0.1) (fill yes)))' if sh=='custom' else ''
        ps=s.o(.2,lambda:f'(padstack (mode front_inner_back) (layer "Inner" (shape circle) (size 1 1)) (layer "B.Cu" (shape rect) (size 1 1)))') if t=='thru_hole' and sh!='custom' else ''
        un=s.c('','(remove_unused_layers no)','(remove_unused_layers yes) (keep_end_layers no) (zone_layer_connections)','(remove_unused_layers yes) (keep_end_layers yes) (zone_layer_connections)') if t=='thru_hole' else ''
        q=s.n(1,2)
        return f'(pad "{s.st("1","A1","")}" {t} {sh} (at {x} 0 {s.ang()}) (size {q} {q if sh=="circle" else s.n(1,2)}) {cr} {dr} {s.o(.4,lambda:"(property pad_prop_"+s.c("bga","fiducial_glob","fiducial_loc","testpoint","heatsink","castellated","mechanical","pressfit")+")")} {s.o(.4,lambda:"(sim_electrical_type "+s.c("source","sink")+")")} (layers {l}) {un} {s.net() if t!="np_thru_hole" else ""} {s.o(.5,lambda:"(pinfunction "+chr(34)+s.st("PA0","GND")+chr(34)+")")} {s.o(.6,lambda:"(pintype "+chr(34)+s.st("passive","power_in","input+no_connect","no_connect","tri_state","bidirectional")+chr(34)+")")} {s.o(.4,lambda:"(die_length "+s.n(.5,3)+")")} {s.o(.4,lambda:"(die_delay "+s.n(1,9)+")")} {s.o(.3,lambda:"(solder_mask_margin "+s.n(0,.2)+")")} {s.o(.3,lambda:"(solder_paste_margin "+s.n(0,.2)+")")} {s.o(.3,lambda:"(solder_paste_margin_ratio "+s.n(0,.2)+")")} {s.o(.3,lambda:"(clearance "+s.n(0,.5)+")")} {s.o(.4,lambda:"(zone_connect "+str(s.c(0,1,2,3))+")")} {s.o(.4,lambda:"(thermal_bridge_width "+s.n(.3,.8)+")")} {s.o(.4,lambda:"(thermal_bridge_angle "+s.c("45","90","30")+")")} {s.o(.4,lambda:"(thermal_gap "+s.n(.2,.6)+")")} {cu} {s.td()} {s.two("tenting") if t!="np_thru_hole" else ""} {ps} (uuid "{s.U("pad "+t+" "+sh)}") {s.cp()})'
    def fp(s,x,y):
        i=s.r.randint(1,99); b=s.c('F','F','B')
        s.strs+=[f'U{i}','lib:part_a']
        prop=lambda n,v,h:f'(property "{n}" "{v}" (at {s.n(-2,2)} {s.n(-3,3)} {s.ang()}) {s.o(.3,lambda:"(unlocked yes)")} (layer "{b}.{s.c("SilkS","Fab")}") {h} (uuid "{s.U("field "+n)}") {s.eff()})'
        at=s.r.sample(['smd','through_hole','board_only','exclude_from_pos_files','exclude_from_bom','exclude_from_sim','allow_missing_courtyard','dnp'],s.r.randint(0,4))
        if 'smd' in at and 'through_hole' in at: at.remove('smd')
        a=s.ang(); pos=s.xy(x,y)
        where=s.c(f'(at {pos} {a})',f'(transform (translate {pos}) (rotate {a}) (scale {s.c("1 1","1 1","2 2","1.5 0.5")}))')
        return f'(footprint "lib:part_a" {s.lock()} (layer "{b}.Cu") (uuid "{s.U("footprint")}") {where} {s.o(.6,lambda:"(descr "+chr(34)+s.st("some part","d")+chr(34)+")")} {s.o(.6,lambda:"(tags "+chr(34)+s.st("t1 t2","kw")+chr(34)+")")} {s.o(.4,lambda:"(height "+s.n(1,5)+")")} {prop("Reference",f"U{i}","")} {prop("Value",s.st("10k","VAL"),s.c("","(hide yes)"))} {prop("Extra",s.st("e1","10k"),s.c("","(hide yes)"))} {s.o(.4,lambda:"(component_classes (class "+chr(34)+s.st("CC","CD")+chr(34)+"))")} {s.o(.3,lambda:"(solder_mask_margin "+s.n(0,.2)+")")} {s.o(.3,lambda:"(solder_paste_margin "+s.n(0,.2)+")")} {s.o(.3,lambda:"(solder_paste_margin_ratio "+s.n(0,.2)+")")} {s.o(.3,lambda:"(clearance "+s.n(0,.5)+")")} {s.o(.5,lambda:"(zone_connect "+str(s.c(0,1,2,3))+")")} {"(attr "+" ".join(at)+")" if at else ""} {s.shape(0,0,"fp")} {s.text(0,2,"fp")} {s.o(.5,lambda:s.box(0,3,"fp"))} {s.pad(0,-3)} {s.pad(1,3)} {s.o(.3,lambda:s.zone(0,0,True))} {s.cp()})'

def build(g):
    # A rigid-flex build in bands across the board, now and then with a hole, a missing stack or no name.
    r=g.r; mm=1000000; stacks=[]; regions=[]
    for k in range(r.randint(1,3)):
        flex=r.random()<.5; cu=r.sample([0,4,6,2],r.randint(0,4)); mats=[r.choice([12500,35000,100000,1234567,62500,500]) for _ in range(r.randint(1,4))]
        name=r.choice(['Main','Tail','']); stacks.append({'id':f's{k}','name':name,'kind':'flex' if flex else 'rigid','copper_layers':cu,'materials':[{'id':f'm{k}{q}','thickness_nm':t} for q,t in enumerate(mats)]})
        g.strs+=[f'{name} (*',', '.join({0:'F.Cu',4:'In1.Cu',6:'In2.Cu',2:'B.Cu'}[c] for c in cu)]+[f'{name} ({sum(mats)*1e-6:.3f} mm)']*2
    x=r.randint(-5,25)
    for k in range(r.randint(1,4)):
        w=r.randint(8,60); name=r.choice(['Board','Arm','']); sid=r.choice([s['id'] for s in stacks]*3+['gone'])
        box=lambda a,b,c,d:[[a*mm,b*mm],[c*mm,b*mm],[c*mm,d*mm],[a*mm,d*mm]]
        regions.append({'id':f'r{k}','name':name,'stack_id':sid,'shape':{'outline':box(x,-20,x+w,90),'holes':[box(x+2,20,x+5,40)] if r.random()<.3 else []}})
        g.strs+=[f'{name or "r%d"%k} ({z})' for z in ('Flex','Rigid')]+[f'{name or "r%d"%k}*','Outside defined regions','Unassigned']
        x+=w-r.choice([0,0,3])
    return json.dumps({'format':'backplane-kicad-metadata','version':2,'extensions':{'root':{'board_structure':{'schema_version':1,'stacks':stacks,'regions':regions}}}})
HEAD='(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user "F.Silkscreen") (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (17 "Dwgs.User" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user)) (setup)\n'
# Property names of KiCad 10.99.0-bp.17.4 that an expression can spell, with the kind of value or the enumeration's words.
PROPERTIES={
    'Allow Teardrops To Span Two Tracks': 'bool',
    'Allowed Copper': 'string',
    'Angle': 'number',
    'Arc End Angle': 'number',
    'Arc Start Angle': 'number',
    'Arrow Direction': ('Inward', 'Outward'),
    'Arrow Length': 'size',
    'Auto Thickness': 'bool',
    'Automatically Update Net': 'bool',
    'Back Covering': ('From board stackup', 'Covered', 'Not covered'),
    'Back Plugging': ('From board stackup', 'Plugged', 'Not plugged'),
    'Back Tenting': ('From board stackup', 'Tented', 'Not tented'),
    'Backdrill Mode': ('No backdrill', 'Backdrill bottom', 'Backdrill top', 'Backdrill both'),
    'Barcode Type': ('CODE_39', 'CODE_128', 'DATA_MATRIX', 'QR_CODE', 'MICRO_QR_CODE'),
    'Best Length Ratio': 'number',
    'Best Width Ratio': 'number',
    'Bold': 'bool',
    'Border': 'bool',
    'Border Color': 'string',
    'Border Style': ('Solid', 'Dashed', 'Dotted', 'Dash-Dot', 'Dash-Dot-Dot', 'Default', ''),
    'Border Width': 'size',
    'Bottom Backdrill Size': 'size',
    'Bottom Counterbore Depth': 'size',
    'Bottom Countersink Angle': 'number',
    'Capping': ('From board stackup', 'Capped', 'Not capped'),
    'Cell Separators': 'bool',
    'Center X': 'size',
    'Center Y': 'size',
    'Clearance': 'size',
    'Clearance Override': 'size',
    'Color': 'string',
    'Column Width': 'size',
    'Component Class': 'string',
    'ComponentClass': 'string',
    'Copper Layers': ('All copper layers', 'Connected layers only', 'Front, back and connected layers', 'Start and end layers only'),
    'Corner Radius': 'size',
    'Corner Radius Ratio': 'number',
    'Corner Radius Size': 'size',
    'Crossbar Height': 'size',
    'Curved Teardrops': 'bool',
    'Diameter': 'size',
    'Do not Populate': 'bool',
    'Ellipse Rotation': 'number',
    'Enable': 'bool',
    'Enable Teardrops': 'bool',
    'End Length': 'size',
    'End Shape': ('None', 'Arrow', 'Circle', 'Square', 'Open Arrow'),
    'End Stroke Width': 'size',
    'End Width': 'size',
    'End X': 'size',
    'End Y': 'size',
    'Error Correction': ('L (Low)', 'M (Medium)', 'Q (Quartile)', 'H (High)'),
    'Exclude From Bill of Materials': 'bool',
    'Exclude From Position Files': 'bool',
    'Exclude From Simulation': 'bool',
    'Exempt From Courtyard Requirement': 'bool',
    'Extension Line Offset': 'size',
    'Extension Line Overshoot': 'size',
    'External Border': 'bool',
    'Fabrication Property': ('None', 'BGA pad', 'Fiducial, global to board', 'Fiducial, local to footprint', 'Test point pad', 'Heatsink pad', 'Castellated pad', 'Mechanical pad', 'Press-fit pad'),
    'Fill': ('None', 'Solid', 'Hatch', 'Reverse Hatch', 'Cross-hatch'),
    'Fill Color': 'string',
    'Fill Mode': ('Solid fill', 'Hatch pattern', 'Copper thieving'),
    'Filling': ('From board stackup', 'Filled', 'Not filled'),
    'Font': 'string',
    'Font Name': 'string',
    'Font Size': 'size',
    'Footprint Type': ('Through hole', 'SMD', 'Unspecified'),
    'Front Covering': ('From board stackup', 'Covered', 'Not covered'),
    'Front Plugging': ('From board stackup', 'Plugged', 'Not plugged'),
    'Front Tenting': ('From board stackup', 'Tented', 'Not tented'),
    'Hatch Gap': 'size',
    'Hatch Minimum Hole Ratio': 'number',
    'Hatch Orientation': 'number',
    'Hatch Width': 'size',
    'Header Border': 'bool',
    'Height': 'size',
    'Hole': 'size',
    'Hole Shape': ('Undefined', 'Round', 'Oblong'),
    'Hole Size X': 'size',
    'Hole Size Y': 'size',
    'Horizontal Justification': ('Left', 'Center', 'Right'),
    'Hyperlink': 'string',
    'Italic': 'bool',
    'Keep Aligned with Dimension': 'bool',
    'Keep Out Footprints': 'bool',
    'Keep Out Pads': 'bool',
    'Keep Out Tracks': 'bool',
    'Keep Out Vias': 'bool',
    'Keep Out Zone Fills': 'bool',
    'Keep Upright': 'bool',
    'Keywords': 'string',
    'Knockout': 'bool',
    'Layer': ('F.Cu', 'B.Cu', 'In1.Cu', 'In2.Cu', 'F.SilkS', 'F.Silkscreen', 'UNDEFINED', 'F.*', '*.Cu'),
    'Layer Bottom': ('F.Cu', 'B.Cu', 'In1.Cu', 'In2.Cu', 'F.SilkS', 'F.Silkscreen', 'UNDEFINED', 'F.*', '*.Cu'),
    'Layer Top': ('F.Cu', 'B.Cu', 'In1.Cu', 'In2.Cu', 'F.SilkS', 'F.Silkscreen', 'UNDEFINED', 'F.*', '*.Cu'),
    'Leader Length': 'size',
    'Library Description': 'string',
    'Library Link': 'string',
    'Line Color': 'string',
    'Line Style': ('Solid', 'Dashed', 'Dotted', 'Dash-Dot', 'Dash-Dot-Dot', 'Default', ''),
    'Line Thickness': 'size',
    'Line Width': 'size',
    'Locked': 'bool',
    'Major Radius': 'size',
    'Margin Bottom': 'size',
    'Margin Left': 'size',
    'Margin Right': 'size',
    'Margin Top': 'size',
    'Margin X': 'size',
    'Margin Y': 'size',
    'Max Length': 'size',
    'Max Width': 'size',
    'Max Width Ratio': 'number',
    'Minimum Island Area': 'number',
    'Minimum Width': 'size',
    'Minor Radius': 'size',
    'Mirrored': 'bool',
    'Name': 'string',
    'Net': 'number',
    'Net Class': 'string',
    'NetClass': 'string',
    'NetName': 'string',
    'Not in Schematic': 'bool',
    'Number Box': 'bool',
    'Orientation': 'number',
    'Origin X': 'size',
    'Override Text': 'string',
    'Pad Connections': ('Inherited', 'None', 'Thermal reliefs', 'Solid', 'Thermal reliefs for PTH'),
    'Pad Number': 'string',
    'Pad Shape': ('Circle', 'Rectangle', 'Oval', 'Trapezoid', 'Rounded rectangle', 'Chamfered rectangle', 'Custom'),
    'Pad To Die Delay': 'number',
    'Pad To Die Length': 'size',
    'Pad Type': ('Through-hole', 'SMD', 'Edge connector', 'NPTH, mechanical', 'Non-component'),
    'Parent': 'string',
    'Pin Name': 'string',
    'Pin Type': ('Passive', 'Power input', 'power_in', 'Input', 'Unconnected', 'Tri-state', 'tri_state', 'Bidirectional', 'passive', 'no_connect'),
    'Position X': 'size',
    'Position Y': 'size',
    'Precision': ('0', '0.0', '0.00', '0.000', '0.0000', '0.00000', '0.00 in / 0 mils / 0.0 mm', '0.000 / 0 / 0.00', '0.0000 / 0.0 / 0.000', '0.00000 / 0.00 / 0.0000'),
    'Prefer Zone Connections': 'bool',
    'Prefix': 'string',
    'Priority': 'number',
    'Radius': 'size',
    'Reference': 'string',
    'Region': 'string',
    'Regional Stack': 'string',
    'Remove Islands': ('Always', 'Never', 'Below area limit'),
    'Row Height': 'size',
    'Row Separators': 'bool',
    'Scale X': 'number',
    'Scale Y': 'number',
    'Separators Color': 'string',
    'Separators Style': ('Solid', 'Dashed', 'Dotted', 'Dash-Dot', 'Dash-Dot-Dot', 'Default', ''),
    'Separators Width': 'size',
    'Shape': ('Segment', 'Rectangle', 'Arc', 'Circle', 'Polygon', 'Bezier', 'Ellipse', 'Elliptical Arc'),
    'Show Text': 'bool',
    'Simulation Electrical Type': ('None', 'Source', 'Sink'),
    'Size': 'size',
    'Size X': 'size',
    'Size Y': 'size',
    'Smoothing Amount': 'number',
    'Smoothing Effort': 'number',
    'Soldermask': 'bool',
    'Soldermask Margin Override': 'size',
    'Solderpaste Margin Override': 'size',
    'Solderpaste Margin Ratio Override': 'number',
    'Source Name': 'string',
    'Source Type': ('Sheet Name', 'Component Class', 'Group', 'Design Block'),
    'Start Length': 'size',
    'Start Shape': ('None', 'Arrow', 'Circle', 'Square', 'Open Arrow'),
    'Start Stroke Width': 'size',
    'Start Width': 'size',
    'Start X': 'size',
    'Start Y': 'size',
    'Suffix': 'string',
    'Suppress Trailing Zeroes': 'bool',
    'Text': 'string',
    'Text Frame': ('None', 'Rectangle', 'Circle'),
    'Text Position': ('Outside', 'Inline', 'Manual'),
    'Text Size': 'size',
    'Thermal Relief Gap': 'size',
    'Thermal Relief Spoke Angle': 'number',
    'Thermal Relief Spoke Width': 'size',
    'Thermal Spoke Template': 'bool',
    'Thickness': 'size',
    'Thieving Element Size': 'size',
    'Thieving Gap': 'size',
    'Thieving Line Width': 'size',
    'Thieving Orientation': 'number',
    'Thieving Pattern': ('Dots', 'Squares', 'Hatch'),
    'Thieving Stagger': 'bool',
    'Top Backdrill Size': 'size',
    'Top Counterbore Depth': 'size',
    'Top Countersink Angle': 'number',
    'Type': ('Track', 'Via', 'Pad', 'Graphic', 'Text', 'Text Box', 'Table', 'Table Cell', 'Zone', 'Footprint', 'Dimension', 'Leader', 'Target', 'Barcode'),
    'Units': ('Inches', 'Mils', 'Millimeters', 'Automatic'),
    'Units Format': ('1234.0', '1234.0 mm', '1234.0 (mm)'),
    'Value': 'string',
    'Value Mode': ('Driven', 'Driving', 'Arbitrary'),
    'Vertical Justification': ('Top', 'Center', 'Bottom'),
    'Via Type': ('Through', 'Blind', 'Buried', 'Micro'),
    'Visible': 'bool',
    'Width': 'size',
    'Zone Connection Style': ('Inherited', 'None', 'Thermal reliefs', 'Solid', 'Thermal reliefs for PTH'),
}
