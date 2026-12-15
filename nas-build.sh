#!/bin/sh
# Sync sources to the NAS and run cargo in the capped cameo-rust container.
# Usage: ./nas-build.sh <cargo args...>   (e.g. check -p cameo-craft)
set -e
K="$HOME/.ssh/playbot_192_168_0_109"; H=heyde@192.168.0.109; B=/mnt/tank/build/cameo
rsync -a --delete --exclude target --exclude .git -e "ssh -i $K" "$(cd "$(dirname "$0")" && pwd)/" $H:$B/cameo5a-gui/
ssh -i "$K" $H "mkdir -p $B/cargo-home && docker run --rm --memory=6g --cpus=4 \
  -v $B:/w -v $B/cargo-home:/usr/local/cargo/registry -w /w/cameo5a-gui \
  -e CARGO_TERM_COLOR=never -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_BUILD_JOBS=4 \
  cameo-rust cargo $*"
