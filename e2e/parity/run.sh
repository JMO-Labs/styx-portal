#!/bin/bash
# run.sh --engine rs|py --case <name>|all [--host user@ip] [--key ssh-key] [--out dir]
# One isolated seat per case. Writes <out>/parity-<engine>-<host>-<case>.json
# ({case, pass, metrics}) and logs under <out>/logs/. Exit 0 only if every case passed.
# Cases: connect resize busy viewer idle files kill rtc clip, perf (stream-ab latency.mjs; h264 60 fps pinned). Local runs use this machine;
# --host runs the harness there (client stays here, through an ssh -L tunnel: plain http over
# the LAN is not a secure context).
# env: PARITY_RS (dir|tgz of selkies 2.3.0), PARITY_WEB (web carrier tgz),
#      PARITY_NODE_MODULES (dir with playwright; default <repo>/e2e/node_modules),
#      PARITY_REMOTE_RS (rs dir on the host),
#      PARITY_DIR (work dir, default $XDG_RUNTIME_DIR/styx-parity or ~/.cache/styx-parity;
#      created mode 700 and refused if not owned by us / not 700 / a symlink)
# The gateway password is random per run: sent to serve.sh on stdin, to the client by env.
set -o pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../.." && pwd)
. "$HERE/common.sh"
ENGINE=rs CASE=all HOST= KEY=$HOME/.ssh/id_gen_key OUT=$HERE/out
while [ $# -gt 0 ]; do case $1 in
  --engine) ENGINE=$2; shift 2;; --case) CASE=$2; shift 2;; --host) HOST=$2; shift 2;;
  --key) KEY=$2; shift 2;; --out) OUT=$2; shift 2;; *) echo "bad arg $1" >&2; exit 2;; esac; done
OUT=$(mkdir -p "$OUT" && cd "$OUT" && pwd)
ALL="connect resize busy viewer idle files kill rtc clip"
if [ "$CASE" = all ]; then
  rc=0 CH=
  trap '[ -n "$CH" ] && kill "$CH" 2>/dev/null; exit 130' INT TERM
  for c in $ALL; do
    "$0" --engine "$ENGINE" --case "$c" ${HOST:+--host "$HOST"} --key "$KEY" --out "$OUT" & CH=$!
    wait "$CH" || rc=1
  done
  exit $rc
fi
LABEL=${HOST:+${HOST#*@}}; LABEL=${LABEL:-local}
RUN=$ENGINE-$CASE; mkdir -p "$OUT/logs/$LABEL-$RUN"
RES=$OUT/parity-$ENGINE-$LABEL-$CASE.json; rm -f "$RES"   # never report a previous run's result
PORT=$((18000 + RANDOM % 900)); LP=$((19000 + RANDOM % 900))
PW=$(python3 -c 'import secrets; print(secrets.token_urlsafe(24))')
if [ -n "$HOST" ]; then
  SSH=(ssh -i "$KEY" -o BatchMode=yes "$HOST")
  H() { "${SSH[@]}" "bash -c '$*'"; }
  PD=$("${SSH[@]}" 'bash -c "echo \${XDG_RUNTIME_DIR:-\$HOME/.cache}/styx-parity"'); SRC=$PD/src
  # verify/create the work dir BEFORE anything is copied into it
  { cat "$HERE/common.sh"; echo "secure_dir '$PD' && mkdir -p '$PD/src'"; } | "${SSH[@]}" bash -s || exit 1
  "${SSH[@]}" "rm -rf $PD/src/agent $PD/src/e2e"
  (cd "$ROOT" && tar c agent/*.py e2e/parity/harness.py e2e/parity/common.sh e2e/parity/serve.sh e2e/parity/stop.sh e2e/stream-ab/workload.html) | "${SSH[@]}" "tar x -C $PD/src"
  scp -q -i "$KEY" "$PARITY_WEB" "$HOST:$PD/web.tgz"; WEB=$PD/web.tgz
  RS=${PARITY_REMOTE_RS:-'$HOME/.local/share/styx-engines/selkies-2.3.0-x86_64-linux-gnu'}
  CTL="[\"ssh\",\"-i\",\"$KEY\",\"$HOST\",\"python3\",\"-I\",\"$SRC/e2e/parity/harness.py\",\"ctl\",\"$PD/inst-$RUN\"]"
else
  H() { bash -c "$*"; }
  PD=${PARITY_DIR:-$(default_workdir)}; secure_dir "$PD" || exit 1
  SRC=$ROOT; WEB=$PARITY_WEB; RS=$PARITY_RS
  CTL="[\"python3\",\"-I\",\"$SRC/e2e/parity/harness.py\",\"ctl\",\"$PD/inst-$RUN\"]"
fi
collect() {   # logs of the finished run (also after a failed start)
  L=$PD/inst-$ENGINE-$CASE
  if [ -n "$HOST" ]; then
    scp -q -i "$KEY" "$HOST:$L/sup.out" "$HOST:$L/perf.jsonl" "$HOST:$L/gateway.log" "$HOST:$L/seat.log" "$HOST:$L/selkies-*.log" "$OUT/logs/$LABEL-$RUN/" 2>/dev/null
  else cp "$L"/{sup.out,perf.jsonl,gateway.log,seat.log} "$L"/selkies-*.log "$OUT/logs/$LABEL-$RUN/" 2>/dev/null; fi
}
STARTED= TUN= NODE= NODEPG=
finish() {   # EXIT/INT/TERM: client, tunnel, then the harness; runs once
  trap - EXIT INT TERM
  [ -n "$NODE" ] && { [ -n "$NODEPG" ] && kill -TERM -- "-$NODE" 2>/dev/null; kill "$NODE" 2>/dev/null; }   # perf: whole group (subshell, timeout, node, chromium)
  [ -n "$TUN" ] && kill "$TUN" 2>/dev/null
  if [ -n "$STARTED" ]; then
    H "bash $SRC/e2e/parity/stop.sh $ENGINE $CASE $PD $SRC" | tee "$OUT/logs/$LABEL-$RUN/stop.txt"
    collect
  fi
}
trap finish EXIT
trap 'exit 130' INT TERM
echo "== $LABEL $RUN (gw :$PORT)"
STARTED=1
if ! printf %s "$PW" | H "bash $SRC/e2e/parity/serve.sh $ENGINE $CASE $PD $SRC $RS $WEB $PORT"; then
  echo "{\"case\":\"$CASE\",\"pass\":false,\"metrics\":{\"error\":\"harness failed to start\"}}" > "$RES"
  exit 1
fi
if [ -n "$HOST" ]; then ssh -i "$KEY" -N -L "127.0.0.1:$LP:127.0.0.1:$PORT" "$HOST" & TUN=$!; sleep 2; else LP=$PORT; fi
CD=$PD/client; mkdir -p "$CD"; cp "$HERE/client.mjs" "$CD/"; ln -sfn "${PARITY_NODE_MODULES:-$ROOT/e2e/node_modules}" "$CD/node_modules"
if [ "$CASE" = perf ] || [ "$CASE" = ramp ]; then   # latency.mjs on the workload page in the seat; raw JSON -> perf-raw, RES = marker
  cp "$HERE/../stream-ab/latency.mjs" "$CD/"
  ctl() { H "python3 -I $SRC/e2e/parity/harness.py ctl $PD/inst-$RUN mark $(printf '{"name":"%s"}' "$1" | base64 -w0)" >/dev/null; }
  set -m; NODEPG=1   # job control: the client subshell gets its own process group
  RAW=$OUT/perf-$ENGINE-$LABEL-raw.json; rm -f "$RAW"
  ( ctl lat_start; cd "$CD" && STYX_USER=t STYX_PASS=$PW timeout --foreground 400 node latency.mjs --url="http://127.0.0.1:$LP/" --n="${PARITY_N:-100}" --fullscreen \
      > "$RAW.tmp" 2> "$OUT/logs/$LABEL-$RUN/client.txt"; rc=$?; ctl lat_end
    [ $rc -eq 0 ] && tail -n1 "$RAW.tmp" > "$RAW" && echo "{\"case\":\"$CASE\",\"pass\": true, \"metrics\": {}}" > "$RES"
    exit $rc ) & NODE=$!; set +m
else
PARITY_PW=$PW PARITY_CTL=$CTL timeout 400 node "$CD/client.mjs" "http://127.0.0.1:$LP/" "$CASE" "$RES" \
  > "$OUT/logs/$LABEL-$RUN/client.txt" 2>&1 & NODE=$!
fi
wait "$NODE"; NRC=$?; NODE=
{ [ "$CASE" = perf ] || [ "$CASE" = ramp ]; } && H "python3 -I $SRC/e2e/parity/harness.py ctl $PD/inst-$RUN state" > "$OUT/perf-$ENGINE-$LABEL-state.json"
grep -E 'RESULT|Error' "$OUT/logs/$LABEL-$RUN/client.txt"
if [ "$NRC" -ne 0 ] || [ ! -s "$RES" ]; then
  echo "client failed (rc=$NRC) or wrote no result" >&2
  [ -s "$RES" ] || echo "{\"case\":\"$CASE\",\"pass\":false,\"metrics\":{\"error\":\"client rc=$NRC, no result\"}}" > "$RES"
  exit 1
fi
grep -q '"pass": true' "$RES"
