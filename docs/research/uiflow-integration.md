# UIFlow integration investigation

Status: first host-bridge spike implemented (2026-12-24). Internal presentation feedback suggested
UIFlow/UiFlow2 as a desirable frontend for the M5Stack work. This note records
how UIFlow2 is built and the realistic integration options for Moqumoqu.

## How UIFlow2 works

- UIFlow2 is M5Stack's web Blockly IDE (`uiflow2.m5stack.com`). Blocks generate
  MicroPython and the program is pushed to the device over USB or Wi-Fi.
- The device must run the official UIFlow2 firmware, installed with
  M5Burner Desktop or the newer WebBurner (<https://burner.m5stack.com/>;
  M5Burner Desktop is being retired).
  UIFlow2 supports M5Stack Basic and Tab5; Tab5 has its own ESP32-P4 firmware
  image. Wi-Fi is configured while burning with WebBurner/M5Burner or in the
  device settings.
- User programs run from `/flash`; project files/resources are managed by the
  IDE file manager, and `/flash/apps` can hold additional Python files.
- UIFlow2 custom blocks use the `.m5b2` format (Block Designer `alpha2`).
  In the current UI they are imported from the bottom-left **Custom** panel
  (`+` → **AddFile** → `.m5b2` → Confirm). A project must be saved before
  custom blocks can be added. A `.m5f2` project can embed the custom
  definition in `customList` so opening the project restores the blocks.
- A custom block normally imports a Python wrapper module from the device
  filesystem. Moqumoqu's blocks instead inject the wrapper class inline via
  the block's multi-line import code, so no separate `.py` upload is needed
  (the readable `Moqumoqu.py` remains in the repository for Block Designer
  use).
- UIFlow1's `.m5b` custom block format is different and does not work in
  UIFlow2.
- M5Burner can also burn/share user custom firmware, and UIFlow2 firmware is
  built from the open `m5stack/uiflow-micropython` repository (MicroPython +
  board files + filesystem images).

Sources:
- [UIFlow2 Web IDE](https://docs.m5stack.com/en/uiflow2/uiflow_web)
- [UIFlow2 layout](https://docs.m5stack.com/en/uiflow2/uiflow2_layout)
- [UIFlow2 Basic quick start](https://docs.m5stack.com/en/uiflow2/m5core/program)
- [UIFlow2 Tab5 quick start](https://docs.m5stack.com/en/uiflow2/Tab5/program)
- [UIFlow2 file management](https://docs.m5stack.com/en/uiflow2/projects/file_manager)
- [UIFlow2 resource files and paths](https://uiflow-micropython.readthedocs.io/en/latest/quick-reference/resource-files.html)
- [UIFlow2 custom blocks example/notes](https://github.com/tuhde/Periph/wiki/UIFlow-2)
- [m5stack/uiflow-micropython](https://github.com/m5stack/uiflow-micropython)

## Integration options

| Option | How it works | Basic/Tab5 fit | Effort | Main risk |
|---|---|---|---|---|
| Host bridge + UIFlow2 custom blocks | UIFlow program sends HTTP commands/events over LAN to a PC bridge; bridge publishes/subscribes MOQT via existing `vpl-bridge`/session API | Good: no MOQT on device, existing Rust bridge/relay | Implemented (experimental) | UIFlow `alpha2` custom-block format may change; bridge HTTP is unauthenticated LAN demo |
| Custom UIFlow2 firmware with native MOQT module | Build `uiflow-micropython` with a frozen Python wrapper and C/Rust module for TLS/QUIC/MOQT | Possible, but Basic RAM/toolchain integration is tight | High | MicroPython/IDF build, native module ABI, firmware distribution and maintenance |
| MicroPython-only MOQT | Implement QUIC/TLS/MOQT in Python on device | Poor on Basic | Very high | Memory/CPU and crypto implementation |
| UIFlow block -> generated Arduino/C++ | Blocks generate an Arduino sketch using `Moqumoqu.h` | Good | Medium | Not UIFlow runtime; requires Arduino build/flash loop |

## Recommendation

Start with **host bridge + UIFlow2 custom blocks**:

1. Add a small, documented HTTP (or WebSocket, if UIFlow2 has usable client
   blocks) endpoint to the existing host bridge for `text` and `clear`.
   The device stays on UIFlow2 firmware and only needs Wi-Fi.
2. ~~Create a UIFlow2 custom block group (`.m5b2`) for `connect`, `text`,
   `clear` and later `on button`/status events.~~ Implemented as
   `examples/vpl-demo/uiflow/Moqumoqu.m5b2` with `connect`, `publish`, `subscribe`,
   `receive`, `send event`, and `status` blocks (wrapper inlined into
   generated code).
3. Distribute the `.m5b2` and sample `.m5f2` projects together; document the
   Custom panel import/save order. No device-side Python upload is required
   for Moqumoqu's blocks.
4. Only if standalone UIFlow operation becomes a hard requirement, evaluate
   building a custom `uiflow-micropython` image with a frozen native MOQT
   module. Do not start with a MicroPython QUIC implementation.

## Security and scope notes

- `vpl-bridge` HTTP/WebSocket endpoints are open by default for local demos;
  set `VPL_BRIDGE_TOKEN` (or `--token`) for optional bearer/query token
  authentication, and bind them to a trusted LAN only.
- UIFlow2 custom blocks use the experimental `alpha2` `.m5b2` format; they are
  generated mechanically from the annotated wrapper and should be re-exported
  from the Block Designer if M5Stack changes the format.
- The device does not speak QUIC/MOQT directly in this integration; the PC
  bridge holds the pinned MOQT session.

## Open questions

- Which network APIs are available in UIFlow2 on Basic and Tab5: HTTP client,
  WebSocket client, raw TCP sockets, or only high-level cloud blocks?
- How should the custom block wrapper be distributed without asking users to
  manually upload Python files through WebTerminal?
- Do we need to support UIFlow2 at all for standalone use, or is UIFlow2 as a
  frontend to a PC relay/bridge enough for the first release?
- UIFlow2 firmware replaces the Arduino/ESP-IDF application; testing on
  borrowed boards must back up and restore the full flash image.

## First spike implemented

- `vpl-bridge` now serves HTTP on `0.0.0.0:9002` by default
  (`--http-bind <addr:port>`):
  - `POST /command` accepts plain text (`text ...` / `clear`) or JSON
    `{"command":"text ..."}` / `{"command":"clear"}` and publishes to the
    configured MOQT track (`moqumoqu/vpl` by default).
  - `GET /health` returns `ok`; `GET /status` reports whether the relay
    session is connected.
  - Responses use `Content-Length` and `Connection: close`, which works with
    UIFlow2's `requests2` HTTP/1.0 client.
- Added [`examples/vpl-demo/uiflow/moqumoqu_vpl_basic.m5f2`](../../examples/vpl-demo/uiflow/moqumoqu_vpl_basic.m5f2),
  a UIFlow2 Basic project using the built-in HTTP Request block: button A
  sends `text Hello UIFlow`, button B sends `clear`, and the label shows the
  response. Setup and test steps are in
  [`examples/vpl-demo/uiflow/README.md`](../../examples/vpl-demo/uiflow/README.md).
- The built-in HTTP Request block is enough for the first spike. A custom
  block package is now also included:
  [`examples/vpl-demo/uiflow/Moqumoqu.m5b2`](../../examples/vpl-demo/uiflow/Moqumoqu.m5b2) plus
  the device wrapper [`Moqumoqu.py`](../../examples/vpl-demo/uiflow/Moqumoqu.py). Blocks:
  `connect bridge`, `publish namespace/track/text`, `subscribe
  namespace/track`, `receive namespace/track`, `bridge status`.
- The bridge HTTP API now exposes MOQT-shaped endpoints in addition to VPL
  `/command`:
  - `POST /publish` JSON `{"namespace":"demo","track":"chat","text":"..."}`
  - `POST /subscribe` JSON `{"namespace":"demo","track":"chat"}`
  - `POST /poll` JSON `{"namespace":"demo","track":"chat"}` returning queued
    messages
  - `POST /event` JSON `{"name":"button_a"}` or
    `{"name":"button_a","value":"1"}` broadcasting `event:button_a` /
    `event:button_a=1` to connected WebSocket clients and publishing it on the
    MOQT event track (`moqumoqu/vpl-events` by default, `--event-track`
    configurable)
  - `GET /status` and `GET /health`
- [`examples/vpl-demo/uiflow/moqumoqu_moqt_basic.m5f2`](../../examples/vpl-demo/uiflow/moqumoqu_moqt_basic.m5f2)
  demonstrates the custom blocks: button A publishes, button B receives and
  displays a message, button C shows bridge status.
- [`examples/vpl-demo/uiflow/moqumoqu_vpl_event_basic.m5f2`](../../examples/vpl-demo/uiflow/moqumoqu_vpl_event_basic.m5f2)
  sends device events (`send event` block) on buttons A/B/C; the Blockly page's
  `when device event` hat block handles them.
- [`examples/vpl-demo/uiflow/moqumoqu_vpl_event_tab5.m5f2`](../../examples/vpl-demo/uiflow/moqumoqu_vpl_event_tab5.m5f2)
  sends a `status` event at setup and edge-triggered `touch` events with
  `x,y` values from the Tab5 touchscreen.
- In the current UIFlow2 UI custom blocks are imported from the bottom-left
  **Custom** panel (`+` → **AddFile** → `.m5b2` → Confirm), not an
  "Extension" menu.
- The `.m5b2` block's `BlockRegExpList` import code embeds the `Moqumoqu`
  wrapper class (including `requests2`/`ujson` imports) directly into the
  generated `main.py`, so no manual `Moqumoqu.py` upload to `/flash/libs/` is
  needed. `Moqumoqu.py` remains as the readable wrapper source and for Block
  Designer use.
- UIFlow2 keeps custom block definitions per project and drops blocks whose
  definitions are missing when a project is opened. A project must be saved
  before custom blocks can be defined via the Custom panel. The bundled
  `moqumoqu_moqt_basic.m5f2` embeds the `Moqumoqu` definition in its
  `customList`, so importing that project restores both the blocks and the
  workspace. The Custom panel's module list is separate UI state and is only
  populated by adding a `.m5b2` through the panel, so the embedded module may
  appear in the Blockly toolbox without being listed in the Custom panel. The
  `.m5b2` is still provided for adding the blocks to other projects.
- Custom block import code can contain multi-line Python; this is used to
  inline the wrapper class so generated programs are self-contained and do
  not need a separate `.py` file on the device.

Hardware validation (2026-12-24): M5Stack Basic was flashed with UIFlow2 via
WebBurner and ran `moqumoqu_vpl_basic.m5f2`. Pressing button A sent HTTP POST
`text Hello UIFlow` to `vpl-bridge`; the bridge published it on
`moqumoqu/vpl` and a host subscriber received it. Button B sent `clear`,
which was also received.

Tab5 event validation (2026-12-25): Tab5 was flashed with UIFlow2 v2.5.6
and ran `moqumoqu_vpl_event_tab5.m5f2` over Wi-Fi. Setup sent
`event:status=connected`; touching the 1280x720 screen sent edge-triggered
`event:touch=<x>,<y>` values on `moqumoqu/vpl-events`. The Blockly page's
`when device event touch` handler published `text Tab5 touch` and the
coordinate string on `moqumoqu/vpl`.

The MOQT custom-block sample (`moqumoqu_moqt_basic.m5f2`) was also validated
on Basic: setup published `boot from UIFlow` and subscribed to `demo/chat`;
button A published `Hello MOQT from UIFlow`, button B polled and displayed
the received message, and button C showed `connected`.

Bidirectional event validation: Basic ran `moqumoqu_vpl_event_basic.m5f2` and
sent `POST /event {"name":"button_a"}`. The bridge broadcast
`event:button_a` to the Blockly page, its `when device event button_a` block
ran `show text "Button A pressed"`, and the host subscriber received
`text Button A pressed` on `moqumoqu/vpl`. Events are also published as
MOQT objects (`event:button_a`) on the event track (`moqumoqu/vpl-events`).
Events may include an optional `value` (string/number/bool), broadcast and
published as `event:<name>=<value>`; the Blockly page has a
`show event value` block to forward the latest value as `text ...`. The
generic `send event` block can be used from Tab5 touch/status handlers too.
