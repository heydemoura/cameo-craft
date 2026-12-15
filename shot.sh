#!/bin/sh
# Screenshot the app under Xvfb in the NAS container. Extra steps (xdotool
# commands) can be passed as $1. Output: ~/scratch/cameo-gui/<name>.png
set -e
NAME=${2:-studio}
K="$HOME/.ssh/playbot_192_168_0_109"; H=heyde@192.168.0.109; B=/mnt/tank/build/cameo
cat > /tmp/shot-inner.sh <<IN
#!/bin/sh
cd /w/cameo5a-gui
CAMEO_DEBUG_KEYS=1 ./target/${BIN:-release}/cameo-craft ${ARGS} > /w/app.log 2>&1 &
sleep 8
$1
sleep 1
scrot -o /w/$NAME.png
IN
scp -q -i "$K" /tmp/shot-inner.sh $H:$B/shot-inner.sh
ssh -i "$K" $H "docker run --rm --memory=3g --cpus=2 -v $B:/w -e LIBGL_ALWAYS_SOFTWARE=1 cameo-rust sh -c 'xvfb-run -a -s \"-screen 0 1440x900x24\" sh /w/shot-inner.sh; tail -5 /w/app.log'"
mkdir -p ~/scratch/cameo-gui; scp -q -i "$K" $H:$B/$NAME.png ~/scratch/cameo-gui/$NAME.png
