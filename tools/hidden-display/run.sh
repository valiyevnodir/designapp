#!/bin/bash
# run.sh <scratch folder> <script inside it> [file]: see docs/testing.md
[ -d "$1" ] || { echo "give a scratch folder"; exit 1; }
S=$(realpath "$1"); : > $1/app.log; cd "$(dirname "$0")/../.."; rm -rf $S/cfg $S/lib $S/shots/*; mkdir -p $S/cfg $S/lib $S/shots
[ -e /tmp/.X11-unix/X1 ] && { echo "X1 taken"; exit 1; }
env -u WAYLAND_DISPLAY -u DISPLAY kwin_wayland --virtual --xwayland --socket wl-test --width 1400 --height 900 >$S/kwin.log 2>&1 & K=$!
for i in $(seq 40); do sleep .25; [ -e /tmp/.X11-unix/X1 ] && break; done
export DISPLAY=:1; unset XAUTHORITY
env -u WAYLAND_DISPLAY XDG_CONFIG_HOME=$S/cfg HOME=$S/lib DESIGNAPP_CPU=1 DESIGNAPP_FPS=1 DESIGNAPP_CLIPBOARD_SOCKET=wl-test target/debug/designapp $3 >>$S/app.log 2>&1 & P=$!
timeout 80 python3 tools/hidden-display/drive.py $S $S/$2 2>&1 | grep -v xauth; kill $P $K; wait $P $K 2>/dev/null
python3 - $S <<'P'
import glob,struct,sys
from PIL import Image
for f in glob.glob(sys.argv[1]+'/shots/*.xwd'):
    b=open(f,'rb').read(); h=struct.unpack('>25I',b[:100]); o=h[0]+h[19]*12
    Image.frombuffer('RGB',(h[4],h[5]),b[o:],'raw','BGRX',h[12],1).save(f[:-3]+'png')
P
cat $S/app.log
