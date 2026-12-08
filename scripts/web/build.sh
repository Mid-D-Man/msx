#!/bin/sh
# scripts/web/build.sh
# Builds the wasm module and its glue code into web/msx-web/pkg.
#
# Needs a Rust toolchain with the wasm32-unknown-unknown target and the
# wasm-bindgen CLI at the same version as the wasm-bindgen crate in
# Cargo.lock. Set WASM_OPT=1 to also run wasm-opt (binaryen).
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

target_dir=${CARGO_TARGET_DIR:-target}

# The WebGPU backend of wgpu uses the browser bindings that web-sys keeps behind
# this flag. Without it the module builds and has no WebGPU.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg=web_sys_unstable_apis"
out=web/msx-web/pkg

[ -f Cargo.lock ] || cargo generate-lockfile

want=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, "", $0); print; exit }' Cargo.lock 2>/dev/null || true)
have=$(wasm-bindgen --version 2>/dev/null | awk '{ print $2 }' || true)
if [ -n "$want" ] && [ "$want" != "$have" ]; then
    echo "wasm-bindgen CLI is '$have', Cargo.lock wants '$want'" >&2
    echo "install it with: cargo install wasm-bindgen-cli --version $want --locked" >&2
    exit 1
fi

cargo build -p msx-wasm --target wasm32-unknown-unknown --release
rm -rf "$out"
wasm-bindgen --target web --out-dir "$out" --out-name msx_wasm \
    "$target_dir/wasm32-unknown-unknown/release/msx_wasm.wasm"

# wasm-opt saves about 7 percent of the gzipped size and has broken the module
# on older binaryen releases, so it only runs when asked for. Test the result
# with `npm test` in web/msx-web before shipping an optimized build.
if [ -n "${WASM_OPT:-}" ]; then
    wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
        --enable-sign-ext --enable-mutable-globals --enable-reference-types \
        --enable-multivalue -o "$out/msx_wasm_bg.wasm.opt" "$out/msx_wasm_bg.wasm"
    mv "$out/msx_wasm_bg.wasm.opt" "$out/msx_wasm_bg.wasm"
fi

ls -l "$out"
