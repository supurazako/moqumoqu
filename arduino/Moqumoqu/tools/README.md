# Moqumoqu Arduino tools

- `make-relay-cert.sh <relay-ip> [output-dir]`: generates a self-signed relay
  key/certificate for local or LAN use. Use `relay-cert.pem` and
  `relay-key.pem` when starting the relay, and select `relay-cert.der` in the
  config generator. Requires `openssl` (built into macOS and most Linux
  systems).
- `moqumoqu-config-generator.html`: local browser page that creates
  `MoqumoquConfig.h` for the `TextNotifyConfig` example. It runs entirely in
  the browser and does not upload credentials.
- `open-config-generator.command`: macOS launcher for the HTML generator
  (double-click in Finder). On other systems open the HTML file directly in a
  browser.

Typical flow:

```sh
cd ~/Documents/Arduino/libraries/Moqumoqu/tools
./make-relay-cert.sh 192.168.0.182 ~/moqumoqu-relay
```

Start the relay with `~/moqumoqu-relay/relay-cert.pem` and
`~/moqumoqu-relay/relay-key.pem`, then open the config generator and select
`~/moqumoqu-relay/relay-cert.der`. Save the downloaded `MoqumoquConfig.h`
into `examples/TextNotifyConfig/` and upload that example from Arduino IDE.
