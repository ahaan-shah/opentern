"""Draws the scene on the Christmas What's new card (0.4.0):
crates/app/assets/whatsnew/christmas.svg. Change it here, run it, and look at
it with `OPENTERN_STILL=whatsnew:christmas`. It prints where the bulbs are, for
`BULBS` in crates/app/src/festive/christmas.rs; the greeting is greeting.py's.

    python3 scripts/festive-cards/christmas.py
"""

import math
import pathlib
import random

OUT = pathlib.Path(__file__).resolve().parents[2] / "crates/app/assets/whatsnew/christmas.svg"
W,H=504,180
random.seed(7)
o=[]
f=lambda v:(f"{v:.1f}".rstrip('0').rstrip('.') or '0').replace('-0.0','0')
A=o.append
def P(d,fill='none',**k): A(f'<path d="{d}" fill="{fill}"'+''.join(f' {a.replace("_","-")}="{v}"' for a,v in k.items())+'/>')
def C(x,y,r,fill,**k): A(f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}" fill="{fill}"'+''.join(f' {a.replace("_","-")}="{v}"' for a,v in k.items())+'/>')
def E(x,y,rx,ry,fill,**k): A(f'<ellipse cx="{f(x)}" cy="{f(y)}" rx="{f(rx)}" ry="{f(ry)}" fill="{fill}"'+''.join(f' {a.replace("_","-")}="{v}"' for a,v in k.items())+'/>')
def R(x,y,w,h,rx,fill,**k): A(f'<rect x="{f(x)}" y="{f(y)}" width="{f(w)}" height="{f(h)}" rx="{rx}" fill="{fill}"'+''.join(f' {a.replace("_","-")}="{v}"' for a,v in k.items())+'/>')
def lin(i,a,b,v=1): return f'<linearGradient id="{i}" x1="0" y1="0" x2="{0 if v else 1}" y2="{1 if v else 0}"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>'
def rad(i,*st,**k): return f'<radialGradient id="{i}"'+''.join(f' {a}="{v}"' for a,v in k.items())+'>'+''.join(f'<stop offset="{p}" stop-color="{c}" stop-opacity="{q}"/>' for p,c,q in st)+'</radialGradient>'
A(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}">')
A('<defs>'+rad('sky',(0,'#d3142c',1),(.5,'#a50a22',1),(1,'#4d0414',1),cx='.5',cy='.36',r='.8')
 +rad('warm',(0,'#ff4a3d',.55),(.5,'#ff3a35',.2),(1,'#ff3a35',0))
 +rad('starglow',(0,'#fff3b8',.95),(.35,'#ffd45c',.45),(1,'#ffd45c',0))
 +rad('noseglow',(0,'#ff5a4a',.6),(1,'#ff5a4a',0))
 +rad('fur',(0,'#d39158',1),(.7,'#b97640',1),(1,'#9c5d30',1),cx='.45',cy='.32',r='.8')
 +rad('muz',(0,'#fdebcf',1),(1,'#f1cfa0',1),cx='.45',cy='.3',r='.8')
 +rad('nose',(0,'#ff8f83',1),(.35,'#f23a35',1),(1,'#c4161f',1),cx='.38',cy='.3',r='.8')
 +rad('cocoa',(0,'#8a5a42',1),(1,'#4f2c1e',1),cx='.38',cy='.3',r='.8')
 +''.join(rad('b'+n,(0,a,1),(.45,b,1),(1,c,1),cx='.36',cy='.3',r='.8') for n,a,b,c in (('r','#ff9c94','#f0353c','#b3121f'),('g','#fff0b0','#ffc332','#d98a10'),('b','#aadcff','#2b86e0','#0f4c9c'),('p','#ffb3c8','#e0296b','#930f43'),('w','#ffffff','#f3f1ee','#cfc7c2'),('t','#a5f7bd','#1bb85a','#077336')))
 +lin('ant','#f6dcb0','#cf9f64')+lin('trunk','#8a5636','#5c3520')
 +lin('t0','#3fc47f','#178a56')+lin('elf','#1fae5c','#07703a')+'</defs>')
# ---- backdrop: warm red, golden lights out of focus, a few flakes
R(0,0,W,H,0,'url(#sky)')
for _ in range(30):
    x,y,r=random.uniform(0,W),random.uniform(18,150),random.choice([4,6,8,11,15])
    C(x,y,r,random.choice(['#ffdf94','#ffc766','#ffe9bd']),opacity=f'{random.uniform(.06,.17):.2f}')
def flake(x,y,r,op):
    d=''
    for k in range(6):
        a=k*math.pi/3+.2; c,s=math.cos(a),math.sin(a)
        d+=f'M{f(x)} {f(y)}L{f(x+r*c)} {f(y+r*s)}'
        for q in (.55,.8):
            for e in (-.75,.75):
                d+=f'M{f(x+r*q*c)} {f(y+r*q*s)}l{f(r*.26*math.cos(a+e))} {f(r*.26*math.sin(a+e))}'
    P(d,stroke='#fff',stroke_width=f(max(.8,r*.11)),stroke_linecap='round',opacity=op)
for x,y,r,op in ((28,56,9,.4),(206,104,6,.35),(352,50,7,.4),(300,112,8,.3),(128,40,5,.4),(394,92,5,.35),(486,70,6,.3)): flake(x,y,r,op)
A(f'<ellipse cx="252" cy="70" rx="170" ry="62" fill="url(#warm)" opacity=".7"/>')
# ---- the tree, large, at the right
tx=440
C(tx,40,30,'url(#starglow)')
R(tx-8,150,16,24,2,'url(#trunk)')
cols=[('#2fbd68','#0c7a3f'),('#22a959','#096b36'),('#189a4e','#075c2e'),('#128a45','#054d26')]
tiers=[(40,74,24),(58,101,40),(81,131,55),(108,165,69)]
bau=[]
for k in range(3,-1,-1):
    t0,t1,hw=tiers[k]; a,b=cols[k]
    A(lin(f'tr{k}',a,b).join(['<defs>','</defs>']))
    n=4+k*1
    def edge(dy=0,sh=1):
        d=f'M{tx} {f(t0+dy)}C{f(tx+hw*.16)} {f(t0+(t1-t0)*.42+dy)} {f(tx+hw*.52)} {f(t0+(t1-t0)*.78+dy)} {f(tx+hw*sh)} {f(t1-4+dy)}'
        for j in range(n):
            x0=tx+hw*sh-2*hw*sh*j/n; x1=tx+hw*sh-2*hw*sh*(j+1)/n; m=(x0+x1)/2; u=(m-tx)/hw
            d+=f'C{f(x0-1)} {f(t1+6-3*u*u+dy)} {f(x1+1)} {f(t1+6-3*u*u+dy)} {f(x1)} {f(t1-(4 if j==n-1 else 1.5*u*u)+dy)}'
        return d+f'C{f(tx-hw*.52)} {f(t0+(t1-t0)*.78+dy)} {f(tx-hw*.16)} {f(t0+(t1-t0)*.42+dy)} {tx} {f(t0+dy)}Z'
    P(edge(4,.98),'#03301a',opacity='.45')
    P(edge(),f'url(#tr{k})')
    # light on the left shoulder, needles as small ticks
    P(f'M{tx-1} {f(t0+3)}C{f(tx-hw*.18)} {f(t0+(t1-t0)*.45)} {f(tx-hw*.5)} {f(t0+(t1-t0)*.76)} {f(tx-hw*.88)} {f(t1-5)}C{f(tx-hw*.5)} {f(t0+(t1-t0)*.84)} {f(tx-hw*.16)} {f(t0+(t1-t0)*.6)} {tx-1} {f(t0+3)}Z','#8df0ae',opacity='.34')
    d=''
    for _ in range(9+k*7):
        v=random.uniform(.3,.92); u=random.uniform(-.8,.8); x=tx+hw*v*u; y=t0+(t1-t0)*v
        d+=f'M{f(x)} {f(y)}l{f(1.6*u+random.uniform(-.6,.6))} 3.4'
    P(d,stroke='#0c5f3b',stroke_width='1',stroke_linecap='round',opacity='.4')
# garlands of gold beads, and baubles
def swag(y,hw,s):
    pts=[]; n=int(hw*2/4.4)
    for j in range(n+1):
        u=-1+2*j/n; pts.append((tx+hw*u,y+s*(1-u*u)-u*3))
    P('M'+'L'.join(f'{f(x)} {f(yy)}' for x,yy in pts),stroke='#c67d12',stroke_width='1.6',opacity='.55')
    for j,(x,yy) in enumerate(pts): C(x,yy,1.75 if j%2 else 1.3,'#ffd75e' if j%2 else '#fff2b8')
for y,hw,s in ((65,15,5),(90,28,7),(118,41,8),(149,54,9)): swag(y,hw,s)
def bauble(x,y,r,c,stripe=False):
    R(x-1.3,y-r-2,2.6,2.8,.6,'#ffdf80'); C(x,y,r,f'url(#b{c})')
    if stripe: P(f'M{f(x-r*.96)} {f(y-r*.1)}Q{f(x)} {f(y+r*.5)} {f(x+r*.96)} {f(y-r*.1)}',stroke='#fff',stroke_width='1.1',opacity='.75')
    E(x-r*.34,y-r*.4,r*.24,r*.34,'#fff',opacity='.8',transform=f'rotate(35 {f(x-r*.34)} {f(y-r*.4)})')
for a in ((438,62,3.4,'r'),(429,81,3.9,'b'),(449,83,4.1,'p',True),(420,107,4.7,'g'),(439,109,4.4,'r',True),(459,106,4.7,'t'),(403,138,5.3,'p'),(424,140,5,'w',True),(446,141,5.3,'b'),(468,138,5.1,'r'),(487,135,4.3,'g'),(393,160,4.2,'t'),(413,161,3.6,'g'),(462,161,3.8,'p')): bauble(*a)
star=lambda x,y,R1,R2:'M'+'L'.join(f'{f(x+(R1 if k%2==0 else R2)*math.sin(k*math.pi/5))} {f(y-(R1 if k%2==0 else R2)*math.cos(k*math.pi/5))}' for k in range(10))+'Z'
P(star(tx,41,12.5,5.8),'#ffc928',stroke='#ffc928',stroke_width='2.4',stroke_linejoin='round')
P(star(tx,41,7.8,3.7),'#ffe98e',stroke='#ffe98e',stroke_width='1',stroke_linejoin='round'); 
# ---- presents
def bow(x,y,s,c,d):
    P(f'M{f(x)} {f(y)}C{f(x-3*s)} {f(y-7*s)} {f(x-10*s)} {f(y-7*s)} {f(x-9*s)} {f(y-2*s)}C{f(x-8.6*s)} {f(y+1.6*s)} {f(x-3*s)} {f(y+1.4*s)} {f(x)} {f(y)}Z',c)
    P(f'M{f(x)} {f(y)}C{f(x+3*s)} {f(y-7*s)} {f(x+10*s)} {f(y-7*s)} {f(x+9*s)} {f(y-2*s)}C{f(x+8.6*s)} {f(y+1.6*s)} {f(x+3*s)} {f(y+1.4*s)} {f(x)} {f(y)}Z',c)
    for q in (-1,1): P(f'M{f(x+q*1.6*s)} {f(y-1.2*s)}C{f(x+q*3.6*s)} {f(y-4.4*s)} {f(x+q*7*s)} {f(y-4.6*s)} {f(x+q*7*s)} {f(y-2.2*s)}C{f(x+q*6.6*s)} {f(y-.4*s)} {f(x+q*3.4*s)} {f(y-.4*s)} {f(x+q*1.6*s)} {f(y-1.2*s)}Z',d,opacity='.5')
    R(x-2*s,y-2.6*s,4*s,4*s,f(1.4*s),c); R(x-2*s,y-2.6*s,4*s,4*s,f(1.4*s),d,opacity='.25')
N=[0]
def gift(x,b,w,h,c,rib,dk,pat=None,s=1,rot=0):
    ink='#e2203a' if c.startswith('#fff') else '#fff'
    N[0]+=1; i=N[0]; lid=min(8,h*.27)
    A(f'<g transform="rotate({rot} {f(x+w/2)} {f(b)})">')
    A(f'<clipPath id="g{i}"><rect x="{f(x)}" y="{f(b-h)}" width="{f(w)}" height="{f(h)}" rx="2"/></clipPath>')
    R(x,b-h,w,h,2,c)
    A(f'<g clip-path="url(#g{i})">')
    if pat=='dots':
        for q in range(0,int(h/5)+1):
            for j in range(int(w/7)+2): C(x+j*7+(3.5 if q%2 else 0),b-h+lid+3+q*6,1.25,'#fff',opacity='.75')
    if pat=='stripes':
        P(''.join(f'M{f(x-h+j*8)} {f(b)}l{f(h)} {f(-h)}' for j in range(int((w+h)/8)+2)),stroke=ink,stroke_width='2.6',opacity='.42' if ink=='#fff' else '.8')
    if pat=='stars':
        for q in range(3):
            for j in range(int(w/9)+2): P(star(x+j*9+(4.5 if q%2 else 0),b-h+lid+4+q*8,2.3,1),'#fff',opacity='.75')
    R(x+w*.72,b-h,w*.28,h,0,dk,opacity='.28')
    A('</g>')
    R(x+w/2-2.7*s,b-h,5.4*s,h,0,rib); R(x+w/2+1*s,b-h,1.7*s,h,0,'#000',opacity='.1')
    R(x,b-h+lid,w,2.4,0,'#000',opacity='.16')
    R(x-2,b-h-1,w+4,lid+1,2,c); R(x-2,b-h-1,w+4,2,1,'#fff',opacity='.35'); R(x+w*.72,b-h-1,w*.28+2,lid+1,2,dk,opacity='.25')
    R(x+w/2-2.7*s,b-h-1,5.4*s,lid+1,0,rib)
    bow(x+w/2,b-h-1,s,rib,'#c9a9a9' if rib=='#ffffff' else '#7a0a1a' if rib in('#d5122b',) else '#a86400' if rib in ('#ffd04a',) else '#0b4a32')
    A('</g>')
def cane(x,b,h,rot,flip=1):
    i=f'cn{int(x)}'; r=5.2
    d=f'M{f(x)} {f(b)}V{f(b-h)}A{r} {r} 0 0 {1 if flip>0 else 0} {f(x+flip*2*r)} {f(b-h)}V{f(b-h+4)}'
    A(f'<g transform="rotate({rot} {f(x)} {f(b)})">'); P(d,stroke='#a30f20',stroke_width='6.6',stroke_linecap='round',opacity='.35'); P(d,stroke='#fff',stroke_width='5.4',stroke_linecap='round'); P(d,stroke='#f0353c',stroke_width='5.4',stroke_dasharray='3.4 4.2'); A('</g>')
base=168
cane(262,base,48,-9,-1); cane(343,base,50,10)
gift(304,base,40,48,'#0f9a4c','#ffd04a','#034a22','stars',1.25)
gift(268,base,38,36,'#ffc02e','#d5122b','#b06a00',None,1.15)
gift(346,base,30,31,'#fff3e0','#d5122b','#c9a986','stripes',1)
gift(238,base,30,25,'#ee1f38','#ffffff','#8a0719','dots',.95)
gift(285,base,32,20,'#fff6e8','#12914a','#cdb79c',None,.9)
gift(330,base,25,17,'#ee1f38','#ffd04a','#8a0719','dots',.8)
gift(212,base,24,18,'#13a352','#ffd04a','#045a2a','stripes',.8)
# ---- the reindeer, looking over the card's edge
def deer(cx,cy,s,nose,hat=False,tilt=0,look=0):
    A(f'<g transform="translate({f(cx)} {f(cy)}) rotate({tilt}) scale({s})">')
    # antlers
    ant='M{0}8 -20C{0}11 -31 {0}17 -35 {0}18 -50M{0}13.6 -33C{0}20 -34 {0}26 -37 {0}28 -44M{0}17.4 -43C{0}13 -46 {0}10.5 -49 {0}10.5 -54'
    for q in ('','-'):
        d=ant.format(q)
        P(d,stroke='#8b5a30',stroke_width='7.4',stroke_linecap='round',stroke_linejoin='round',opacity='.55',transform='translate(0 1.2)'); P(d,stroke='#f3d3a0',stroke_width='5.6',stroke_linecap='round',stroke_linejoin='round')
        P(d,stroke='#fff3da',stroke_width='1.5',stroke_linecap='round',opacity='.7',transform='translate(-1 -.6)')
    # body behind the edge
    P('M-20 14C-24 30 -26 40 -26 60H26C26 40 24 30 20 14Z','url(#fur)')
    # ears
    for q in (1,-1):
        A(f'<g transform="scale({q} 1)">'); P('M17 -13C25 -22 37 -22 41 -17C39 -8 29 -4 19 -5Z','#a96a38'); P('M21 -12.4C27 -17.6 34 -18 37.4 -15.6C35 -10 28.6 -7.6 21.6 -8Z','#ffb8a8'); A('</g>')
    # head: broad brow, soft cheeks
    P('M0 -27C15 -27 23 -18 23 -5C23 3 25 8 24 15C22.4 27 11 32 0 32S-22.4 27 -24 15C-25 8 -23 3 -23 -5C-23 -18 -15 -27 0 -27Z','url(#fur)')
    P('M-6 -26.4C-3 -32 -1 -33 1 -30.4C3 -33 6 -31 5.6 -26.6C3 -24 -4 -24 -6 -26.4Z','#8f5329')
    for x,y in ((-7,-19.5),(0,-21.5),(7,-19.5)): C(x,y,1.3,'#f6dcb0',opacity='.9')
    E(0,17,17.5,13.6,'url(#muz)')
    for q in (-1,1):
        E(q*17,8.6,4.6,3.2,'#ff7b7b',opacity='.55')
        E(q*10.4,-3,4.9,6.3,'#2b160e'); E(q*10.4+look,-1.6,3.9,4.6,'#4a271a'); C(q*10.4-1.5+look,-5.2,1.95,'#fff'); C(q*10.4+1.7+look,-.4,1,'#fff',opacity='.85')
        P(f'M{f(q*6.6)} -11.8Q{f(q*10.6)} -15 {f(q*14.8)} -11.6',stroke='#7b4522',stroke_width='1.7',stroke_linecap='round')
    if nose=='nose': C(0,10.4,17,'url(#noseglow)')
    E(0,10.6,7 if nose=='nose' else 5.4,5.9 if nose=='nose' else 4.4,f'url(#{nose})'); E(-2.2,8.2,1.9,1.3,'#fff',opacity='.85')
    P('M0 16.6V19.6M-6.4 19.2Q-3.4 23.8 0 19.9Q3.4 23.8 6.4 19.2',stroke='#7b4522',stroke_width='1.6',stroke_linecap='round')
    if hat:
        P('M-19 -17C-15 -33 -6 -45 12 -50C21 -52 27 -46 30 -36C25 -40 21 -41 18 -38C20 -31 20 -25 19 -17C8 -23 -8 -23 -19 -17Z','url(#elf)')
        P('M-9 -28C-4 -37 3 -43 12 -46',stroke='#8ff0bb',stroke_width='1.8',stroke_linecap='round',opacity='.55')
        d='M-20.5 -16.6C-9 -23.4 9 -23.4 20.5 -16.6'
        P(d,stroke='#c9b8a8',stroke_width='9.4',stroke_linecap='round',opacity='.5',transform='translate(0 1)'); P(d,stroke='#fffaf2',stroke_width='8.4',stroke_linecap='round')
        for x in range(-18,20,6): C(x,-17.8-4.4*(1-(x/20)**2)*1.0+1,3.3,'#fff')
        C(30.4,-34.4,4.6,'url(#bw)')
    else:
        # lights caught in the antlers
        d='M-24 -41C-18 -30 -8 -36 0 -33S16 -28 25 -40'; P(d,stroke='#1d5a3c',stroke_width='1.5')
        for x,y,c in ((-23.6,-37.6,'g'),(-15,-31.4,'b'),(-5.4,-31.2,'p'),(4.6,-29.6,'t'),(14.6,-29.6,'g'),(24,-35.6,'r')): E(x,y,2.7,3.6,f'url(#b{c})'); C(x-.8,y-1.2,.8,'#fff',opacity='.85')
    A('</g>')
deer(76,120,1.06,'nose',False,-4,.5)
deer(160,137,.8,'cocoa',True,7,-.6)
# ---- snow along the edge, and the card below
def wave(y0,a,b,ph):
    d=f'M-4 {f(y0+a*math.sin(ph))}'
    for x in range(8,W+16,8): d+=f'L{x} {f(y0+a*math.sin(x/b+ph)+a*.45*math.sin(x/(b*.41)+1.3*ph))}'
    return d+f'V{H+4}H-4Z'
P(wave(161.4,2.4,31,.6),'#b9465a',opacity='.35')
P(wave(163,2.4,31,.6),'#ffffff'); P(wave(166.6,1.7,24,2.1),'#dfeaf5')
P(wave(170.4,1.9,37,1.1),'#010203')
# hooves over the snow
def hoof(x,y,s,rot):
    A(f'<g transform="translate({f(x)} {f(y)}) rotate({rot}) scale({s})">'); P('M-7 -9C-7 -13 7 -13 7 -9L7.6 2C7.6 8 -7.6 8 -7.6 2Z','#b97640'); P('M-7.8 -1.4C-8.4 9 -1 9.4 -.6 5.4V-1.6C-.2 -2.6 .2 -2.6 .6 -1.6V5.4C1 9.4 8.4 9 7.8 -1.4C4 -3.6 -4 -3.6 -7.8 -1.4Z','#4d2c1c'); P('M-5.6 .8C-5.6 3 -4.6 4.6 -3.6 5',stroke='#8a5a42',stroke_width='1.3',stroke_linecap='round'); A('</g>')
hoof(48,162,1,6); hoof(103,163,1,-4); hoof(141,164,.78,7); hoof(180,164.6,.78,-6)
# ---- a garland of pine along the top
needles={'#064d28':'','#0d7a3e':'','#26a558':''}; pts=[]
def wire(x):
    u=((x+6)/172)%1; return 2+66*u*(1-u)
x=-8
while x<W+10:
    y=wire(x); e=(wire(x+1)-wire(x-1))/2; a0=math.atan(e)
    for _ in range(5):
        c=random.choice(list(needles)); a=a0+random.choice([-1,1])*random.uniform(.5,1.25)+random.choice([0,math.pi]); l=random.uniform(5,8.5)
        needles[c]+=f'M{f(x+random.uniform(-1,1))} {f(y)}l{f(l*math.cos(a))} {f(l*math.sin(a))}'
    x+=1.9
for c,d in needles.items(): P(d,stroke=c,stroke_width='1.5',stroke_linecap='round')
for x in range(8,W,43):
    y=wire(x)
    for dx,dy in ((-2.2,.6),(1.8,1.6),(.2,-2)): C(x+dx,y+dy,2.1,'#e02535'); C(x+dx-.6,y+dy-.7,.6,'#ffc6c2')
B=[]
for n in range(18):
    x=22+n*27.4; c='gtbprw'[n%6]; B.append((round(x,1),round(wire(x)+5,1),c))
    y=wire(x)+5; R(x-1.5,y-5.6,3,3,.8,'#1f4f39'); P(f'M{f(x)} {f(y-4)}C{f(x+4.6)} {f(y-2)} {f(x+3.6)} {f(y+3)} {f(x)} {f(y+5.2)}C{f(x-3.6)} {f(y+3)} {f(x-4.6)} {f(y-2)} {f(x)} {f(y-4)}Z',f'url(#b{c})'); E(x-1,y-1.2,.7,1.3,'#fff',opacity='.85')
for x,l,c,st in ((166,17,'g',True),(338,17,'w',True),(118,6,'b',False),(290,6,'t',False),(386,6,'p',False)):
    y=wire(x); P(f'M{x} {f(y)}V{f(y+l)}',stroke='#ffe7a6',stroke_width='.9'); bauble(x,y+l+(8 if st else 5.6),7 if st else 5,c,st)
A('</svg>')
OUT.write_text('\n'.join(o)+'\n'); print('bulbs',B)
