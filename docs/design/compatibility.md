# MOQT compatibility

Reference client: MOQtail 0.19.0 (`apps/client`), because it targets the same
relay and draft-22 wire format as this project. Parity here means the protocol
features the reference client exposes, not its browser/load-test tooling.

See [conformance.md](conformance.md) for the draft-22 wire-format audit and
open gaps. The `moqumoqu` endpoint library is a non-relay subset; draft-22
Section 1.6 allows that, while relays must implement all messages. The
in-repository `crates/relay` demo relay is tracked separately.

Legend: yes = implemented and exercised, partial = implemented for a subset,
no = not implemented.

| Feature | MOQtail client | `moqumoqu` | ESP32 demo |
|---|---|---|---|
| SETUP / GOAWAY | yes | yes (filter/update limits) | yes (reconnect/resubscribe) |
| PUBLISH / REQUEST_OK / REQUEST_ERROR | yes | yes | yes |
| SUBSCRIBE / SUBSCRIBE_OK | yes | yes | yes |
| PUBLISH_NAMESPACE / PUBLISH_NAMESPACE_DONE | yes | yes | no |
| PUBLISH_DONE | yes | yes | yes (receive/log) |
| PUBLISH_STATE_NOTIFY | no | yes (library) | yes (receive/log) |
| PUBLISH_SKIPPED | yes | yes (library/host) | no |
| SUBSCRIBE_UPDATE | yes | yes | yes (FORWARD pause/resume) |
| TRACK_STATUS | yes | yes | yes (cache join) |
| SUBSCRIBE_NAMESPACE | yes | yes (host CLI) | no |
| SUBSCRIBE_TRACKS | yes | yes (host CLI) | no |
| FETCH / FETCH_OK | yes | yes (cached ranges, publisher response) | yes (latest video group) |
| FETCH_CANCEL | yes | yes (stream reset) | yes (stream reset) |
| Subgroup streams | yes | yes | yes |
| OBJECT_DATAGRAM | yes | yes | yes (video/bench) |
| Publisher priority | yes | yes | yes |
| Subscriber priority | yes | yes (fixed 128) | yes (fixed 128) |
| Priority update | yes | yes (host CLI) | no |
| LOCATION_FILTER NextObject | yes | yes | yes |
| Location filters | yes | yes (SUBSCRIBE and FETCH) | yes (video filter env) |
| Range filters 0x25-0x29 | yes | yes (host CLI) | no |
| FILL_PARAMETERS / fill fetch | yes | yes (host CLI + upstream FETCH) | no |
| Delivery timeout parameters | yes | partial (object check) | no |
| Padding stream/datagram | partial | yes (library/host) | yes (discard) |
| Authorization Token | yes | yes (wire format + cache) | yes (Managed profile) |
| Object properties | yes | yes (parity; LOC timestamp) | partial (timestamp/delta) |
| End of group | yes | yes | yes |
| End of track | yes | partial (status) | partial (parse) |
| Fetch header / fetch objects | yes | yes (ascending/descending) | yes (first object) |
| QUIC datagram delivery | yes | yes | yes |
| WebTransport | yes | no (host gateway spike) | no |

The `interop-client` passes the nine interop-runner control-plane cases:
setup-only, announce-only, publish-namespace-done,
subscribe-namespace-lifecycle, publish-namespace-multi-publisher-retention,
subscribe-error, rendezvous-timeout, announce-subscribe, and
subscribe-before-announce. See [`crates/interop-client/README.md`](../../crates/interop-client/README.md)
and run them against the local relay with
`./crates/interop-client/run-local.sh`. These cover the control plane, not the media
plane above; malformed-input conformance, parser robustness and security tests
are a separate test layer.

## Parity plan

1. **Datagram data plane** (done): encode/decode, host publish/subscribe, and
   ESP32 video/bench receive.
2. **Control completeness** (done on host and device): PUBLISH_DONE,
   TRACK_STATUS and SUBSCRIBE_UPDATE codecs; the host publisher answers
   TRACK_STATUS, `track-status` queries the relay, and a priority update and
   PUBLISH_DONE are exercised end to end. The device logs PUBLISH_DONE, uses
   TRACK_STATUS for cache join and SUBSCRIBE_UPDATE for pause/resume.
3. **Cache join** (done for cached ranges): FETCH, FETCH_OK, fetch headers and
   objects; a host `fetch` command; and an ESP32 path that fetches the latest
   cached video group before subscribing. FETCH_CANCEL is a stream reset.
   Descending fetch order, subscriber-side fill and publisher-side FETCH
   responses are now implemented.
4. **Discovery** (done on the host): SUBSCRIBE_NAMESPACE and
   SUBSCRIBE_TRACKS; the host prints namespace catch-up and accepts pushed
   PUBLISH. Device discovery is not needed for the demo.
5. **Filters and properties** (host and firmware filters done): NextObject,
   RelativeStart, AbsoluteStart, AbsoluteStartGroupEnd, and AbsoluteRange;
   Range Filters 0x25-0x29; FILL_PARAMETERS; LOC Timestamp properties and
   host-side latency. The ESP32 video filter is
   build-time configurable. The ESP32 has no synchronized clock, so it logs the
   publisher timestamp and the inter-frame delta; end-to-end latency is measured
   on the host.
6. **Performance**: hardware AES-GCM for QUIC packets is implemented in
   `moqumoqu-esp`; larger windows and higher object rates remain tuning work.

Until the gaps above are filled, describe the project as a **MOQT draft-22
subset for live low-rate media**, not as a complete MOQT implementation.

## ESP32 datagram budget

noq's default datagram receive buffer is 1.25 MB, which does not fit the
ESP32. The firmware sets it to 2 KiB, shrinks the stream windows in datagram
mode, and keeps the crypto buffer at 4 KiB. That is enough for 1-bit video at
5 fps (174-334 byte frames) but not for a 90 obj/s benchmark: the relay's
datagrams arrive faster than the queue drains, so most are dropped. This is a
deliberate trade for heap, not a protocol limitation.

## FETCH range encoding

The End Group in `AbsoluteStartGroupEnd` and `AbsoluteRange` is a **delta from
the Start Group**, not an absolute group. `encode_fetch_group` therefore writes
`0`, and `encode_fetch_range` writes `end_group - start_group`. Writing the
absolute group makes the relay clamp the request to the Largest Object, which
turns a one-group FETCH into an open-ended one.

## Control message framing

Control messages are `type || u16 length || payload`. A single QUIC read can
contain a response and the message that follows it (for example REQUEST_OK and
the first NAMESPACE, or SUBSCRIBE_OK and PUBLISH_DONE). The client therefore
reads exactly the type bytes, the two length bytes, and the declared payload,
so the next message is not consumed and discarded.

## Filters and properties

SUBSCRIBE carries `INCLUDE_PROPERTIES=1`, so the relay forwards object
properties. The video publisher stamps each object with a LOC Timestamp
(`0x10`, microseconds); the host subscriber reports the difference as latency.
Property lists use parity for their value shape (even: varint, odd: bytes),
which differs from the message-parameter shape table.
