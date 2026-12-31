#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

relay_port="${RELAY_PORT:-14434}"
ws_port="${WS_PORT:-9001}"
http_port="${HTTP_PORT:-9002}"
web_port="${WEB_PORT:-8080}"
tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/moqumoqu-stack.XXXXXX")"
relay_pid=""
bridge_pid=""
web_pid=""

cleanup() {
  if [ -n "$web_pid" ]; then kill "$web_pid" 2>/dev/null || true; fi
  if [ -n "$bridge_pid" ]; then kill "$bridge_pid" 2>/dev/null || true; fi
  if [ -n "$relay_pid" ]; then kill "$relay_pid" 2>/dev/null || true; fi
  wait 2>/dev/null || true
  rm -rf "$tmp_dir"
}
trap cleanup EXIT INT TERM

if [ ! -f "$ROOT/bindings/web/dist/index.js" ]; then
  echo "Web SDK is not built yet. Run:" >&2
  echo "  (cd bindings/web && npm install && npm run build)" >&2
  exit 1
fi

echo "Building relay and vpl-bridge..."
cargo build -p relay -p vpl-bridge >/dev/null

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

"$ROOT/target/debug/vpl-bridge" \
  --relay "127.0.0.1:$relay_port" \
  --cert "$tmp_dir/relay/relay-cert.der" \
  --ws-bind "127.0.0.1:$ws_port" \
  --http-bind "127.0.0.1:$http_port" \
  >"$tmp_dir/bridge.log" 2>&1 &
bridge_pid=$!

status=""
for _ in $(seq 1 50); do
  status="$(curl -fsS "http://127.0.0.1:$http_port/status" 2>/dev/null || true)"
  [ "$status" = "connected" ] && break
  sleep 0.2
done
if [ "$status" != "connected" ]; then
  echo "vpl-bridge failed to connect to relay:" >&2
  cat "$tmp_dir/bridge.log" >&2
  exit 1
fi

python3 -m http.server "$web_port" --bind 127.0.0.1 --directory "$ROOT" \
  >"$tmp_dir/web.log" 2>&1 &
web_pid=$!

page_url="http://127.0.0.1:$web_port/examples/personal-web/"
if [ "$ws_port" != "9001" ]; then
  page_url="${page_url}?bridge=127.0.0.1:${ws_port}"
fi

echo
echo "Moqumoqu personal stack is running:"
echo "  Page:   $page_url"
echo "  Bridge: ws://127.0.0.1:$ws_port/ (HTTP status: http://127.0.0.1:$http_port/status)"
echo
echo "Press Ctrl+C to stop."

wait "$web_pid"
