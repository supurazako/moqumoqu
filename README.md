# moqumoqu

MOQT draft-22 over QUIC in Rust, with an Arduino library for M5Stack Basic and
Tab5, Node.js/TypeScript bindings, and a local playground for learning MOQT.

Supported hardware is deliberately limited to **M5Stack Basic** and
**M5Stack Tab5** for Arduino/ESP work.

## Start here

### Arduino (Basic / Tab5) — `v0.1.1`

- [Arduino library guide](arduino/Moqumoqu/README.md)
- [Release zip](https://github.com/supurazako/moqumoqu/releases/download/v0.1.1/Moqumoqu-0.1.1.zip)
  (SHA-256 `bf6113bca39e2f680f083157899d116403afec6b5fc75582998dc2aee4f86981`)
- Standalone library repository:
  <https://github.com/supurazako/moqumoqu-arduino>

The library ships prebuilt ESP32 and ESP32-P4 Rust archives, so sketches do not
need a Rust toolchain. Upload `TextNotify`, then provision Wi-Fi, relay address
and pinned relay certificate over USB with Web Serial. No eFuse, Flash
Encryption or NVS encryption is performed; borrowed boards stay reversible.

### Learn MOQT locally — TypeScript playground (Lessons 1–5)

- [Playground guide](apps/playground/README.md)

Lesson 1 shows one text publish going through the local relay to two
subscribers (fan-out). Lesson 2 sends multiple Objects in one Group and shows
their Group/Object IDs. Lesson 3 demonstrates a late-joining subscriber missing
earlier generated frames and fetching a cached Group from the relay with
`fetchGroup()`. Lesson 4 pauses and resumes live forwarding for one subscriber
while the other keeps receiving. Lesson 5 uses a token-protected relay to show
scoped publish/subscribe authorization. Each page pairs the interactive demo
with equivalent TypeScript. A Node/TS server runs the Rust core through the Node
binding and streams lesson events to the browser over SSE; the browser does
not speak MOQT directly yet.

### Browser WebTransport SDK — experimental

- [Personal web stream example](examples/personal-web/README.md)
- [Live video example](examples/live-video/README.md)
- [Embed live video viewer quickstart](examples/live-video/embedding.md)
- [Share a stream over the internet](docs/guides/share.md)
- [TypeScript SDK](bindings/web/README.md)

The browser SDK speaks MOQT draft-22 directly over WebTransport using the Rust
codecs compiled to WebAssembly. `tools/dev-personal-web.sh` starts the relay,
the temporary `webtransport-gateway` and the sample pages with a local
short-lived certificate. The live video page publishes a generated moving
canvas as binary 1-bit Objects on `moqumoqu/video` for a separate browser
viewer. WSS/MOQT fallback and direct relay WebTransport are not implemented
yet.

### VPL / UIFlow2 — experimental

- [VPL and UIFlow2 guide](docs/guides/vpl-and-uiflow.md)
- [Blockly page](examples/vpl-demo/README.md)
- [UIFlow2 custom blocks and samples](examples/vpl-demo/uiflow/README.md)
- Release downloads:
  - [UIFlow2 custom blocks and samples zip](https://github.com/supurazako/moqumoqu/releases/download/v0.1.2/Moqumoqu-UIFlow-0.1.2.zip)
  - [macOS Apple Silicon local stack (relay + vpl-bridge)](https://github.com/supurazako/moqumoqu/releases/download/v0.1.2/Moqumoqu-macOS-arm64-0.1.2.zip)

`vpl-bridge` connects a Blockly page and UIFlow2 programs on Basic/Tab5 to the
relay over WebSocket/HTTP. UIFlow2 custom blocks use the experimental `alpha2`
format; the bridge is a local-demo convenience, with optional token auth.

### Local relay and host tools

- [Relay quick start](docs/guides/relay.md)
- [Relay reference](crates/relay/README.md)

The in-repository relay is a **demo relay** with cache, FETCH, discovery,
federation, token policy and reconnect features. It is not advertised as a
fully conformant relay. `text-publisher` provides PC text publish/subscribe.

## Repository map

```text
crates/          Rust workspace crates (protocol, client, relay, tools)
bindings/node/   napi-rs addon + TypeScript wrapper
bindings/web/    Browser TypeScript SDK (MOQT over WebTransport + WASM)
apps/playground/ Local TypeScript playground
arduino/         Arduino library, prebuilt archives and browser tools
examples/        Blockly VPL page and UIFlow2 samples
firmware/        Basic ESP-IDF example (outside host workspace)
docs/            Guides, design records and research notes
tools/           Provisioning/config helper scripts and tests
demo/            Legacy text demo scripts
fuzz/            cargo-fuzz targets (outside host workspace)
```

## Status and security

MOQT draft-22 over native QUIC is the default path. The client core covers the
control plane, subgroup/object streams, priorities, filters, datagrams, cached
FETCH, discovery, delivery timeouts, padding and authorization-token framing.
The browser SDK uses the temporary host-only WebTransport gateway; the
gateway and experimental 0-RTT relay path are not part of the Arduino runtime.
WSS/MOQT fallback for the browser SDK is still planned.

The default configuration targets a **trusted local LAN and development/demo
use**:

- Devices pin a self-signed relay certificate without checking its validity
  period; anonymous relay access is the default unless `--auth-file` is set.
- `vpl-bridge` HTTP/WebSocket endpoints are open unless a token is configured.
- Wi-Fi/relay/certificate settings in NVS are **not encrypted**.
- Flash encryption, Secure Boot and eFuse changes are intentionally not
  performed by the provided tools.

See the [security model](docs/design/security-model.md),
[compatibility](docs/design/compatibility.md),
[conformance notes](docs/design/conformance.md) and the
[documentation index](docs/README.md) for details and known limits.

## Development checks

```sh
cargo test --workspace
cargo test -p moqumoqu-client --features insecure-dev
python3 -m unittest discover -s tools -p 'test_*.py'
./crates/interop-client/run-local.sh
```

Arduino Basic/Tab5 compilation checks and Python tests run in CI; see
[.github/workflows/ci.yml](.github/workflows/ci.yml).

## Releases and license

Versioned snapshots and the Arduino library zip are on
[GitHub Releases](https://github.com/supurazako/moqumoqu/releases). See
[CHANGELOG.md](CHANGELOG.md).

Licensed under either of MIT or Apache License, Version 2.0 at your option
(`MIT OR Apache-2.0`). See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).
