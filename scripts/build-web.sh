#!/usr/bin/env bash
# Build the browser version into web/dist.
# Needs: rustup target add wasm32-unknown-unknown
#        cargo install wasm-bindgen-cli --version <version of wasm-bindgen in Cargo.lock>
# Optional: wasm-opt (binaryen) to shrink the output.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --target wasm32-unknown-unknown --bin cwp
rm -rf web/dist
mkdir -p web/dist
wasm-bindgen --target web --no-typescript --out-dir web/dist \
  target/wasm32-unknown-unknown/release/cwp.wasm
if command -v wasm-opt >/dev/null; then
  wasm-opt -O2 --enable-bulk-memory --enable-nontrapping-float-to-int \
    web/dist/cwp_bg.wasm -o web/dist/cwp_bg.wasm
fi
cp web/index.html web/dist/index.html
echo "Built web/dist. Serve it with e.g.:  python3 -m http.server -d web/dist 8080"
