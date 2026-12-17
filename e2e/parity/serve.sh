#!/bin/bash
# serve.sh <engine> <case> <workdir> <srcroot> <rs-bin: dir|tgz> <web tgz> <gw_port>
# Builds a throwaway install (this repo's agent/*.py + engines) and starts the harness
# detached. Prints READY or exits 1. Never touches ~/.local/share/styx-agent (its venv is
# only symlinked read-only for the Python deps).
set -e
. "$(dirname "$0")/common.sh"
E=$1 CASE=$2 PD=$3 SRC=$4 RS=$5 WEB=$6 PORT=$7
I=$PD/inst-$E-$CASE RT=$PD/rt-$E-$CASE
X11=off IDLE=0 TR=websockets PIN=
# perf|ramp|resize: codec/fps pinned (h264 60 fps) the same for both engines; perf/ramp show the workload page in a Chrome app window on the seat
case $CASE in clip) X11=on;; idle) IDLE=20;; rtc) TR=webrtc;;
  resize) PIN="--encoder h264 --fps 60";;
  ramp) PIN="--encoder h264 --fps 60 --env SELKIES_DEBUG=true --workload $SRC/e2e/stream-ab/workload.html";;
  perf) PIN="--encoder h264 --fps 60 --workload $SRC/e2e/stream-ab/workload.html";; esac
secure_dir "$PD"
if grep -q " $RT" /proc/mounts; then echo "stale mounts under $RT" >&2; exit 1; fi
rm -rf "$I" "$RT"; mkdir -p -m 700 "$I" "$I/engines"; mkdir -m 700 "$RT"
umask 077; cat > "$I/pw"   # per-run gateway password arrives on stdin
cp "$SRC"/agent/*.py "$I/"
ln -s "${PARITY_VENV:-$HOME/.local/share/styx-agent/venv}" "$I/venv"
for n in bus pipewire-0 pipewire-0-manager; do ln -s "/run/user/$(id -u)/$n" "$RT/$n"; done   # user PipeWire + bus only
if [ -d "$RS" ]; then ln -s "$RS" "$I/engines/selkies-2.3.0"
else mkdir "$I/engines/selkies-2.3.0"; tar xzf "$RS" -C "$I/engines/selkies-2.3.0" --strip-components=1; fi
mkdir "$I/engines/selkies-web-2.3.0-styx1"; tar xzf "$WEB" -C "$I/engines/selkies-web-2.3.0-styx1" --strip-components=1
setsid nohup python3 -I "$SRC/e2e/parity/harness.py" run "$I" "$RT" "$PORT" "${PARITY_SECS:-600}" \
  --engine "$E" --x11 $X11 --idle $IDLE --transport $TR $PIN > "$I/sup.out" 2>&1 < /dev/null &
echo $! > "$I/harness.pid"
for _ in $(seq 150); do
  grep -q '^.* \[sup .*\] READY' "$I/sup.out" && { echo READY; exit 0; }
  kill -0 "$(cat "$I/harness.pid")" 2>/dev/null || { echo "harness exited:" >&2; tail -20 "$I/sup.out" >&2; exit 1; }
  sleep 1
done
echo "timeout waiting for READY" >&2; tail -20 "$I/sup.out" >&2; exit 1
