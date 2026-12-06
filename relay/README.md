# Local MOQT relay

M1 demo relay: enough to move the Bad Apple video from a publisher to a
subscriber without the external MOQtail relay.

This is **not** a conformant relay. Draft-22 requires relays to implement all
messages; M1 implements only the path below. See
[`docs/relay-design.md`](../docs/relay-design.md) and
[`docs/relay-goal.md`](../docs/relay-goal.md).

## Build and run

```sh
cargo build -p relay

RUST_LOG=info cargo run -p relay -- \
  --bind 127.0.0.1:14434 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem
```

The certificate must contain the name the client validates. The host tools
connect with TLS name `localhost`, and the demo certificate includes
`DNS:localhost`.

## What M1 supports

- SETUP exchange and ALPN `moqt-22`.
- PUBLISH_NAMESPACE and PUBLISH, with REQUEST_OK.
- SUBSCRIBE with a relay-assigned downstream Track Alias and SUBSCRIBE_OK.
- Subgroup stream forwarding with the Track Alias rewritten.
- Object datagram forwarding with the Track Alias rewritten.
- Basic REQUEST_UPDATE `FORWARD` handling for pause/resume.
- Unknown messages close the session; unsupported known requests get
  REQUEST_ERROR NOT_SUPPORTED.
- Ctrl-C sends GOAWAY and closes the endpoint.

## ESP32 compatibility

The M5Stack firmware's crypto provider is stripped to X25519 and
TLS13_AES_128_GCM_SHA256. The relay filters its own rustls provider to the same
two algorithms; without that, the ESP32 handshake times out.

In M1 the firmware logs `TRACK_STATUS ... rejected: 0x5` and skips its cache
FETCH. It then subscribes normally and receives datagram video. Those two
requests are implemented in M2.

## What M1 does not support yet

- FETCH, FETCH_OK, TRACK_STATUS, cache and fill (M2).
- Multiple subscribers are accepted, but there is no stream batching or cache.
- Discovery (SUBSCRIBE_NAMESPACE, SUBSCRIBE_TRACKS, NAMESPACE) (M3).
- Range filters, location filters beyond forwarding, fill and auth (M3/M4).
- Upstream relay federation and full relay conformance (M5).

## Test with the host tools

Terminal 1:

```sh
cargo run -p relay -- \
  --bind 127.0.0.1:14440 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem
```

Terminal 2:

```sh
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --file test.bar --fps 10 --loop --delivery-mode subgroup
```

Terminal 3:

```sh
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --filter next --out /tmp/relay-m1
ls /tmp/relay-m1 | wc -l
```

Repeat Terminal 2 with `--delivery-mode datagram`. The host subscriber handles
both delivery modes.

## Expected relay log

```text
relay listening on 127.0.0.1:14440 (ALPN moqt-22)
session 1: PUBLISH_NAMESPACE moqumoqu/* (request 0)
session 1: PUBLISH moqumoqu/video alias 1
session 2: SUBSCRIBE moqumoqu/video alias 10
```

`cargo test -p relay` covers state and alias behaviour. The media path is
tested with the host tools above.
