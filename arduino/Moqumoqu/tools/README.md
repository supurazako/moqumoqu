# Moqumoqu Arduino tools

- `moqumoqu-config-generator.html`: local browser page that creates a
  ready-to-upload `TextNotifyConfig.ino` sketch with the Wi-Fi/relay settings
  embedded. It fetches the relay certificate over localhost when the relay is
  on the same computer, or verifies it against the relay's printed setup code
  when the relay is on another computer. It runs in the browser and does not
  upload credentials.
- `provision.html`: browser Web Serial provisioner for the NVS-based
  `TextNotify` path (recommended). Fetches and verifies the relay certificate
  the same way, and sends the same Wi-Fi/relay/certificate commands as
  `tools/provision.py` over USB without Python. Hold button A while resetting
  the board to clear the stored configuration and re-enter provisioning mode.

Typical flow:

```sh
relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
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
