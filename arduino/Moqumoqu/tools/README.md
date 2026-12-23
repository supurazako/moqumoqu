# Moqumoqu Arduino tools

- `moqumoqu-config-generator.html`: local browser page that creates a
  ready-to-upload `TextNotifyConfig.ino` sketch with the Wi-Fi/relay settings
  embedded. It fetches the relay certificate over localhost when the relay is
  on the same computer, or verifies it against the relay's printed setup code
  when the relay is on another computer. It runs in the browser and does not
  upload credentials.
- `provision.html`: browser Web Serial provisioner for the NVS-based
  `TextNotify` path. Fetches and verifies the relay certificate the same way,
  and sends the same Wi-Fi/relay/certificate commands as `tools/provision.py`
  over USB without Python.

Typical flow:

```sh
relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

The relay creates `relay-key.pem`, `relay-cert.pem` and `relay-cert.der` in
that directory when they do not exist, serves the public certificate at
`http://<relay-address>/relay-cert.der`, and prints a setup code derived from
the certificate fingerprint. Open the config generator, enter Wi-Fi and the
relay address (plus the setup code when the relay is on another computer), and
download the generated sketch; no certificate file selection is needed. Open
the downloaded `TextNotifyConfig.ino` in Arduino IDE and upload it.
