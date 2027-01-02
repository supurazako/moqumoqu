# Moqumoqu Arduino tools

## Opening the tools

- **Relay running on this computer:** the relay serves these pages itself.
  Open the printed URL, for example `http://127.0.0.1:14434/provision` or
  `http://127.0.0.1:14434/config-generator` (Chrome/Edge/Opera for Web Serial).
- **Relay on another computer:** open the files in this folder locally in
  Chrome/Edge/Opera. Browsers only allow Web Serial on localhost, HTTPS or
  local files, so the LAN relay URL cannot use Web Serial.

  | OS | Example command |
  |---|---|
  | macOS | `open ~/Documents/Arduino/libraries/Moqumoqu/tools/provision.html` |
  | Windows | `start %USERPROFILE%\Documents\Arduino\libraries\Moqumoqu\tools\provision.html` |
  | Linux | `xdg-open ~/Arduino/libraries/Moqumoqu/tools/provision.html` |

  If your Arduino sketchbook is in a custom location, use
  `<sketchbook>/libraries/Moqumoqu/tools/provision.html`.


- `moqumoqu-config-generator.html`: local browser page that creates a
  ready-to-upload `TextNotifyConfig.ino` sketch with the Wi-Fi/relay settings
  embedded. It fetches the relay certificate over localhost when the relay is
  on the same computer, or verifies it against the relay's printed setup code
  when the relay is on another computer. It runs in the browser and does not
  upload credentials.
- `provision.html`: browser Web Serial provisioner for the NVS-based
  `TextNotify` path (recommended). Fetches and verifies the relay certificate
  the same way, and sends the same Wi-Fi/relay/certificate commands as the
  maintainer CLI `tools/provision.py` over USB, without requiring Python. Hold
  button A while resetting the board to clear the stored configuration and
  re-enter provisioning mode. Python is only needed for repository development
  automation and HIL tests, not for normal provisioning.

Typical flow:

From the main repository root (build once with `cargo build -p relay`):

```sh
./target/debug/relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

The relay creates `relay-key.pem`, `relay-cert.pem` and `relay-cert.der` in
that directory when they do not exist, serves the public certificate at
`http://<relay-address>/relay-cert.der`, and prints a setup code derived from
the certificate fingerprint.

Recommended: upload the `TextNotify` example once, then open `provision.html`,
enter Wi-Fi and the relay address (plus the setup code when the relay is on
another computer), and click **Connect USB & Provision**. Hold button A while
resetting the board to clear stored settings and re-enter provisioning mode.

Alternative: open `moqumoqu-config-generator.html`, enter the same fields, and
download a self-contained `TextNotifyConfig.ino` sketch to upload from
Arduino IDE.
