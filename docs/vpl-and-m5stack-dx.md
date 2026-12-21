# M5Stack library DX and VPL research

Status: research memo, no code or runtime selected yet.

This note corrects an earlier framing: "making M5Stack easier to use" here
means **developer experience for a reusable M5Stack-facing library**, not a
device launcher UI. VPL is one possible consumer of that library's high-level
API, not a replacement for the MOQT/TLS implementation.

## Current state

- `moqumoqu` owns draft-22 wire codecs and parsers.
- `moqumoqu-client` owns TLS profiles, QUIC bootstrap, control framing and
  incremental stream decoding. It intentionally does not own session policy,
  subscriptions, reconnect or media.
- `moqumoqu-esp` + `moqumoqu-provision` own ESP-IDF crypto and NVS serial
  provisioning.
- `firmware/` (public Basic text example) and the private `bad-apple/` demo
  contain hand-written session loops: SETUP, PUBLISH/SUBSCRIBE, request
  updates, FETCH, reconnect, aliases and media handling. `video_client.rs`
  also mixes session logic with Bad Apple geometry, ADPCM audio and display.
- Board/display/audio/input support lives in demo-specific code. Tab5 BSP C
  shims exist for display, audio and touch; Basic has Button A and display
  setup.
- VPL appears only as a security-model requirement ("capability API, no raw
  sockets/keys, bounded resources"). There is no VPL format, editor, runtime
  or loader in this repository yet.

The main DX gap is therefore below both UI and VPL: there is no shared,
host-testable high-level session API and no small M5Stack board abstraction
that applications can build on without copying `video_client.rs`.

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

Open crate-boundary questions: whether the high-level session API belongs in
`moqumoqu-client` or a new sibling crate, and whether M5Stack board adapters
live in `moqumoqu-esp` or a separate public `moqumoqu-m5stack` crate. Decide
after a small API spike so protocol and host users are not forced through
ESP-IDF types.

## VPL research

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

1. **Define and host-test a high-level MOQT session API** (crate boundary
   TBD) with a minimal Rust example and mock/in-process relay tests. This is
   useful to every M5Stack developer even if VPL never happens.
2. **Sketch the board/capability abstraction** for Basic and Tab5 based on
   that API; keep board C shims and media code outside the core library.
3. **VPL discovery spike**: make a tiny block/graph -> generated Rust
   prototype for one flow (connect -> subscribe -> display/print event) and
   test the authoring model with users. Do not start with a VM or WAMR.
4. Revisit dynamic loading only after answering: standalone or PC-connected
   programs? Is compile/flash per change acceptable? Which M5Stack products?
   What is the VPL audience (beginners vs Rust developers)?

Open questions for the project owner:

- Which M5Stack products are in scope after Basic and Tab5 (e.g. CoreS3,
  Cardputer, StickC)?
- Should the first VPL target beginners (UiFlow-like) or programmers who want
  visual MOQT/media pipelines?
- Is standalone operation on device required, or may a host PC build/compile
  and deploy programs?
- Is runtime program loading (no firmware rebuild) required for the first
  VPL version?
