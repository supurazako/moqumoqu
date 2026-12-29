# VPL and UIFlow2 host bridge

`vpl-bridge` is an experimental local host bridge that connects block-based
frontends to MOQT:

- [Blockly page](../../examples/vpl-demo/README.md): sends `text ...` /
  `clear` commands from the browser over WebSocket, and handles device events.
- [UIFlow2 custom blocks and samples](../../examples/vpl-demo/uiflow/README.md):
  send HTTP commands/events to the bridge from M5Stack Basic or Tab5.
- `vpl-bridge` publishes the commands and device events to the relay and
  exposes HTTP publish/subscribe/poll endpoints.

## Endpoints

- WebSocket `ws://127.0.0.1:9001`: VPL commands (`text ...` / `clear`) and
  device event broadcasts.
- HTTP `0.0.0.0:9002`:
  - `POST /command` — VPL `text ...` / `clear` (plain text or JSON)
  - `POST /publish`, `/subscribe`, `/poll` — MOQT publish/subscribe over HTTP
  - `POST /event` — device event, broadcast to WebSocket clients and
    published on `moqumoqu/vpl-events`
  - `GET /health`, `/status`

The HTTP/WebSocket endpoints are open by default for local demos. For a
shared LAN, set `VPL_BRIDGE_TOKEN` or `--token`; see the
[Blockly page README](../../examples/vpl-demo/README.md) for the bearer/query
token details and `--http-bind`/`--ws-bind` options.

## Quick start

From the repository root:

```sh
cargo build -p relay -p vpl-bridge

RUST_LOG=info ./target/debug/relay \
  --bind 0.0.0.0:14434 \
  --identity-dir ~/moqumoqu-relay

./target/debug/vpl-bridge \
  --relay 127.0.0.1:14434 --cert ~/moqumoqu-relay/relay-cert.der

python3 -m http.server 8000 --directory examples/vpl-demo
```

Open <http://127.0.0.1:8000/>. The Blockly page loads Blockly from unpkg.com,
so the first load needs network access. See the
[Blockly page README](../../examples/vpl-demo/README.md) for the private
device-agent workflow and the
[UIFlow2 README](../../examples/vpl-demo/uiflow/README.md) for device setup.

UIFlow2 custom blocks use the experimental `alpha2` format; treat this path as
a development integration. Keep it on a trusted LAN and do not commit
generated sketches or credentials.
