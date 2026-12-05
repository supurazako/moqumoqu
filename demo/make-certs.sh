#!/bin/sh
# Generates the relay certificate and the public DER certificate the firmware embeds.
# Usage: ./make-certs.sh <relay-ip> [output-dir]
set -eu

ip=${1:?usage: make-certs.sh <relay-ip> [output-dir]}
out=${2:-./relay-identity}
mkdir -p "$out"
umask 077

openssl ecparam -name prime256v1 -genkey -noout -out "$out/relay-key.pem"
openssl req -new -x509 -sha256 -days 30 -key "$out/relay-key.pem" \
    -out "$out/relay-cert.pem" -config /dev/stdin <<CONF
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
openssl x509 -inform PEM -outform DER -in "$out/relay-cert.pem" -out "$out/relay-cert.der"

echo "relay certificate: $out/relay-cert.pem"
echo "firmware certificate: $out/relay-cert.der"
