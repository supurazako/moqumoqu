# UIFlow2 samples and custom blocks for MOQT

This folder contains the UIFlow2 integration for Moqumoqu:

```text
M5Stack UIFlow2 (Blockly)
        |  HTTP on the LAN
        v
vpl-bridge on macOS
        |  MOQT over QUIC (loopback)
        v
relay
```

UIFlow2 runs MicroPython + Blockly and does not speak MOQT directly. The
`vpl-bridge` host process accepts HTTP requests from UIFlow2 and performs MOQT
publish/subscribe on the device's behalf. This is an experimental host-bridge
integration; `Moqumoqu.m5b2` uses UIFlow2's `alpha2` custom-block format.

## Download

Get the latest Release at
<https://github.com/supurazako/moqumoqu/releases/latest>.

- `Moqumoqu-UIFlow-<version>.zip`
  - `Moqumoqu.m5b2`
  - `Moqumoqu.py`
  - `moqumoqu_moqt_basic.m5f2` and other samples
  - README and licenses
- `Moqumoqu-macOS-arm64-<version>.zip`
  - `relay` and `vpl-bridge` for macOS Apple Silicon
  - a short `README.txt`

For other platforms, build from the repository root with
`cargo build -p relay -p vpl-bridge` or use `cargo run` as shown below.

## Included samples

- `moqumoqu_moqt_basic.m5f2`: publish/subscribe demo with the **Moqumoqu**
  custom blocks. Button A publishes `Hello MOQT from UIFlow`, Button B polls
  and displays a received message, Button C shows bridge status.
- `moqumoqu_vpl_basic.m5f2`: built-in HTTP Request blocks send VPL
  `text`/`clear` commands (`POST /command`).
- `moqumoqu_vpl_event_basic.m5f2`: buttons A/B/C send `button_a`, `button_b`
  and `button_c` events with value `1` to the bridge.
- `moqumoqu_vpl_event_tab5.m5f2` (Tab5): setup sends a `status` event and the
  touchscreen sends edge-triggered `touch` events with an `x,y` value.

The custom block package provides:

- `connect bridge <host> port <port> token <token>`
- `publish namespace <ns> track <track> text <text>`
- `subscribe namespace <ns> track <track>`
- `receive namespace <ns> track <track>`
- `send event <name> value <value>`
- `bridge status`

## Start the relay and bridge (macOS)

Download and unzip `Moqumoqu-macOS-arm64-<version>.zip` and open a terminal in
the extracted folder.

Terminal A — start the relay and create its local certificate on first run:

```sh
./relay --bind 127.0.0.1:14434 --identity-dir ~/moqumoqu-relay
```

Terminal B — start the bridge (leave both terminals open):

```sh
./vpl-bridge \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der \
  --http-bind 0.0.0.0:9002
```

Check the bridge:

```sh
curl http://127.0.0.1:9002/health
curl -X POST --data-binary 'text hello from curl' http://127.0.0.1:9002/command
```

From the source tree, the equivalent commands are:

```sh
cargo build -p relay -p vpl-bridge
./target/debug/relay --bind 127.0.0.1:14434 --identity-dir ~/moqumoqu-relay
./target/debug/vpl-bridge \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der \
  --http-bind 0.0.0.0:9002
```

The relay listens on loopback only. The bridge HTTP listener defaults to
`0.0.0.0:9002` so an M5Stack on the same LAN can reach it.

### Optional bridge token

The bridge is open by default for local demos. On a shared LAN, set a token
with `VPL_BRIDGE_TOKEN` or `--token` (16-256 visible ASCII characters), for
example:

```sh
TOKEN=$(openssl rand -hex 16)
./vpl-bridge \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der \
  --http-bind 0.0.0.0:9002 \
  --token "$TOKEN"
```

Enter the same token in the UIFlow2 `connect bridge` block. HTTP requests then
need `Authorization: Bearer <token>`; WebSocket clients need `?token=<token>`.

## M5Stack side (UIFlow2)

1. Open <https://burner.m5stack.com/> in Chrome/Edge/Opera, connect the board
   over USB, select the official UIFlow2 firmware, enter Wi-Fi credentials and
   flash it. Back up borrowed boards before replacing their firmware.
2. Open <https://uiflow2.m5stack.com/> and connect the board (USB WebTerminal
   or the Access Code shown on screen).
3. Load `moqumoqu_moqt_basic.m5f2` via
   **File Operations → Import Project**. Its `customList` embeds the
   Moqumoqu block definition, so the custom blocks are restored with the
   project.
4. Edit the `connect bridge` block so the host is the Mac's LAN IP, port is
   `9002`, and token is empty or the configured bridge token.
5. Run with **Run Always**. Setup connects the bridge, publishes
   `boot from UIFlow` on `demo/chat` (creating the track), and subscribes to
   `demo/chat`.
   - Button A publishes `Hello MOQT from UIFlow` and shows `published`.
   - Button B polls `demo/chat` and shows the received message.
   - Button C shows `connected` or `disconnected`.
6. If the relay or bridge restarts, rerun the project. The bridge clears
   subscriptions on reconnect, so otherwise `/poll` returns
   `503 not subscribed`.

No `Moqumoqu.py` upload is needed on the device: the custom block's injected
import code embeds the `Moqumoqu` wrapper class in the generated `main.py`.
`Moqumoqu.py` remains the readable wrapper source for the Block Designer.

### Use the blocks in your own project

UIFlow2 requires a saved project before adding custom blocks:

1. Save the project.
2. Open **Custom** at the bottom-left.
3. Click **+** → **AddFile** and select `Moqumoqu.m5b2`.
4. Save again.

Opening a `.m5f2` that references custom blocks without embedding their
definitions drops those blocks. The `alpha2` `.m5b2` format may change in
future UIFlow2 updates; re-export from M5Stack's Block Designer if needed.

## Bridge HTTP endpoints

- `POST /command` — plain text `text ...` / `clear` or JSON
  `{"command":"text ..."}` / `{"command":"clear"}`
- `POST /publish` — JSON `{"namespace":"demo","track":"chat","text":"..."}`
- `POST /subscribe` / `POST /poll` — JSON
  `{"namespace":"demo","track":"chat"}`
- `POST /event` — JSON `{"name":"button_a"}` or
  `{"name":"button_a","value":"1"}`; broadcasts to WebSocket clients and
  publishes on `moqumoqu/vpl-events`
- `GET /health`, `GET /status`

WebSocket defaults to `127.0.0.1:9001` and is used by the Blockly VPL page in
`examples/vpl-demo/`.

## Security and limitations

- This is a trusted-LAN / local-development setup. Do not expose the bridge
  to the internet. Use `--token` on shared LANs and bind only to trusted
  networks.
- UIFlow2-to-Mac communication is HTTP without TLS.
- The relay stays on `127.0.0.1`; only the bridge needs to be reachable from
  the M5Stack.
- Custom blocks use the experimental UIFlow2 `alpha2` format.
- `Moqumoqu.py` source wrapper and `Moqumoqu.m5b2` must stay compatible if
  regenerated.
