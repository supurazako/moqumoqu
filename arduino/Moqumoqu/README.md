# Moqumoqu Arduino library

Publish and subscribe to MOQT draft-22 text tracks from M5Unified sketches on
**M5Stack Basic (ESP32)** and **M5Stack Tab5 (ESP32-P4)**. Prebuilt Rust
archives provide TLS, QUIC and MOQT, so no Rust toolchain is needed.

Tested with Arduino-ESP32 **3.3.13**, M5Unified/M5GFX **0.3.1**, and archives
built from `crates/moqumoqu-ffi` with ESP-IDF **v5.5.7**.

This folder is also published at
<https://github.com/supurazako/moqumoqu-arduino>. Rust crates, host tools, the
playground and UIFlow2 samples live in
<https://github.com/supurazako/moqumoqu>; paths below refer to that repository
unless noted.

## Install

1. Install the Arduino-ESP32 **3.3.13** board package and **M5Unified 0.3.1**.
2. Install this `Moqumoqu` folder as a library, or install the
   [release zip](https://github.com/supurazako/moqumoqu/releases) via
   **Sketch → Include Library → Add .ZIP Library**.
3. Open **File → Examples → Moqumoqu**:
   - `TextNotify` — receives `demo/message`, displays it and publishes a
     boot message/button track.
   - `TextPublish` — publish-only example (boot and button A).

Basic needs **16MB flash** and **Huge APP (3MB No OTA)**; Tab5's default
partition scheme is enough.

## Provision

1. Build and start the relay from the main repository:

   ```sh
   cargo build -p relay
   ./target/debug/relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
   ```

   First run creates the key, certificate and `.der` pin. Add
   `--cert-ip <lan-ip>` if automatic IP detection is wrong. The relay logs a
   certificate setup code and serves the pin at `/relay-cert.der`.

2. Upload `TextNotify` once with the board options selected.
3. Open the Web Serial provisioner in desktop Chrome/Edge/Opera:
   - Same computer as the relay: `http://127.0.0.1:14434/provision`
   - Another computer: `<sketchbook>/libraries/Moqumoqu/tools/provision.html`
4. Enter SSID, password, relay address (and the setup code when the relay is
   remote), then click **Connect USB & Provision**.

To re-provision, hold **button A** while resetting the board; `TextNotify`
erases only the `moqumoqu` NVS namespace. Details, CLI provisioning and the
generated-sketch alternative are in
[`tools/README.md`](tools/README.md).

## Security scope

For trusted local LANs and development:

- Wi-Fi credentials, relay address and certificate are stored in NVS
  **unencrypted**. No eFuse, Flash Encryption or NVS encryption is performed.
- The relay certificate is pinned without checking its validity period.
- The relay is anonymous unless `--auth-file` is set; its setup pages can be
  disabled with `--no-cert-http`.
- Generated sketches contain secrets; do not commit them.

See the main repository's
[security model](https://github.com/supurazako/moqumoqu/blob/main/docs/design/security-model.md).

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
    int status = moq.update();  // MOQ_MESSAGE / MOQ_IDLE / MOQ_OVERFLOW / MOQ_ERROR
    delay(10);
}
```

- `begin()` connects Wi-Fi and starts the runtime; call it from `setup()`.
- `subscribe()` / `publish_track()` configure one track each.
- `update()` polls the 4-entry queue and runs the callback on the Arduino loop.
- `reconnect()` recreates saved tracks; `stop()` / `close()` end the runtime.

## Rebuild archives

From the main repository root, run `crates/moqumoqu-ffi/build-archives.sh`
(requires the esp-rs toolchain and ESP-IDF tools installed by `embuild`). The
standalone library repository does not contain Rust sources.

Licensed under MIT OR Apache-2.0; see `LICENSE`, `LICENSE-MIT` and
`LICENSE-APACHE`.
