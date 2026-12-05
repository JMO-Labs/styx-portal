#!/bin/bash
# stop.sh <engine> <case> <workdir> <srcroot>: SIGINT the harness (it tears down its
# process groups), then verify nothing is left and kill only what is tied to this run.
. "$(dirname "$0")/common.sh"
E=$1 CASE=$2 PD=$3 SRC=$4
I=$PD/inst-$E-$CASE RT=$PD/rt-$E-$CASE
secure_dir "$PD" || exit 1
pid=$(cat "$I/harness.pid" 2>/dev/null)
[ -n "$pid" ] && kill -INT "$pid" 2>/dev/null
for _ in $(seq 60); do kill -0 "$pid" 2>/dev/null || break; sleep 1; done
kill -0 "$pid" 2>/dev/null && { echo "harness ignored SIGINT; SIGKILL" ; kill -KILL "$pid"; }
sleep 1
left=$(python3 -I "$SRC/e2e/parity/harness.py" leftover "$RT" "$I/")
echo "LEFTOVER $left"
if [ "$left" != "[]" ]; then
  for p in $(echo "$left" | tr -d '[],'); do ps -o pid=,pgid=,args= -p "$p" | cut -c1-140; kill -KILL "$p" 2>/dev/null; done
  sleep 1; echo "LEFTOVER_AFTER_KILL $(python3 -I "$SRC/e2e/parity/harness.py" leftover "$RT" "$I/")"
fi
for m in $(awk -v r="$RT/" 'index($2,r)==1{print $2}' /proc/mounts); do echo "still mounted $m"; fusermount -u -z "$m"; done
grep -q " $RT" /proc/mounts && echo "MOUNTS_REMAIN" || rm -rf "$RT"
