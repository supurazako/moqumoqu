#!/bin/sh
# Starts the MOQtail relay with the generated certificate.
# Usage: RELAY_BIN=/path/to/relay ./run-relay.sh [port] [identity-dir]
set -eu

relay_bin=${RELAY_BIN:?set RELAY_BIN to the moqtail relay binary}
port=${1:-14434}
identity=${2:-./relay-identity}

exec "$relay_bin" \
    --bind "0.0.0.0:$port" \
    --cert-file "$identity/relay-cert.pem" \
    --key-file "$identity/relay-key.pem"
