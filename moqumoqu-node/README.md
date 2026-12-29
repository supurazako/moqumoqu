# moqumoqu-node

Rust core binding for Node.js/TypeScript using napi-rs.

Current code is a technical spike: it exposes the low-level `connect` /
`publish` / `subscribe` primitives that the playground builds on.

## Build

```sh
npm install
npm run build:native
npm run build
```

`build:native` runs `cargo build -p moqumoqu-node` from the repository root and
copies the shared library to `moqumoqu-node.node`. `build` compiles the
TypeScript wrapper to `dist/`.

## TypeScript API (spike)

```ts
import { connect } from "./dist/index.js";

const relay = await connect({
  relay: "127.0.0.1:14600",
  certPath: "/path/to/relay-cert.der",
});
const publisher = await relay.publish("demo", "live");
const subscriber = await relay.subscribe("demo", "live");
await publisher.send(Buffer.from("hello"));
const message = await subscriber.next(3000);
```
