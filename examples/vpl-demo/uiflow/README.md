# UIFlow2 Basic sample

This is the first UIFlow2 spike for the host-bridge path:

```text
M5Stack Basic (UIFlow2, HTTP Request block)
        |  HTTP POST /command: {"command":"text ..."} or {"command":"clear"}
        v
vpl-bridge on PC (POST http://<pc-ip>:9002/command)
        |  MOQT PUBLISH on moqumoqu/vpl
        v
relay -> subscriber (host text-publisher or M5Stack VPL agent)
```

There are three Basic samples and one Tab5 sample:

- `moqumoqu_vpl_basic.m5f2`: built-in HTTP Request blocks send VPL `text`/`clear`
  commands (`POST /command`).
- `moqumoqu_moqt_basic.m5f2`: custom **Moqumoqu** blocks publish and subscribe
  MOQT tracks through the bridge (`POST /publish`, `/subscribe`, `/poll`).
- `moqumoqu_vpl_event_basic.m5f2`: buttons A/B/C send `button_a`/`button_b`/
  `button_c` events with value `1` to the bridge for the Blockly
  `when device event` blocks.
- `moqumoqu_vpl_event_tab5.m5f2` (Tab5): setup sends a `status` event with
  the bridge status; touching the screen sends a `touch` event whose value is
  `x,y` (edge-triggered once per touch).

The custom block package is `Moqumoqu.m5b2` plus the device-side wrapper
`Moqumoqu.py`. Blocks provided:

- `connect bridge <host> port <port> token <token>` — create a `moqumoqu_0`
  bridge client (leave token empty for the open local demo; set it when the
  bridge runs with `VPL_BRIDGE_TOKEN`/`--token`)
- `publish namespace <ns> track <track> text <text>` — publish a text object
- `subscribe namespace <ns> track <track>` — start receiving that track
- `receive namespace <ns> track <track>` — return queued messages joined by
  newlines (empty string when none)
- `send event <name> value <value>` — send a device event to the bridge
  (`POST /event`), delivered to Blockly pages as `event:<name>` or
  `event:<name>=<value>` and published on the MOQT event track
  (`moqumoqu/vpl-events` by default). Any UIFlow2 board (including Tab5
  touch/status handlers) can call this block with an event name and value.
- `bridge status` — return `connected` or `disconnected`

## PC side

Start the relay and `vpl-bridge` on the PC. The bridge's HTTP listener defaults
to `0.0.0.0:9002`, so the device can reach it over Wi-Fi:

```sh
cargo build -p vpl-bridge

QUIC_SERVER_ADDR=192.168.1.100:14434 \
QUIC_SERVER_CERT_PATH=~/moqumoqu-relay-cert.der \
cargo run -p vpl-bridge -- --http-bind 0.0.0.0:9002
```

Replace `192.168.1.100` with the relay host address. Check the bridge:

```sh
curl http://127.0.0.1:9002/health
curl -X POST --data-binary 'text hello from curl' http://127.0.0.1:9002/command
```

To watch the published MOQT objects on the host:

```sh
cargo run -p text-publisher -- subscribe \
  --server 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay-cert.der \
  --namespace moqumoqu --track vpl
```

## Basic side (UIFlow2)

1. Back up the board's full flash before replacing the firmware.
2. Open <https://burner.m5stack.com/> (WebBurner) in Chrome/Edge/Opera,
   connect Basic over USB, select the official UIFlow2 firmware for Basic,
   and enter the Wi-Fi SSID/password during burning. (M5Burner Desktop is
   being retired in favor of WebBurner.)
3. Open <https://uiflow2.m5stack.com/> and connect Basic (USB WebTerminal or
   the Access Code shown on screen).
4. For the VPL sample: load `moqumoqu_vpl_basic.m5f2` and edit both HTTP
   Request URL blocks so `192.168.1.100:9002` points to the PC's LAN IP.
   Press button A for `text Hello UIFlow`; button B sends `clear`.

For the MOQT custom-block sample:

1. Load `moqumoqu_moqt_basic.m5f2` (File Operations → Import Project). Its
   `customList` embeds the Moqumoqu block definition, so the blocks load
   together with the project. (Opening a `.m5f2` that references custom blocks
   without embedding their definitions drops those blocks.)
   UIFlow2's bottom-left Custom panel only lists modules added through its own
   AddFile flow, so an embedded definition appears in the Blockly toolbox
   (`Custom(Alpha)`) and on the workspace but may not be listed in that panel.
   To also list it in the Custom panel, save the project and add
   `Moqumoqu.m5b2` once via Custom → + → AddFile (the same id replaces the
   embedded definition).
2. Edit the `connect bridge` block so `192.168.1.100:9002` points to the PC's
   LAN IP.
3. Run the project. Setup connects the bridge, publishes `boot from UIFlow`
   on `demo/chat` (creating the track), and subscribes to `demo/chat`.
   Start the relay and bridge before running the project, and rerun the
   project (Run Always) if the relay or bridge is restarted: the bridge
   clears its subscriptions on reconnect, so `receive`/`poll` would otherwise
   return `503 not subscribed`.

No `Moqumoqu.py` upload to the device is needed: the custom block's injected
import code embeds the `Moqumoqu` wrapper class directly into the generated
`main.py`. `Moqumoqu.py` remains in this folder as the readable wrapper source
and for use with the Block Designer. (UIFlow2 may still create a
`Moqumoqu.py` entry in project files from the `.m5b2` `pyCode`; it is not
imported by the generated program.)

To use the blocks in a new project (not the bundled sample), UIFlow2 requires
a saved project before custom definitions can be added: save the project,
open **Custom** at the bottom-left, click **+** → **AddFile**, select
`Moqumoqu.m5b2`, confirm, and save again.
   - Button A publishes `Hello MOQT from UIFlow` and shows `published`.
   - Button B polls `demo/chat` and shows the received message in the label.
   - Button C shows the bridge connection status.
5. To watch from the PC, subscribe to `demo/chat` (after the track exists):

   ```sh
   cargo run -p text-publisher -- subscribe \
     --server 127.0.0.1:14434 \
     --cert ~/moqumoqu-relay-cert.der \
     --namespace demo --track chat
   ```

For the Tab5 event sample:

1. Flash the official UIFlow2 Tab5 firmware (WebBurner, or the
   `uiflow-*-esp32p4-16mb-tab5-*.bin` asset from
   <https://github.com/m5stack/uiflow-micropython/releases>) and configure
   Wi-Fi on the device or during burning. Back up the full Tab5 flash first if
   the board is borrowed.
2. Load `moqumoqu_vpl_event_tab5.m5f2` in UIFlow2, change the
   `connect bridge` host to the PC's LAN IP, and Run Always.
3. Setup sends `status` with the bridge status (`event:status=connected` on
   `moqumoqu/vpl-events`). Touch the Tab5 screen: the bridge receives
   `event:touch=<x>,<y>` and the Blockly page's default
   `when device event touch` handler publishes `text Tab5 touch` and the
   coordinates on `moqumoqu/vpl`.

For the Basic event sample:

1. Load `moqumoqu_vpl_event_basic.m5f2`, edit the `connect bridge` host to the
   PC's LAN IP, and Run Always.
2. Open the Blockly page from `examples/vpl-demo/` (the bridge WebSocket is
   `ws://127.0.0.1:9001`). It includes a default
   `when device event button_a -> show text "Button A pressed"` stack.
3. Press Basic button A. The bridge receives `POST /event`, broadcasts
   `event:button_a` to the browser, and publishes `event:button_a` on
   `moqumoqu/vpl-events`. The Blockly handler then publishes
   `text Button A pressed` on `moqumoqu/vpl`.
4. Watch the browser footer and/or run subscribers:

   ```sh
   # device event over MOQT
   cargo run -p text-publisher -- subscribe \
     --server 127.0.0.1:14434 \
     --cert ~/moqumoqu-relay-cert.der \
     --namespace moqumoqu --track vpl-events
   # VPL command published by the Blockly handler
   cargo run -p text-publisher -- subscribe \
     --server 127.0.0.1:14434 \
     --cert ~/moqumoqu-relay-cert.der \
     --namespace moqumoqu --track vpl
   ```

Notes:

- `POST /command` accepts plain-text bodies (`text ...` or `clear`) and JSON
  `{"command":"text ..."}` / `{"command":"clear"}` for the VPL samples.
- `POST /publish` takes `{"namespace":"demo","track":"chat","text":"..."}`,
  `POST /subscribe` takes `{"namespace":"demo","track":"chat"}`, and
  `POST /poll` returns `{"ok":true,"messages":[...]}`.
- The bridge keeps subscriptions and per-track publishers for the current
  relay session; on relay reconnect they are cleared and re-created lazily by
  the next publish/subscribe request.
- The `.m5b2` was generated mechanically from the annotated `Moqumoqu.py`
  wrapper using the documented alpha2 layout; if a UIFlow2 update changes
  that format, re-export it from M5Stack's Block Designer.
- The bridge is open by default for local demos. For a shared LAN, start it
  with `VPL_BRIDGE_TOKEN=<token>` (or `--token <token>`) and put the same token
  in the UIFlow2 `connect bridge` block and the Blockly page URL
  (`http://<host>:8000/?token=<token>`). Bind it to a trusted LAN only
  (`--http-bind`).
