#!/bin/sh
# Run the bundled CLI through LaunchServices (so Bluetooth permission
# applies) and stream its output back to this terminal.
cd "$(dirname "$0")/.."
LOG=$(mktemp -t cameo5a)
open -W -n --stdout "$LOG" --stderr "$LOG" target/cameo5a.app --args "$@" &
PID=$!
tail -f "$LOG" & TAIL=$!
wait $PID; STATUS=$?
sleep 0.2
kill $TAIL 2>/dev/null; wait $TAIL 2>/dev/null
rm -f "$LOG"
exit $STATUS
