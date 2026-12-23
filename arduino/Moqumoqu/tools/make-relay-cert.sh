#!/bin/sh
# Generate a self-signed relay certificate for local/LAN use.
# Usage: ./make-relay-cert.sh <relay-ip> [output-dir]
# Requires openssl (built into macOS and most Linux systems).
set -eu

ip=${1:?usage: make-relay-cert.sh <relay-ip> [output-dir]}
out=${2:-./relay-identity}
if ! command -v openssl >/dev/null 2>&1; then
    echo "error: openssl not found" >&2
    exit 1
fi

mkdir -p "$out"
umask 077
conf=$(mktemp "${TMPDIR:-/tmp}/moqumoqu-cert.XXXXXX")
trap 'rm -f "$conf"' EXIT
cat > "$conf" <<CONF
[req]
prompt = no
distinguished_name = dn
x509_extensions = server

[dn]
CN = localhost

[server]
subjectAltName = DNS:localhost,IP:$ip
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = serverAuth
CONF

openssl ecparam -name prime256v1 -genkey -noout -out "$out/relay-key.pem"
openssl req -new -x509 -sha256 -days 30 -key "$out/relay-key.pem" \
    -out "$out/relay-cert.pem" -config "$conf"
openssl x509 -inform PEM -outform DER -in "$out/relay-cert.pem" -out "$out/relay-cert.der"
chmod 600 "$out/relay-key.pem"

echo "relay key:          $out/relay-key.pem (keep private)"
echo "relay certificate:  $out/relay-cert.pem"
echo "device pin (DER):   $out/relay-cert.der (select this in the config generator)"
