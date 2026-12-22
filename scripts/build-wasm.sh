#!/usr/bin/env bash
# Builds both WebAssembly modules and their JS glue into apps/site/pkg/:
#   1. crates/tapiti-wasm  -> tapiti.{js,wasm}     (used by landing 3D walk + /lab Web Worker)
#   2. apps/lab-web        -> tapiti_lab.{js,wasm} (unified GPUI /lab workbench)
#   3. apps/site/assets/lab/worker.js -> apps/site/pkg/worker.js
#
#   scripts/build-wasm.sh            single-threaded            -> apps/site/pkg        works on any page, no special headers
#   scripts/build-wasm.sh simd       single-threaded, +simd128  -> apps/site/pkg-simd   generator-only benchmark comparison
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen 0.2.130.
set -euo pipefail
cd "$(dirname "$0")/.."
mode="${1:-st}"
target=wasm32-unknown-unknown
case "$mode" in
  st)
    cargo build --release --locked --manifest-path crates/tapiti-wasm/Cargo.toml --target "$target"
    cargo build --profile wasm-ui --locked --manifest-path apps/lab-web/Cargo.toml --target "$target"
    out=apps/site/pkg
    mkdir -p "$out"
    wasm-bindgen --target web --out-dir "$out" --no-typescript "target/$target/release/tapiti.wasm"
    wasm-bindgen --target web --out-dir "$out" --no-typescript "target/$target/wasm-ui/tapiti_lab.wasm"
    if command -v wasm-opt >/dev/null 2>&1; then
      wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext -o "$out/tapiti_bg.wasm" "$out/tapiti_bg.wasm"
      wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext -o "$out/tapiti_lab_bg.wasm" "$out/tapiti_lab_bg.wasm"
    fi
    cp apps/site/assets/lab/worker.js "$out/worker.js"
    ;;
  simd)
    RUSTFLAGS="-C target-feature=+simd128" cargo build --release --locked --manifest-path crates/tapiti-wasm/Cargo.toml --target "$target"
    out=apps/site/pkg-simd
    mkdir -p "$out"
    wasm-bindgen --target web --out-dir "$out" --no-typescript "target/$target/release/tapiti.wasm"
    ;;
  *) echo "usage: $0 [st|simd]" >&2; exit 1 ;;
esac
ls -lh "$out"/*.wasm
