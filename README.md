# moqumoqu

MOQT draft-22 over QUIC for M5Stack Basic (ESP32) and Tab5 (ESP32-P4),
including a reusable Rust client core, an Arduino C++ library, a local demo
relay, serial/Web Serial provisioning, and host-connected VPL/UIFlow2
prototypes.

Supported hardware is deliberately limited to **M5Stack Basic** and
**M5Stack Tab5** for now.

## Quick start

### Arduino library

See [arduino/Moqumoqu/README.md](arduino/Moqumoqu/README.md).

Release zip: [Moqumoqu-0.1.1.zip](https://github.com/supurazako/moqumoqu/releases/download/v0.1.1/Moqumoqu-0.1.1.zip)
(SHA-256 `bf6113bca39e2f680f083157899d116403afec6b5fc75582998dc2aee4f86981`). Also published as a standalone Arduino library
repository at <https://github.com/supurazako/moqumoqu-arduino>.
Install it with Arduino IDE's **Sketch → Include Library → Add .ZIP
Library**, or:

```sh
arduino-cli lib install --zip-path Moqumoqu-0.1.1.zip
```

- Install `arduino/Moqumoqu` (or the release zip) as an Arduino library
  (prebuilt ESP32 and ESP32-P4 archives are included; no Rust toolchain is
  needed for sketches).
- Upload the `TextNotify` example once, then provision Wi-Fi, relay address
  and pinned relay certificate over USB with `tools/provision.html`
  (Chrome/Edge Web Serial). Hold button A while resetting to clear stored
  settings and re-enter provisioning mode.
- For development without NVS, `tools/moqumoqu-config-generator.html`
  generates a self-contained sketch. Keep credentials in NVS for field
  devices.
- Supported stack: Arduino-ESP32 3.3.13, M5Unified/M5GFX 0.3.1, archives
  built with ESP-IDF v5.5.7.

### Relay and host tools

The in-repository demo relay can create its own identity, key and certificate
on first run and serves the public certificate over HTTP for browser setup:

```sh
cargo build -p relay -p vpl-bridge -p text-publisher

RUST_LOG=info ./target/debug/relay \
  --bind 0.0.0.0:14434 \
  --identity-dir ~/moqumoqu-relay
```

The relay logs a short setup code derived from the certificate fingerprint;
browser setup tools on another computer require that code, while tools on the
same computer can fetch the certificate over localhost. Explicit
`--cert-file`/`--key-file` options are still supported.

Text publish/subscribe tools:

```sh
./target/debug/text-publisher publish \
  --server 127.0.0.1:14434 --cert ~/moqumoqu-relay-cert.der \
  --namespace demo --track message

./target/debug/text-publisher subscribe \
  --server 127.0.0.1:14434 --cert ~/moqumoqu-relay-cert.der \
  --namespace demo --track message
```

### VPL / UIFlow2 host bridge

`vpl-bridge` publishes WebSocket/HTTP commands and device events to MOQT:

- WebSocket `ws://127.0.0.1:9001`: browser VPL commands (`text ...` / `clear`)
- HTTP `0.0.0.0:9002`:
  - `POST /command` — VPL `text ...` / `clear`
  - `POST /publish`, `/subscribe`, `/poll` — MOQT publish/subscribe over HTTP
  - `POST /event` — device event, broadcast to WebSocket clients and
    published on `moqumoqu/vpl-events`
  - `GET /health`, `/status`

See [vpl-demo/README.md](vpl-demo/README.md) and
[vpl-demo/uiflow/README.md](vpl-demo/uiflow/README.md) for the Blockly page,
UIFlow2 custom blocks (`Moqumoqu.m5b2`), and Basic samples. UIFlow2 custom
blocks are experimental (`alpha2` format) and the HTTP bridge is a local
demo convenience.

## Layout

- `moqumoqu/`: MOQT draft-22 wire codecs, control messages, streams and
  datagrams
- `moqumoqu-client/`: reusable client foundation over QUIC with `LocalPinned`
  (default), `Managed` (pinned + bearer token) and feature-gated `InsecureDev`
  profiles, endpoint bootstrap, and the high-level `session` API (`Session`,
  `TrackPublisher`, `Subscription`) with request routing, bounded queues and
  QUIC keep-alive
- `moqumoqu-provision/`: dependency-free runtime config validation and serial
  provisioning protocol
- `moqumoqu-esp/`: M5Stack device startup, Wi-Fi and pinned MOQT sessions
  (built with firmware outside the host workspace)
- `moqumoqu-ffi/`: shared C ABI and archive build script for Basic/Tab5
- `arduino/Moqumoqu/`: Arduino library, prebuilt archives, examples and
  browser provisioning/config tools
- `relay/`: local demo relay with cache, FETCH, discovery, federation,
  authorization policy and certificate setup helpers
- `tools/`: provisioning/config helper scripts and tests
- `firmware/`: Basic ESP-IDF text application (outside the host workspace)
- `text-publisher/`: PC text track publish/subscribe tool
- `vpl-bridge/`, `vpl-demo/`: host bridge, Blockly VPL page and UIFlow2
  samples
- `live-demo/`: host/browser live streaming recipe (`live-publisher` +
  `live-viewer`, generated JPEG test pattern over MOQT)
- `quic-probe/`, `interop-client/`, `fuzz/`: connectivity, interop and fuzz
  tools
- `webtransport-gateway/`: host-only experimental WebTransport gateway

## Releases

See [GitHub Releases](https://github.com/supurazako/moqumoqu/releases) for
versioned source snapshots and the Arduino library zip.

## Status

MOQT draft-22 over raw QUIC. The client core covers the control plane,
subgroup/object streams, publisher/subscriber priority, Location and Range
Filters, object datagrams, cached FETCH, fill fetch streams, namespace/track
discovery, delivery timeouts, padding, authorization-token framing and
caching, publisher-side FETCH, and LOC timestamp properties.

The in-repo `relay/` is a demo relay (cache, TRACK_STATUS, FETCH/FETCH_OK,
PUBLISH_DONE, discovery, Range Filters, fill, auth policy, federation and
reconnect features). It passes the local interop cases but is **not**
advertised as fully conformant; set `RELAY_BIN` to use an external relay.

See [COMPATIBILITY.md](COMPATIBILITY.md), [CONFORMANCE.md](CONFORMANCE.md),
[docs/security-model.md](docs/security-model.md),
[docs/m5stack-cpp.md](docs/m5stack-cpp.md),
[docs/provisioning-dx.md](docs/provisioning-dx.md),
[docs/uiflow-integration.md](docs/uiflow-integration.md), and
[docs/vpl-and-m5stack-dx.md](docs/vpl-and-m5stack-dx.md) for details.

## Tests

```sh
cargo test --workspace
cargo test -p moqumoqu-client --features insecure-dev
python3 -m unittest discover -s tools -p 'test_*.py'
./interop-client/run-local.sh
# Optional: cargo +nightly fuzz run moqt_parse -- -max_total_time=30
```

Arduino compilation checks (Basic and Tab5) are also run in CI; see
[.github/workflows/ci.yml](.github/workflows/ci.yml).

## Security and deployment scope

The default relay/setup/bridge configuration is intended for a **trusted local
LAN and development/demo use**:

- The device pins a self-signed relay certificate and does not check its
  validity period, so it does not need a synchronized clock.
- The relay's setup HTTP listener serves the public certificate and browser
  tools; remote browser tools require the printed setup code. Use
  `--no-cert-http` to disable it.
- The relay accepts anonymous clients unless `--auth-file` is configured.
  Managed deployments should enable scoped tokens.
- `vpl-bridge` HTTP and WebSocket endpoints are open by default for local
  demos; set `VPL_BRIDGE_TOKEN` (or `--token`) to require bearer/query token
  authentication on shared LANs, and bind them only to a trusted network.
- Device Wi-Fi/relay/certificate settings in NVS are **not encrypted**.
  Flash/NVS encryption and eFuse changes are intentionally not performed,
  especially on borrowed hardware.
- UIFlow2 custom blocks use the experimental `alpha2` format and generated
  code embeds the Python wrapper; treat them as a development integration.

Known technical limitations:

- The relay is a demo implementation, not a fully conformant relay.
- WebTransport/0-RTT support is an experimental host-only path behind
  `--enable-0rtt`; it is not part of the Arduino device runtime.
- Authorization tokens have a session cache and alias resolution; delivery
  timeout enforcement covers the object send check, not the QUIC FIN/ack
  timer.
- The Basic text firmware uses one track and one object per subgroup stream.
- SUBSCRIBE_NAMESPACE, SUBSCRIBE_TRACKS, range filters, fill, padding and
  latency reporting are exercised by host tools; the ESP32 text example uses
  NextObject and parses but does not display properties.

## License

Licensed under either of MIT or Apache License, Version 2.0 at your option
(`MIT OR Apache-2.0`). See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).
