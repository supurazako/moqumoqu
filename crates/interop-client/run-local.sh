#!/usr/bin/env bash
# Runs interop-client against an external relay (RELAY_URL=...) or starts the
# in-repo relay locally with an ephemeral self-signed certificate.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

if [[ -n "${RELAY_URL:-}" ]]; then
    exec cargo run -q -p interop-client --features insecure-dev -- "$@"
fi

port="${PORT:-14434}"
relay_url="moqt://127.0.0.1:${port}"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/moqumoqu-interop.XXXXXX")"
relay_pid=""

cleanup() {
    status=$?
    if [[ -n "$relay_pid" ]]; then
        kill "$relay_pid" 2>/dev/null || true
        wait "$relay_pid" 2>/dev/null || true
    fi
    if [[ $status -ne 0 && -f "$scratch/relay.log" ]]; then
        echo "--- relay log ($scratch/relay.log) ---" >&2
        tail -n 30 "$scratch/relay.log" >&2 || true
    fi
    rm -rf "$scratch"
    exit "$status"
}
trap cleanup EXIT INT TERM

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
    cargo build -q -p relay
    cargo build -q -p interop-client --features insecure-dev
fi
relay_bin="${RELAY_BIN:-$root/target/debug/relay}"
client_bin="$root/target/debug/interop-client"

if [[ -n "${TLS_CERT:-}" && -n "${TLS_KEY:-}" ]]; then
    cert="$TLS_CERT"
    key="$TLS_KEY"
else
    if ! command -v openssl >/dev/null 2>&1; then
        echo "openssl is required to generate a temporary relay certificate" >&2
        exit 1
    fi
    cert="$scratch/relay-cert.pem"
    key="$scratch/relay-key.pem"
    umask 077
    openssl ecparam -name prime256v1 -genkey -noout -out "$key"
    openssl req -new -x509 -sha256 -days 1 -key "$key" -out "$cert" \
        -config /dev/stdin <<'CONF'
[req]
prompt = no
distinguished_name = dn
x509_extensions = server

[dn]
CN = localhost

[server]
subjectAltName = DNS:localhost,IP:127.0.0.1
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = serverAuth
CONF
fi

RUST_LOG="${RUST_LOG:-info}" "$relay_bin" \
    --bind "127.0.0.1:${port}" \
    --cert-file "$cert" \
    --key-file "$key" >"$scratch/relay.log" 2>&1 &
relay_pid=$!

for _ in $(seq 1 50); do
    if ! kill -0 "$relay_pid" 2>/dev/null; then
        echo "local relay exited before listening" >&2
        exit 1
    fi
    if grep -q "relay listening" "$scratch/relay.log" 2>/dev/null; then
        break
    fi
    sleep 0.1
done

# Local relay uses a self-signed certificate; verification is disabled only
# for this loopback test run. See docs/design/security-model.md.
RELAY_URL="$relay_url" TLS_DISABLE_VERIFY=1 "$client_bin" "$@"
