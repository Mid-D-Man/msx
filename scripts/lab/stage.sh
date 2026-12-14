#!/bin/sh
# scripts/lab/stage.sh <outdir>
# Lays the device lab out as a static site: the lab page, the JavaScript
# package with its wasm, and the examples. The Android app and the web lab
# workflow both start from this directory. Build the package first with
# scripts/web/build.sh.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:?usage: stage.sh <outdir>}
cd "$root"

if [ ! -f web/msx-web/pkg/msx_wasm_bg.wasm ]; then
    echo "web/msx-web/pkg is missing, run: sh scripts/web/build.sh" >&2
    exit 1
fi

rm -rf "$out"
mkdir -p "$out/lab" "$out/msx-web"
cp web/msx-web/lab/index.html web/msx-web/lab/lab.js "$out/lab/"
cp -R web/msx-web/src "$out/msx-web/src"
cp -R web/msx-web/pkg "$out/msx-web/pkg"
cp -R examples "$out/examples"
printf '%s\n' '<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0; url=lab/"><a href="lab/">MSX device lab</a>' > "$out/index.html"

commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
printf '{"commit":"%s","date":"%s"}\n' "$commit" "$(date -u +%Y-%m-%dT%H:%MZ)" > "$out/build.json"
echo "staged the lab in $out ($(du -sk "$out" | cut -f1) KB)"
