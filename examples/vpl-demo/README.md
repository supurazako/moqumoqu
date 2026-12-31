# Blockly VPL prototype

Experimental host-connected VPL slice. The public repository contains the
Blockly page and UIFlow2 samples; the device VPL agents below live in the
private companion `moqumoqu-demos` checkout. For the UIFlow2 host-bridge path,
start with [`uiflow/README.md`](uiflow/README.md).

## Browser-only two-tab demo

No M5Stack is needed for the first pub/sub demo.

1. Start the relay and `vpl-bridge` (see [Run](#run) below).
2. Serve this directory:
   ```sh
   python3 -m http.server 8000 --directory examples/vpl-demo
   ```
3. Open <http://127.0.0.1:8000/> in two browser tabs and press **Run** in each.
   Each tab subscribes to `moqumoqu/vpl` (the bridge's default track) and
   publishes `Hello MOQ from VPL`; the other tab receives it in the **Messages**
   panel and through its `when message arrives` blocks.
4. Edit the namespace, track, or text in the blocks, or add more MOQ blocks
   from the toolbox. To use another namespace/track from a fresh relay, publish
   once before subscribing (or start the bridge with `--namespace` / `--track`
   matching the block fields). The page connects to `ws://<page-host>:9001/`
   by default. Use `?bridge=<host:port>` to point at another bridge and
   `?token=<token>` when the bridge has token authentication enabled.

### Browser WebSocket pub/sub protocol

In addition to the legacy plain-text `text ...` / `clear` commands, the
bridge accepts JSON messages on the WebSocket:

- `{"type":"publish","namespace":"demo","track":"chat","text":"hello"}`
  publishes one Object and replies with an `ack` message.
- `{"type":"subscribe","namespace":"demo","track":"chat"}` subscribes this
  WebSocket client to the track. Each delivered Object is pushed as
  `{"type":"message","namespace":"demo","track":"chat","text":"hello"}`.
- `{"type":"unsubscribe","namespace":"demo","track":"chat"}` stops pushes to
  this client.

Multiple WebSocket clients can subscribe to the same track and each receives
its own copy of delivered Objects. `namespace` and `track` are optional and
default to the bridge's configured target.

```text
Blockly page (browser)
        |  WebSocket: text <message> / clear, JSON publish / subscribe
        v
vpl-bridge (host, existing MOQT client)
        |  MOQT PUBLISH on moqumoqu/vpl
        v
relay -> M5Stack Tab5 VPL agent (subscribes and renders text)

M5Stack Basic (UIFlow2) -- HTTP POST /event --> vpl-bridge
        |  WebSocket broadcast: event:<name>
        v
Blockly page: "when device event <name>" blocks
```

The browser page uses Blockly from unpkg.com, so the first prototype needs
network access to load the editor. The bridge exposes a local WebSocket on
`ws://127.0.0.1:9001` and a LAN HTTP endpoint on `0.0.0.0:9002` for UIFlow2:

- `POST /command` with plain text (`text ...` / `clear`) or JSON
  `{"command":"text ..."}` / `{"command":"clear"}`
- `POST /publish` JSON `{"namespace":"demo","track":"chat","text":"..."}`
- `POST /subscribe` / `POST /poll` JSON `{"namespace":"demo","track":"chat"}`
- `POST /event` JSON `{"name":"button_a"}` or
  `{"name":"button_a","value":"1"}` broadcasts `event:button_a` /
  `event:button_a=1` to connected WebSocket clients and publishes the same
  string on the MOQT event track (`moqumoqu/vpl-events` by default;
  `--event-track` overrides it)
- `GET /health` and `GET /status`

Use `--http-bind <addr:port>` to change the HTTP address; the WebSocket
listener defaults to `127.0.0.1:9001` and can be exposed with
`--ws-bind 0.0.0.0:9001` when the browser is on another LAN machine.

By default the HTTP/WebSocket endpoints are unauthenticated for local demos.
For a shared LAN, set a token with `VPL_BRIDGE_TOKEN` (or `--token`; use
16-256 visible ASCII characters, for example `openssl rand -hex 16`):

```sh
VPL_BRIDGE_TOKEN=$(openssl rand -hex 16) ./target/debug/vpl-bridge \
  --relay 127.0.0.1:14434 --cert ~/moqumoqu-relay-cert.der \
  --http-bind 0.0.0.0:9002 --ws-bind 0.0.0.0:9001
```

With a token enabled, HTTP requests need `Authorization: Bearer <token>`,
WebSocket clients need `?token=<token>` on the WebSocket URL, and the Blockly
page can be opened as `http://<host>:8000/?token=<token>`. The UIFlow2
`connect bridge` block has an optional token field. See
[`uiflow/README.md`](uiflow/README.md) for the UIFlow2 Basic sample projects
and the `Moqumoqu.m5b2` custom block package.

### Device-to-VPL events

The Blockly page has a `when device event %1` hat block. A device can trigger
it with the UIFlow2 `send event` block (`POST /event`):

1. Start the relay and `vpl-bridge`, then serve/open this page (for example
   `python3 -m http.server 8000 --directory examples/vpl-demo` and open
   <http://127.0.0.1:8000/>).
2. Run `uiflow/moqumoqu_vpl_event_basic.m5f2` on Basic (edit the
   `connect bridge` host to the PC's LAN IP). Buttons A/B/C send
   `button_a`/`button_b`/`button_c`.
3. Press button A. The bridge broadcasts `event:button_a=1` to the browser
   and publishes it on `moqumoqu/vpl-events`. Add a `when device event
   button_a` hat block in the workspace; its handler can use `show text` or
   `show event value` to publish `text Button A pressed` / `text 1` on
   `moqumoqu/vpl`. The browser footer shows the bridge reply; subscribers
   receive `event:button_a=1` on `moqumoqu/vpl-events` and the text commands
   on `moqumoqu/vpl`.

## Run

Assumes the two checkouts are siblings (`moqumoqu/` and
`moqumoqu-demos/bad-apple/`).

Terminal 1 - relay (or reuse a running local relay) from the `moqumoqu`
checkout:

```sh
cargo run -p relay -- \
  --bind 0.0.0.0:14434 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem
```

Terminal 2 - local bridge, from `moqumoqu-demos/bad-apple/` (source the
device `.env` for relay address and certificate; `QUIC_AUTH_TOKEN` is
optional and read from the environment):

```sh
set -a
. firmware-tab5/.env
set +a
../moqumoqu/target/debug/vpl-bridge
```

Build it once from the `moqumoqu` checkout with
`cargo build -p vpl-bridge`.

Terminal 3 - serve this directory and open the page in a browser:

```sh
python3 -m http.server 8000 --directory examples/vpl-demo
# open http://127.0.0.1:8000/
```

Flash and start the Tab5 VPL agent from `moqumoqu-demos/bad-apple/`:

```sh
(cd firmware-tab5 && cargo build --bin firmware-tab5-vpl)
# flash target/riscv32imafc-esp-espidf/debug/firmware-tab5-vpl the same way as
# firmware-tab5 (bootloader, partitions.csv, --flash-size 16mb), then reset.
```

Both the bridge and the Tab5 agent use `moqumoqu-client`'s high-level
`Session` API; high-level sessions enable QUIC keep-alive so an idle bridge can
wait for the first command without the 30-second QUIC idle timeout. The bridge
keeps its WebSocket listener up and retries/re-publishes the relay track when
the session ends, while commands return `error: relay not connected` until it
is back. The Tab5 agent renders a disconnected state and retries after its
session ends; an abruptly lost relay can take up to the QUIC idle timeout
(~30s) to be noticed.

The Basic agent is built the same way from the demo repository:

```sh
(cd firmware && cargo build --bin firmware-vpl)
# flash target/xtensa-esp32-espidf/debug/firmware-vpl as the Basic app image
```

Start the bridge before the device so the `moqumoqu/vpl` track exists; the
device subscribes with NextObject and retries every 2 seconds. Wait for the
device monitor to show `Subscribed to VPL track`, then press **Run** in the
Blockly page (or send commands over a WebSocket client). The agent logs
`VPL command: ...` and renders `text <message>` / `clear` on the board
display. Restore the normal `firmware-tab5` / Basic firmware afterwards to
return to Bad Apple playback.
