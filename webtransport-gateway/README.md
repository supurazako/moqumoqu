# WebTransport gateway

Host-only spike for MOQT over WebTransport. It terminates one WebTransport
session and bridges its streams and datagrams to one native QUIC connection to
the local relay.

This is not a browser MOQT client. The WebTransport client still needs to speak
MOQT; `wt-probe` is a small Rust test client for SETUP + SUBSCRIBE.

## Run

```sh
# Relay and publisher.
cargo run -p relay -- \
  --bind 127.0.0.1:14440 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem

cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --file test.bar --fps 10 --loop --delivery-mode datagram

# Gateway (ALPN h3) -> relay (ALPN moqt-22).
cargo run -p webtransport-gateway -- \
  --bind 127.0.0.1:14435 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem \
  --relay 127.0.0.1:14440 \
  --relay-cert-file ~/moqumoqu-relay-cert.der

# Rust WebTransport probe.
cargo run -p webtransport-gateway --bin wt-probe -- \
  --url https://127.0.0.1:14435/ --seconds 4
```

The probe disables certificate verification because the demo certificate is
self-signed. It requests the `moqt-22` WebTransport subprotocol.

## Current limits

- Browser JavaScript MOQT client and trusted HTTPS certificates are out of
  scope.
- Stream close/reset mapping and backpressure are best-effort.
- The ESP32 firmware does not use WebTransport.
- The gateway currently uses one relay connection per WebTransport session.
