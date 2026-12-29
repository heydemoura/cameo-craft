# Which build server nas-build.sh and shot.sh use. That is each developer's own, so it is not kept here.
# ~/.config/cameo-craft-dev/nas.env sets:
#   CAMEO_NAS_KEY   the SSH key file
#   CAMEO_NAS_HOST  user@host
#   CAMEO_NAS_DIR   the build folder on it
conf="${XDG_CONFIG_HOME:-$HOME/.config}/cameo-craft-dev/nas.env"
if [ -f "$conf" ]; then . "$conf"; fi
K=${CAMEO_NAS_KEY:?set it in $conf}; H=${CAMEO_NAS_HOST:?set it in $conf}; B=${CAMEO_NAS_DIR:?set it in $conf}
