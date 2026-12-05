#!/bin/bash
# run.sh --engine rs|py --case <name>|all [--host user@ip] [--key ssh-key] [--out dir]
# One isolated seat per case. Writes <out>/parity-<engine>-<host>-<case>.json
# ({case, pass, metrics}) and logs under <out>/logs/. Cases: connect resize busy viewer
# idle files kill rtc clip. Local runs use this machine; --host runs the harness there
# (client stays here, through an ssh -L tunnel: plain http over LAN is not a secure context).
# env: PARITY_RS (dir|tgz of selkies 2.3.0), PARITY_WEB (web carrier tgz),
#      PARITY_NODE_MODULES (dir with playwright; default <repo>/e2e/node_modules),
#      PARITY_REMOTE_RS (rs dir on the host), PARITY_DIR (workdir, default /tmp/styx-parity-$USER)
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../.." && pwd)
ENGINE=rs CASE=all HOST= KEY=$HOME/.ssh/id_gen_key OUT=$HERE/out
while [ $# -gt 0 ]; do case $1 in
  --engine) ENGINE=$2; shift 2;; --case) CASE=$2; shift 2;; --host) HOST=$2; shift 2;;
  --key) KEY=$2; shift 2;; --out) OUT=$2; shift 2;; *) echo "bad arg $1" >&2; exit 2;; esac; done
ALL="connect resize busy viewer idle files kill rtc clip"
if [ "$CASE" = all ]; then
  for c in $ALL; do "$0" --engine "$ENGINE" --case "$c" ${HOST:+--host "$HOST"} --key "$KEY" --out "$OUT"; done; exit 0
fi
PD=${PARITY_DIR:-/tmp/styx-parity-$(id -un)}; LABEL=${HOST:+${HOST#*@}}; LABEL=${LABEL:-local}
RUN=$ENGINE-$CASE; mkdir -p "$OUT/logs/$LABEL-$RUN"
PORT=$((18000 + RANDOM % 900)); LP=$((19000 + RANDOM % 900))
if [ -n "$HOST" ]; then
  SSH=(ssh -i "$KEY" -o BatchMode=yes "$HOST"); SRC=$PD/src
  H() { "${SSH[@]}" "bash -c '$*'"; }
  H "mkdir -p $PD/src && rm -rf $PD/src/agent $PD/src/e2e"
  (cd "$ROOT" && tar c agent/*.py e2e/parity/harness.py e2e/parity/serve.sh e2e/parity/stop.sh) | "${SSH[@]}" "tar x -C $PD/src"
  scp -q -i "$KEY" "$PARITY_WEB" "$HOST:$PD/web.tgz"; WEB=$PD/web.tgz
  RS=${PARITY_REMOTE_RS:-'$HOME/.local/share/styx-engines/selkies-2.3.0-x86_64-linux-gnu'}
  CTL="[\"ssh\",\"-i\",\"$KEY\",\"$HOST\",\"python3\",\"-I\",\"$SRC/e2e/parity/harness.py\",\"ctl\",\"$PD/inst-$RUN\"]"
else
  H() { bash -c "$*"; }; SRC=$ROOT; WEB=$PARITY_WEB; RS=$PARITY_RS
  CTL="[\"python3\",\"-I\",\"$SRC/e2e/parity/harness.py\",\"ctl\",\"$PD/inst-$RUN\"]"
fi
collect() {   # logs of the finished run (also after a failed start)
  L=$PD/inst-$ENGINE-$CASE
  if [ -n "$HOST" ]; then
    scp -q -i "$KEY" "$HOST:$L/sup.out" "$HOST:$L/gateway.log" "$HOST:$L/seat.log" "$HOST:$L/selkies-*.log" "$OUT/logs/$LABEL-$RUN/" 2>/dev/null
  else cp "$L"/{sup.out,gateway.log,seat.log} "$L"/selkies-*.log "$OUT/logs/$LABEL-$RUN/" 2>/dev/null; fi
}
echo "== $LABEL $RUN (gw :$PORT)"
if ! H "bash $SRC/e2e/parity/serve.sh $ENGINE $CASE $PD $SRC $RS $WEB $PORT"; then
  echo "{\"case\":\"$CASE\",\"pass\":false,\"metrics\":{\"error\":\"harness failed to start\"}}" > "$OUT/parity-$ENGINE-$LABEL-$CASE.json"
  H "bash $SRC/e2e/parity/stop.sh $ENGINE $CASE $PD $SRC" | tee "$OUT/logs/$LABEL-$RUN/stop.txt"; collect; exit 1
fi
if [ -n "$HOST" ]; then ssh -i "$KEY" -N -L "$LP:127.0.0.1:$PORT" "$HOST" & TUN=$!; sleep 2; else LP=$PORT; fi
CD=$PD/client; mkdir -p "$CD"; cp "$HERE/client.mjs" "$CD/"; ln -sfn "${PARITY_NODE_MODULES:-$ROOT/e2e/node_modules}" "$CD/node_modules"
PARITY_CTL=$CTL timeout 400 node "$CD/client.mjs" "http://127.0.0.1:$LP/" "$CASE" "$OUT/parity-$ENGINE-$LABEL-$CASE.json" \
  2>&1 | tee "$OUT/logs/$LABEL-$RUN/client.txt" | grep -E 'RESULT|Error'
[ -n "$TUN" ] && kill "$TUN" 2>/dev/null
H "bash $SRC/e2e/parity/stop.sh $ENGINE $CASE $PD $SRC" | tee "$OUT/logs/$LABEL-$RUN/stop.txt"
collect
exit 0
