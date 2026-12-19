# moqumoqu-client

Reusable client foundation for MOQT over raw QUIC (`noq`).

Modules:

- `tls`: pinned-certificate TLS 1.3 configuration and MOQT ALPN setup
- `connect`: QUIC endpoint bootstrap with stateless-reset protection
- `reset`: HMAC reset-protection key for `noq`
- `control`: control-message framing over QUIC receive streams
- `session`: CLIENT_SETUP/SERVER_SETUP exchange helper
- `stream`: incremental subgroup/object stream decoding

Track names, namespace policy, media codecs, display/audio drivers and playback
synchronization scheduling do not belong here; applications keep those layers
on top of this crate and `moqumoqu`.
