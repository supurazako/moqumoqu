#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WEB_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$(cd "$WEB_DIR/../.." && pwd)"
OUT_DIR="$WEB_DIR/src/wasm"

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "wasm-bindgen is required. Install it with:" >&2
  echo "  cargo install wasm-bindgen-cli --version 0.2.130 --locked" >&2
  exit 1
fi

cargo build --manifest-path "$ROOT/Cargo.toml" \
  -p moqumoqu-wasm \
  --target wasm32-unknown-unknown \
  --release >/dev/null

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
wasm-bindgen --target web \
  --out-dir "$OUT_DIR" \
  "$ROOT/target/wasm32-unknown-unknown/release/moqumoqu_wasm.wasm" >/dev/null
