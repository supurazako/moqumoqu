# moqumoqu

## Goal

Run a publisher and a subscriber on M5Stack Basic (ESP32).

A relay may be implemented as part of this project, but using an existing relay
implementation is also an option if time or effort is limited.

See the [M5Stack roadmap](docs/m5stack-roadmap.md) for working prototypes and planned features.

## Layout

- `moqumoqu/`: the MOQT draft-22 implementation
- `moqumoqu-client/`: reusable MOQT client foundation over raw QUIC with explicit `LocalPinned` (default), `Managed` (pinned + bearer token) and feature-gated `InsecureDev` security profiles, endpoint bootstrap, control-message framing, subgroup/object stream decoding, and a high-level `session` API (`Session`, `TrackPublisher`, `Subscription`) with request routing, bounded queues and QUIC keep-alive
- `moqumoqu-provision/`: dependency-free runtime device config validation and serial provisioning protocol
- [moqumoqu-esp](moqumoqu-esp/README.md): M5Stack device startup, Wi-Fi and pinned MOQT sessions (built with the firmware outside the host workspace)
- `moqumoqu-ffi/`: shared C ABI and build script for the Basic/Tab5 Rust static archives
- [arduino/Moqumoqu](arduino/Moqumoqu/README.md): Arduino library with prebuilt ESP32/ESP32-P4 archives and M5Unified example
- `tools/provision.py`: host provisioning tool for writing Wi-Fi/relay/pinned certificate, runtime options and optional auth token into device NVS over serial
- `firmware/`: ESP32 application for M5Stack Basic (built outside the workspace)
- `text-publisher/`: PC tool for publishing and subscribing to text tracks
- `quic-probe/`: small QUIC connectivity probe
- `interop-client/`: TAP test client for the MoQ interop runner, with a local
  relay runner (`run-local.sh`)
- `fuzz/`: out-of-workspace cargo-fuzz/libFuzzer targets for protocol parsers,
  relay auth policy and provisioning/NVS decoding
- `vpl-bridge/`: local WebSocket -> MOQT bridge for the first host-connected VPL prototype
- `vpl-demo/`: Blockly prototype page that sends text/clear commands to `vpl-bridge`

## Demo

See `demo/README.md` for the repeatable text demo (relay, certificate setup,
firmware configuration, and the PC subscriber).

## Status

MOQT draft-22 over raw QUIC. This is a non-relay endpoint subset (draft-22
Section 1.6), not a relay; relay conformance is the external relay's
responsibility. The library covers the control plane used by the demo, subgroup streams, publisher/subscriber priority, Location and Range
Filters, object datagrams, cached FETCH, fill fetch streams, namespace/track
discovery, delivery timeouts, padding, authorization-token framing and
caching, publisher-side FETCH, and LOC timestamp properties. The M5Stack Basic demo in this repository publishes and
subscribes to a text track; the separate video demo adds video, telemetry,
control, benchmark tracks, and a cache-join FETCH.

See [COMPATIBILITY.md](COMPATIBILITY.md) for the feature matrix against the
MOQtail reference client and the parity plan, and
[docs/security-model.md](docs/security-model.md) for the threat model and
security profiles. The [VPL and M5Stack library DX research](docs/vpl-and-m5stack-dx.md)
records the proposed high-level API direction and visual-programming survey.

## Tests

```sh
cargo test --workspace                 # codec, provision, conformance, security, parser robustness, relay
cargo test -p moqumoqu-client --features insecure-dev  # feature-gated InsecureDev profile test
python3 -m unittest discover -s tools -p 'test_*.py'
# Hardware-in-the-loop provisioning negative tests (erases NVS, reprovisions):
# python3 tools/provision_hil_check.py --port /dev/ttyACM0 --env-file firmware/.env
./interop-client/run-local.sh          # 9 TAP interop cases against the local relay
# Optional coverage-guided fuzzing (nightly + cargo-fuzz; see fuzz/README.md):
# cargo +nightly fuzz run moqt_parse -- -max_total_time=30
```

The draft-22 conformance, negative/security and deterministic parser tests are
separate from the interop TAP cases; see [CONFORMANCE.md](CONFORMANCE.md) and
`moqumoqu/tests/`. Fuzz targets live in [`fuzz/`](fuzz/README.md) outside the
workspace so stable tests stay lightweight. Device/media performance tests
live in the demo repository and are separate from Bad Apple playback tests.

## Relay

The demo uses the in-repo relay by default; set `RELAY_BIN` to use an external
MOQtail relay. The relay design is in [docs/relay-design.md](docs/relay-design.md)
and the milestones are in [docs/relay-goal.md](docs/relay-goal.md). M7 is
implemented in [`relay/`](relay/README.md) as a demo relay: cache, TRACK_STATUS,
FETCH/FETCH_OK, PUBLISH_DONE, discovery, multiple publishers and subscribers,
Range Filters, fill, auth framing, PUBLISH_STATE_NOTIFY, object and subgroup
timeouts, future track announcements, Track Property Filters, held
subscriptions, deduplication, namespace publishers, pull federation, M6
publish federation, local-relay demo defaults, the M8 subgroup forwarding
benchmark/fast path, M9 cache TTL/limits, M10 live video batching, M11
multi-upstream failover and M12 upstream reconnect. The nine interop-client
cases pass (see [`interop-client/README.md`](interop-client/README.md)), but
transport extensions and full relay meshes remain, so it is **not** advertised
as fully conformant.

Transport follow-up: [WebTransport and 0-RTT investigation](docs/transport-investigation.md).
The host-only M13 WebTransport gateway spike is implemented in
[`webtransport-gateway/`](webtransport-gateway/README.md); it is optional and
does not change the relay or firmware. M14 adds an experimental native QUIC
0-RTT path behind `--enable-0rtt`; M15 uses it for pull-subscription reconnect
with a 1-RTT fallback, and M16 waits for authentication before applying 0-RTT
requests, streams or datagrams.

Measured envelope (M5Stack Basic, display and client threads running):

| Object size | Publish time | Notes |
|---|---|---|
| up to 1 KiB | a few ms | recommended for interactive use |
| 8 KiB | about 350 ms | limited by the QUIC send window |
| 16 KiB | about 750 ms | free heap falls to about 11 KiB |
| larger | rejected | received objects over 16 KiB are dropped with a log |

Known limitations:

- The relay certificate is pinned and its validity period is not checked, so
  the device does not need a synchronized clock.
- The relay is an external implementation (MOQtail); no relay is included.
- WebTransport and 0-RTT are not implemented. GOAWAY is handled by
  reconnecting and reissuing FETCH/SUBSCRIBE, not by moving in-flight requests
  to a new session.
- Authorization Tokens have a session cache and alias resolution, and the
  relay supports an opt-in scoped-token policy (`--auth-file`); without that
  flag the local demo relay still accepts anonymous clients. Delivery-timeout
  enforcement covers the object send check, not the QUIC FIN/ack timer.
- SUBSCRIBE_NAMESPACE, SUBSCRIBE_TRACKS, range filters, fill, padding, and
  latency reporting are exercised by the host tools; the ESP32 demo uses
  NextObject and parses but does not display properties. The current MOQtail
  relay does not understand PUBLISH_STATE_NOTIFY, so the publisher sends it
  only with `--state-notify`.
- The main text firmware uses one track (`moqumoqu/text`) and one object per
  subgroup stream. The video demo uses several tracks and both subgroup and
  datagram delivery.
- The main text firmware starts one MOQT session at boot; the video demo
  reconnects on failure.
