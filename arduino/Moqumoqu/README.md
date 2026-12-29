# Moqumoqu Arduino library

Publish and subscribe to MOQT draft-22 text tracks from M5Unified sketches on
**M5Stack Basic (ESP32)** and **M5Stack Tab5 (ESP32-P4)**. Prebuilt Rust
archives provide TLS, QUIC and MOQT, so Arduino users do not need a Rust
toolchain.

- Arduino-ESP32 **3.3.13**, M5Unified/M5GFX **0.3.1**
- Archives built from `crates/moqumoqu-ffi` with ESP-IDF **v5.5.7** and
  esp-idf-svc 0.53 (git `6d804b1f`)
- Boards: `esp32:esp32:m5stack_core`, `esp32:esp32:m5stack_tab5`
- Archives live in `src/esp32` and `src/esp32p4`

This folder is also published as a standalone library repository at
<https://github.com/supurazako/moqumoqu-arduino>. Rust crates, host tools,
the TypeScript playground and UIFlow2 samples live in the main repository
<https://github.com/supurazako/moqumoqu>; paths such as `tools/`,
`firmware/` and `crates/` below refer to that repository.

## Install and compile

1. Install the ESP32 board package **3.3.13** and **M5Unified 0.3.1** (M5GFX
   is installed as its dependency).
2. Install this `Moqumoqu` folder as an Arduino library, or install the
   [release zip](https://github.com/supurazako/moqumoqu/releases) with
   **Sketch → Include Library → Add .ZIP Library** (or
   `arduino-cli lib install --zip-path Moqumoqu-0.1.1.zip`).
3. Under **File → Examples → Moqumoqu**, try:
   - `TextNotify` — subscribes to `demo/message`, displays received text and
     publishes a boot message/button track.
   - `TextPublish` — publish-only example; publishes on boot and when button A
     is pressed.

For Basic, select **16MB flash** and **Huge APP (3MB No OTA)**; the sketch is
about 2.84 MB, so the default 1.2 MB partition is too small. Tab5's default
partition scheme is enough. Optional CLI check from the main repository root:

```sh
arduino-cli compile \
  --fqbn 'esp32:esp32:m5stack_core:FlashSize=16M,PartitionScheme=huge_app' \
  --libraries arduino arduino/Moqumoqu/examples/TextNotify
arduino-cli compile --fqbn 'esp32:esp32:m5stack_tab5' \
  --libraries arduino arduino/Moqumoqu/examples/TextNotify
```

## Provision Wi-Fi and relay settings

### 1. Start a relay

Build with `cargo build -p relay` in the main repository and run:

```sh
./target/debug/relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

On first run the relay creates `relay-key.pem`, `relay-cert.pem` and
`relay-cert.der`. Use the LAN IP the board can reach; add
`--cert-ip 192.168.1.100` if automatic detection picks the wrong address.
The relay serves the public certificate at
`http://<relay-address>/relay-cert.der` and logs a setup code derived from its
fingerprint, for example `certificate setup code: 4F2A9-C1D7B`. Tools on the
same computer fetch the certificate over localhost; tools on another computer
need the setup code to verify it. Existing `--cert-file`/`--key-file` options
work, and `--cert-http`/`--no-cert-http` control the setup HTTP listener.

### 2. Web Serial NVS provisioning (recommended)

`TextNotify` reads Wi-Fi, relay address and pinned certificate from the
`moqumoqu` NVS namespace. Upload it once; later changes only need USB
provisioning.

1. Upload `TextNotify` in Arduino IDE with the board options selected.
2. Open the provisioner in desktop Chrome/Edge/Opera (Web Serial):
   - Relay on this computer: open the printed URL, e.g.
     `http://127.0.0.1:14434/provision`.
   - Relay on another computer: open
     `<sketchbook>/libraries/Moqumoqu/tools/provision.html` locally (Web
     Serial works only on localhost, HTTPS or local files).
3. Enter SSID, password and relay; on another computer also enter the setup
   code.
4. Click **Connect USB & Provision** and choose the board's serial port.

A fresh board prints `MOQUMOQU_PROVISION_READY`. To re-provision an existing
board, hold button A while resetting/powering it until the display shows
`USB provisioning mode`; `TextNotify` calls `Moqumoqu::erase_config()`, which
erases only the `moqumoqu` NVS namespace.

The page runs locally, never uploads credentials, and sends the same commands
as `tools/provision.py` (from the main repository root:
`python3 tools/provision.py --port /dev/ttyACM0 --env-file firmware/.env`).
Use **Advanced** to pick a certificate file if the relay is unreachable. If
Web Serial is blocked on `file://`, serve the library folder from localhost or
HTTPS.

The provisioning console is UART0 at 115200 baud on Basic and USB
Serial/JTAG at 115200 baud on Tab5. On Basic, call `moq.begin()` before
`Serial.begin()` so the provisioning driver can claim UART0 when NVS is
empty. On Tab5, `begin()` configures Arduino `Serial` with a 16 KB RX buffer.

### 3. Generated self-contained sketch (alternative)

For development sketches that should not use NVS, open the sketch generator
at `http://127.0.0.1:14434/config-generator` (or locally at
`<sketchbook>/libraries/Moqumoqu/tools/moqumoqu-config-generator.html`), enter
the fields and setup code if needed, then download `TextNotifyConfig.ino` and
upload it in Arduino IDE.

The generated sketch contains secrets: do not commit or share it. The legacy
header-based sketch in `extras/TextNotifyConfig/` works with
`tools/make_arduino_config.py` from the main repository root:

```sh
python3 tools/make_arduino_config.py --env-file firmware/.env \
  --out arduino/Moqumoqu/extras/TextNotifyConfig/MoqumoquConfig.h
```

## Security and deployment scope

This library targets local/LAN demos and development unless you add
deployment-specific hardening:

- NVS stores Wi-Fi credentials, relay address and certificate **unencrypted**.
  No eFuse, Flash Encryption or NVS encryption operations are performed.
- The self-signed relay certificate is pinned without checking its validity
  period, so the device needs no synchronized clock.
- The relay accepts anonymous clients unless `--auth-file` is configured. Its
  setup HTTP listener serves only the public certificate and browser pages;
  remote browser tools rely on the printed setup code. Disable it with
  `--no-cert-http`.
- Keep NVS configuration and generated config headers out of version control.

See the main repository's
[security model](https://github.com/supurazako/moqumoqu/blob/main/docs/design/security-model.md)
for details.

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
  runtime. On Basic it runs the handshake on a temporary 48 KB stack thread,
  then keeps the steady-state runtime on a 32 KB thread. On Tab5 it starts
  ESP-Hosted first.
- `subscribe(namespace, track, callback)` and `publish_track(namespace, track)`
  configure one subscription and publisher; call them from `setup()`.
- `update()` polls the 4-entry receive queue and runs the callback on the
  Arduino loop task. Returns `MOQ_MESSAGE`, `MOQ_IDLE`, `MOQ_OVERFLOW` or
  `MOQ_ERROR`.
- `reconnect()` recreates the session and saved tracks after a disconnect.
- `stop()` ends the runtime; `close()` stops the runtime thread and releases
  the handle.

## Rebuilding the archives

From the main repository root, run `crates/moqumoqu-ffi/build-archives.sh`
(requires the esp-rs `esp` Rust toolchain, Cargo and the ESP-IDF tools
installed by `embuild`). It copies rebuilt archives into
`arduino/Moqumoqu/src/esp32/libmoqumoqu.a` and `src/esp32p4/libmoqumoqu.a`.
The standalone library repository does not contain Rust sources.

## License

Licensed under either of MIT or Apache License, Version 2.0 at your option
(`MIT OR Apache-2.0`). See `LICENSE`, `LICENSE-MIT` and `LICENSE-APACHE` in
this folder.
