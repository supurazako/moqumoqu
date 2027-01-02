#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

relay_bind="${RELAY_BIND:-127.0.0.1}"
relay_port="${RELAY_PORT:-14434}"
wt_port="${WT_PORT:-14435}"
web_port="${WEB_PORT:-8080}"
example_dir="$ROOT/examples/personal-web"
video_dir="$ROOT/examples/live-video"
tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/moqumoqu-stack.XXXXXX")"
relay_pid=""
gateway_pid=""
web_pid=""

cleanup() {
  if [ -n "$web_pid" ]; then kill "$web_pid" 2>/dev/null || true; fi
  if [ -n "$gateway_pid" ]; then kill "$gateway_pid" 2>/dev/null || true; fi
  if [ -n "$relay_pid" ]; then kill "$relay_pid" 2>/dev/null || true; fi
  wait 2>/dev/null || true
  rm -f "$example_dir/cert.der" "$video_dir/cert.der"
  rm -rf "$tmp_dir"
}
trap cleanup EXIT INT TERM

if [ ! -f "$ROOT/bindings/web/dist/index.js" ] || [ ! -f "$ROOT/bindings/web/dist/wasm/moqumoqu_wasm.js" ]; then
  echo "Web SDK is not built yet. Run:" >&2
  echo "  (cd bindings/web && npm install && npm run build)" >&2
  exit 1
fi

echo "Building relay and webtransport-gateway..."
cargo build -p relay -p webtransport-gateway >/dev/null

# Local development certificate for WebTransport. Browsers accept it with
# serverCertificateHashes because it is ECDSA P-256 and valid for at most 14 days.
# Use the portable curve name and explicitly encode a named-curve PKCS#8 key.
openssl ecparam -name prime256v1 -param_enc named_curve -genkey -noout |
  openssl pkcs8 -topk8 -nocrypt -out "$tmp_dir/wt-key.pem"
openssl req -x509 -new -key "$tmp_dir/wt-key.pem" \
  -out "$tmp_dir/wt-cert.pem" -days 7 \
  -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
  -addext "basicConstraints=critical,CA:FALSE" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=serverAuth" >/dev/null 2>&1
openssl x509 -in "$tmp_dir/wt-cert.pem" -outform DER \
  -out "$tmp_dir/wt-cert.der"
cp "$tmp_dir/wt-cert.der" "$example_dir/cert.der"
cp "$tmp_dir/wt-cert.der" "$video_dir/cert.der"

relay_args=(--bind "$relay_bind:$relay_port" --identity-dir "$tmp_dir/relay")
if [ -n "${AUTH_FILE:-}" ]; then
  relay_args+=(--auth-file "$AUTH_FILE")
fi
if [ -n "${PUBLIC_VIEW:-}" ]; then
  relay_args+=(--public-view "$PUBLIC_VIEW")
fi

"$ROOT/target/debug/relay" "${relay_args[@]}" \
  >"$tmp_dir/relay.log" 2>&1 &
relay_pid=$!

for _ in $(seq 1 50); do
  [ -f "$tmp_dir/relay/relay-cert.der" ] && break
  sleep 0.1
done
sleep 0.2
if [ ! -f "$tmp_dir/relay/relay-cert.der" ] || ! kill -0 "$relay_pid" 2>/dev/null; then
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

node "$ROOT/tools/serve-static.mjs" "$web_port" "$ROOT" \
  >"$tmp_dir/web.log" 2>&1 &
web_pid=$!

sleep 0.2
if ! kill -0 "$web_pid" 2>/dev/null; then
  echo "static file server failed to start:" >&2
  cat "$tmp_dir/web.log" >&2
  exit 1
fi

text_url="http://127.0.0.1:$web_port/examples/personal-web/?wt=https://127.0.0.1:$wt_port/"
video_url="http://127.0.0.1:$web_port/examples/live-video/?wt=https://127.0.0.1:$wt_port/"

echo
echo "Moqumoqu local stack is running:"
echo "  Text page:        $text_url"
echo "  Video publisher:  ${video_url}&role=publisher"
echo "  Video viewer:     ${video_url}&role=viewer"
echo "  Relay:            $relay_bind:$relay_port"
echo "  WT:               https://127.0.0.1:$wt_port/"
if [ -n "${AUTH_FILE:-}" ]; then
  echo "  Auth file:        $AUTH_FILE"
fi
if [ -n "${PUBLIC_VIEW:-}" ]; then
  echo "  Public view:      $PUBLIC_VIEW (anonymous subscribe)"
fi
echo
echo "Press Ctrl+C to stop."

wait "$web_pid"
