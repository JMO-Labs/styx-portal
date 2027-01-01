#!/bin/bash
# Cross-builds the Styx Windows engine on Linux: upstream selkies at a pinned commit plus
# docs/upstream/windows/*.patch, as one selkies.exe that needs no DLLs beside it.
#
#   scripts/build_selkies_windows.sh [out dir]
#
# Needs git, npm and docker. SRC=<prepared selkies worktree> builds that instead of fetching.
# WORK keeps the sources and build caches between runs; MEM and JOBS cap the build.
# Output: selkies-<sha7>-styx-x86_64-pc-windows-gnu.zip, for build_windows_release.ps1 -EngineZip.
set -euo pipefail
SHA=5811a6621dac215d10ec78232382bfc729c5ddbe
here=$(cd "$(dirname "$0")" && pwd)
out=$(mkdir -p "${1:-.}" && cd "${1:-.}" && pwd)
work=${WORK:-$HOME/.cache/styx-windows-engine}
mem=${MEM:-8g} jobs=${JOBS:-4}
mkdir -p "$work"/{build,cargo,exe}

src=${SRC:-}
if [ -z "$src" ]; then
  src=$work/src
  rm -rf "$src" && git init -q "$src"
  git -C "$src" remote add origin https://github.com/selkies-project/selkies
  git -C "$src" fetch -q --depth 1 origin "$SHA"
  git -C "$src" checkout -q FETCH_HEAD
  git -C "$src" -c user.name=styx-build -c user.email=build@localhost am -q --3way "$here"/../docs/upstream/windows/*.patch
  (cd "$src" && sh scripts/ci/build-web.sh)
fi
# cargo goes by file times: sources older than the last build's would be taken for built.
git -C "$src" ls-files -z crates | (cd "$src" && xargs -0 touch -c)
[ -f "$src/dist/web/index.html" ] || { echo "no web client in $src/dist/web" >&2; exit 1; }

docker build -q -t styx-windows-engine "$here/windows-engine" >/dev/null
docker run --rm --memory "$mem" --memory-swap "$mem" --cpus "$jobs" --cpu-shares 128 \
  -u "$(id -u):$(id -g)" -e HOME=/build -e CARGO_HOME=/cargo -e CARGO_BUILD_JOBS="$jobs" \
  -e SELKIES_BUILD_DIR=/build -e SELKIES_VERSION=2.4.0 ${TESTS:+-e SELKIES_TESTS=1} \
  -v "$src:/repo:ro" -v "$work/build:/build" -v "$work/cargo:/cargo" -v "$work/exe:/out" \
  styx-windows-engine sh /repo/infra/windows/build.sh /out

[ -n "${TESTS:-}" ] && { echo "tests in $work/exe"; exit; }
zip=$out/selkies-${SHA:0:7}-styx-x86_64-pc-windows-gnu.zip
rm -f "$zip"
(cd "$work/exe" && python3 -m zipfile -c "$zip" selkies.exe selkies-display-agent.exe LICENSE.txt THIRD-PARTY-NOTICES.txt)
sha256sum "$zip"
