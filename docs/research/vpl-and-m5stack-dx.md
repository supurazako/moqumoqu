# M5Stack library DX and VPL research

Status: research memo; first host-connected prototype implemented
(`vpl-bridge` + `examples/vpl-demo` + Tab5 agent) on top of the high-level
`moqumoqu_client::session` API.

This note corrects an earlier framing: "making M5Stack easier to use" here
means **developer experience for a reusable M5Stack-facing library**, not a
device launcher UI. VPL is one possible consumer of that library's high-level
API, not a replacement for the MOQT/TLS implementation.

## Current state

- `moqumoqu` owns draft-22 wire codecs and parsers.
- `moqumoqu-client` owns TLS profiles, QUIC bootstrap, control framing,
  incremental stream decoding, and the high-level `session` API (`Session`,
  `TrackPublisher`, `Subscription`, `ReceivedObject`) with request routing,
  bounded object queues, QUIC keep-alive, and connection state/disconnect
  notification (`SessionState`, `Session::state`, `Session::wait_disconnected`).
  Automatic reconnect policy and media stay outside this crate.
- `moqumoqu-esp` + `moqumoqu-provision` own ESP-IDF crypto and NVS serial
  provisioning.
- `firmware/` (public Basic text example) and the private `bad-apple/` demo
  still contain hand-written session loops in older apps: SETUP,
  PUBLISH/SUBSCRIBE, request updates, FETCH, reconnect, aliases and media
  handling. `video_client.rs` also mixes session logic with Bad Apple geometry,
  ADPCM audio and display.
- Board/display/audio/input support lives in demo-specific code. Tab5 BSP C
  shims exist for display, audio and touch; Basic has Button A and display
  setup.
- VPL appears only as a security-model requirement ("capability API, no raw
  sockets/keys, bounded resources"). There is no VPL format, editor, runtime
  or loader in this repository yet.

## M5Stack scope

The supported hardware target is deliberately **M5Stack Basic and Tab5**;
the owner can debug those. Do not expand the board matrix as part of the
library/VPL work unless that changes. Board abstractions should still keep
display/audio/input differences explicit because Basic and Tab5 differ:
Basic has a small display, DAC audio and a button; Tab5 has M5Gfx-class
display/audio and touch (BSP touch hooks exist, Rust wiring does not yet).

The main DX gap is still below both UI and VPL: there is no small M5Stack
board/capability abstraction that applications can build on without copying
`video_client.rs` (the high-level session foundation now exists).

## First prototype (2026-12)

The first experiment implements the host-connected path (option A) with
Blockly as the initial VPL front end. Official Scratch support is not a
requirement for this experiment; future Scratch-compatible or other child
VPLs can reuse the same bridge/device surface.

- [`crates/vpl-bridge/`](../../crates/vpl-bridge): host binary that publishes commands to a
  MOQT track and serves the relay's downstream SUBSCRIBE/TRACK_STATUS updates.
  It listens on `ws://127.0.0.1:9001`; plain WebSocket text commands are
  `text <message>` and `clear`. Relay address/certificate come from
  `QUIC_SERVER_ADDR`/`QUIC_SERVER_CERT_PATH`, with optional `QUIC_AUTH_TOKEN`
  (Managed profile on PUBLISH).
- [`examples/vpl-demo/`](../../examples/vpl-demo): static Blockly page (blocks: show text, clear
  screen, wait, repeat) that connects to the bridge over WebSocket and runs a
  simple block interpreter in the browser. Blockly is loaded from unpkg.com
  for now, so loading the page needs network access.
- `firmware-tab5-vpl` and `firmware-vpl` (Basic) in the demo repository:
  agents that connect with the existing NVS config, subscribe to
  `moqumoqu/vpl`, and render `text` or `clear` on the board display. Tab5 was
  verified with the host bridge and the Blockly page; Basic was verified on
  hardware with the host bridge delivering `text Hello Basic` and `clear`.

This is deliberately a thin vertical slice, not the reusable library yet:

- Tab5 and Basic agents are implemented; device-to-VPL events (for example
  Basic Button A, Tab5 touch, connection status) are still to do.
- Only text/clear commands exist; no color/shape/audio events yet.
- Device-to-VPL events are implemented for the host bridge/UIFlow2 path:
  `POST /event` broadcasts to Blockly WebSocket clients and the Blockly page
  has `when device event` hat blocks; the UIFlow2 custom block has
  `send event`. Basic buttons A/B/C are wired in the event sample. Events are
  broadcast to browser WebSocket clients and published on the MOQT event
  track (`moqumoqu/vpl-events` by default). Events support an optional value
  (`event:<name>=<value>`); the Blockly page has a `show event value` block.
- `vpl-bridge` also exposes `POST http://<pc>:9002/command` (plain text or
  JSON `{"command":...}`) and `GET /health` / `GET /status` for UIFlow2 on
  Basic/Tab5; see `examples/vpl-demo/uiflow/` and `docs/research/uiflow-integration.md`.
- Bridge and agent now use the shared high-level MOQT session API
  (`Session::connect` + `publish_track` in the bridge;
  `Session::connect_with_limits` + `subscribe` in the Tab5 agent). The API
  enables QUIC keep-alive at 10s so idle sessions survive the 30s default
  idle timeout; an idle bridge session was verified for >30s before commands
  were delivered.
- The bridge keeps its local WebSocket listener alive and reconnects/re-publishes
  the track when the relay session ends; the Tab5 agent waits on
  `Session::wait_disconnected` alongside `Subscription::next_object`, renders
  a disconnected state and retries in its existing outer loop. Verified on
  hardware by restarting the relay and delivering commands before and after
  reconnect. The relay session can take up to the QUIC idle timeout (~30s) to
  detect an abruptly lost peer.
- The bridge assumes one relay session; reconnect timing after an abrupt relay
  loss is not tuned yet, and the Blockly page has only a simple statement
  interpreter.

## What a reusable M5Stack library should provide

Keep protocol code unchanged and add layers above it:

```text
Rust apps / VPL generator or runtime / demos
                    |
        High-level MOQT session API
  connect, status/events, publish, subscribe, fetch, updates, reconnect
                    |
        M5Stack device runtime (capabilities + lifecycle)
  config/provisioning, Wi-Fi/relay events, display, audio, input, timers
                    |
  moqumoqu-client / moqumoqu-esp / moqumoqu
```

### API principles

- **Event/state oriented, not stream oriented.** Application code should see
  `Connected`, `Disconnected`, `Object`, `TrackEnded`, `Error` events instead
  of QUIC streams, control-message framing, track aliases and retry loops.
- **Sessions own reconnection and request updates.** Reissue FETCH/SUBSCRIBE
  and expect callers to keep application state; expose a policy/config object
  rather than hiding retries with sleeps.
- **Coarse-grained operations.** Examples: `subscribe(namespace, track,
  options)`, `publish(...)`, `fetch_latest(...)`, `set_forward(...)`,
  `status(...)`. Keep raw `moqumoqu`/`noq` access as an escape hatch.
- **Typed errors and observable states.** Replace `Box<dyn Error>` and
  stringly logs in examples with a `SessionError` plus status events that a
  display, CLI or VPL runtime can render.
- **Capabilities over hardware assumptions.** A board/device object exposes
  display, audio, input and network capabilities; Basic vs Tab5 differences
  are feature/capability flags, not `#[cfg(tab5)]` branches in every app.
  Existing `embedded-graphics` `DrawTarget` and audio sink abstractions are
  useful seams.
- **Host-testable core.** Session behavior and state transitions should be
  testable without ESP hardware (mock transport/clock or in-process relay
  tests), with hardware adapters kept thin.
- **Provisioning stays a library service, not app copy-paste.** Reuse the
  existing NVS config/provisioning validation and avoid putting credentials,
  tokens or raw TLS APIs in application-facing types.
- **Documentation and examples.** Start with a minimal Rust example (connect,
  show status, subscribe to a track, draw/print events), then one media
  example. Keep Bad Apple/media decoding in the private demo.

Crate boundary so far: the high-level session API lives in
`moqumoqu-client::session` with no ESP-IDF types, and is covered by
integration tests against the real in-repo relay. M5Stack board/capability
adapters are still open: they could live in `moqumoqu-esp` or a separate
public `moqumoqu-m5stack` crate after a small API spike.

## VPL research

The long-term VPL goal is broader than M5Stack UiFlow: programs and
extensions should become usable from the visual environments children
commonly use, such as Scratch, Blockly-based tools and MakeCode/micro:bit-style
editors. The exact first environment is still open, but the library design
should not assume UiFlow/MicroPython or a device-side VM.

### What "VPL" can mean

Before choosing a runtime, separate four layers:

1. **Authoring model**: block-based imperative (Blockly/Scratch-like),
   data-flow/graph (Node-RED-like), or hybrid.
2. **Program representation**: visual graph, high-level DSL, bytecode, or
   generated Rust.
3. **Execution model**: on-device interpreter/VM, generated native firmware,
   or host-assisted runtime.
4. **Deployment**: compile/flash with firmware, transfer a program file to
   NVS/flash, or stream from a host.

The high-level MOQT API above is required in every option. VPL should not
expose tokens, TLS, NVS, raw sockets, byte buffers or QUIC streams directly.

### Prior art and usability findings

- **M5Stack UiFlow / UiFlow2**: official visual programming uses Blockly
  blocks backed by MicroPython, with hardware/UI/Unit blocks, a UI editor,
  wired/wireless deployment and (in UiFlow1) a Blockly/Python view switch.
  M5Stack's code path uses M5Unified/M5GFX on Arduino and ESP-IDF/MicroPython
  toolchains. This sets user expectations: hardware blocks, quick transfer,
  and a way to inspect the underlying code. It also means reusing UiFlow
  directly would require MicroPython, not the current Rust firmware.
  ([M5Stack docs overview](https://docs.m5stack.com/en/learn/intro),
  [UiFlow2 web IDE](https://docs.m5stack.com/en/uiflow2/uiflow_web),
  [UiFlow1 layout](https://docs.m5stack.com/en/uiflow/uiflow1_layout))
- **Blocks vs data-flow**: studies of end-user embedded programming find
  block-based tools reduce syntax barriers, while data-flow graphs fit
  event/message wiring and pipelines. A 2025 controlled study found blocks
  better for imperative tasks and did not show a hybrid automatically beating
  a well-designed block interface; Flowboard found flow graphs can map well
  to electronics and benefit from liveness, but hardware mental models still
  caused difficulties. Do not assume a node graph is automatically easier for
  all MOQT workflows.
  ([hybrid VPL study](https://academic.oup.com/iwc/article/38/1/40/8151473),
  [Flowboard](https://dl.acm.org/doi/full/10.1145/3533015),
  [Node-RED concepts](https://nodered.org/docs/user-guide/concepts))
- **Event-driven messaging**: Node-RED's message/node model hides much of
  asynchronous plumbing and has a large reusable node ecosystem, but custom
  nodes still require code and complex state/error handling remains hard.
  MOQT is event/stream oriented, so event blocks (`on_message`, `on_timer`,
  `on_button`, `on_frame`) map naturally, while long-lived subscriptions and
  reconnection need careful lifecycle semantics.
  ([Node-RED about](https://nodered.org/about/))
- **Scratch 3**: Scratch runs in the browser and its hardware extensions use
  a JavaScript extension layer plus Scratch Link, a local helper that speaks
  WebSocket/JSON-RPC 2.0 to peripherals (officially BLE/Bluetooth transports).
  Scratch Link is therefore a useful precedent for a **local host bridge**
  talking to a browser VPL. However, official Scratch supports only built-in
  extensions; arbitrary custom extensions require modded/alternative editors
  such as TurboWarp or Xcratch. A child-facing Scratch integration must
  account for extension distribution and sandbox/network permissions.
  ([Scratch Link protocol](https://github.com/scratchfoundation/scratch-link/blob/develop/Documentation/NetworkProtocol.md),
  [Scratch hardware extensions](https://deepwiki.com/scratchfoundation/scratch-editor/5.1-hardware-extensions),
  [Xcratch](https://xcratch.github.io/docs),
  [TurboWarp custom extensions](https://docs.turbowarp.org/development/extensions/introduction))
- **Blockly**: Blockly is an editor/block-definition library, not a runtime;
  it generates strings through language code generators and leaves execution
  to the host application. It can therefore target either host-side
  JavaScript (calling a bridge) or generated Rust/bytecode later. Custom
  blocks provide the child-friendly surface without tying us to MicroPython.
  ([Blockly code generation](https://developers.google.com/blockly/guides/create-custom-blocks/code-generation/overview),
  [Blockly custom blocks](https://docs.blockly.com/guides/create-custom-blocks/overview))
- **MakeCode / micro:bit**: MakeCode is blocks + Static TypeScript/Python
  targeting the micro:bit runtime (DAL/CODAL), compiled to a `.hex` that runs
  on the device, with a browser simulator and extensions. Adding M5Stack as a
  MakeCode target would be a major compiler/runtime port; using M5Stack from
  MakeCode would more realistically involve a serial/network gateway or
  extension with a host helper. Its block UX and Blocks/JS/Python views are
  useful reference points even if we do not port MakeCode.
  ([MakeCode software](https://tech.microbit.org/software/makecode),
  [MakeCode Python](https://makecode.com/python),
  [micro:bit MakeCode guide](https://microbit.org/get-started/user-guide/microsoft-makecode/))
- **Wasm / VM on microcontrollers**: WAMR and wasm3 run on ESP32-class
  devices, but add meaningful memory/CPU/energy overhead compared with native
  code. Published ESP32 experiments report hundreds of KB of runtime memory
  for WAMR, and a minimal ESP32-S3 PoC used a 128 KB static pool plus ~67 KB
  flash for the runtime. That may fit Tab5 PSRAM but is a poor default for the
  memory-tight ESP32 Basic demo. A Wasm runtime is not a prerequisite for a
  high-level API.
  ([Wasm on constrained IoT paper](https://arxiv.org/html/2512.00035),
  [ESP32-S3 WAMR PoC](https://zenn.dev/wurly/articles/01d68ab988610b),
  [WAMR docs](https://wamr.gitbook.io/document/basics/introduction/wamr_project))

### Execution-model options

| Model | Basic fit | Iteration UX | Security boundary | Effort |
|---|---|---|---|---|
| Block graph -> generated Rust -> build/flash | Good | Rebuild/flash; can show generated code | Compile-time API surface | Medium |
| Small custom bytecode VM calling high-level host functions | Possible if tiny | Fast program upload | Runtime validator + capabilities + fuel/memory quotas | Medium-high |
| Wasm (WAMR/wasm3) calling host imports | Tight | Fast program upload | Mature module sandbox + quotas | High footprint/integration |
| Host-driven/remote flow | Good host-side | Instant, but device needs PC | Host owns everything | Poor standalone fit |

### Child-friendly VPL integration paths

1. **Host-side VPL extension + bridge (recommended first hypothesis).**
   Children run Scratch/Blockly/MakeCode-style editors in a browser or desktop
   app. A local bridge translates VPL blocks/events into high-level MOQT
   operations (or device-agent commands) using the same Rust session API.
   The M5Stack firmware stays a generic agent/app that maps high-level
   commands to display/audio/publish/subscribe. No VM is required on Basic.
   Scratch Link's WebSocket/JSON-RPC architecture is a concrete precedent.
   Scratch's official-extension limitation and MakeCode's device-specific
   runtime must be resolved per target editor.
2. **Code generation into native firmware.** A Blockly/custom editor
   generates Rust using the high-level API, then builds/flashes. This fits
   standalone devices and compile-time capabilities, but has a compile/flash
   loop rather than Scratch-like instant connection.
3. **Dynamic program on device (bytecode/Wasm).** Best for standalone,
   no-reflash program transfer, but adds runtime footprint, validation and
   quota concerns; investigate on Tab5 before Basic and only if the first two
   paths cannot meet the user experience goal.

### Implications for VPL usability

- VPL should mostly hide **session lifecycle**: `connect`, retry/reconnect,
  auth token, track aliases, control messages and stream framing. Expose
  coarse events and actions instead.
- **Media pipelines** are naturally data-flow (track -> filter -> display /
  audio), while **control/event logic** is usually clearer as imperative
  blocks. A hybrid may be justified only if usability tests show it helps.
- Provide **generated-code or raw-API escape hatch** (similar to UiFlow's
  Blockly/Python switch) so advanced users can inspect and extend programs.
- Make **capabilities explicit** in the library before inventing VPL blocks:
  allowed namespace/track patterns, publish/subscribe, display, audio,
  buttons/touch, timers; enforce memory/rate/instruction limits depending on
  the execution model.
- **No reloadable VM on Basic initially.** If dynamic program loading is a
  hard requirement later, prototype first on Tab5 (PSRAM) with WAMR or a
  compact VM; keep Basic on generated Rust/native until measured.

## Recommended next steps

1. **High-level MOQT session API** (done for the first slice): `Session`
   with `publish_track`/`subscribe`, bounded object queues, keep-alive,
   connection state/disconnect notification, relay request routing and host
   tests against the real relay; `vpl-bridge` and the Tab5 agent use it and
   reconnect in their outer loops. Next API additions: a minimal Rust example,
   then move other M5Stack apps onto it; add a reusable reconnect helper later
   if multiple apps repeat the same retry loop. This is useful to every
   M5Stack developer even if VPL never happens.
2. **Sketch the board/capability abstraction for Basic and Tab5 only** based
   on that API; keep board C shims and media code outside the core library.
3. **Extend the first host-bridge slice**: Basic agent text/clear is done;
   next add device-to-VPL events (button/touch/error), and a small capability
   command set (text/color/shape/sound). Keep the WebSocket command protocol
   generic enough for a Scratch-compatible extension and other VPL front ends.
4. Revisit standalone/dynamic loading only after answering: is standalone
   operation required, and is compile/flash per change acceptable for the
   first VPL release?

Decisions adopted so far:

- First VPL prototype uses Blockly; official Scratch is not required now.
- Internal presentation feedback suggested UIFlow/UiFlow2 as a desirable
  frontend; evaluate how MOQT blocks or an extension can be exposed to
  UIFlow after the host-bridge and device-event slice.
- First execution model is PC/browser + local bridge (device stays a generic
  agent, no VM on Basic).
- Supported hardware remains Basic + Tab5 only for now.

Remaining open questions:

- Is TurboWarp/Xcratch-based Scratch-compatible support the next VPL target
  after Blockly, or should we improve the Blockly page further?
- Which device-to-VPL events matter first: Basic Button A, Tab5 touch,
  connection/error status, or audio completion?
- Is standalone device operation eventually required once the host-connected
  experience is validated?
- How should UIFlow2 be integrated (host-bridge custom blocks vs custom
  UIFlow2 firmware)? See [UIFlow integration investigation](uiflow-integration.md).
