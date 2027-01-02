# moqumoqu-web

Small browser TypeScript SDK for Moqumoqu. The primary transport speaks MOQT
draft-22 directly over WebTransport; MOQT encoding/decoding lives in the Rust
`moqumoqu` crate compiled to WebAssembly.

The legacy JSON-over-WebSocket adapter for `vpl-bridge` remains available as
`connectBridge` / `BridgeClient`, but it is a compatibility path for existing
VPL/UIFlow setups, not the default library transport.

## Build

Prerequisites: Rust with the `wasm32-unknown-unknown` target, and
`wasm-bindgen-cli` matching the crate version (0.2.130).

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
cd bindings/web
npm install
npm run build
```

`npm run build` builds `crates/moqumoqu-wasm`, runs `wasm-bindgen --target web`
into the git-ignored `src/wasm/`, compiles TypeScript into `dist/`, and copies
the generated WASM glue to `dist/wasm/`.

## API

```ts
import {
  connect,
  sha256CertificateHash,
} from "../../bindings/web/dist/index.js";

const hash = await sha256CertificateHash(await (await fetch("./cert.der")).arrayBuffer());
const client = await connect({
  url: "https://127.0.0.1:14435/",
  serverCertificateHashes: [{ algorithm: "sha-256", value: hash }],
});

client.onStatus((state) => console.log("status:", state));
client.onMessage((message) => {
  console.log(message.namespace, message.track, message.text);
});

await client.publishTrack("moqumoqu", "text");
await client.subscribe("moqumoqu", "text");
await client.publish("moqumoqu", "text", "hello");
```

- `connect(options)`: connect and complete MOQT SETUP over WebTransport.
  - `url`: WebTransport endpoint URL (for example
    `https://127.0.0.1:14435/`). The gateway or relay must select the `moqt-22`
    WebTransport subprotocol.
  - `serverCertificateHashes`: optional SHA-256 hashes for short-lived local
    dev certificates; omit when using a normal CA-issued HTTPS certificate.
  - Negotiated transport: WebTransport. The legacy bridge is separate:
    `connectBridge({ url, token })` / `BridgeClient`.
- `client.publishTrack(namespace, track)`: send PUBLISH once and keep the track
  open for subsequent Objects.
- `client.publish(namespace, track, text)`: lazily publish the track if needed,
  then send one text Object on a new unidirectional subgroup stream.
- `client.subscribe(namespace, track)` / `unsubscribe(...)`: request and cancel
  a text subscription. The track must exist (publish it first, or have another
  publisher on the relay).
- `client.onMessage(fn)` / `onStatus(fn)`: register listeners; return removal
  functions.
- `client.close()`: close the WebTransport session.

`MoqumoquMessage` includes `groupId` on the WebTransport path. Current
limitations: text Objects only, single-field namespaces, one Object per
subgroup stream, no datagrams/fetch/reconnect yet, and browser WebTransport
needs a browser with subprotocol negotiation support (Chromium 143+ or
Firefox 155+). No WSS/MOQT fallback is implemented yet.

## Example app

From the repository root:

```sh
(cd bindings/web && npm install && npm run build)
./tools/dev-personal-web.sh
```

Open <http://127.0.0.1:8080/examples/personal-web/> in two tabs or on two
machines that can reach the gateway.
