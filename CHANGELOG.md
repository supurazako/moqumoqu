# Changelog

## 0.1.2 - 2026-12-31

- UIFlow2 wrapper: replace raw connection errors with actionable
  `vpl-bridge` host/IP/firewall guidance, return `disconnected` from
  `bridge status` when unreachable, and report bridge token failures.
- Re-embedded the updated wrapper in `Moqumoqu.m5b2` and the sample `.m5f2`
  projects.
- Release assets: publish the UIFlow2 and macOS arm64 bundles as 0.1.2; the
  Arduino library remains 0.1.1.

## 0.1.1 - 2026-12-29

- Arduino library: add `TextPublish` example (publish-only / button A).
- Arduino library: add `LICENSE` file and prepare standalone Arduino library
  mirror for Arduino Library Manager.
- `vpl-bridge`: optional token authentication for HTTP (`Authorization:
  Bearer`) and WebSocket (`?token=`) via `--token` or `VPL_BRIDGE_TOKEN`;
  local demo mode remains open by default.
- UIFlow2 `connect bridge` block accepts an optional token; Blockly page reads
  the token from its URL query string.
- Add Tab5 touch/status VPL event sample and record hardware validation.

## 0.1.0 - 2026-12-24

First public developer-preview release.

### Arduino library (Basic / Tab5)

- Prebuilt ESP32 and ESP32-P4 Rust archives for MOQT draft-22 over QUIC.
- `Moqumoqu` C++ API (`begin`, `subscribe`, `publish_track`, `publish`,
  `update`, `reconnect`, `stop`, `close`) with runtime threads sized for
  M5Stack Basic and Tab5.
- NVS configuration for Wi-Fi, relay address, pinned relay certificate and
  runtime options; `erase_config()` for re-provisioning.
- Cross-platform Web Serial provisioner (`tools/provision.html`) and relay
  setup-code verification for remote certificate fetch.
- Browser sketch generator (`tools/moqumoqu-config-generator.html`) for
  development sketches without NVS.

### Relay and host tools

- In-repo demo relay with auto-generated identity (`--identity-dir`),
  certificate HTTP setup endpoint and setup code, caching, FETCH, discovery,
  federation, auth policy and reconnect features.
- `text-publisher` CLI for text track publish/subscribe.
- `vpl-bridge` with WebSocket VPL commands, HTTP MOQT publish/subscribe/poll,
  device events on `moqumoqu/vpl-events`, and Blockly `when device event`
  support.
- UIFlow2 host-bridge samples and experimental `Moqumoqu.m5b2` custom blocks
  (publish, subscribe, receive, send event, status) with inline Python wrapper.

### Validation

- Basic: Arduino compile/upload, NVS Web Serial provisioning, message receive.
- Tab5: Arduino compile/provisioning/message receive.
- Basic + UIFlow2: VPL HTTP commands, MOQT publish/subscribe/poll, and
  device-to-VPL events with values.

### Known limitations

- Local/LAN development defaults: relay anonymous mode, unauthenticated
  `vpl-bridge` HTTP/WS, unencrypted NVS, self-signed pinned certificates
  without validity-period checks.
- Demo relay is not advertised as fully conformant.
- UIFlow2 custom-block format (`alpha2`) is experimental.
