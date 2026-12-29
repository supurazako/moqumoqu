# Security model

## Scope and audience

The initial target is **home hackers building local IoT/media projects**:
people who run their own relay on a home PC/Mac, connect M5Stack devices over
their home Wi-Fi, and experiment with firmware and visual programs.

This profile is intentionally pragmatic. The goal is not enterprise or
nation-state security; it is a safe, predictable baseline that is still
pleasant to use on a trusted home LAN and does not become dangerous through
ordinary mistakes.

The `Managed` profile adds stronger authorization without weakening the
defaults: pinned TLS plus scoped relay bearer tokens (see below). Remote
deployment and end-to-end guarantees remain future work.

## Assets

- Relay identity (the relay's certificate/private key and how devices pin it)
- Device configuration and credentials (Wi-Fi credentials, tokens, future
  per-device keys)
- Integrity and availability of devices, firmware and the relay
- Media/application payloads and metadata
- The user's home LAN and PC

## Assumptions (LocalPinned profile)

- The home LAN uses WPA2/WPA3 and is not hostile by default.
- The relay runs on a machine controlled by the user and is trusted.
- Physical access to the device and relay is controlled by the owner.
- The user may copy example code and configurations and is not assumed to be
  a security expert.
- The device has no reliable wall-clock time at boot.

## Threat coverage

### In scope

| Threat | Expected mitigation |
|---|---|
| Malformed or hostile MOQT packets from the LAN or from an exposed relay | Memory-safe parsing, strict bounds, resource limits, no panics on untrusted input |
| Fake relay / person-in-the-middle | TLS 1.3, ALPN pinning, exact pinned relay certificate (no verification-skip in normal API) |
| Accidental insecure configuration | Secure defaults and explicit profile selection; insecure modes are feature-gated and named clearly |
| Resource exhaustion (huge objects, many streams, slow consumers) | Per-object/stream/session limits and bounded queues with target-specific profiles |
| Secret leakage through logs | No payload/key logging in the library; secret debug output redacted |
| Malicious VPL program on the device (future on-device runtime) | Not provided by the current host-bridge prototype; future on-device VPL design uses a capability-based runtime with only explicit media/device capabilities |
| Certificate renewal or device relocation requiring reflashing | Runtime NVS provisioning over USB serial; app rebuild/reflash is not needed (NVS encryption/hardware protection remains a hardening item) |
| Unauthorized LAN client publishing/subscribing when the relay is managed | `relay --auth-file` enables scoped bearer tokens with default-deny, operation and namespace/track ACLs; firmware uses `ClientProfile::Managed` and sends the provisioned token |
| Relay exposure beyond the home LAN | Do not publish the demo relay directly to the internet; use a VPN (for example WireGuard/Tailscale). `--auth-file` adds application-layer authorization on the LAN but is not a substitute for internet hardening |

### Out of scope for the default home profile

- Physical extraction attacks, fault injection, side channels and chip
  decapping
- A compromised relay or PC (E2EE and host hardening are separate features)
- Compromised C6/ESP-Hosted firmware or other supply-chain attacks
- Wi-Fi jamming, power loss and physical denial of service
- Protecting secrets embedded in an unencrypted firmware image if the device
  is stolen

If a deployment needs these guarantees, use a stricter profile and document
its provisioning and hardware protections explicitly.

## Security profiles

### `LocalPinned` (default for home/M5Stack use)

- Self-signed relay certificate generated locally and pinned by the device.
- TLS 1.3 only; the ESP32 provider (`moqumoqu-esp`) restricts cipher suites to
  X25519 with AES-128-GCM and uses hardware AES/GCM.
- Exact certificate pinning; certificate validity time is not checked because
  devices may boot without a clock.
- QUIC 0-RTT disabled by default.
- Bounded object/stream/session resources using a target profile (Basic:
  minimal memory; Tab5: larger PSRAM budget).
- The relay is trusted: no E2EE is implied.
- The home LAN is trusted enough that anonymous access is acceptable for a
  local demo, but the relay is not intended to be exposed to the public
  internet.

### `InsecureDev` (development only)

- Enabled only through an explicit Cargo feature and/or clearly named CLI
  flag; never enabled by default and never selectable from VPL.
- May disable certificate verification, allow anonymous access or enable
  verbose payload diagnostics for local debugging.
- Must not be tied to `debug_assertions`: firmware uses the dev Cargo profile
  even on devices.
- Production builds should compile this mode out and log a prominent warning
  if it is enabled.

### `Managed` (first slice implemented)

- `ClientProfile::Managed { cert_der, auth_token }` keeps the pinned TLS 1.3
  relay leaf and adds an application-layer bearer token. The client sends it
  as a MOQT `AUTHORIZATION_TOKEN` `USE_VALUE` parameter (token type 0) on
  requests; aliases can still be used through the draft-22 token cache.
- The relay `--auth-file <path>` loads scoped rules at startup:
  `label token publish,subscribe namespace-prefix track-prefix` (one per
  line, `*` wildcards, comments with `#`). Tokens must be 16-256 visible
  non-whitespace ASCII bytes. On Unix the file must be regular and have no
  group/other permission bits (`chmod 600`); insecure files are rejected at
  startup and reload. When `--auth-file` is present, requests without a
  matching token and scope are denied with `UNAUTHORIZED`; malformed token
  structures return `MALFORMED_AUTH_TOKEN`.
- Abuse limits: 8 failed authorizations in 5 seconds close the session with
  code 0 / `TOO_MANY_AUTH_FAILURES`; authorization failure warnings are
  rate-limited (one per second plus suppressed count). `--max-sessions`
  (default 32) closes extra connections with code 0 / `TOO_MANY_SESSIONS`.
  `--enable-0rtt` is rejected together with `--auth-file` until managed 0-RTT
  replay gating exists.
- ACLs cover both operation (`publish` vs `subscribe`) and namespace/track
  prefix. Track-scoped tokens cannot make namespace-wide requests
  (`PUBLISH_NAMESPACE`, `SUBSCRIBE_NAMESPACE`, `SUBSCRIBE_TRACKS`).
- Multiple rules allow overlapping tokens during rotation: add the new
  token, send `SIGHUP` to reload the policy, reprovision devices, remove the
  old line, then `SIGHUP` again. Reload swaps the policy atomically; a
  malformed file logs an error and keeps the previous policy.
- Sessions that authenticated with a token whose rule was removed or changed
  are closed with application code 0 / `AUTHORIZATION_RELOAD` so revoked
  tokens cannot keep existing subscriptions alive. Sessions using unchanged
  rules stay connected.
- Tokens are provisioned into NVS schema v3 through `QUIC_AUTH_TOKEN` /
  `set auth_token`; status, logs and serial transcripts mask the value.
  Tokens are 16-256 visible non-whitespace ASCII bytes and are stored in
  unencrypted NVS on devices without NVS encryption (borrowed Tab5), so treat
  physical flash access as in scope for credentials until encrypted hardware
  is used.
- Still future for a full managed deployment: CA trust anchors and
  certificate rotation/revocation instead of a single embedded leaf,
  mutual TLS, token expiry metadata and per-token traffic rate limits, E2EE
  for payload confidentiality against an untrusted relay, and signed OTA /
  Secure Boot v2 / Flash Encryption / NVS Encryption / debug-port lockdown as
  documented deployment steps.

## Library guarantees and boundaries

### Protocol library (`moqumoqu`)

Baseline contract:

- Memory-safe Rust implementation; `#![forbid(unsafe_code)]` is the intended
  policy for the protocol and client crates.
- Parsing untrusted input returns a typed error instead of panicking.
- No unbounded allocation driven directly by untrusted length fields.
- Exact wire-format behavior for the supported draft version, covered by tests.

### Client library (`moqumoqu-client`)

Baseline contract:

- Connection setup requires a trust anchor (currently a pinned DER
  certificate) and a crypto provider; there is no ordinary "skip
  verification" constructor. `Managed` adds a required non-empty bearer
  token to the pinned profile without changing TLS verification.
- ALPN is fixed to `moqumoqu::ALPN`; TLS 1.3 is required.
- Control-message framing and subgroup/object parsing are incremental and
  bounded.
- Reset-protection keys are generated from OS randomness and redacted from
  `Debug` output.
- 0-RTT is not used by the default client connection path.

### ESP transport crate (`moqumoqu-esp`)

- Isolates ESP-IDF FFI and the hardware-AES QUIC crypto provider behind a
  small documented unsafe boundary.
- Provides the AES-128-GCM/X25519-only provider used by firmware.
- Provides the NVS-backed configuration store and serial provisioning loop;
  schema v3 stores Wi-Fi credentials, relay/certificate, runtime options
  (delivery mode, audio-only and video filter/range) and an optional relay auth
  token; schema v1/v2 configs migrate with default runtime options/token. NVS
  keys are bounded/validated blobs and the pinned certificate is DER-checked
  before storage. NVS encryption is
  available as an opt-in configuration, but is disabled by default: with
  Flash Encryption off, ESP-IDF derives NVS keys from an HMAC eFuse key and
  irreversibly burns the selected eFuse block on first boot, so it must only
  be enabled on owned hardware. Physical flash reads remain out of scope for
  the default dev build.

### What the library cannot guarantee

- Confidentiality of firmware or Wi-Fi credentials stored in unencrypted flash
- Integrity of a device whose physical debug/flashing interface is accessible
- Confidentiality of media from the relay unless an application-layer E2EE
  scheme is added
- Availability against radio jamming, power loss or a compromised host
- Security of C BSP components, ESP-IDF, C6 firmware or user-provided VPL
  programs beyond the capability enforcement runtime

## Current implementation status (2026-12)

Implemented or partially implemented:

- `moqumoqu` is dependency-free; both `moqumoqu` and `moqumoqu-client`
  forbid `unsafe` with `#![forbid(unsafe_code)]`.
- `moqumoqu-client` provides explicit security profiles: the default
  `ClientProfile::LocalPinned` uses TLS 1.3 with exact leaf pinning (empty pins
  rejected, no wall-clock check); `ClientProfile::Managed` keeps that pin and
  adds a required non-empty bearer token for request authorization; meanwhile
  `ClientProfile::InsecureDev` is compiled only with the `insecure-dev` Cargo
  feature, disables certificate verification and logs a warning. `connect()`
  requires a profile; there is no ordinary skip-verification path in the
  default build. Resource limits stay explicit target-specific
  transport/stream arguments.
- `moqumoqu-client` also provides QUIC endpoint bootstrap with
  reset-protection keys, control-message framing with a whole-message timeout,
  SETUP exchange and incremental subgroup/object stream decoding.
- `moqumoqu` has separate draft-22 conformance tests, negative/malformed
  protocol tests, and deterministic no-panic parser mutation tests; the
  client has pinning, LocalPinned/Managed/InsecureDev profile, ALPN/provider
  and reset-key authentication tests (run the feature-gated test with
  `cargo test -p moqumoqu-client --features insecure-dev`).
- `fuzz/` contains cargo-fuzz/libFuzzer targets (`moqt_parse`,
  `policy_parse`, `provision_commands`, `provision_decode`) outside the
  workspace; local runs completed without crashes (see
  [`fuzz/README.md`](../../fuzz/README.md) for commands and targets).
- `crates/relay/tests/endpoint_security.rs` starts the real relay binary and checks
  end-to-end QUIC close codes and `REQUEST_ERROR` responses for bad request
  IDs, duplicate track aliases, malformed/out-of-order SETUP and control
  frames, malformed request frames, invalid filters and auth-token errors.
  With `--auth-file` it also checks default-deny, malformed/unknown tokens,
  operation/namespace/track ACLs, overlapping rotation tokens and token-alias
  cache resolution while a session stays usable. SIGHUP reload tests verify
  atomic policy swap, closing only sessions whose token rule changed/removed,
  unchanged sessions remaining connected, malformed/insecure reloads keeping
  the previous policy, weak-token/private-file rejection, auth-failure
  session close (`TOO_MANY_AUTH_FAILURES`), `--max-sessions` rejection and
  the `--auth-file`/`--enable-0rtt` conflict. Relay unit tests cover policy
  parsing, scope matching, constant-time comparison, rotation overlap,
  rule-count/size limits, token-rule change comparison, failure-log
  suppression and the failure window.
- `moqumoqu-esp` provides the ESP32 hardware-AES QUIC crypto provider plus
  NVS-backed device configuration and serial provisioning (via
  `moqumoqu-provision` and `tools/provision.py`). Firmware no longer embeds
  Wi-Fi passwords or the relay certificate via `env!`/`include_bytes!`;
  missing/invalid NVS config enters the `MOQUMOQU_PROVISION_READY` console loop,
  stages bounded values (credentials, relay/cert, delivery mode, audio-only,
  video filter/range and optional auth token), writes `cert` as validated DER
  and commits schema v3 with a `ready` marker last. The provisioning protocol
  rejects control characters, oversized lines/certificates, invalid hex/DER/
  addresses, bad runtime options/ranges and malformed tokens, and requires
  all required fields.
- `moqumoqu-provision` has 14 host tests for validation, hex/DER checks,
  boundary/overlong inputs, command/state flow including clear/retry state
  sequences, runtime option parsing, schema v3 encode/decode, NVS key-length
  limits, v1/v2-to-v3 migration defaults and corrupt/missing options or
  tokens. Non-empty auth tokens are 16-256 visible non-whitespace ASCII bytes. `tools/test_provision.py`
  covers env parsing, runtime option/auth-token commands and validation,
  command building, pty framing and error/timeout capture.
  `tools/provision_hil_check.py` runs malformed-input HIL tests
  (unknown/bad/control/overlong lines, invalid UTF-8, bad runtime
  options/ranges, malformed auth token, rejected partial commits, serial
  close/reopen while staged, split writes, no password/token echo, runtime
  options and token staged, final commit). Tab5 HIL verified fresh and
  `--reset` provisioning, partial/no-ready and invalid-ready NVS images
  entering provisioning, a real v1 NVS config migrating to v2 defaults, and a
  real v2 config migrating to v3 with no token, non-default runtime options
  and auth-token values persisting through NVS while logs/status mask the
  token, Bad Apple playback from NVS config, and that no credentials or
  derivative bytes are compiled into firmware. These checks found a 4 KiB
  USB-Serial-JTAG RX overflow on very long lines; provisioning console
  buffers are now 16 KiB.
- The Basic and Tab5 firmware use the shared client and crypto crates; the
  Tab5 board path is documented in the separate `moqumoqu-demos` demo
  repository (`bad-apple/README.md`).
- The demo relay keeps 0-RTT behind an explicit experimental flag and waits
  for authentication before processing early data.

Known gaps / next hardening work:

- `Managed` is a first slice (pinned TLS + scoped bearer tokens with SIGHUP
  reload). Trust anchors/CA rotation, mutual TLS and E2EE remain future work.
- Extend fuzz coverage to longer CI runs and additional stateful relay/session
  sequences; device-side serial rate-limit checks are still manual HIL.
- Firmware configuration lives in unencrypted NVS by default. Tab5 has an
  opt-in HMAC-eFuse NVS encryption configuration (commented in
  `firmware-tab5/sdkconfig.defaults`; compile-verified) that is left disabled
  on borrowed hardware because first boot irreversibly burns an eFuse HMAC key
  (the Flash Encryption/nvs_keys path is also irreversible). Enable only on
  owned devices, then HIL-verify encrypted save/load; Basic/public Basic still
  need partition-table/flash workflow updates before encryption can be enabled.
- Without `--auth-file` the demo relay still accepts anonymous clients for
  local demos. Managed relays use default-deny token ACLs, but tokens are
  static (no expiry), SIGHUP reload is Unix-only, and tokens are stored in
  unencrypted NVS on devices without NVS encryption; use a VPN rather than
  exposing the relay directly to the internet. Weak tokens under 16 bytes are
  rejected, but token entropy still depends on how operators generate them.
- No E2EE, signed OTA, Secure Boot or Flash Encryption is enabled in the
  development builds. Production hardening steps must be documented separately.
- The factory ESP32-C6 firmware may be older than the host ESP-Hosted
  component; treat the radio as a separately updated component and keep its
  firmware supply chain in mind.

## VPL implications

Visual programs should target a small capability API, not raw MOQT, TLS or
filesystem APIs:

- Capabilities: connect to the configured relay, publish/subscribe to allowed
  tracks, display/sound output, button/GPIO input.
- No access to keys, tokens, raw sockets or `InsecureDev` modes.
- Runtime-enforced limits on object size, rate, memory and execution time.
- If community-shared programs are supported later, validate signed program
  bundles and keep the same capability policy on the device. See
  [vpl-and-m5stack-dx.md](../research/vpl-and-m5stack-dx.md) for the current VPL/
  M5Stack-library research and proposed layering.
