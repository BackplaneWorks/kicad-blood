"""Makes a folder with a font collection, a font of pictures alone and two broken files, out of Lato.

    font_folder.py FOLDER [FSTYPE|bare]

FSTYPE 4 makes the collection one that may not be put into a PDF, as that of macOS is; bare makes one without hinting programs.
"""
import sys
from fontTools.ttLib import TTFont, TTCollection
L='/usr/share/fonts/truetype/lato/Lato-'; out=sys.argv[1]
c=TTCollection(); c.fonts=[]
for f,fam,sub,tf,ts in(('Regular','Avenir','Regular',None,None),('Bold','Avenir','Bold',None,None),('Black','Avenir Black','Regular','Avenir','Black')):
    t=TTFont(L+f+'.ttf'); n=t['name']; n.names=[x for x in n.names if x.nameID not in(1,2,4,6,16,17)]
    for i,s in((1,fam),(2,sub),(4,'Avenir '+f),(6,'Avenir-'+f),(16,tf),(17,ts)):
        if s: n.setName(s,i,3,1,0x409); n.setName(s,i,1,0,0)
    if sys.argv[2:]==['bare']:
        for x in('fpgm','prep','cvt '): del t[x]
    elif len(sys.argv)>2: t['OS/2'].fsType=int(sys.argv[2])
    c.fonts.append(t)
c.save(out+'/Avenir.ttc')
d=bytearray(open(L+'Italic.ttf','rb').read())
for i in range(int.from_bytes(d[4:6],'big')):
    r=12+16*i
    if d[r:r+4]==b'head': d[r:r+4]=b'bhed'
open(out+'/NISC18030.ttf','wb').write(d)
open(out+'/short.ttc','wb').write(b'ttcf\0\1\0\0\xff\xff\xff\xff\0\0')
open(out+'/cut.ttf','wb').write(open(L+'Regular.ttf','rb').read()[:300])
