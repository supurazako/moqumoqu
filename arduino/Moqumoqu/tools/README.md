# Moqumoqu Arduino tools

- `moqumoqu-config-generator.html`: local browser page that creates
  `MoqumoquConfig.h` for the `TextNotifyConfig` example. It fetches the relay
  certificate automatically from `http://<relay-address>/relay-cert.der`,
  runs in the browser and does not upload credentials.
- `provision.html`: browser Web Serial provisioner for the NVS-based
  `TextNotify` path. Fetches the relay certificate automatically, and sends
  the same Wi-Fi/relay/certificate commands as `tools/provision.py` over USB
  without Python.

Typical flow:

```sh
relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

The relay creates `relay-key.pem`, `relay-cert.pem` and `relay-cert.der` in
that directory when they do not exist, and serves the public certificate at
`http://<relay-address>/relay-cert.der`. Open the config generator, enter
Wi-Fi and the relay address, and generate `MoqumoquConfig.h`; no certificate
file selection is needed. Save the downloaded header into
`examples/TextNotifyConfig/` and upload that example from Arduino IDE.
