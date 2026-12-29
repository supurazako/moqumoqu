# Using moqumoqu from M5Unified C++

Status: Basic and Tab5 C++ mixed firmware validated; same-probe comparison recorded (2026-12-22). The goal is a C++ application that receives a MOQT text object, prints it with M5.Display and plays a short tone with M5.Speaker.

## Basic hardware result

The companion demo's `bad-apple/firmware/build-mixed.sh` builds a Rust-led
ESP-IDF 5.5.3 application with M5Unified and M5GFX 0.3.1. The application
image was 2,579,728 bytes. C++ called the Rust MOQT varint helper and Rust
passed borrowed payloads to M5.Display synchronously. The legacy IDF I2C
constructor conflicted with the new driver at startup. The probe excludes
the old driver source and leaves I2C to M5Unified.

On ESP32 rev 3.1, 16 MB flash, the local publisher sent 100 identical
12-byte messages about 70 ms apart on demo/message. Concurrent serial
capture recorded 100 display calls returning. This counts callbacks, not
unique payloads or verified pixels. An earlier capture paused serial reads
during transmission and contained truncated records.

| Stage | Free internal heap (bytes) | Largest block (bytes) |
|---|---:|---:|
| Before M5.begin | 208316 | 110592 |
| After M5.begin | 203448 | 110592 |
| Wi-Fi up | 152964 | 110592 |
| Session open | 55992 | 51200 |
| Subscribed | 54872 | 51200 |
| Last message | 52064 | 47104 |

Minimum free heap was 48,296 bytes and minimum remaining main task stack
was 13,480 bytes. The session delta includes runtime initialization and
network buffers. It cannot be attributed to Rust alone.

Keep Rust for Wi-Fi, TLS, QUIC and MOQT in the baseline. Next compare a
C++-owned application using the same session with one runtime and a bounded
handoff. Move the existing stack budget with the runtime before adding
another task. Arduino, audio, large objects and recovery remain untested.

## C++ foreground loop on Basic (2026-12-21)

The next probe keeps a Rust startup shim and Cargo linking. The C++ loop
opens demo/message, polls a Rust handle and writes the returned bytes to
M5.Display. A poll drives the single-threaded runtime for up to roughly
20 ms when idle. C++ owns a static 2 KiB output buffer. Blocking display work
also pauses networking. This is a single-use prototype.

With the same 100 messages and approximately 70 ms spacing, 100 display
calls returned. The image was 2,580,640 bytes (+912). Minimum free internal
heap was 45,848 bytes (2,448 below the previous run). Minimum unused main
stack was 14,712 bytes. These are single runs and include network variation.

A forced relay stop produced no close log within 10 seconds. In a separate
three-message test, SIGINT to the relay eventually led to a poll error
and successful close. Free heap after close was 192,144 bytes, with a
low-water mark of 29,432 bytes across that run. The timing of the low
point is unknown. Measure teardown and repeated reconnects before budgeting
a worker stack. Publishing and reconnect were still pending at this point.

## Standalone Rust archive on Basic (2026-12-21)

The C++ ESP-IDF project now owns `app_main`. Cargo builds
`libmoqumoqu_basic.a` with the esp-idf-svc binstart feature disabled.
The archive exports the C API in `client.h` without an application entry point. The CMake project declares the IDF
dependencies of the archive so the linker can resolve networking and TLS.
The regular Rust player still enables binstart by default.

With the prebuilt archive and the installed IDF 5.5.3 tools, the C++ build
ran without Cargo. The 2,578,816-byte application recorded 100 returns from
M5.Display for 100 identical 12-byte messages at roughly 70 ms intervals.
Free internal heap was 52,524 bytes after subscribe. Minimum free heap was
37,720 bytes and minimum remaining main stack was 14,984 bytes. The heap
minimum was 8,128 bytes below the previous run. A single pair of runs
cannot attribute this difference to static linking. In a separate run with
three messages, stopping the relay eventually returned a poll error.
The close call completed with 192,180 bytes free.

See `bad-apple/firmware/mixed/README.md` in the demo repository for build
steps. The archive is specific to the tested ESP32 target and IDF settings.

## C++ publish on Basic (2026-12-21)

The C ABI in `client.h` now separates session setup from tracks:
`moq_open`, `moq_subscribe`, `moq_publish_track`, `moq_publish`, `moq_poll`
and `moq_close`. One handle owns one session, one subscription and one
publisher on the foreground task. Names are borrowed only for the call;
published and received bytes stay in caller-owned buffers.

The C++ probe subscribes to `demo/message` and publishes to `demo/button`.
Button A calls `moq_publish` with `"button A from Basic"`; the same helper
publishes `"boot from Basic"` once after opening both tracks so the host
test does not need a physical button press.

With the prebuilt archive and the ESP-IDF 5.5.3 C++ build, the Basic probe
delivered `boot from Basic` to a PC subscriber on `demo/button`, while a PC
publisher on `demo/message` delivered `Hello Basic!` back to the board. The
application image was 2,619,424 bytes (+40,608 from the subscribe-only
probe). This was a single run with logging and network variation.

| Stage | Free internal heap (bytes) | Minimum (bytes) |
|---|---:|---:|
| After `M5.begin` | 201,584 | 201,544 |
| Session opened | 53,620 | 52,056 |
| Subscription and publisher ready | 48,236 | 47,024 |
| After publishing | 47,696 | 47,024 |
| After receiving a message | 47,076 | 46,268 |

Minimum remaining main task stack was 15,080 bytes. The handle was closed
after the test. A physical Button A press was also verified: the serial log
reported `PROBE publish status=0 text=button A from Basic`, and a PC
subscriber on `demo/button` received `button A from Basic`. Repeated
publish/teardown and long-run memory checks remain pending.

## C++ reconnect and clean shutdown on Basic (2026-12-21)

`moq_reconnect` drops the old session and recreates the saved subscription
and publisher targets on the same `Device`/runtime. The handle stores the
session as an `Option` so the old QUIC endpoint and buffers are released
before connecting again; keeping both sessions alive briefly exhausted the
Basic heap (`memory allocation of 12112 bytes failed`).

The C++ probe detects `MOQ_ERROR` from `moq_poll`, prints
`PROBE disconnected`, calls `moq_reconnect` in a retry loop, re-subscribes,
re-creates the publisher and publishes `reconnected from Basic`. Sending
`shutdown` on `demo/message` exits the loop, calls `moq_close` and prints
`PROBE closed`.

On Basic with the relay stopped with SIGINT and restarted on the same port,
the probe printed `PROBE disconnected: -1`, then `PROBE reconnected`; a PC
subscriber received `reconnected from Basic`, and a PC message
`Hello after reconnect` arrived after recovery. `shutdown` produced
`PROBE shutdown requested` and `PROBE closed` with 192,160 bytes free.
During the reconnect run the application image was 2,621,824 bytes, minimum
free internal heap was 31,640 bytes (at the reconnect transition), and
minimum remaining main stack was 14,836 bytes.

## Continuous Tokio runtime and bounded queue on Basic (2026-12-22)

Running Tokio on a separate pthread did not fit Basic. A 16 KB or 24 KB
worker stack overflowed during the rustls/QUIC handshake and corrupted the
TLSF heap; a 48 KB stack left too little heap for connect (a 2,600-byte
allocation failed). The working layout keeps the Rust runtime on the main
task, which already has a 55,296-byte stack, and moves the small M5Unified
loop to a 12 KB pthread. The C++ `app_main` starts that thread, calls
`moq_open` on the main task, then calls `moq_run` to drive Tokio
continuously. The UI thread sends commands (`subscribe`, `publish_track`,
`publish`, `reconnect`) and drains a bounded receive queue with a
non-blocking `moq_poll`. Display and button callbacks stay on the UI thread.

The queue holds four objects. If the UI thread falls behind, new objects are
dropped and `moq_poll` returns `MOQ_OVERFLOW` (-3) once so the application
can report it. `moq_stop` asks `moq_run` to return; `moq_close` runs on the
main task after the UI thread joins.

On Basic, the probe verified:

- boot publish and incoming `Hello Basic!` delivery;
- relay stop (`PROBE disconnected: -1`), reconnect, `reconnected from Basic`
  received on PC, and a post-reconnect message received on Basic;
- a 40-line burst produced `PROBE queue overflow` reports;
- `shutdown` stopped the runtime cleanly (`PROBE closed`).

The application image was 2,650,304 bytes. Free internal heap was 188,656
bytes after `M5.begin`, 38,808 after opening, 32,352 after tracks were
ready, and 32,288 after publishing. Minimum free heap was 24,756 bytes
during the reconnect/burst run. The 12 KB UI thread had 8,564 bytes of
stack left during the loop; after close, free heap was 190,372 bytes and
the main task stack high-water was 9,512 bytes free.

## Moqumoqu.h C++ API prototype on Basic (2026-12-22)

A small header-only wrapper, `Moqumoqu.h`, hides the C ABI and the task
split. The application keeps a global `Moqumoqu` object and writes setup
and loop callbacks:

```cpp
Moqumoqu moq;

static void setup() {
    M5.begin();
    moq.subscribe("demo", "message", on_message);
    moq.publish_track("demo", "button");
}

static void loop() {
    M5.update();
    if (M5.BtnA.wasPressed()) moq.publish("button A from Basic");
    moq.update();
}

extern "C" void app_main() {
    moq.begin();
    moq.run(setup, loop);
    moq.close();
}
```

`begin()` opens the session on the main task. `run()` starts the 12 KB UI
pthread for `setup`/`loop` and drives Tokio on the main task; `update()`
drains the four-object queue and calls the subscription callback on the UI
thread. `reconnect()`, `stop()`, `publish()`, `subscribe()` and
`publish_track()` complete the prototype. The header is copied alongside
`client.h` by `build-mixed.sh`.

On Basic the wrapper passed boot publish, incoming message, relay
reconnect/re-publish, post-reconnect message, 40-line overflow reporting,
and clean shutdown. The application image remained 2,650,304 bytes. Free
internal heap was 57,320 bytes after open, 39,232 after `M5.begin`, 31,820
after tracks, and 31,264 after publishing; minimum free heap was 26,240
bytes. The UI stack high-water left 8,588 bytes free, and after close the
main task stack had 9,520 bytes free with 190,400 bytes heap free.

A physical check on Basic also confirmed the received-message path clears
the screen to black, shows `Hello M5Stack` in white 2x text, and plays an
audible 1 kHz, 100 ms tone through M5Unified. The probe handled 17 repeated
messages. With the clear-and-tone probe the application image was
2,674,080 bytes and minimum free heap was 22,480 bytes after a message.

## Tab5 C++ static library validation (2026-12-22)

The shared C API (`firmware/src/client.rs`) now selects the Tab5 USB
Serial/JTAG provisioning console when built with the `tab5` feature, and
`firmware-tab5` builds `libmoqumoqu_tab5.a` with Rust `app_main` disabled.
The new `firmware/mixed-tab5` ESP-IDF project links M5Unified/M5GFX 0.3.1
and the esp_hosted 2.12.12 / esp_wifi_remote 1.6.4 components, reuses
`Moqumoqu.h`, and runs the same C++ API probe. The main task stack is
57,344 bytes in this project: 65,536 bytes failed to create the main task
after global constructors and esp_hosted initialization reduced the
available internal heap (`assert failed: esp_startup_start_app`).

On Tab5 the probe verified:

- boot publish (`boot from Tab5`) received on PC;
- PC message `Hello Tab5` received and displayed by the probe;
- relay stop (`PROBE disconnected: -1`), reconnect, `reconnected from Tab5`
  received on PC, and a post-reconnect message received;
- 40-line burst produced `PROBE queue overflow`;
- `shutdown` stopped the runtime cleanly (`PROBE closed`).

The Tab5 image was 2,650,800 bytes. Internal heap was 316,087 bytes after
`M5.begin`, 204,999 after opening, 187,127 after tracks, 186,591 after
publishing, and 177,847 after receiving; minimum internal heap was 169,631
bytes with 94,208 bytes in the largest block. PSRAM had about 29.07 MB
free. The 12 KB UI thread kept about 10.2 KB of stack headroom, while the
main task had 16,796 bytes left after open and 11,480 after close. After
close, internal heap was 297,563 bytes. Physical Tab5 screen output and the
1 kHz tone were both confirmed during the run.

## Bounded receive queue fix (2026-12-22)

A Tab5 benchmark run triggered the ESP-IDF task watchdog while the UI task
was spinning in `std::sync::mpsc`'s `try_recv`. The lock-free channel can
livelock when the higher-priority UI pthread preempts the main task after
the sender reserves a slot but before it stores the slot stamp; the UI
thread then waits in `spin_light` on the same core and starves the main
task. The C ABI now uses a `Mutex<VecDeque<Vec<u8>>>` with capacity 4 and
the same overflow flag. This keeps the bounded handoff and avoids the
priority-inversion livelock on both boards.

## Basic/Tab5 C++ probe comparison (2026-12-22)

The same `Moqumoqu.h` probe, C ABI and 26-byte payloads were used on both
boards. The host sent `bench:` objects on `demo/message` through the same
relay; the probe skipped display/tone and printed `PROBE received=26`.
Tests were 100 messages at 50 ms (20/s), 100 messages at 20 ms (50/s), and
a 40-message burst at 1 ms. Latency is host send to serial receive and
includes the probe's 10 ms idle poll on both boards. Each board was backed
up (app+NVS) before flashing and restored afterwards with matching
SHA-256; Basic needed temporary serial provisioning because its original
NVS had no `moqumoqu` namespace.

| Metric | Basic | Tab5 |
|---|---:|---:|
| Application image | 2,671,168 B | 2,645,792 B |
| 20/s received | 100/100 | 100/100 |
| 20/s latency avg / p95 / max | 66.61 / 78.10 / 79.49 ms | 10.42 / 14.36 / 15.65 ms |
| 50/s received | 35/100 (overflow) | 100/100 |
| 50/s receive window | 2.86 s (dropped) | 2.00 s |
| 1 ms burst received | 16/40 (overflow) | 9/40 (overflow) |
| After-message free | 22,904 B | 175,707-178,275 B |
| Snapshot free / largest / min | 25,564 / 19,456 / 16,808 B | 176,171 / 98,304 / 172,883 B |
| UI stack headroom (12 KB) | 8,620 B | 10,276 B |
| After close free / main stack | 183,428 B / 14,888 B | 298,771 B / 16,776 B |
| PSRAM free | n/a | 29.07 MB |

At 20/s both boards delivered every message; Basic latency was about six
times Tab5. At 50/s Tab5 kept up with no overflow, while Basic overflowed
the 4-entry queue and dropped messages, so its 50/s latency pairing is not
reported. The 1 ms burst intentionally overflows both queues. Basic is
usable for small text/control objects with the current queue and poll
loop, while Tab5 has much more headroom for larger media and higher rates.

## Rust-only vs C++-led probe comparison (2026-12-22)

A Rust-only probe (`bad-apple/probe_bench.rs`, linked into both firmware
crates) used the same `Device::connect` session limits, `demo/message`
subscription, `demo/button` publisher, 26-byte payloads, relay and release
profile as the C++-led probe. The Rust-only probe has no display/audio
initialization, no UI pthread and no bounded receive queue; the C++-led
probe includes M5Unified initialization, the 12 KB UI thread and the
4-entry queue. Its `bench:` path skips display/tone, though the warmup
messages allocated the display/tone state. Treat the heap difference as
the cost of the C++ UI/thread layer, not of the Rust runtime alone.

| Metric | Basic Rust-only | Basic C++-led | Tab5 Rust-only | Tab5 C++-led |
|---|---:|---:|---:|---:|
| Application image | 2,435,600 B | 2,671,168 B | 2,426,192 B | 2,645,792 B |
| 20/s latency avg / p95 | 45.70 / 55.47 ms | 66.61 / 78.10 ms | 4.94 / 5.57 ms | 10.42 / 14.36 ms |
| 50/s received | 75/100 | 35/100 (overflow) | 100/100 | 100/100 |
| 1 ms burst received | 37/40 | 16/40 (overflow) | 40/40 | 9/40 (overflow) |
| After-message free heap | 57,936 B | 22,904 B | 210,531-212,839 B | 175,707-178,275 B |
| Snapshot min free | 50,872 B | 16,808 B | 204,859 B | 172,883 B |
| Main stack headroom | 11,456 B | 14,888 B + UI 8,620 B | 22,384 B | 16,776 B + UI 10,276 B |
| After-close free heap | 202,292 B | 183,428 B | 318,167 B | 298,771 B |

The Rust runtime alone leaves about 51 KB (Basic) and 205 KB (Tab5) of
minimum internal heap in this probe. The C++-led build costs about
220-236 KB more flash and 32-35 KB more internal heap on these runs,
mostly the UI thread stack, M5Unified/display state and the extra queue
path; Tab5 M5Unified also uses about 2 MB of PSRAM. The C++ poll loop adds
about 5 ms average latency on Tab5 and about 21 ms on Basic at 20/s, and
its 4-entry queue limits Basic to below 50/s for this workload. Rust
remains the right place for TLS, QUIC and MOQT: replacing those components
would add risk and code size while the measured Rust runtime already fits
both boards. Keep the C ABI thin and keep the display/audio path optional
for memory-constrained sketches.

## Repeated reconnect memory check on Basic (2026-12-22)

With the `Moqumoqu.h` probe, the relay was stopped and restarted six times.
After each reconnect the probe re-subscribed, re-published
`reconnected from Basic` (received on a PC subscriber), and received a
fresh message from the PC. Free internal heap after each message stayed
between 22,212 and 22,476 bytes with no downward trend across cycles; the
largest free block was 11,776 bytes after reconnect. The minimum free heap
seen during the run was 11,940 bytes at the final disconnect transition.
The 12 KB UI thread kept 8,612 bytes of stack headroom throughout. After
clean shutdown, free heap was 182,184 bytes and the main task had 9,512
bytes of stack headroom. Headroom at the reconnect transition is now the
tightest constraint; a longer soak and the same test on Tab5 remain.

## Arduino library packaging (2026-12-23)

The public repository now contains `crates/moqumoqu-ffi/` (the shared C ABI and
archive build script) and `arduino/Moqumoqu/` (the Arduino library with
precompiled `esp32` and `esp32p4` archives, `TextNotify` example and setup
instructions). `crates/moqumoqu-ffi/build-archives.sh` builds the archives with
ESP-IDF **v5.5.7**, `esp-idf-svc` 0.53.0 at git rev `6d804b1f` (which sets
`wifi_task_stack_size`), and a pinned `libc` 0.2.191 in the lock files.
Arduino-ESP32 **3.3.13** and M5Unified/M5GFX **0.3.1** were used for the
clean Arduino CLI builds; no Cargo invocation is needed to build a sketch.

Issues found and fixed for Arduino:

- Arduino-ESP32 3.3.13 ships an ESP-IDF 5.5 update where
  `wifi_init_config_t` has `wifi_task_stack_size` before `magic`. An archive
  built against IDF 5.5.3 left that field zero and failed with
  `wifi:create wifi task: failed to create task` on Basic. Rebuilding with
  IDF 5.5.7 and the fixed `esp-idf-svc` resolved the ABI mismatch.
- Tab5's Arduino core initializes ESP-Hosted lazily from its WiFi library.
  The library calls Arduino's `hostedInitWiFi()` before opening the Rust
  session, which starts the SDIO link to the C6.
- On Tab5, Arduino-ESP32 owns USB Serial/JTAG as a write-only secondary
  console, so the ESP-IDF VFS console cannot read provisioning input. The
  Tab5 archive uses the `arduino` feature and routes provisioning through
  Arduino `Serial` callbacks with a 16 KB RX buffer; `tools/provision.py`
  then succeeds over USB Serial/JTAG.
- Arduino-ESP32 precompiles the legacy I2C driver with a constructor that
  aborts when the new I2C driver is linked. Unused legacy I2C references from
  the Rust archive are resolved by small compatibility stubs so the legacy
  object is not pulled in; M5Unified keeps using the new I2C driver.
- On Basic, a 48-55 KB Arduino loop task stack left too little heap for the
  session and UI thread. The library now runs the connect handshake on a
  temporary 48 KB thread, frees it, and runs the steady-state Tokio loop on a
  32 KB runtime thread while the normal 8 KB Arduino loop task handles
  M5Unified callbacks.

Hardware checks on the final Arduino library:

- Basic: compiled to about 2.84 MB with the 16 MB / Huge APP partition
  option; initial NVS provisioning over UART0 succeeded with
  `tools/provision.py`; a PC message was received (`Moqumoqu received 13
  bytes`) and the display/tone callback path ran without a panic.
- Tab5: compiled to about 2.87 MB with the default partition; initial NVS
  provisioning over USB Serial/JTAG succeeded with `tools/provision.py`;
  a PC message was received (`Moqumoqu received 13 bytes`) without a panic.
- Both boards were restored to their original app+NVS images with matching
  SHA-256 after testing.

Arduino CLI 1.6.1 was used for the clean builds. Arduino IDE and PlatformIO
were not separately verified; the v0.1.1 release zip is published on GitHub
Releases. Physical screen/tone confirmation was done earlier with the ESP-IDF
M5Unified probe, not re-observed for the Arduino example.

## Two separate milestones

1. **C++ application on ESP-IDF.** Use one ESP-IDF 5.5.3 CMake project,
   M5Unified and a Rust component built from source. The
   [esp-rs mixed project template](https://github.com/esp-rs/esp-idf-template/blob/master/README-cmake.md)
   is a starting point. Enable the ESP-IDF components needed by the Rust
   bindings. Check that there is one SDK configuration, one app_main and
   no duplicate startup or allocator symbols. Developers still need Rust.
2. **Arduino sketch without a Rust installation.** Build and test archives
   for specific board package versions. The [Arduino library specification](https://docs.arduino.cc/arduino-cli/library-specification/)
   supports C++ sources alongside precompiled archives. Architecture alone
   does not guarantee compatible IDF configuration, compiler flags or link
   dependencies. Test a clean sketch build without Cargo before advertising
   Arduino IDE support.

[M5Unified](https://github.com/m5stack/M5Unified) lists both boards and
supports native ESP-IDF. Arduino can also be [built as an IDF component](https://docs.espressif.com/projects/arduino-esp32/en/latest/esp-idf_component.html).
That route requires a 1000 Hz FreeRTOS tick. Verify the chosen core against
the exact IDF patch and board package before changing the firmware.

## Board constraints found in the demo checkout

- Basic uses Xtensa ESP32, a 100 Hz tick in the generated configuration and
  a 55,296-byte main task stack. Measure free internal heap, largest free
  block and stack high-water mark before and after connecting. Do not
  assume the Arduino loop task can host the existing Rust runtime.
- Tab5 uses RISC-V ESP32-P4, a 1000 Hz tick, a 65,536-byte main task stack
  and esp_hosted 2.12.12 for the C6. Follow the [Tab5 Wi-Fi example](https://docs.m5stack.com/en/arduino/m5tab5/wifi)
  for SDIO and board package requirements. Avoid initializing the existing
  display/audio BSP alongside M5Unified.
- Both firmware projects select IDF 5.5.3. Stack settings are allocations,
  not measurements. Arduino CLI, PlatformIO and M5Unified were not found
  in the inspected environment.

## Original experiment plan on Basic

Keep M5Unified in charge of display, buttons and audio. Let C++ bring up
Wi-Fi once. Separate pinned session construction from Device::start, which
currently takes the default event loop and NVS and initializes Wi-Fi.
Keep the existing certificate pin and optional managed token. Never pass
secrets through the message callback.

Run the Rust Tokio runtime continuously with eventfd mounted once. Session
spawns background tasks even when the application is idle. On Basic, keep
the runtime on the main task and run the small M5 loop in a pthread; a
separate Tokio pthread did not fit the available heap and stack. Use a small
bounded queue and let C++ poll it from the foreground. Do not call display
code on the runtime task. Start with a single subscription, one namespace
component and the current 2 KiB object limit.

The C ABI should copy input strings, use explicit byte lengths and return
status codes. Copy received bytes into caller-owned storage. Specify empty,
buffer-too-small, overflow, invalid UTF-8 and disconnected outcomes. Stop
and join the worker before freeing its state. No unwinding across the ABI.

First link a Rust version query from C++, then test one real subscription
to demo/message with the existing relay and text-publisher. Confirm display
and tone, rejection of a wrong pin, recovery after relay restart and stable
heap under repeated messages. Record flash fit against the selected partition
and compare memory against the Rust notify example on the same board.
Repeat on Tab5 before packaging either Arduino archive.
