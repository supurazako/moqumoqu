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
2. Install this `Moqumoqu` folder as an Arduino library.
3. Select the board and compile the `TextNotify` example.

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

### Development quick start: generated config header

This path needs only Arduino IDE and a browser. No Python, openssl, certificate
files or Serial Monitor commands are required.

1. **Start the relay with an auto-generated identity** (skip if you already
   have a relay certificate). The relay is a Rust binary from this
   repository (`cargo build -p relay` or a release build). Point it at a
   directory; if no certificate exists there, it creates the key,
   certificate and DER pin automatically:

   ```sh
   relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
   ```

   Use the LAN IP that the board can reach. If the relay detects the wrong
   address, add `--cert-ip 192.168.1.100`. The generated files are:

   - `~/moqumoqu-relay/relay-key.pem` (keep private; used by the relay)
   - `~/moqumoqu-relay/relay-cert.pem` (used by the relay)
   - `~/moqumoqu-relay/relay-cert.der` (also served over HTTP for setup)

   The relay also serves the public certificate on the same port over TCP:
   `http://<relay-address>/relay-cert.der`, and prints a setup code derived
   from the certificate fingerprint at startup, for example:

   ```text
   certificate setup code: 4F2A9-C1D7B
   ```

   Browser tools fetch the certificate over localhost when the relay runs on
   the same computer. When the relay runs on another computer, enter this
   setup code so the tool can verify the certificate it fetched. Running
   `relay --bind 0.0.0.0:14434` without `--identity-dir` uses
   `./relay-identity` by default. Existing `--cert-file`/`--key-file` options
   continue to work; use `--cert-http <addr:port>` to change the certificate
   HTTP address or `--no-cert-http` to disable it.

2. **Generate `MoqumoquConfig.h` in a browser.** Open
   `<sketchbook>/libraries/Moqumoqu/tools/moqumoqu-config-generator.html`
   directly in any browser. Fill in the Wi-Fi SSID/password and relay
   address. If the relay is on the same computer, the certificate is fetched
   over localhost automatically. If the relay is on another computer, enter
   the setup code printed in the relay's startup log. Save the downloaded
   `MoqumoquConfig.h` into:

   ```text
   <sketchbook>/libraries/Moqumoqu/examples/TextNotifyConfig/MoqumoquConfig.h
   ```

   The page runs locally and does not upload anything. If the relay cannot be
   reached, the Advanced section still allows selecting a certificate file.
   Do not commit the generated header; it contains secrets.

3. **Upload the example.** Restart Arduino IDE, open
   `File > Examples > Moqumoqu > TextNotifyConfig`, select the Basic board
   options, and upload. The sketch calls `moq.begin(config)` with an
   in-memory `MoqConfig`; it needs no Serial Monitor provisioning and no NVS
   setup.

A command-line generator is also available for automation from the
repository root:

```sh
python3 tools/make_arduino_config.py --env-file firmware/.env \
  --out arduino/Moqumoqu/examples/TextNotifyConfig/MoqumoquConfig.h
```

This matches the `arduino_secrets.h` pattern used by many Arduino examples,
but it compiles secrets into the firmware, so use it for development only.

### NVS provisioning (recommended for field devices)

The `TextNotify` example loads Wi-Fi credentials, the relay address and the
pinned relay certificate from the `moqumoqu` NVS namespace, the same
namespace used by the ESP-IDF firmware.

The easiest cross-platform way is the browser provisioner:

1. Open `<sketchbook>/libraries/Moqumoqu/tools/provision.html` in
   Chrome/Edge/Opera on desktop (Web Serial API).
2. Reset the board with a sketch that waits in provisioning mode (or an
   empty NVS) so it prints `MOQUMOQU_PROVISION_READY`.
3. Fill in SSID/password/relay. If the relay is on the same computer, the
   certificate is fetched over localhost; if it is on another computer, enter
   the setup code printed in the relay's startup log. Click **Connect USB &
   Provision** and choose the board's serial port.

The page sends the same commands as `tools/provision.py` directly over USB
and does not upload credentials anywhere. An optional certificate file can
still be selected under Advanced if the relay is not reachable. If the browser blocks Web Serial on
`file://`, serve the library folder from localhost or HTTPS.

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
