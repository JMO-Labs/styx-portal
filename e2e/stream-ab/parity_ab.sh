#!/bin/bash
# parity_ab.sh <outdir> [reps] [host] [key] [cases]: rs vs py performance on one remote box through the parity harness.
# Per rep (engines alternate, so drift hits both): each case in `cases` (default "perf resize").
# Before every run a passive nvidia-smi snapshot (encoder sessions, utilisation, clocks) goes to <outdir>/r<N>/gpu-<engine>-<case>.txt:
# other users of the GPU are the main suspect for slow outlier runs.
# Needs PARITY_WEB (carrier tgz) and PARITY_NODE_MODULES; see e2e/parity/README.md. Summary: python3 parity_ab.py <outdir>
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?outdir}; REPS=${2:-3}; HOST=${3:-user@192.168.1.64}; KEY=${4:-$HOME/.ssh/id_gen_key}; CASES=${5:-"perf resize"}
for r in $(seq "$REPS"); do
  for case in $CASES; do
    for e in rs py; do
      mkdir -p "$OUT/r$r"
      ssh -i "$KEY" -o BatchMode=yes "$HOST" 'bash -c "nvidia-smi --query-gpu=encoder.stats.sessionCount,utilization.gpu,utilization.encoder,clocks.sm,power.draw --format=csv,noheader"' > "$OUT/r$r/gpu-$e-$case.txt" 2>&1
      "$HERE/../parity/run.sh" --engine "$e" --case "$case" --host "$HOST" --key "$KEY" --out "$OUT/r$r" || echo "FAILED $e $case r$r"
    done
  done
done
echo DONE
