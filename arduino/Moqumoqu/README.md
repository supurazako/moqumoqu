# Moqumoqu Arduino library

Publish and subscribe to MOQT draft-22 text tracks from M5Unified sketches on
M5Stack Basic (ESP32) and M5Stack Tab5 (ESP32-P4). The library ships prebuilt
Rust archives for TLS, QUIC and MOQT, so Arduino users do not need a Rust
toolchain.

## Tested versions

- Arduino-ESP32 **3.3.13** (ESP-IDF release/v5.5), M5Unified/M5GFX **0.3.1**
- Rust archives built from `moqumoqu-ffi` with ESP-IDF **v5.5.7** and the
  esp-idf-svc 0.53 (git `6d804b1f`) / esp-idf-sys 0.38 crates
- Boards: `esp32:esp32:m5stack_core` and `esp32:esp32:m5stack_tab5`

The archive for each MCU is in `src/{build.mcu}` (`src/esp32` and
`src/esp32p4`), as required by the Arduino library specification.

This folder is also published as the standalone Arduino library repository
at <https://github.com/supurazako/moqumoqu-arduino>. The Rust firmware crates,
relay, host tools and UIFlow2 samples live in the main repository
<https://github.com/supurazako/moqumoqu>.

The paths below use `<sketchbook>` for the Arduino sketchbook folder
configured in Arduino IDE Preferences. Common defaults:

| OS | Sketchbook folder |
|---|---|
| macOS | `~/Documents/Arduino` |
| Windows | `%USERPROFILE%\Documents\Arduino` |
| Linux | `~/Arduino` |

## Install and build

1. Install the ESP32 board package **3.3.13** and the **M5Unified 0.3.1**
   library (M5GFX is pulled in as its dependency).
2. Install this `Moqumoqu` folder as an Arduino library. The packaged release
   zip is available from
   [GitHub Releases](https://github.com/supurazako/moqumoqu/releases)
   (`Moqumoqu-0.1.0.zip` can be installed with Arduino IDE's
   **Sketch → Include Library → Add .ZIP Library**, or
   `arduino-cli lib install --zip-path Moqumoqu-0.1.0.zip`).
3. Select the board and compile an example:
   - `File > Examples > Moqumoqu > TextNotify` — subscribe to `demo/message`
     and display received text; also publishes a boot message and button track
   - `File > Examples > Moqumoqu > TextPublish` — publish-only example;
     publishes on boot and when button A is clicked (watch it with
     `text-publisher subscribe`)

For M5Stack Basic, select **16MB flash** and the **Huge APP (3MB No OTA)**
partition scheme. The sketch is about 2.84 MB, so the default 1.2 MB Basic
partition is too small:

```sh
arduino-cli compile \
  --fqbn 'esp32:esp32:m5stack_core:FlashSize=16M,PartitionScheme=huge_app' \
  --libraries arduino \
  arduino/Moqumoqu/examples/TextNotify
```

For Tab5, the default 2 x 6.5 MB partition scheme is enough:

```sh
arduino-cli compile --fqbn 'esp32:esp32:m5stack_tab5' \
  --libraries arduino arduino/Moqumoqu/examples/TextNotify
```

## Provisioning Wi-Fi and relay settings

### Start the relay

The relay is a Rust binary from this repository (`cargo build -p relay` or a
release build). Point it at a directory; if no certificate exists there, it
creates the key, certificate and DER pin automatically:

```sh
relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

Use the LAN IP that the board can reach. If the relay detects the wrong
address, add `--cert-ip 192.168.1.100`. The generated files are:

- `~/moqumoqu-relay/relay-key.pem` (keep private; used by the relay)
- `~/moqumoqu-relay/relay-cert.pem` (used by the relay)
- `~/moqumoqu-relay/relay-cert.der` (also served over HTTP for setup)

The relay serves the public certificate on the same port over TCP:
`http://<relay-address>/relay-cert.der`, and prints a setup code derived from
the certificate fingerprint at startup, for example:

```text
certificate setup code: 4F2A9-C1D7B
```

Browser tools fetch the certificate over localhost when the relay runs on the
same computer. When the relay runs on another computer, enter this setup code
so the tool can verify the certificate it fetched. Running
`relay --bind 0.0.0.0:14434` without `--identity-dir` uses
`./relay-identity` by default. Existing `--cert-file`/`--key-file` options
continue to work; use `--cert-http <addr:port>` to change the certificate
HTTP address or `--no-cert-http` to disable it.

### Web Serial NVS provisioning (recommended)

The `TextNotify` example loads Wi-Fi credentials, the relay address and the
pinned relay certificate from the `moqumoqu` NVS namespace. Upload the sketch
once; changing Wi-Fi or relay settings later only needs USB provisioning, not
a rebuild.

1. Install the library, open `File > Examples > Moqumoqu > TextNotify` in
   Arduino IDE, select the Basic board options, and upload it.
2. Open the provisioner in Chrome/Edge/Opera on desktop (Web Serial API):
   - **Relay on this computer:** open the `provisioner` URL printed by the
     relay, for example `http://127.0.0.1:14434/provision`. The relay serves
     the page itself.
   - **Relay on another computer:** open
     `<sketchbook>/libraries/Moqumoqu/tools/provision.html` locally. Browsers
     only allow Web Serial on localhost, HTTPS or local files, not on a LAN
     HTTP page.
3. Fill in SSID/password/relay. If the relay is on the same computer, the
   certificate is fetched over localhost; if it is on another computer, enter
   the setup code printed in the relay's startup log.
4. Click **Connect USB & Provision** and choose the board's serial port.
   - A fresh board with empty NVS waits in provisioning mode and prints
     `MOQUMOQU_PROVISION_READY`.
   - To re-provision a board that already has settings, hold button A while
     resetting/powering it until the display shows `USB provisioning mode`.
     The `TextNotify` example calls `Moqumoqu::erase_config()`, which erases
     only the `moqumoqu` NVS namespace, then waits in provisioning mode.

The page sends the same commands as `tools/provision.py` directly over USB
and does not upload credentials anywhere. An optional certificate file can
still be selected under Advanced if the relay is not reachable. If the browser
blocks Web Serial on `file://`, serve the library folder from localhost or
HTTPS.

For automation/CLI, from the repository root:

```sh
python3 tools/provision.py --port /dev/ttyACM0 --env-file firmware/.env
```

The provisioning console is UART0 at 115200 baud on Basic and USB
Serial/JTAG at 115200 baud on Tab5. On Basic, call `moq.begin()` before
`Serial.begin()` in your sketch so the provisioning driver can claim UART0
when NVS is empty. On Tab5, `begin()` configures Arduino `Serial` with a
16 KB RX buffer and uses it for provisioning input/output. Once provisioning
commits, the library connects and runs normally.

### Alternative: generated self-contained sketch

For development sketches that should not use NVS, the browser generator
creates a ready-to-upload sketch with settings compiled in:

1. Open the sketch generator in any browser: use
   `http://127.0.0.1:14434/config-generator` when the relay runs on this
   computer, or open
   `<sketchbook>/libraries/Moqumoqu/tools/moqumoqu-config-generator.html`
   directly.
2. Fill in SSID/password/relay (and the setup code when the relay is on
   another computer). The page verifies the fetched certificate before using
   it. Advanced allows selecting a certificate file if the relay is not
   reachable.
3. Click **Generate & Download Sketch**, open the downloaded
   `TextNotifyConfig.ino` in Arduino IDE (accept the sketch-folder prompt),
   select the Basic board options, and upload.

The legacy header-based sketch is kept in `extras/TextNotifyConfig/` (outside
the Examples menu so it does not appear broken before its header is generated);
open it manually if you use `tools/make_arduino_config.py`.

The page runs locally and does not upload anything. The generated sketch
contains secrets: do not commit or share it. A command-line generator is also
available in the main repository for automation:

```sh
python3 tools/make_arduino_config.py --env-file firmware/.env \
  --out arduino/Moqumoqu/extras/TextNotifyConfig/MoqumoquConfig.h
```

## Security and deployment scope

This library is intended for local/LAN demos and development unless you add
deployment-specific hardening:

- Wi-Fi credentials, relay address and certificate are stored in NVS and are
  **not encrypted**. No eFuse, Flash Encryption or NVS encryption operations
  are performed by the library or tools (important for borrowed boards).
- The relay's setup HTTP listener serves only the public certificate and
  browser setup pages, but browser tools on another computer rely on the
  printed setup code for authentication. Use `--no-cert-http` to disable it.
- The relay accepts anonymous clients unless `--auth-file` is configured;
  managed deployments should enable scoped bearer tokens.
- The self-signed relay certificate is pinned; its validity period is not
  checked, so the device does not need a synchronized clock.
- Keep NVS configuration and generated config headers out of version control.

## API

```cpp
Moqumoqu moq;

void setup() {
    M5.begin();
    if (!moq.begin()) return;  // before Serial.begin() for provisioning
    Serial.begin(115200);
    moq.subscribe("demo", "message", onMessage);
    moq.publish_track("demo", "button");
    moq.publish("boot from Arduino");
}

void loop() {
    M5.update();
    int status = moq.update();
    // handle MOQ_MESSAGE / MOQ_OVERFLOW / MOQ_ERROR
    delay(10);
}
```

- `begin()` opens Wi-Fi and one pinned MOQT session and starts the Rust
  runtime task. On Basic it first runs `moq_open()` on a temporary 48 KB
  stack thread (the TLS/QUIC handshake needs about 44 KB), then frees that
  stack and runs the steady-state Tokio loop on a 32 KB runtime thread. The
  normal 8 KB Arduino loop task remains available for M5Unified callbacks.
  On Tab5 it calls Arduino's `hostedInitWiFi()` first to bring up ESP-Hosted.
- `subscribe(namespace, track, callback)` and `publish_track(namespace, track)`
  configure one subscription and one publisher. Call them from `setup()`.
- `update()` polls the 4-entry receive queue and invokes the callback on the
  Arduino loop task. It returns `MOQ_MESSAGE`, `MOQ_IDLE`, `MOQ_OVERFLOW` or
  `MOQ_ERROR`.
- `reconnect()` recreates the session and saved tracks after a disconnect.
- `stop()` ends the runtime; `close()` stops the runtime thread and releases
  the handle.

## Rebuilding the archives

From the repository root:

```sh
moqumoqu-ffi/build-archives.sh
```

This requires the esp-rs `esp` Rust toolchain, Cargo, and the ESP-IDF tools
that `embuild` installs on first run. The script rebuilds both archives and
copies them into `arduino/Moqumoqu/src/esp32/libmoqumoqu.a` and
`arduino/Moqumoqu/src/esp32p4/libmoqumoqu.a`.

## License

Licensed under either of MIT or Apache License, Version 2.0 at your option
(`MIT OR Apache-2.0`). See `LICENSE`, `LICENSE-MIT` and `LICENSE-APACHE` in
this folder.
