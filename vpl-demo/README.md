# Blockly VPL prototype

This is the first host-connected VPL slice:

```text
Blockly page (browser)
        |  WebSocket: text <message> / clear
        v
vpl-bridge (host, existing MOQT client)
        |  MOQT PUBLISH on moqumoqu/vpl
        v
relay -> M5Stack Tab5 VPL agent (subscribes and renders text)
```

The browser page uses Blockly from unpkg.com, so the first prototype needs
network access to load the editor. The bridge exposes a local WebSocket on
`ws://127.0.0.1:9001` and a LAN HTTP endpoint on `0.0.0.0:9002` for UIFlow2:

- `POST /command` with plain text (`text ...` / `clear`) or JSON
  `{"command":"text ..."}` / `{"command":"clear"}`
- `POST /publish` JSON `{"namespace":"demo","track":"chat","text":"..."}`
- `POST /subscribe` / `POST /poll` JSON `{"namespace":"demo","track":"chat"}`
- `GET /health` and `GET /status`

Use `--http-bind <addr:port>` to change the HTTP address. See
[`uiflow/README.md`](uiflow/README.md) for the UIFlow2 Basic sample projects
and the `Moqumoqu.m5b2` custom block package.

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
python3 -m http.server 8000 --directory vpl-demo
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
