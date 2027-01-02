#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

relay_port="${RELAY_PORT:-14440}"
wt_port="${WT_PORT:-14435}"
web_port="${WEB_PORT:-8085}"
example_dir="$ROOT/examples/webtransport-spike"
tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/moqumoqu-wt.XXXXXX")"
relay_pid=""
gateway_pid=""
web_pid=""

cleanup() {
  if [ -n "$web_pid" ]; then kill "$web_pid" 2>/dev/null || true; fi
  if [ -n "$gateway_pid" ]; then kill "$gateway_pid" 2>/dev/null || true; fi
  if [ -n "$relay_pid" ]; then kill "$relay_pid" 2>/dev/null || true; fi
  wait 2>/dev/null || true
  rm -f "$example_dir/cert.der"
  rm -rf "$example_dir/wasm" "$tmp_dir"
}
trap cleanup EXIT INT TERM

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "wasm-bindgen is required. Install it with:" >&2
  echo "  cargo install wasm-bindgen-cli --version 0.2.130 --locked" >&2
  exit 1
fi

echo "Building relay, webtransport-gateway, and WASM codec..."
cargo build -p relay -p webtransport-gateway >/dev/null
cargo build -p moqumoqu-wasm --target wasm32-unknown-unknown --release >/dev/null
rm -rf "$example_dir/wasm"
wasm-bindgen --target web \
  --out-dir "$example_dir/wasm" \
  target/wasm32-unknown-unknown/release/moqumoqu_wasm.wasm >/dev/null

echo "Generating ephemeral WebTransport certificate..."
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 \
  -out "$tmp_dir/wt-key.pem" >/dev/null 2>&1
openssl req -x509 -new -key "$tmp_dir/wt-key.pem" \
  -out "$tmp_dir/wt-cert.pem" -days 7 \
  -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
  -addext "basicConstraints=critical,CA:FALSE" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=serverAuth" >/dev/null 2>&1
openssl x509 -in "$tmp_dir/wt-cert.pem" -outform DER \
  -out "$example_dir/cert.der"

"$ROOT/target/debug/relay" \
  --bind "127.0.0.1:$relay_port" \
  --identity-dir "$tmp_dir/relay" \
  >"$tmp_dir/relay.log" 2>&1 &
relay_pid=$!

for _ in $(seq 1 50); do
  [ -f "$tmp_dir/relay/relay-cert.der" ] && break
  sleep 0.1
done
if [ ! -f "$tmp_dir/relay/relay-cert.der" ]; then
  echo "relay failed to start:" >&2
  cat "$tmp_dir/relay.log" >&2
  exit 1
fi

"$ROOT/target/debug/webtransport-gateway" \
  --bind "127.0.0.1:$wt_port" \
  --cert-file "$tmp_dir/wt-cert.pem" \
  --key-file "$tmp_dir/wt-key.pem" \
  --relay "127.0.0.1:$relay_port" \
  --relay-cert-file "$tmp_dir/relay/relay-cert.der" \
  >"$tmp_dir/gateway.log" 2>&1 &
gateway_pid=$!

sleep 0.3
if ! kill -0 "$gateway_pid" 2>/dev/null; then
  echo "webtransport-gateway failed to start:" >&2
  cat "$tmp_dir/gateway.log" >&2
  exit 1
fi

python3 -m http.server "$web_port" --bind 127.0.0.1 --directory "$example_dir" \
  >"$tmp_dir/web.log" 2>&1 &
web_pid=$!

page_url="http://127.0.0.1:$web_port/?wt=https://127.0.0.1:$wt_port/"

echo
echo "Moqumoqu WebTransport spike is running:"
echo "  Page:   $page_url"
echo "  Relay:  127.0.0.1:$relay_port"
echo "  WT:     https://127.0.0.1:$wt_port/"
echo
echo "Press Ctrl+C to stop."

wait "$web_pid"
