# Draft-22 conformance notes

Reference: `draft-ietf-moq-transport-22` (1 October 2026), fetched from
`https://www.ietf.org/archive/id/draft-ietf-moq-transport-22.txt`.

This is an audit of the wire formats and behaviours used by `moqumoqu` and the
M5Stack demo. The endpoint crates remain a subset aimed at live low-rate
media; they do not implement every draft-22 feature.

## Conformance statement

Draft-22 Section 1.6 allows non-relay endpoints to implement only the subset of
functionality they need. The `moqumoqu` and `moqumoqu-client` crates are a
**non-relay endpoint subset**. "Conformant" in this document means conformant
for the messages and behaviours listed below; anything not listed is not
claimed. Relays MUST implement all messages, so relay conformance is the
responsibility of an external conformant relay.

The in-repository demo relay is implemented in
[`crates/relay/`](../../crates/relay/README.md) with cache/TTL, FETCH,
discovery, Range Filters, fill, auth-token framing and policy,
PUBLISH_STATE_NOTIFY, object/subgroup timeouts, future track announcements,
Track Property Filters, multiple publishers, deduplication, held subscriptions,
RENDEZVOUS_TIMEOUT, namespace publishers, pull/push federation, upstream
failover and reconnect, plus host-only WebTransport and experimental 0-RTT
spikes. All nine
interop-client cases pass against it. Remaining limits include request
migration, relay meshes and full relay conformance, so it is not advertised as
a fully conformant relay.

Even a subset endpoint has mandatory behaviour for messages it does not
implement: an unknown message type closes the session, and a known but
unsupported request is answered with REQUEST_ERROR NOT_SUPPORTED rather than
ignored. The firmware and host request handlers follow that rule.

## What matches

| Area | Draft-22 | Status |
|---|---|---|
| Variable-length integers | Section 8.1: leading-one length, 1-9 bytes, `0xFF` + 8 bytes | conformant |
| Control framing | Section 9: type (vi64) + 16-bit length + body | conformant |
| Message types | Table 5 | conformant for implemented messages |
| SETUP | Section 9.1: PATH, AUTHORITY, MAX_FILTER_RANGES, MAX_REQUEST_UPDATES | conformant for native QUIC |
| Request IDs | Section 6.4.2.1: client even, +2 per request | conformant |
| SUBSCRIBE / SUBSCRIBE_OK | Sections 9.6-9.7 | conformant, including LARGEST_OBJECT |
| PUBLISH / PUBLISH_DONE | Sections 9.8-9.9 | conformant, including Stream Count |
| PUBLISH_STATE_NOTIFY | Section 9.10 | encode/parse; firmware logs it |
| PUBLISH_SKIPPED | Section 9.19 | encode/parse; host logs it |
| TRACK_STATUS | Section 9.13 | conformant, including LARGEST_OBJECT |
| REQUEST_UPDATE | Section 9.5 | conformant, including FORWARD and LARGEST_OBJECT |
| FETCH / FETCH_OK | Sections 9.11-9.12 | conformant for cached ascending/descending ranges and publisher responses |
| FETCH_CANCEL | Section 12.5: stream reset CANCELLED 0x1 | conformant |
| PUBLISH_NAMESPACE | Section 9.14 | conformant |
| SUBSCRIBE_NAMESPACE / TRACKS | Sections 9.15, 9.18 | conformant on the host |
| NAMESPACE / NAMESPACE_DONE | Sections 9.16-9.17 | NAMESPACE conformant |
| Message parameters | Section 9.20 | types and shapes conformant |
| Location filters | Section 9.20.9 | types 0-5, checked EndGroupDelta |
| Range filters | Sections 3.3.2, 8.6, 9.20.10-9.20.14 | types 0x25-0x29, SetID, property type, delta ranges, limit/duplicate validation |
| FILL_PARAMETERS | Sections 3.4, 9.20.15 | count + inner parameters; host fill fetch |
| Delivery timeouts | Sections 5.2, 9.20.3-9.20.4, 10.1-10.2 | parameters and properties; object timeout check |
| Subgroup header/object | Section 11.3.1 | flags, fields and all Subgroup ID modes |
| Object Status | Section 11.1.1 | exposed; unknown values rejected |
| Object datagram | Section 11.2.1 | flags, fields and properties conformant |
| Fetch header/objects | Section 11.4 | ascending and descending forms |
| Properties | Section 8.3 | parity (even varint, odd bytes) conformant |
| Authorization Token | Section 8.9 | Token structure, Alias Types 0x0-0x3, alias cache with size limit |
| Padding | Section 11.5 | stream 0x132B3E28, datagram 0x132B3E29; firmware discards |
| GOAWAY | Section 9.2 | parse; the firmware reconnects and reissues its requests |
| Unknown messages | Sections 1.6, 9 | unknown type closes; known unsupported request gets NOT_SUPPORTED |
| Protocol violations | Section 12 | `DecodeError::Invalid`; the firmware closes with 0x3 |

## Fixes applied during the audit

1. **Request ID parity and sequence** (Section 6.4.2.1). The client must use
   even Request IDs and increment by 2. Fixed:
   - firmware: TRACK_STATUS 0, FETCH 2, subscriptions 4/6/8/10; video update 4;
   - video publisher: PUBLISH_NAMESPACE 0, PUBLISH 2/4/6;
   - bench publisher: PUBLISH 0.

2. **PUBLISH_DONE Stream Count** (Section 9.9). The bench publisher sent 0 after
   opening streams; it now reports the exact number. The video publisher sends
   `2^64-1`, which the draft allows when the exact count is unknown.

3. **LARGEST_OBJECT** (Sections 9.7, 9.13, 9.20.17). The publisher tracks the
   largest Location per track and includes it in SUBSCRIBE_OK,
   TRACK_STATUS_OK and REQUEST_UPDATE_OK.

4. **Object Status** (Section 11.1.1). `parse_object` now returns
   `status: Option<u64>` for Normal, End of Group (0x3) and End of Track
   (0x4); unknown values and properties on non-Normal statuses are rejected.

5. **Subgroup ID mode 0b01** (Section 11.3.1). The parser records the mode and
   `resolved_subgroup_id(first_object_id)` resolves "Subgroup ID is the first
   Object ID".

6. **Protocol violation handling** (Section 12). `DecodeResult` now uses
   `DecodeError::{NeedMore, Invalid}`. Invalid type bits, reserved values,
   overflow and malformed status/property combinations return `Invalid`. The
   firmware closes the session with PROTOCOL_VIOLATION (0x3) for invalid
   subgroup, object and datagram data.

7. **Filter overflow** (Section 9.20.9). Filter and fetch encoders return
   `InvalidData` when End Group precedes Start Group instead of silently
   writing a zero delta.

8. **Fetch flags and order** (Section 11.4.1). Unknown flag values 128-255 are
   rejected, and `parse_fetch_object_with_order` handles descending Group
   Order.

9. **SETUP option encoding** (Section 9.1). Even option types carry a bare
   varint, odd types carry a length-prefixed byte string. The client advertises
   MAX_FILTER_RANGES=32 and MAX_REQUEST_UPDATES=4 before using range filters.

10. **PUBLISH_STATE_NOTIFY** (Section 9.10). Added encode/parse for
    LARGEST_OBJECT, FORWARD and LOCATION_FILTER parameters. The firmware logs
    it. The publisher can send it with `--state-notify`; the MOQtail relay does
    not understand 0x22 yet, so it is off by default.

11. **PUBLISH_SKIPPED** (Section 9.19). Added the namespace-suffix and track
    body encoder/parser, and the host discovery tool logs skipped tracks.

12. **Range filters** (Sections 3.3.2, 8.6). Added `RangeFilter` with SetID,
    optional property type, delta-encoded inclusive ranges, matching and
    validation. SUBSCRIBE, FETCH and SUBSCRIBE_TRACKS can carry 0x25-0x29.
    The host `subscribe` command accepts `--range-filter` values.

13. **Delivery timeouts** (Sections 5.2, 10.1-10.2). Added the parameter and
    property types 0x02/0x06, PUBLISH track properties, and an object timeout
    check before sending. The local relay also waits for the subgroup FIN/ack
    with `noq::SendStream::stopped()`; the endpoint library does not.

14. **Fill** (Sections 3.4, 9.20.15). Added FILL_PARAMETERS (0x23) encoding and
    parsing. The host `subscribe --fill` requests a fill fetch stream and reads
    its FETCH_HEADER and fetch objects. The MOQtail relay serves the fill from
    its cache.

15. **Padding** (Section 11.5). Added padding stream and datagram encoders.
    The firmware discards both before subgroup/datagram parsing. The host has a
    `padding` command; padding datagrams are opt-in with `--padding-datagram`
    because the MOQtail relay rejects that type.

16. **Authorization Token** (Section 8.9). Added the Token structure for
    DELETE, REGISTER, USE_ALIAS and USE_VALUE, including length checks, and a
    session-local `TokenCache` that enforces MAX_AUTH_TOKEN_CACHE_SIZE,
    duplicate aliases and unknown aliases. The host `subscribe --auth-token`
    sends a USE_VALUE token, which the relay parses. Authorization policy is
    still the application's responsibility.

17. **Publisher-side FETCH** (Sections 9.11-9.12, 11.4). Added `parse_fetch`,
    FETCH_OK encoding, FETCH_HEADER/FETCH object encoding and a bounded video
    cache. The host publisher answers an upstream FETCH from the relay; the
    relay log shows `Upstream FETCH ... accepted`. This also gives the relay a
    publisher-side path for fill.

18. **GOAWAY reconnect** (Section 9.2). The ESP32 demos now loop around the
    session: after GOAWAY or connection loss they wait, reconnect, and reissue
    FETCH, SUBSCRIBE and REQUEST_UPDATE. This is a reconnect-and-resubscribe
    approximation, not in-session request migration. If the relay is up but
    the publisher is not, a rejected video SUBSCRIBE also triggers a retry.

19. **Unknown and unsupported messages** (Sections 1.6, 9). Added
    `is_known_message`, `is_request_first`, `is_request` and
    `encode_request_error`. The firmware and host tools now close with
    PROTOCOL_VIOLATION on an unknown or out-of-place message, and answer a
    known but unsupported request with REQUEST_ERROR NOT_SUPPORTED. The first
    server message must be SETUP, the host tools watch the control stream for
    GOAWAY/unknown messages, and the firmware rejects peer-initiated requests
    such as PUBLISH with NOT_SUPPORTED.

## Remaining scope

- Native QUIC through `noq` is the default and only device transport. A
  host-only WebTransport gateway spike and an experimental relay 0-RTT path
  exist; firmware 0-RTT and direct WebTransport are out of scope. GOAWAY is
  handled by reconnecting and reissuing requests, not by moving in-flight
  requests to a new session.
- Endpoint delivery timeout enforcement covers the object send check. The
  local relay implements the subgroup FIN/ack timer with
  `noq::SendStream::stopped()`, but the firmware does not.
- The relay deduplicates objects from multiple publishers with a bounded
  per-track history. It subscribes to namespace-only publishers and supports
  per-track upstream SUBSCRIBE, FETCH, TRACK_STATUS, namespace discovery,
  push federation, ordered upstream failover (M11) and pull reconnect after
  GOAWAY (M12). Full relay meshes are not implemented.
- SUBSCRIBE_TRACKS discovery and FILL_PARAMETERS are mirrored upstream. The
  local relay merges the fetched fill range into its cache before serving the
  downstream fill stream.
- MAX_FILTER_RANGES is advertised by the client and the relay (32) and checked
  by `validate_range_filters`.
- Track Property Filters are applied by the local relay during track
  discovery; the endpoint library only encodes and parses them.
- The endpoint library provides token encoding, the per-session cache and
  alias resolution; deciding whether a token is acceptable is the
  application's responsibility. The relay adds `--auth-file` scoped-token
  policy and SIGHUP reload.

The host tools are deliberately lenient: they skip malformed data rather than
closing the session. The library and the M5Stack firmware enforce the
PROTOCOL_VIOLATION path.

LOC Timestamp (property 0x10) is a provisional registration from
`draft-ietf-moq-loc`, not a core draft-22 property. Unknown properties must be
ignored by peers, so using it is compatible with the extension model. The
firmware has no synchronized clock, so it logs the publisher timestamp and the
inter-frame delta; end-to-end latency is measured on the host.

## Second pass

The fixed areas were re-checked against Sections 3.3.2, 3.4, 6.4.2.1, 8.6,
8.9, 9.1, 9.7, 9.9, 9.10, 9.13, 9.19, 9.20, 10.1-10.2, 11.1.1, 11.2.1,
11.3.1, 11.4.1, 11.5 and 12. No remaining wire-format mismatches were found in
the implemented subset. The remaining items are the scope limits listed above
and the deliberate host-side leniency.

## Automated tests

Run all host tests with:

```sh
cargo test --workspace
```

The draft-22 checks are split into three layers, separate from the interop
runner's TAP cases:

- `crates/moqumoqu/tests/draft22_conformance.rs`: table values, SETUP option shapes,
  request/response bodies, Location/Range Filter delta encodings, timeouts,
  fill, namespace messages, subgroup/object framing, datagrams, FETCH streams,
  auth tokens and constants.
- `crates/moqumoqu/tests/protocol_security.rs`: truncated frames, trailing bytes,
  oversized lengths, overflowing varints/offsets, invalid flags and statuses,
  filter limits, auth-token shapes/cache bounds, and invalid Range Filter
  structs; malformed input must return a decode error and must not panic.
- `crates/moqumoqu/tests/parser_robustness.rs`: deterministic seeded mutations, all
  prefixes of valid encodings and pseudo-random buffers against every parser,
  checking that calls never panic or report over-consumption.
- `fuzz/` (`cargo-fuzz`/libFuzzer, nightly-only, outside the workspace):
  `moqt_parse` exercises every protocol parser plus RangeFilter round trips;
  `policy_parse` exercises relay auth policy parsing/authorization and rule
  comparison; `provision_commands` exercises provisioning state-machine
  command sequences and commit/re-encode invariants; `provision_decode`
  exercises length-prefixed NVS blob decoding and schema v3 re-encoding.
  Local smoke runs passed without crashes. See
  [`fuzz/README.md`](../../fuzz/README.md).
- `crates/relay/tests/endpoint_security.rs`: starts the real relay binary with a
  test-only certificate and drives malformed traffic over QUIC; verifies
  INVALID_REQUEST_ID (4) for odd/duplicate IDs, DUPLICATE_TRACK_ALIAS (5),
  PROTOCOL_VIOLATION (3) for malformed/incomplete SETUP, out-of-order control
  messages, non-request-first/unknown request-stream messages and malformed
  request frames, GOAWAY close (0), and request-level INVALID_FILTER /
  MALFORMED_AUTH_TOKEN / UNAUTHORIZED errors while the session stays usable.
  With `--auth-file` it also verifies default-deny, unknown/malformed token
  handling, scoped operation/namespace/track ACLs, namespace-wide request
  denial for track-scoped tokens, overlapping rotation tokens and the
  session token-alias cache, plus SIGHUP reload (excluding `#[cfg(unix)]`):
  atomic swap, selective session close on removed/changed token rules and
  retention of the previous policy on malformed or insecure-permission
  reloads. It also verifies weak-token rejection, auth-failure session close
  (`TOO_MANY_AUTH_FAILURES`), `--max-sessions` (`TOO_MANY_SESSIONS`) and the
  `--auth-file`/`--enable-0rtt` conflict. Relay unit tests cover policy
  parsing, matching, constant-time token comparison, rotation overlap,
  limits, token-rule comparison, failure-log suppression, the failure window
  and private-file loading.
- `crates/moqumoqu-provision` and `crates/moqumoqu-esp/src/provisioning.rs`: host tests for
  provisioning value validation (SSID/password limits, control characters,
  socket addresses, bounded hex/outer DER certificate check), auth-token
  validation, boundary/max sizes, line protocol state machine (including
  clear/retry and token clear sequences), runtime option commands/validation,
  schema v3 encode/decode, NVS key length limits, v1/v2-to-v3 default
  migration, and corrupt/missing option or token rejection (including the
  16-byte minimum for non-empty tokens). NVS blob storage writes schema v3 fields with a final `ready`
  marker and uses bounded reads; the console line reader bounds line length
  and handles invalid UTF-8/control input. `tools/provision.py` +
  `tools/test_provision.py` cover env/CLI runtime options and auth token,
  command construction, serial framing (pty), split/partial writes and
  error/timeout capture; `tools/provision_hil_check.py` is the
  hardware-in-the-loop negative test (malformed commands/lines, invalid
  runtime options/ranges, malformed auth token, invalid UTF-8, overlong line,
  serial close/reopen with staged state, no password/token echo, runtime
  options and token staged, final commit). Tab5 HIL verified fresh and
  `--reset` provisioning, partial/no-ready and invalid-ready NVS images
  entering provisioning, v1/v2 config migration, non-default runtime options
  and auth tokens saved/reloaded/masked through NVS, verified host tools
  against a managed relay, and the provisioning RX buffers were raised to
  16 KiB after a 4 KiB USB-Serial-JTAG overflow was found with overlong lines.
  NVS encryption is prepared as an opt-in Tab5 config (compile-verified) but
  disabled by default because enabling it on borrowed hardware would burn an
  eFuse HMAC key.
- `crates/moqumoqu-client/tests/security.rs`: exact pinned-leaf matching (including
  rejection of empty pins and empty `LocalPinned` config), Managed profile
  requiring a non-empty token while keeping pinning, ALPN/provider pinning,
  and reset-key authentication/redaction; `tests/insecure_dev.rs` is compiled
  with `--features insecure-dev` and checks the explicit dev verifier accepts
  arbitrary certs while keeping the MOQT ALPN and provider.

Parser hardening found by these checks: length conversion now rejects values
that do not fit or overflow offset arithmetic (safe on 32-bit targets too),
trailing bytes in fixed control bodies are rejected, parameter/property type
overflow returns `Invalid`, and invalid manually-built Range Filters return
`InvalidData` from `encode_body` instead of underflowing.

## Regression

The extended hardware/demo checks below were run in the private companion
`moqumoqu-demos` checkout (`./demo.sh`, `video-tool` and board firmware) and
are recorded here as historical validation. The reusable crates in this
repository are covered by the automated tests above and the local interop
script (`./crates/interop-client/run-local.sh`).

After the fixes:

- `cargo test -p moqumoqu`: 95 unit tests plus the separate draft-22
  conformance, protocol-security and deterministic parser-robustness suites;
- `cargo test -p relay`: 34 unit tests plus 12 real-QUIC endpoint negative
  tests (including managed `--auth-file` default-deny/ACL/alias/SIGHUP
  reload/abuse-limit coverage);
- `cargo test -p moqumoqu-provision`: 14 unit tests;
- `cargo +nightly fuzz run` local runs: no crashes in target smoke runs;
- managed-token demo: a relay with `--auth-file` rejected no-token and
  wrong-token requests, accepted a scoped token through host `video-tool`,
  and the Tab5 firmware provisioned with an NVS schema v3 token connected,
  subscribed and received frames using `ClientProfile::Managed`; the token
  was masked in status/logs and removed again after the test;
- interop client: 9/9 cases against the MOQtail relay and 9/9 against the
  local relay;
- local pull federation: a subscriber on a downstream relay received datagram
  and subgroup video from a publisher on an upstream relay; TRACK_STATUS,
  FETCH, SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS were served through the
  downstream relay; a federated `--fill` subscription fetched 30 older objects
  upstream and served them from the local fill stream;
- M6 push federation: an upstream subscriber received 49 datagram and 40
  subgroup frames from an edge publisher; PUBLISH_DONE status 2 propagated
  upstream; the edge relay re-sent PUBLISH_NAMESPACE and PUBLISH with its own
  aliases; `--pause-after 2 --pause-for 2` paused and resumed the upstream
  publish path;
- M7 demo adoption: `./demo.sh smoke` passed datagram and subgroup modes (49
  frames each) plus TRACK_STATUS, FETCH, discovery and fill without MOQtail;
  `./demo.sh smoke-federation` passed 49 push and 49 pull frames;
- M8 batching: `./demo.sh bench` measured about 4.1k obj/s for one object per
  subgroup stream and about 12k obj/s for eight objects per stream in an
  unlimited local run; datagram stayed around 370 obj/s;
- M9 cache: expired objects are hidden from FETCH and fill, expired objects
  and empty tracks are pruned, and `--cache-ttl-ms 0` disables expiry;
- M10 live batching: four video frames per subgroup stream delivered 40
  frames through the relay; the host subscriber and firmware decode every
  object in a stream; default one-object streams still pass smoke;
- M11 failover: with an empty primary upstream and a publisher on the
  secondary, the downstream subscriber received 58 frames; TRACK_STATUS,
  FETCH and fill also skipped the rejecting primary;
- M12 reconnect: an upstream GOAWAY did not end the downstream subscription;
  29 frames arrived before the outage and 127 after the upstream relay was
  restarted, with no PUBLISH_DONE;
- M13 WebTransport gateway: a Rust WebTransport probe completed SETUP and
  SUBSCRIBE and received 41 datagram or 40 subgroup video frames through the
  gateway; browser JavaScript and ESP32 WebTransport are out of scope;
- M14 0-RTT spike: with `--enable-0rtt`, the second probe connection reported
  `zero_rtt=true` and SUBSCRIBE_OK against a running publisher; without the
  flag it reported no resumption; side-effectful requests wait for
  authentication;
- M15 0-RTT reconnect: an upstream GOAWAY reconnect logged
  `0-RTT accepted` and the same downstream subscription resumed from 30 to
  168 frames; the reconnect path falls back to 1-RTT when needed;
- M16 0-RTT hardening: 0-RTT requests, data streams and datagrams wait for
  `Connection::authenticated()`; the replay window covers the cache size and
  duplicate objects cannot replace cached payloads; the M14 probe and M15
  reconnect still pass;
- namespace publisher: a relay-initiated SUBSCRIBE was accepted and the
  interop `announce-subscribe` case passed;
- deduplication: repeated `(group, object)` pairs are ignored after the first
  forwarding decision;
- M5Stack: cache FETCH, live datagram video, telemetry/control, and
  SUBSCRIBE_UPDATE pause/resume all work;
- range filters against the relay: priority 0-100 delivered 0 frames,
  priority 190-210 delivered 40; ObjectID and Subgroup filters excluded all
  video, and an object-property filter selected 25 of 25 cached frames;
- fill: `subscribe --fill` received a fill fetch stream plus live frames;
- padding: the relay accepted a 64-byte padding stream;
- delivery timeout parameters were accepted in SUBSCRIBE and PUBLISH;
- an AUTHORIZATION_TOKEN USE_VALUE parameter was parsed by the relay and the
  subscription still delivered 30 frames;
- local M5 relay: two subscribers both received 49 frames; priority 0-100
  delivered 0 and 190-210 delivered 39; namespace/track discovery returned
  `moqumoqu`; fill returned one cached frame plus live datagrams; a
  USE_VALUE auth token was accepted; PUBLISH_STATE_NOTIFY and PUBLISH_DONE
  reached the subscriber; padding was accepted; a waiting SUBSCRIBE_TRACKS
  received tracks published later; a Track Property Filter selected only
  matching tracks; a SUBSCRIBE held until its publisher appeared and then
  received frames; two publishers for one track were both accepted; the ESP32
  cache join drew one cached frame and then live datagrams;
- publisher-side FETCH: with the relay cache empty, the relay forwarded FETCH
  upstream and the publisher returned the cached object;
- GOAWAY: the ESP32 reconnected after the relay restarted, retried while the
  publisher was absent, and resumed video once both were available;
- message handling: unknown types close the session, unsupported known
  requests return NOT_SUPPORTED, and a non-SETUP first message is rejected.
