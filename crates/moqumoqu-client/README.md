# moqumoqu-client

Reusable client foundation for MOQT over raw QUIC (`noq`).

Modules and API:

- `profile` / `tls`: explicit security profiles (`LocalPinned` default,
  `Managed` pinned + bearer token, feature-gated `InsecureDev`), pinned TLS 1.3
  configuration and MOQT ALPN setup.
- `connect`: QUIC endpoint bootstrap with stateless-reset protection.
- `reset`: HMAC reset-protection key for `noq`.
- `control`: control-message framing over QUIC receive streams.
- `session`: CLIENT_SETUP/SERVER_SETUP exchange and the high-level `Session`
  API (`TrackPublisher`, `Subscription`, group FETCH, request routing, bounded
  queues and QUIC keep-alive).
- `stream`: incremental subgroup/object stream decoding.

Track names, namespace policy, media codecs, display/audio drivers and playback
synchronization scheduling do not belong here; applications keep those layers
on top of this crate and `moqumoqu`.
