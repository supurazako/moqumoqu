# Moqumoqu Arduino tools

- `moqumoqu-config-generator.html`: local browser page that creates
  `MoqumoquConfig.h` for the `TextNotifyConfig` example. It runs entirely in
  the browser and does not upload credentials.

Typical flow:

```sh
relay --bind 0.0.0.0:14434 --identity-dir ~/moqumoqu-relay
```

The relay creates `relay-key.pem`, `relay-cert.pem` and `relay-cert.der` in
that directory when they do not exist. Open the config generator and select
`~/moqumoqu-relay/relay-cert.der`. Save the downloaded `MoqumoquConfig.h`
into `examples/TextNotifyConfig/` and upload that example from Arduino IDE.
