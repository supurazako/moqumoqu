# moqumoqu-node

Rust core binding for Node.js/TypeScript using napi-rs. The
[local playground](../../apps/playground/README.md) uses this wrapper.

Current code is a technical spike: it exposes the local connection helper and
the first learner-facing `Relay` / `Track` / `Publisher` / `Subscription` API.

## Build

From this directory (`bindings/node`):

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
import { connectLocal } from "./dist/index.js";

const relay = await connectLocal();
const track = relay.track("demo", "groups");

const publisher = await track.publish();
const subscriber = await track.subscribe();

const groupId = await publisher.sendGroup(["hello", "MOQT"]);
const object = await subscriber.nextObject(3000);
console.log(groupId, object?.groupId, object?.objectId);
const cached = await subscriber.fetchGroup(groupId);
console.log(cached.map((item) => Buffer.from(item.data).toString()));
```

- `connectLocal(options?)` hides the local relay setup. It reads
  `MOQUMOQU_RELAY` (default `127.0.0.1:14600`), `MOQUMOQU_CERT_PATH`
  (required unless passed as `certPath`) and optional `MOQUMOQU_AUTH_TOKEN`.
- `connect({ relay, certPath, token? })` connects explicitly when needed.
- `relay.track(namespace, name)` returns a `Track`; `track.publish()` and
  `track.subscribe()` create a `Publisher` and a `Subscription`.
- `publisher.send(text | bytes)` publishes one Object in a new Group;
  `publisher.sendGroup(messages)` publishes several Objects in one Group.
  Both return the numeric Group ID.
- `subscription.nextObject(ms)` returns `{ groupId, objectId, data }` or
  `null` on timeout. `subscription.next(ms)` returns only the payload bytes.
- `subscription.fetchGroup(groupId)` (also on `Track`) asks the relay for the
  cached Objects in that Group and returns them as `{ groupId, objectId, data }`.
- `subscription.pause()` / `subscription.resume()` send REQUEST_UPDATE with
  `FORWARD=0/1` to stop or resume live forwarding.
