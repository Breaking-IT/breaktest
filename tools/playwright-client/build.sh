#!/bin/bash
# Builds crates/bt-engine/src/browser/playwright-client.js, the Playwright client bt embeds
# for browser flows, from a checkout of Playwright's source at the pinned release:
#
#   git clone --depth 1 --branch v1.65.1 https://github.com/microsoft/playwright.git <dir>
#   tools/playwright-client/build.sh <dir>
#
# ESBUILD names the esbuild binary (default: esbuild on PATH). The output is committed, so
# building bt needs neither Node nor this script.
set -euo pipefail

PLAYWRIGHT_VERSION=1.65.1
PLAYWRIGHT_COMMIT=bbd948344ea9a60bf1e6f125c02ca99b2b51593b
ESBUILD_VERSION=0.28.1

PW="$(cd "${1:?usage: build.sh <playwright checkout at v$PLAYWRIGHT_VERSION>}" && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
OUT="$REPO/crates/bt-engine/src/browser/playwright-client.js"
ESBUILD="${ESBUILD:-esbuild}"

commit="$(git -C "$PW" rev-parse HEAD)"
if [ "$commit" != "$PLAYWRIGHT_COMMIT" ]; then
  echo "error: $PW is at $commit, expected v$PLAYWRIGHT_VERSION ($PLAYWRIGHT_COMMIT)" >&2
  exit 1
fi
if [ -n "$(git -C "$PW" status --porcelain)" ]; then
  echo "error: $PW has local changes" >&2
  exit 1
fi
esbuild_version="$("$ESBUILD" --version)"
if [ "$esbuild_version" != "$ESBUILD_VERSION" ]; then
  echo "error: esbuild $esbuild_version, expected $ESBUILD_VERSION" >&2
  exit 1
fi
# The version in crates/bt-engine/src/browser/version.rs must be the same.
grep -q "\"$PLAYWRIGHT_VERSION\"" "$REPO/crates/bt-engine/src/browser/version.rs" || {
  echo "error: crates/bt-engine/src/browser/version.rs does not pin $PLAYWRIGHT_VERSION" >&2
  exit 1
}

# Patch a private copy of the pinned client. Keep the upstream checkout clean and
# the paths in esbuild's source comments independent of the build machine.
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
WORK="$STAGE/.bt-playwright-client"
mkdir "$WORK"
git -C "$PW" archive "$commit" tsconfig.json packages/{playwright-core,isomorphic,protocol,utils} | tar -x -C "$STAGE"
cp -R "$HERE/entry.ts" "$HERE/shims" "$WORK/"
(
  cd "$STAGE"
  git apply "$HERE/network.patch" "$HERE/channels.patch"
  "$ESBUILD" .bt-playwright-client/entry.ts \
    --bundle --format=iife --global-name=client --target=es2022 --platform=neutral \
    --main-fields=module,main --tsconfig=tsconfig.json \
    --alias:@pwcore=./packages/playwright-core/src \
    --alias:stream=./.bt-playwright-client/shims/empty.js \
    --alias:fs=./.bt-playwright-client/shims/empty.js \
    --alias:path=./.bt-playwright-client/shims/empty.js \
    --alias:events=./.bt-playwright-client/shims/empty.js \
    --alias:util=./.bt-playwright-client/shims/empty.js \
    --alias:os=./.bt-playwright-client/shims/empty.js \
    --alias:child_process=./.bt-playwright-client/shims/empty.js \
    --alias:inspector=./.bt-playwright-client/shims/empty.js \
    --alias:colors/safe=./.bt-playwright-client/shims/colors.js \
    --alias:@utils/crypto=./.bt-playwright-client/shims/utils.js \
    --alias:@utils/debugLogger=./.bt-playwright-client/shims/utils.js \
    --alias:@utils/zones=./.bt-playwright-client/shims/utils.js \
    --define:process.env={} \
    --inject:./.bt-playwright-client/shims/buffer.js \
    --legal-comments=eof \
    --log-level=warning \
    --outfile=.bt-playwright-client/client.js
)

# The bundle becomes a factory: the glue calls it with its own timers and clock, so
# `setTimeout`, `clearTimeout` and `performance` are private to the client and never globals
# that flow code could reach.
BODY="$WORK/body.js"
{
  echo "/*"
  echo " * Playwright $PLAYWRIGHT_VERSION"
  echo " * Copyright (c) Microsoft Corporation."
  echo " *"
  echo " * Licensed under the Apache License, Version 2.0 (the \"License\"); you may not use this"
  echo " * file except in compliance with the License. You may obtain a copy of the License at"
  echo " * http://www.apache.org/licenses/LICENSE-2.0, or see tools/playwright-client/LICENSE and"
  echo " * NOTICE in the breaktest repository. Changed for bt: bundled with shims for Node APIs"
  echo " * (tools/playwright-client/shims), wrapped in a factory and patched for lazy channel and network metadata."
  echo " */"
  echo "globalThis.__btPlaywrightClient = function (setTimeout, clearTimeout, performance) {"
  cat "$WORK/client.js"
  echo "return client;"
  echo "};"
} > "$BODY"
SUM="$(shasum -a 256 "$BODY" | cut -d' ' -f1)"
{
  echo "// Playwright $PLAYWRIGHT_VERSION client for bt's browser flows. Generated; do not edit."
  echo "// Built by tools/playwright-client/build.sh from microsoft/playwright@$PLAYWRIGHT_COMMIT"
  echo "// with esbuild $ESBUILD_VERSION."
  echo "// sha256 of the rest of this file: $SUM"
  cat "$BODY"
} > "$OUT"
ls -l "$OUT"
