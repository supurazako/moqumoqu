#!/bin/sh
# Subscribes to the demo track and prints received text.
# Usage: ./subscribe.sh <relay-ip> [port] [identity-dir]
set -eu

ip=${1:?usage: subscribe.sh <relay-ip> [port] [identity-dir]}
port=${2:-14434}
identity=${3:-./relay-identity}
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)

exec "$root/text-publisher/target/debug/text-publisher" subscribe \
    --cert "$identity/relay-cert.der" \
    --server "$ip:$port"
