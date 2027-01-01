"""Outlines the greeting on a festive What's new card in each language:
crates/app/assets/whatsnew/<card>-greeting.txt (language|width|height|path).
Only outlines go into the app, no font. Needs `usvg` (from resvg), `fc-scan`, Noto
Serif Devanagari Bold, Noto Sans CJK Medium (New Year's Chinese) and Great Vibes (SIL Open Font License; google/fonts,
ofl/greatvibes/GreatVibes-Regular.ttf).

    python3 scripts/festive-cards/greeting.py christmas|newyear GreatVibes-Regular.ttf
"""

import os
import pathlib
import re
import subprocess
import sys

ROOT=pathlib.Path(__file__).resolve().parents[2]/'crates/app/assets'
CARD,FONT,I18N=sys.argv[1],sys.argv[2],str(ROOT/'fonts/i18n')
HINDI='/usr/share/fonts/noto/NotoSerifDevanagari-Bold.ttf'
TEXTS={
    'christmas':{'en':'Merry Christmas','de':'Frohe Weihnachten','es':'Feliz Navidad','fr':'Joyeux Noël','pt-BR':'Feliz Natal','sv':'God jul','ru':'С Рождеством!','hi':'क्रिसमस की शुभकामनाएँ','ja':'メリークリスマス','zh-Hans':'圣诞开心'},
    # (`year` is the line under the greeting.)
    'newyear':{'en':'Happy New Year','de':'Frohes neues Jahr','es':'Feliz Año Nuevo','fr':'Bonne année','pt-BR':'Feliz Ano Novo','sv':'Gott nytt år','ru':'С Новым годом!','hi':'नए साल की शुभकामनाएँ','year':'2027','ja':'あけましておめでとう','zh-Hans':'新年快乐'},
}[CARD]
OURS={'ja':I18N+'/japanese-Medium.ttf','zh-Hans':I18N+'/chinese-Medium.ttf'}
T=[(l,t,HINDI if l=='hi' else FONT) for l,t in TEXTS.items() if l not in OURS]
CJK=[(l,TEXTS[l],f) for l,f in OURS.items()]
if CARD=='newyear': # 乐 isn't in our cut-down font
    T.append(('zh-Hans',CJK.pop()[1],'/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc'))
import struct
def glyphs(path,text):
    # Our cut-down fonts have no names, so their outlines are read by hand.
    d=open(path,'rb').read(); u=lambda f,o:struct.unpack_from('>'+f,d,o)
    tb={d[12+16*i:16+16*i]:u('II',20+16*i) for i in range(u('H',4)[0])}
    head,loca,glyf,hhea,hmtx,cm=(tb[k][0] for k in (b'head',b'loca',b'glyf',b'hhea',b'hmtx',b'cmap'))
    upm=u('H',head+18)[0]; long=u('h',head+50)[0]; nh=u('H',hhea+34)[0]
    def gid(c):
        for k in range(u('H',cm+2)[0]):
            so=cm+u('I',cm+8+8*k)[0]
            if u('H',so)[0]==12:
                for g in range(u('I',so+12)[0]):
                    a,b,s=u('III',so+16+12*g)
                    if a<=c<=b: return s+c-a
            if u('H',so)[0]==4:
                n=u('H',so+6)[0]//2
                for j in range(n):
                    e=u('H',so+14+2*j)[0]; st=u('H',so+16+2*n+2*j)[0]
                    if st<=c<=e:
                        dl=u('H',so+16+4*n+2*j)[0]; ro=u('H',so+16+6*n+2*j)[0]
                        if ro==0: return (c+dl)&0xffff
                        g=u('H',so+16+6*n+2*j+ro+2*(c-st))[0]; return (g+dl)&0xffff if g else 0
        raise SystemExit(f'no glyph {chr(c)}')
    pen=0; out=''
    for ch in text:
        g=gid(ord(ch)); assert g; a,b=(u('II',loca+4*g) if long else tuple(2*x for x in u('HH',loca+2*g)))
        adv=u('H',hmtx+4*min(g,nh-1))[0]
        if b>a:
            o=glyf+a; nc=u('h',o)[0]; assert nc>=0,'composite'
            ends=u(f'{nc}H',o+10); q=o+10+2*nc; q+=2+u('H',q)[0]; n=ends[-1]+1; fl=[]
            while len(fl)<n:
                f=d[q]; q+=1; fl.append(f)
                if f&8: fl+= [f]*d[q]; q+=1
            co=[]
            for sh,sm in ((2,16),(4,32)):
                v=0; r=[]
                for f in fl:
                    if f&sh: v+= d[q] if f&sm else -d[q]; q+=1
                    elif not f&sm: v+=u('h',q)[0]; q+=2
                    r.append(v)
                co.append(r)
            i0=0
            for e in ends:
                P=[(co[0][i]+pen,-co[1][i],fl[i]&1) for i in range(i0,e+1)]; i0=e+1
                k=next((i for i,p in enumerate(P) if p[2]),None); assert k is not None; P=P[k:]+P[:k]+[P[k]]
                t=lambda p:f'{p[0]*100/upm:.2f} {p[1]*100/upm:.2f}'
                out+=f'M {t(P[0])} '; c=None
                for p in P[1:]:
                    if p[2]: out+=(f'Q {t(c)} {t(p)} ' if c else f'L {t(p)} '); c=None
                    else:
                        if c: m=((c[0]+p[0])/2,(c[1]+p[1])/2); out+=f'Q {t(c)} {t(m)} '
                        c=p
                out+='Z '
        pen+=adv+upm*.03
    return out
out=[]
for lang,text,font in T:
    open('/dev/shm/t.svg','w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 300"><text x="100" y="180" font-size="100">{text}</text></svg>')
    fam=subprocess.run(['fc-scan','--format','%{family[0]}',font],capture_output=True,text=True).stdout.split(',')[0]
    fam='Noto Sans CJK SC" font-weight="500' if 'CJK' in font else fam
    s=open('/dev/shm/t.svg').read().replace('<text ',f'<text font-family="{fam}" '); open('/dev/shm/t.svg','w').write(s)
    r=subprocess.run(['usvg','--skip-system-fonts','--use-font-file',font,'--coordinates-precision','2','--resources-dir','/dev/shm','/dev/shm/t.svg','/dev/shm/o.svg'],capture_output=True,text=True)
    o=open('/dev/shm/o.svg').read() if os.path.exists('/dev/shm/o.svg') else ''
    ds=re.findall(r'<path[^>]*?\bd="([^"]+)"',o); tr=re.findall(r'transform="([^"]+)"',o)
    print(lang,fam,'paths',len(ds),'transforms',tr[:2],r.stderr[:200]); out.append((lang,' '.join(ds)))
    if os.path.exists('/dev/shm/o.svg'): os.remove('/dev/shm/o.svg')
os.remove('/dev/shm/t.svg')
out+=[(l,glyphs(p,t)) for l,t,p in CJK]
lines=[]
for lang,d in out:
    # to one box: 0,0 at its top left, one decimal at a size of 100
    tok=re.findall(r'[A-Za-z]|-?\d*\.?\d+(?:e-?\d+)?',d); xs=[];ys=[];n=0
    assert set(t for t in tok if t.isalpha())<=set('MLQCZ'),set(t for t in tok if t.isalpha())
    for t in tok:
        if t.isalpha(): n=0
        else: (xs if n%2==0 else ys).append(float(t)); n+=1
    x0,y0=min(xs),min(ys); w,h=max(xs)-x0,max(ys)-y0; r=[];n=0
    for t in tok:
        if t.isalpha(): r.append(t); n=0
        else: r.append(f'{float(t)-(x0 if n%2==0 else y0):.1f}'.rstrip('0').rstrip('.')); n+=1
    p=re.sub(r' ?([A-Z]) ?',r'\1',' '.join(r)); lines.append(f'{lang}|{w:.1f}|{h:.1f}|{p}')
(ROOT/f'whatsnew/{CARD}-greeting.txt').write_text('\n'.join(lines)+'\n'); print([ (l.split('|')[:3]) for l in lines], len('\n'.join(lines)))
