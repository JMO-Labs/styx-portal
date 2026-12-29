#!/bin/bash
# Builds the Styx Linux engine: upstream selkies at a pinned commit plus docs/upstream/windows
# and docs/upstream/linux, with its web client beside it in web/.
#
#   scripts/build_selkies_linux.sh [out dir]
#
# Needs git, npm and docker. SRC=<prepared selkies worktree> builds that instead of fetching.
# WORK keeps the sources and build caches between runs; MEM and JOBS cap the build.
# Output: selkies-2.3.0-styx-x86_64-linux-gnu.tar.gz, for the portal's ARTIFACT_CACHE_DIR.
set -euo pipefail
VERSION=2.3.0   # what the agent and enroll.sh look for
here=$(cd "$(dirname "$0")" && pwd)
SHA=$(sed -n 's/^SHA=//p' "$here/build_selkies_windows.sh")   # one base for both engines
out=${1:-${ARTIFACT_CACHE_DIR:-./data/artifacts}}
out=$(mkdir -p "$out" && cd "$out" && pwd)
work=${WORK:-$HOME/.cache/styx-linux-engine}
mem=${MEM:-8g} jobs=${JOBS:-4}
mkdir -p "$work"/{build,sources}

src=${SRC:-}
if [ -z "$src" ]; then
  src=$work/src
  rm -rf "$src" && git init -q "$src"
  git -C "$src" remote add origin https://github.com/selkies-project/selkies
  git -C "$src" fetch -q --depth 1 origin "$SHA"
  git -C "$src" checkout -q FETCH_HEAD
  git -C "$src" -c user.name=styx-build -c user.email=build@localhost am -q --3way \
    "$here"/../docs/upstream/{windows,linux}/*.patch
  (cd "$src" && sh scripts/ci/build-web.sh)
fi
[ -f "$src/dist/web/index.html" ] || { echo "no web client in $src/dist/web" >&2; exit 1; }

image=$(cd "$src" && sh infra/bundle/toolchain.sh ensure glibc | tail -1)
made=$(mktemp -d "$work/out.XXXXXX")
docker run --rm --memory "$mem" --memory-swap "$mem" --cpus "$jobs" --cpu-shares 128 \
  -e SELKIES_SOURCE_CACHE=/sources -e SELKIES_VERSION="$VERSION" -e CARGO_BUILD_JOBS="$jobs" \
  -v "$src:/repo:ro" -v "$work/build:/build" -v "$work/sources:/sources" -v "$made:/out" "$image" \
  sh -c 'sh /repo/infra/bundle/build-in-image.sh /out; s=$?; chown -R "$1" /out /build /sources; exit $s' \
  _ "$(id -u):$(id -g)"

name=selkies-$VERSION-x86_64-linux-gnu
tar -xzf "$made/$name.tar.gz" -C "$made"
cp -r "$src/dist/web" "$made/$name/web"
tar -czf "$made/styx.tar.gz" -C "$made" "$name"
mv "$made/styx.tar.gz" "$out/selkies-$VERSION-styx-x86_64-linux-gnu.tar.gz"
rm -rf "$made"
sha256sum "$out/selkies-$VERSION-styx-x86_64-linux-gnu.tar.gz"
