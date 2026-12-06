# MOQT compatibility

Reference client: MOQtail 0.19.0 (`apps/client`), because it targets the same
relay and draft-22 wire format as this project. Parity here means the protocol
features the reference client exposes, not its browser/load-test tooling.

Legend: yes = implemented and exercised, partial = implemented for a subset,
no = not implemented.

| Feature | MOQtail client | `moqumoqu` | ESP32 demo |
|---|---|---|---|
| SETUP / GOAWAY | yes | yes | yes |
| PUBLISH / REQUEST_OK / REQUEST_ERROR | yes | yes | yes |
| SUBSCRIBE / SUBSCRIBE_OK | yes | yes | yes |
| PUBLISH_NAMESPACE / PUBLISH_NAMESPACE_DONE | yes | yes | no |
| PUBLISH_DONE | yes | no | no |
| SUBSCRIBE_UPDATE | yes | no | no |
| TRACK_STATUS | yes | no | no |
| SUBSCRIBE_NAMESPACE | yes | no | no |
| SUBSCRIBE_TRACKS | yes | no | no |
| FETCH / FETCH_OK / FETCH_CANCEL | yes | no | no |
| Subgroup streams | yes | yes | yes |
| OBJECT_DATAGRAM | yes | yes | yes (video/bench) |
| Publisher priority | yes | yes | yes |
| Subscriber priority | yes | yes (fixed 128) | yes (fixed 128) |
| Priority update | yes | no | no |
| LOCATION_FILTER NextObject | yes | yes | yes |
| Absolute / range filters | yes | no | no |
| Object properties | yes | partial (parse) | partial (parse) |
| End of group | yes | yes | yes |
| End of track | yes | no | no |
| Fetch header / fetch objects | yes | no | no |
| QUIC datagram delivery | yes | yes | yes |
| WebTransport | yes | no | no |

The `interop-client` passes the seven non-media cases: setup-only,
announce-only, publish-namespace-done, subscribe-error, rendezvous-timeout,
announce-subscribe, and subscribe-before-announce. These cover the control
plane, not the media plane above.

## Parity plan

1. **Datagram data plane** (done): encode/decode, host publish/subscribe, and
   ESP32 video/bench receive.
2. **Control completeness**: PUBLISH_DONE, TRACK_STATUS, SUBSCRIBE_UPDATE.
3. **Cache join**: FETCH, FETCH_OK, FETCH_CANCEL, fetch headers and objects;
   a host `fetch` command and an ESP32 "join the latest cached group" path.
4. **Discovery**: SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS.
5. **Filters and properties**: absolute/range filters, end-of-track objects,
   prior-object-ID-gap properties.
6. **Performance**: hardware AES-GCM for QUIC packets, then larger windows and
   higher object rates.

Until the gaps above are filled, describe the project as a **MOQT draft-22
subset for live low-rate media**, not as a complete MOQT implementation.
