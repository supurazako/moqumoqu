# moqumoqu-web

Small browser TypeScript SDK for Moqumoqu. The primary transport speaks MOQT
draft-22 directly over WebTransport; MOQT encoding/decoding lives in the Rust
`moqumoqu` crate compiled to WebAssembly.

The API has progressive layers:

- **L0 app API**: `connect`, `channel`, `channel.onMessage`, `channel.publish`.
  No MOQT, transport or certificate vocabulary.
- **L1 MOQT API**: `connectMoqt` / `MoqtSession` with `publishTrack`,
  `publish`, `subscribe`, `unsubscribe`, `onMessage`, `onStatus`, `close`.
- **Legacy bridge**: `connectBridge` / `BridgeClient` for the old
  `vpl-bridge` JSON WebSocket path. This is not the default transport.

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

## L0 quick start

```ts
import { connect } from "../../bindings/web/dist/index.js";

const client = await connect({
  url: "https://127.0.0.1:14435/",
  token: optionalRelayToken,
});
client.onStatus((state) => console.log("status:", state));

const chat = await client.channel("text");
chat.onMessage((message) => {
  console.log(message.channel, message.text, message.groupId);
});
await chat.publish("hello");
```

- `connect({ url, token?, serverCertificateHashes? })`: connect and complete
  SETUP.
  - `url`: WebTransport endpoint URL. The gateway or relay must select the
    `moqt-22` WebTransport subprotocol.
  - `token`: optional bearer token for a relay started with `--auth-file`.
    Send it as a MOQT `AUTHORIZATION_TOKEN` on PUBLISH and SUBSCRIBE requests.
    Leave it unset for anonymous local development. A viewer-only client uses
    `channel(name, { publish: false })`; the relay still enforces the token's
    permissions even if the SDK restriction is bypassed.
  - `serverCertificateHashes`: rarely needed at L0. On a loopback endpoint with
    a loopback page, the SDK automatically fetches `./cert.der` next to the page
    and uses its SHA-256 hash for local development. Real deployments use a
    normal CA-issued HTTPS certificate and need no hash.
- `client.channel(name, options?)`: open a channel (default mapping:
  namespace `moqumoqu`, track `name`). By default it both publishes and
  subscribes so participants can exchange messages.
  - `{ publish: false }`: viewer-only (requires an existing publisher/track
    and subscribe permission when relay auth is enabled).
  - `{ subscribe: false }`: publisher-only.
  - Returns `MoqumoquChannel` with `name`, `onMessage(listener)`, `publish(text)`,
    `publishBytes(bytes)`, and `close()`.
  - The text API is unchanged. `publishBytes(Uint8Array)` sends a raw binary
    Object, and `ChannelMessage.bytes` carries the raw Object bytes alongside
    the decoded `text` on the WebTransport path.
  - Messages that arrive before the first `onMessage` listener is attached are
    buffered (up to the 32 most recent) and replayed to that first listener.
    Later listeners only receive messages from when they subscribe.
  - `channel.close()` is idempotent: it stops delivery to that channel and
    releases its share of the underlying track subscription. Other open
    channels are unaffected; the L1 subscription is cancelled only when the
    last subscribed channel for that name closes. A closed channel throws on
    further `onMessage` calls and rejects `publish`; `client.channel(name)` can
    be used to reopen it. Published tracks remain advertised until the session
    closes.
- `client.onStatus(fn)` / `client.close()`: connection state and shutdown.
  `client.close()` also closes all open channels.
- `client.moqt`: underlying L1 `MoqtSession` escape hatch.
- Messages (`ChannelMessage` at L0, `MoqumoquMessage` at L1) include
  `groupId` on the WebTransport path.

## L1 MOQT API

```ts
import {
  connectMoqt,
  sha256CertificateHash,
} from "../../bindings/web/dist/index.js";

const session = await connectMoqt({
  url: "https://127.0.0.1:14435/",
  token: optionalRelayToken,
});
session.onStatus((state) => console.log("status:", state));
session.onMessage((message) => {
  console.log(message.namespace, message.track, message.text);
});

await session.publishTrack("moqumoqu", "text");
await session.subscribe("moqumoqu", "text");
await session.publish("moqumoqu", "text", "hello");
```

- `publishTrack(namespace, track)`: send PUBLISH once and keep the track open
  for subsequent Objects. Concurrent calls for the same track share one
  in-flight request.
- `publish(namespace, track, text)`: lazily publish the track if needed, then
  send one UTF-8 text Object on a new unidirectional subgroup stream.
- `publishBytes(namespace, track, bytes)`: same as `publish`, but sends the
  `Uint8Array` payload without text encoding. Received messages include the raw
  payload in `message.bytes` in addition to `message.text` for compatibility.
- `subscribe(namespace, track)` / `unsubscribe(...)`: subscribe/cancel.
  Concurrent `subscribe` calls for the same track share one in-flight request;
  failed requests are cleared so they can be retried.
- `onMessage(fn)` / `onStatus(fn)`: register listeners; return removal
  functions.
- `token`: optional bearer token sent as `AUTHORIZATION_TOKEN` with PUBLISH
  and SUBSCRIBE requests.
- `serverCertificateHashes`: explicit hashes when needed (for example a
  non-loopback dev cert); use `sha256CertificateHash(der)` to compute one.

## Legacy bridge

```ts
import { connectBridge } from "../../bindings/web/dist/index.js";

const client = await connectBridge({ url: "ws://127.0.0.1:9001/", token });
```

`vpl-bridge` compatibility only; new apps should use L0/L1.

## Example app

From the repository root:

```sh
(cd bindings/web && npm install && npm run build)
./tools/dev-personal-web.sh
```

Open <http://127.0.0.1:8080/examples/personal-web/> in two tabs or on two
machines that can reach the gateway. The same launcher prints URLs for the
[live video example](../../examples/live-video/README.md), which publishes raw
binary 1-bit frames on `moqumoqu/video`.

Current limitations: UTF-8 text and raw binary Objects only (no media codecs),
single-field namespaces, one Object per subgroup stream, no
datagrams/fetch/reconnect yet, no WSS/MOQT fallback yet, and browser
WebTransport needs subprotocol negotiation support (Chromium 143+ or Firefox
155+).
