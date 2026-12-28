import sys,time,subprocess
from Xlib import X,XK,display
from Xlib.ext import xtest
S=sys.argv[1]; d=display.Display(); root=d.screen().root
def find(w):
    try: n=w.get_wm_name() or ''
    except Exception: n=''
    if 'DesignApp' in str(n): return w
    for c in w.query_tree().children:
        r=find(c)
        if r: return r
win=None
for _ in range(60):
    win=find(root)
    if win: break
    time.sleep(.25)
if not win: sys.exit('no window')
time.sleep(1.2)
def mv(x,y):
    p=root.translate_coords(win,int(x),int(y)); xtest.fake_input(d,X.MotionNotify,x=p.x,y=p.y); d.sync(); time.sleep(.05)
def btn(down,b=1): xtest.fake_input(d,X.ButtonPress if down else X.ButtonRelease,b); d.sync(); time.sleep(.07)
def mods_down(mods,down):
    for m in mods: xtest.fake_input(d,X.KeyPress if down else X.KeyRelease,d.keysym_to_keycode(XK.string_to_keysym(m)))
    d.sync()
def key(k,mods=()):
    mods_down(mods,True)
    c=d.keysym_to_keycode(XK.string_to_keysym(k))
    for t in (X.KeyPress,X.KeyRelease): xtest.fake_input(d,t,c); d.sync(); time.sleep(.04)
    mods_down(mods,False); time.sleep(.15)
def drag(a,b,hold=None):
    mv(*a); btn(1)
    for i in range(1,9): mv(a[0]+(b[0]-a[0])*i/8,a[1]+(b[1]-a[1])*i/8)
    if hold: shot(hold)
    btn(0); time.sleep(.15)
def click(x,y,b=1): mv(x,y); btn(1,b); btn(0,b); time.sleep(.45)
def shot(n):
    time.sleep(.4); open(f'{S}/shots/{n}.xwd','wb').write(subprocess.check_output(['xwd','-silent','-id',str(win.id)]))
exec(open(sys.argv[2]).read())
