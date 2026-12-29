# Provisioning developer-experience notes

Status: historical research note after trying the Arduino library on M5Stack
Basic. The implemented provisioning flow is documented in
[`arduino/Moqumoqu/README.md`](../../arduino/Moqumoqu/README.md). The first
implementation used Serial Monitor commands including a hex DER certificate;
that is too tedious for hobby development.

## Existing patterns reviewed

- **WiFiManager (tzapu)**: ESP32/ESP8266 starts a temporary SoftAP when no
  saved Wi-Fi works; the user joins it from a phone and selects a network on
  a captive-portal page. Custom parameters (for example an MQTT host) can be
  added and are stored in NVS. This is a common hobby pattern and removes
  Serial Monitor credential entry.
- **M5Stack UIFlow / M5Burner**: Wi-Fi can be configured while burning the
  UIFlow firmware with M5Burner, or later through the device's AP setup
  screen. UIFlow uses an API key for its service rather than asking the user
  to paste a TLS certificate.
- **ESP-IDF network_provisioning / wifi_provisioning**: SoftAP or BLE
  transport with Espressif phone apps (ESP SoftAP Prov / BLE Provisioning)
  and protocomm sessions. More capable and secure for products, but requires
  an app/QR flow and more firmware setup.
- **Arduino IoT Cloud / Blynk**: beginner Arduino examples usually put Wi-Fi
  and device credentials in `arduino_secrets.h`; cloud wizards or secure
  elements handle device certificates so users do not handle DER/HEX.
- **M5Burner-style configuration**: users expect Wi-Fi setup during flashing
  or from a phone AP page rather than a serial console protocol.

## Certificate findings

A raw DER certificate hex line is the main usability problem. Realistic
options are:

1. Bundle the demo relay certificate with the example/library so users only
   enter Wi-Fi and relay address (acceptable for a public demo relay; not for
   arbitrary self-hosted relays).
2. Generate a development `MoqumoquConfig.h` from `.env` and the relay
   certificate, matching the Arduino `secrets.h` pattern. The certificate is
   an array, not something the user types.
3. Keep NVS provisioning for production/field devices, with CLI/Web Serial
   or BLE/SoftAP tools for onboarding.
4. Add certificate file upload to a future captive portal or Web Serial page
   for self-hosted relays.

## Implemented first step

- Added `MoqConfig` / `moq_open_config` to the C ABI and
  `Moqumoqu::begin(const MoqConfig &)` to the Arduino wrapper.
- Added `tools/make_arduino_config.py` to generate `MoqumoquConfig.h` from a
  firmware `.env` file and certificate.
- Added `arduino/Moqumoqu/tools/moqumoqu-config-generator.html`, a local
  browser page that generates a ready-to-upload `TextNotifyConfig.ino` sketch
  from a form without Python or a command line.
- Added the `TextNotifyConfig` Arduino example using the generated header.
- Made relay identity generation cross-platform: `relay --identity-dir <dir>`
  (or the default `./relay-identity`) creates `relay-key.pem`,
  `relay-cert.pem` and `relay-cert.der` with `rcgen` when missing. This
  removes the openssl/shell dependency for beginners on macOS, Windows and
  Linux.
- Removed the macOS-only `.command` launcher and shell certificate helper;
  the browser generator and relay binary are the cross-platform tools.
- Added `arduino/Moqumoqu/tools/provision.html`, a Chrome/Edge Web Serial
  page for NVS provisioning without Python or a serial terminal.
- Made Web Serial NVS provisioning the recommended onboarding path and added
  `Moqumoqu::erase_config()` plus a button-A hold trigger in `TextNotify` so
  an already-provisioned board can re-enter provisioning mode without
  erasing the whole flash.
- The relay now serves the provisioner and sketch generator pages on its
  setup HTTP listener and logs `http://127.0.0.1:<port>/provision`, so local
  relay users can open the tools directly without locating the Arduino
  library folder.
- The relay serves its public certificate over HTTP on the same port
  (`GET /relay-cert.der`) and logs a short setup code derived from the
  certificate's SHA-256 fingerprint. Browser tools fetch the certificate over
  localhost when the relay is on the same computer, and otherwise require the
  setup code and verify the fetched certificate against it before use. This
  avoids unauthenticated remote certificate delivery while keeping certificate
  files out of the beginner flow.
- Kept NVS provisioning and `TextNotify` as the primary path; the generated
  self-contained sketch remains an alternative for development.

## Next steps

- Try the config-header example on Basic/Tab5 hardware.
- Prototype a captive-portal or Web Serial provisioner for Wi-Fi/relay setup
  without recompiling the sketch (Web Serial is already available).
- Revisit UIFlow/M5Burner-style setup if UIFlow integration becomes a goal.
