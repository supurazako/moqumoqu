# moqumoqu-web

Small browser/Node TypeScript client for the Moqumoqu WebSocket bridge. This is
the first L0 SDK slice: it uses the bridge's JSON WebSocket protocol today and
keeps transport details isolated so a WebTransport transport can be added later.

## Build

```sh
npm install
npm run build
```

## API

```ts
import { connect } from "../../bindings/web/dist/index.js";

const client = await connect({ url: "ws://127.0.0.1:9001/", token });
client.onStatus((state) => console.log("bridge:", state));
client.onMessage((message) => {
  console.log(message.namespace, message.track, message.text);
});

await client.subscribe("moqumoqu", "vpl");
await client.publish("moqumoqu", "vpl", "hello");
```

- `connect(options?)`: connect and resolve once the WebSocket is open.
  - `url`: defaults to `ws(s)://<page-host>:9001/` in a browser, or
    `ws://127.0.0.1:9001/` in Node.
  - `token`: appended as `?token=...` when missing from `url`.
  - `reconnect` (default `true`): reconnect and re-subscribe after a drop.
- `client.publish(namespace, track, text)`: publish one text Object.
- `client.subscribe(namespace, track)` / `unsubscribe(...)`.
- `client.onMessage(fn)` / `onStatus(fn)`: return unsubscribe functions.
- `client.close()`: stop reconnecting and close the socket.

The current bridge protocol requires the track to exist before subscribing. The
default bridge target (`moqumoqu/vpl`) is created when the bridge connects to
the relay, so it works out of the box.

## Example app

From the repository root:

```sh
(cd bindings/web && npm install && npm run build)
./tools/dev-personal-web.sh
```

Open <http://127.0.0.1:8080/examples/personal-web/> in two tabs or on two
machines that can reach the bridge.

Current limitations: text-only JSON protocol; no pause/fetch/forward control
yet; uses `vpl-bridge`'s WebSocket JSON adapter. WebTransport is planned as the
first-class browser transport in the T1 milestone.
