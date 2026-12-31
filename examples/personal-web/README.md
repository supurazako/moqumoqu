# Personal web stream example

Minimal browser frontend for the Moqumoqu WebSocket bridge and TypeScript SDK.
It subscribes to `moqumoqu/vpl`, publishes messages with a random local name,
and shows incoming messages from other tabs/devices.

## Run

From the repository root:

```sh
(cd bindings/web && npm install && npm run build)
./tools/dev-personal-web.sh
```

Open <http://127.0.0.1:8080/examples/personal-web/> in two tabs.

Query parameters:

- `?bridge=host:port`: override the bridge WebSocket address (default: current
  page host on port 9001).
- `?token=<token>`: bridge token when `vpl-bridge --token` is enabled.
- `?namespace=...&track=...`: use another track (publish once first if the track
  does not exist on the relay yet).
