# Relay M1 goal

Status: M1 implemented as a demo relay. See
[`crates/relay/README.md`](../../crates/relay/README.md).

Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Make a publisher and a subscriber exchange MOQT objects through the in-repo
relay, with no MOQtail process involved.

M1 is deliberately small: one publisher, one subscriber, one video track. It
proves the session setup, request handling, track-alias mapping and data
fan-out before cache and FETCH are added in M2.

## Why this milestone

The external relay currently hides the forwarding rules. M1 puts the smallest
useful relay on the critical path and gives the demo a local implementation to
debug. It also establishes the state and task structure that M2-M5 extend.

## Scope

- New `relay/` binary crate in the workspace.
- QUIC server with `--bind`, `--cert-file`, `--key-file` and ALPN `moqt-22`.
- SETUP exchange on the control streams.
- PUBLISH_NAMESPACE and PUBLISH handling, with REQUEST_OK responses.
- SUBSCRIBE handling with a relay-assigned downstream Track Alias and
  SUBSCRIBE_OK.
- Forward subgroup streams and object datagrams from the publisher to the
  subscriber.
- Rewrite the Track Alias for each downstream subscription.
- Preserve group ID, object ID, subgroup ID, priority, properties and
  end-of-group flags.
- Unknown message types close the session; known unsupported requests receive
  REQUEST_ERROR NOT_SUPPORTED.
- Graceful shutdown on Ctrl-C: send GOAWAY and close.

## Non-goals

- FETCH, TRACK_STATUS, cache or fill (M2).
- REQUEST_UPDATE, discovery, range filters or multiple subscribers (M3).
- PUBLISH_DONE forwarding and subscription accounting (M2).
- Authorization, delivery timeouts, padding or PUBLISH_STATE_NOTIFY (M4).
- Upstream relay federation or full draft-22 relay conformance (M5).
- Stream batching: M1 may open one uni stream per object.

## Acceptance criteria

1. `cargo build -p relay` succeeds.
2. The relay starts with a generated certificate and accepts a QUIC connection
   from `video-tool` with ALPN `moqt-22`.
3. Subgroup mode: `video-tool publish --delivery-mode subgroup` and
   `video-tool subscribe` through the relay write at least 10 `frame_*.pgm`
   files in 5 seconds.
4. Datagram mode: the same test with `--delivery-mode datagram` also writes at
   least 10 frames (the host subscriber now handles object datagrams).
5. The publisher's Track Alias is not reused downstream; the subscriber sees
   the alias assigned by the relay in SUBSCRIBE_OK.
6. The relay rejects an unknown control message by closing the session.
7. A known unsupported request, such as SUBSCRIBE_NAMESPACE, receives
   REQUEST_ERROR NOT_SUPPORTED.
8. `cargo test` in the workspace and `cargo test -p relay` pass.
9. The existing MOQtail demo still works; M1 does not change the external-relay
   path.

## M1 result

Implemented `relay/` with:

- QUIC/TLS server, ALPN `moqt-22`, SETUP exchange.
- PUBLISH_NAMESPACE, PUBLISH and SUBSCRIBE dispatch.
- Relay-assigned downstream Track Alias and SUBSCRIBE_OK.
- Subgroup stream and object datagram forwarding with the alias rewritten.
- REQUEST_UPDATE `FORWARD` handling.
- Unknown/unsupported request classification and NOT_SUPPORTED responses.
- Ctrl-C GOAWAY drain.

Host verification: 59 frames in 6 seconds in both subgroup and datagram modes
through `127.0.0.1:14440`. SUBSCRIBE_NAMESPACE, TRACK_STATUS and FETCH returned
`NOT_SUPPORTED` as expected. The MOQtail path still delivered 59 frames.

ESP32 verification: the relay offers only X25519 and TLS13_AES_128_GCM_SHA256,
matching the firmware's stripped crypto provider. The device connected, logged
the expected TRACK_STATUS/FETCH `NOT_SUPPORTED` warnings, subscribed to the
video track and drew 65 datagram frames. Telemetry text arrived; control
pause/resume was not verified in this pass.

M2 is next: cache, TRACK_STATUS, FETCH/FETCH_OK, PUBLISH_DONE, and the ESP32
FETCH path.

## Test commands

```sh
# Terminal 1: relay
cargo run -p relay -- \
  --bind 127.0.0.1:14434 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem

# Terminal 2: publisher
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14434 \
  --file test.bar --fps 10 --loop --delivery-mode subgroup

# Terminal 3: subscriber
./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14434 \
  --filter next --out /tmp/relay-m1
ls /tmp/relay-m1 | wc -l
```

Run the same test with `--delivery-mode datagram`.

## Deliverables

- `relay/Cargo.toml`, `relay/src/main.rs` and the modules listed in the design.
- Unit tests for state, alias allocation and request dispatch.
- A short `relay/README.md` with the M1 commands and current limitations.
- Updates to `docs/design/relay-design.md` if implementation changes a decision.
- A note in the main README that the local relay is M1, not yet a conformant
  relay.

## Definition of done

M1 is done when the acceptance criteria pass on the host, the code is reviewed
for lock scopes and error handling, and the limitations are documented. The
relay must not be described as "MOQT conformant" at this point.

## Follow-ups

- M2: cache, TRACK_STATUS, FETCH/FETCH_OK, PUBLISH_DONE. Replace MOQtail in
  `demo.sh smoke` and test the ESP32 FETCH path.
- M3: multiple subscribers, REQUEST_UPDATE, discovery and filters.
- M4: fill, authorization, notifications and timeouts.
- M5: full relay conformance and upstream federation.
- M6: publish federation (local publishers to an upstream relay) is
  implemented. See [relay-m6.md](relay-m6.md).
- M7: the local relay is the demo default; host and federation smoke tests
  are implemented. See [relay-m7.md](relay-m7.md).
- M8: subgroup batching benchmark and the raw-object forwarding fast path
  are implemented. See [relay-m8.md](relay-m8.md).
- M9: cache TTL, configurable per-track limits and empty-track pruning are
  implemented. See [relay-m9.md](relay-m9.md).
- M10: live video batching with `--frames-per-group` is implemented. See
  [relay-m10.md](relay-m10.md).
- M11: ordered multiple-upstream failover is implemented. See
  [relay-m11.md](relay-m11.md).
- M12: pull-subscription reconnect after upstream GOAWAY is implemented. See
  [relay-m12.md](relay-m12.md).
- M13: the host-only WebTransport gateway spike is implemented. See
  [relay-m13.md](relay-m13.md).
- M14: the native QUIC 0-RTT spike is implemented behind `--enable-0rtt`.
  See [relay-m14.md](relay-m14.md).
- M15: 0-RTT upstream reconnect with 1-RTT fallback is implemented. See
  [relay-m15.md](relay-m15.md).
- M16: 0-RTT replay and cache hardening is implemented. See
  [relay-m16.md](relay-m16.md).
