#!/usr/bin/env bash
# Build the patched selkies web client carrier (upstream 2.3.0 client + PR #694).
# Remove once a selkies release contains #694.
# Usage: scripts/build_selkies_web.sh <selkies checkout on fix/relock-cursor-on-reconnect>
# Output: $ARTIFACT_CACHE_DIR (default ./data/artifacts)/selkies-web-2.3.0-styx1.tar.gz
set -euo pipefail

SRC="${1:?usage: $0 <selkies checkout>}"
OUT="${ARTIFACT_CACHE_DIR:-./data/artifacts}"
mkdir -p "$OUT"
OUT="$(realpath "$OUT")"

(cd "$SRC" && bash scripts/ci/build-web.sh)
[[ -f "$SRC/dist/web/index.html" ]] || { echo "build produced no dist/web/index.html" >&2; exit 1; }
# Single top-level dir so enroll's --strip-components=1 yields index.html at the root.
tar -C "$SRC/dist" -czf "$OUT/selkies-web-2.3.0-styx1.tar.gz" web
echo "wrote $OUT/selkies-web-2.3.0-styx1.tar.gz"
