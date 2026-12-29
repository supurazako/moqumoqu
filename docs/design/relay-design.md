# Local MOQT relay design

Status: M1-M16 implemented as a demo relay. It covers the draft-22 message
set, the main relay rules, multiple publishers with deduplication, namespace
publishers, pull/push federation, upstream failover/reconnect and the nine
interop cases. Host-only WebTransport and 0-RTT spikes are tracked separately.
See the milestone notes in [`docs/research/`](../research/).

The first implementation target is [relay-goal.md](../research/relay-goal.md)
(M1), now implemented in [`crates/relay/`](../../crates/relay/README.md).
Milestone notes refer to tools in the private companion demo checkout
(`demo.sh`, `video-tool`) where noted.

## Goal

Replace the external MOQtail relay for the Bad Apple demo with an in-repo Rust
relay, then extend the same crate toward full draft-22 relay conformance.

The relay should reuse `moqumoqu` for message and data-stream codecs, use `noq`
for QUIC, and speak the same `moqt-22` ALPN as the existing host tools and
firmware.

## Conformance warning

Draft-22 Section 1.6 requires **relays to implement all MOQT messages**. The
first milestones below are a demo relay, not a conformant relay. Do not label
the crate "MOQT conformant relay" until the full-relay milestone is complete.
Until then, the external MOQtail relay remains the reference for interop tests.

## Scope

### Demo relay (M1-M4)

- Native QUIC server with a pinned certificate, run as `relay --bind ...`.
- Multiple sessions, publishers and subscribers in one process.
- SETUP exchange, GOAWAY drain.
- PUBLISH_NAMESPACE, PUBLISH, PUBLISH_DONE.
- SUBSCRIBE, SUBSCRIBE_OK, REQUEST_ERROR, REQUEST_UPDATE.
- TRACK_STATUS.
- FETCH and FETCH_OK served from a bounded cache.
- Subgroup streams and object datagrams, including properties and priority.
- A small per-track cache of recent groups.
- Discovery: SUBSCRIBE_NAMESPACE, SUBSCRIBE_TRACKS, NAMESPACE, PUBLISH_SKIPPED.
- Location filters and Range Filters on subscriptions and fetches.
- Fill fetch streams from the cache.
- Authorization token framing and a per-session token cache.

### Full relay (M5)

- Every message defined in draft-22 Table 5.
- Multiple publishers per track and stable track properties.
- Held SUBSCRIBE requests and prefix-overlap rejection.
- Request ID, filter-range and setup-limit validation.
- Upstream relay/publisher behavior where required by relay rules.
- Request migration, 0-RTT and WebTransport only if the transport layer
  supports them.
- Full relay conformance tests against the interop suite.

## Crate layout

```
crates/relay/
  Cargo.toml
  README.md
  examples/zero_rtt_probe.rs
  src/
    main.rs        CLI, TLS, QUIC endpoint, setup HTTP, signal handling
    config.rs      limits, timeouts, cache sizes, upstream config
    state.rs       RelayState, tracks, sessions, subscriptions
    session.rs     per-connection setup, control stream, request dispatch
    cache.rs       bounded per-track object cache and range selection
    filters.rs     location/range/property filter evaluation
    policy.rs      scoped-token policy parsing, reload and matching
    upstream.rs    upstream SUBSCRIBE, FETCH, TRACK_STATUS, federation
  tests/           real-QUIC endpoint security and session API tests
```

`relay` is a binary crate in the workspace and depends on `moqumoqu`, `noq`,
`rustls`, `tokio` and `bytes`. Use manual argument parsing like the existing
tools unless the CLI grows enough to justify `clap`.

## State model

All shared state lives behind one `Arc<RwLock<RelayState>>`. Keep lock scopes
short and never hold a lock across an `.await`.

```rust
struct RelayState {
    sessions: HashMap<SessionId, SessionHandle>,
    namespaces: HashMap<Namespace, NamespaceEntry>,
    tracks: HashMap<FullTrackName, TrackEntry>,
}

struct NamespaceEntry {
    publishers: HashMap<SessionId, RequestId>,
    subscribers: HashMap<SessionId, RequestId>,
}

struct TrackEntry {
    publishers: HashMap<SessionId, UpstreamTrack>,
    subscriptions: HashMap<SubscriptionId, Subscription>,
    largest: Option<Location>,
    cache: ObjectCache,
    end_of_track: bool,
}

struct UpstreamTrack {
    session: SessionId,
    alias: u64,            // publisher's Track Alias
    properties: Vec<Entry>,
}

struct Subscription {
    session: SessionId,
    request_id: u64,
    track_alias: u64,      // relay-assigned downstream alias
    forward: bool,
    subscriber_priority: u8,
    group_order: u8,
    location_filter: Option<LocationFilter>,
    range_filters: Vec<(u64, RangeFilter)>,
    last_sent: Option<Location>,
}

struct CachedObject {
    location: Location,
    subgroup_id: Option<u64>,
    publisher_priority: u8,
    properties: Bytes,
    payload: Bytes,
    delivery: Delivery,    // Subgroup or Datagram
    end_of_group: bool,
    received_at: Instant,
}
```

Use `Bytes` for payloads and properties so fan-out to several subscribers is a
cheap reference-counted clone.

## Per-session state

```rust
struct SessionHandle {
    connection: noq::Connection,
    control_send: Mutex<noq::SendStream>,
    requests: Mutex<HashMap<u64, RequestHandle>>,
    publisher_aliases: Mutex<HashMap<u64, FullTrackName>>,
    subscriber_aliases: Mutex<HashMap<u64, SubscriptionId>>,
    next_track_alias: AtomicU64,
    token_cache: Mutex<auth::TokenCache>,
    draining: AtomicBool,
}
```

- One task reads the session's control stream.
- One task per bidi request stream.
- One task per incoming unidirectional data stream.
- One task reads incoming datagrams.
- The `Connection` is cloneable, so forwarding tasks can open new uni streams
  or send datagrams without a central writer task.
- A request stream's `SendStream` is kept in a `Mutex` so the request task and
  later response paths (PUBLISH_DONE, REQUEST_OK) can write to it.

## Task and forwarding model

### Publisher connects

1. Accept a uni control stream, read the client SETUP, send the server SETUP.
2. Accept bidi request streams. The first message selects the handler.
3. PUBLISH_NAMESPACE registers a namespace, replies REQUEST_OK and notifies
   namespace subscribers (M3).
4. PUBLISH registers the track and the publisher's track alias, replies
   REQUEST_OK.
5. Accept uni data streams and datagrams. Map the upstream track alias to the
   full track name through the session.
6. Parse each object, update `largest`, insert into the cache, and fan out to
   matching subscriptions.
7. PUBLISH_DONE marks the track ended and forwards PUBLISH_DONE to subscribers.

### Subscriber connects

1. SETUP exchange as above.
2. SUBSCRIBE looks up the track. If there is no publisher, reply with
   DOES_NOT_EXIST or hold for RENDEZVOUS_TIMEOUT (M3).
3. Allocate a downstream Track Alias, reply SUBSCRIBE_OK with LARGEST_OBJECT,
   and register the subscription.
4. Start from the requested Location Filter. For a past range, serve cached
   objects; for NextObject, start with future objects.
5. Read REQUEST_UPDATE on the same request stream and update forward,
   priority, filters and end locations.
6. On stream reset or cancellation, remove the subscription.

### Object fan-out

When an object arrives from a publisher:

1. Check the subscription's forward flag and filters.
2. Re-encode the object with the subscriber's Track Alias.
3. Subgroup deliveries open a new uni stream per object in M1. Reusing one
   stream per subgroup is an M5 optimization.
4. Datagram deliveries are re-encoded as object datagrams.
5. Update `last_sent` for cache/FETCH and PUBLISH_DONE accounting.

Do not hold the global state lock while writing to QUIC. Clone the session
handle, alias and object, drop the lock, then await the write.

### FETCH

1. Parse the FETCH Location Filter and Range Filters.
2. Select matching cached objects.
3. Reply FETCH_OK with the end location.
4. Open one uni stream, write FETCH_HEADER, then the fetch objects.
5. If part of the range is missing, use End of Unknown Range markers. An
   upstream fetch (M4) can fill cache misses from the publisher.

### GOAWAY / shutdown

On SIGTERM or Ctrl-C:

1. Stop accepting new sessions.
2. Send GOAWAY to every session with a drain timeout.
3. Reject new requests with REQUEST_ERROR GOING_AWAY.
4. Wait for in-flight request streams to finish or time out.
5. Close the endpoint.

## Cache design

- One `ObjectCache` per track.
- Bounded by object count and total bytes; evict oldest groups first.
- Key: `(group_id, object_id)`.
- Store the object header fields, properties and payload.
- `largest` is the maximum Location ever accepted for the track.
- `select(filter)` returns objects in ascending group/object order.
- FETCH and fill read from this cache. The demo needs at least the latest
  group of `moqumoqu/video`.
- Cache insertion happens before fan-out, using `Bytes` clones.

## Track aliases and request IDs

- Track Aliases are per session. The relay assigns downstream aliases from a
  session-local counter and never reuses a live alias.
- Request IDs are per session. Client-initiated requests must be even; the
  relay validates parity and rejects duplicates with INVALID_REQUEST_ID.
- When the relay acts as a client to an upstream relay/publisher, it allocates
  even Request IDs and increments by two.
- A request stream maps one `RequestId` to one handler and one send stream.

## Error handling

- Unknown message type: close the session with PROTOCOL_VIOLATION.
- Known but unsupported request: REQUEST_ERROR NOT_SUPPORTED.
- Malformed control message, bad request parity or duplicate request ID:
  close or reject as required by draft-22.
- Malformed data stream/header: reset the stream; if the session state is
  corrupted, close with PROTOCOL_VIOLATION.
- A control stream that closes during the session: close with
  PROTOCOL_VIOLATION.
- Log protocol errors with the peer, message type and request ID.

## Milestones

### M1: one publisher, one subscriber

- Skeleton, TLS, SETUP, PUBLISH_NAMESPACE, PUBLISH, SUBSCRIBE, data fan-out.
- Test: host video publisher and host subscriber exchange subgroup frames.

### M2: demo parity (implemented)

- TRACK_STATUS, cache, FETCH/FETCH_OK, PUBLISH_DONE.
- Test: host track-status and FETCH of the latest cached group.
- Test: ESP32 FETCH and datagram video against the new relay.
- Result: the ESP32 draws one cached frame, then continues with live
  datagrams; PUBLISH_DONE is forwarded to subscribers.

### M3: multiple subscribers and discovery (implemented)

- Multiple publishers/subscribers, REQUEST_UPDATE, location/range filters.
- SUBSCRIBE_NAMESPACE, SUBSCRIBE_TRACKS, NAMESPACE, PUBLISH_SKIPPED.
- Test: range-filter and pause/resume tests from the current README.
- Result: two subscribers both receive the live stream; priority, object ID,
  subgroup and object-property filters select as expected; namespace and track
  discovery return the published namespaces and tracks.

### M4: fill, auth and notifications (implemented)

- FILL_PARAMETERS and fill fetch streams from cache.
- Authorization token cache and advertised MAX_AUTH_TOKEN_CACHE_SIZE.
- PUBLISH_STATE_NOTIFY forwarding, object delivery timeouts, padding.
- Future track announcements after SUBSCRIBE_TRACKS.
- Track Property Filters on track discovery.
- Test: auth token, fill, padding and notification cases.
- Result: fill returned a cached frame plus live video; a USE_VALUE token was
  accepted; PUBLISH_STATE_NOTIFY and PUBLISH_DONE reached the subscriber;
  padding stream/datagram were accepted and ignored; future tracks were pushed
  to a waiting discovery subscriber; Track Property Filters selected matching
  tracks; subgroup streams use `stopped()` for the FIN/ack timeout.

### M5: full relay

- Message and relay-rule coverage: all Table 5 messages, request ID and
  SETUP-limit validation, track properties in every response, multiple
  publishers, bounded deduplication, held subscriptions, RENDEZVOUS_TIMEOUT
  and prefix-overlap rejection. Implemented.
- Upstream federation: namespace publishers receive SUBSCRIBE for requested
  tracks; relay-to-relay SUBSCRIBE, FETCH, TRACK_STATUS, namespace discovery,
  SUBSCRIBE_TRACKS discovery and upstream fill merging work on demand.
  Implemented.
- Request migration, WebTransport and 0-RTT remain transport features.
- Relay-to-relay publishing of local namespaces upstream is implemented in M6.
- Test: the nine interop-client cases pass against the local relay; the
  conformance document reports the remaining transport and publishing scope.

### M6: publish federation (implemented)

- Forward local PUBLISH_NAMESPACE and PUBLISH to an upstream relay.
- Rewrite aliases for the upstream direction and forward subgroup streams,
  datagrams, PUBLISH_DONE and PUBLISH_STATE_NOTIFY.
- Apply upstream REQUEST_UPDATE to the publish path.
- Test: edge publisher -> upstream subscriber in datagram and subgroup modes;
  M5 pull federation and interop stay green.
- Result: 49 datagram and 40 subgroup frames arrived through the edge relay;
  PUBLISH_DONE propagated upstream; pull federation and interop still pass.
- Full scope and acceptance criteria: [relay-m6.md](../research/relay-m6.md).

### M7: local relay default and demo hardening (implemented)

- Build and run the local relay from `demo.sh` by default.
- Host smoke covers datagram/subgroup, TRACK_STATUS, FETCH, discovery and fill.
- Federation smoke covers push and pull directions.
- Keep `RELAY_BIN` as an external MOQtail override.
- Result: both smoke commands pass; 49 frames per delivery mode and 49 frames
  in each federation direction.
- Full scope and result: [relay-m7.md](../research/relay-m7.md).

### M8: subgroup benchmark and fast path (implemented)

- Add `./demo.sh bench` for subgroup batching and datagram baselines.
- Copy object bytes verbatim when filtering, timeouts and deduplication leave
  the subgroup unchanged.
- Result: subgroup `objects-per-stream=8` reached about 12k obj/s versus about
  4k obj/s for one object per stream in a local unlimited run; datagram stayed
  around 370 obj/s.
- Full scope and result: [relay-m8.md](../research/relay-m8.md).

### M9: cache TTL and limits (implemented)

- Add per-track cache TTL and configurable object/byte limits.
- Hide expired objects from FETCH and fill; prune expired objects and empty
  tracks periodically.
- Result: default cache is 600 objects, 4 MiB and a 30-second TTL; `0` TTL
  disables expiry.
- Full scope and result: [relay-m9.md](../research/relay-m9.md).

### M10: live video batching (implemented)

- Add `publish --frames-per-group N` for subgroup video.
- Update the host subscriber and firmware to decode every object in a stream.
- Keep datagram delivery and telemetry/control unchanged.
- Result: four-frame groups deliver through the relay; `N=1` remains the
  default.
- Full scope and result: [relay-m10.md](../research/relay-m10.md).

### M11: multiple upstream failover (implemented)

- Make `--upstream` repeatable.
- Try upstreams in order for pull SUBSCRIBE, FETCH, TRACK_STATUS and fill.
- Push uses the first upstream that accepts a namespace.
- Discovery stays on the first configured upstream.
- Result: an empty primary and a publisher on the secondary delivered 58
  frames through the downstream relay.
- Full scope and result: [relay-m11.md](../research/relay-m11.md).

### M12: upstream reconnect (implemented)

- Persist pull subscription configs/parameters and retry after GOAWAY or a
  request-stream failure.
- Detach the old upstream publisher without ending local subscriptions.
- Retry upstreams in order with connection timeouts and backoff.
- Result: video resumed on the same downstream subscription; 29 frames before
  GOAWAY and 127 after reconnect, with no PUBLISH_DONE.
- Full scope and result: [relay-m12.md](../research/relay-m12.md).

### M13: WebTransport gateway spike (implemented)

- Add `webtransport-gateway` with `web-transport-noq`: one WebTransport
  session per native relay connection, streams and datagrams bridged 1:1.
- Add `wt-probe` for SETUP/SUBSCRIBE and video frame counting.
- Result: 41 datagrams and 40 subgroup frames through the gateway; browser
  JavaScript, production HTTPS and ESP32 remain out of scope.
- Full scope and result: [relay-m13.md](../research/relay-m13.md).

### M14: native QUIC 0-RTT spike (implemented)

- `--enable-0rtt` sets the server early-data limit and accepts 0.5-RTT.
- A host probe reuses a TLS resumption store and verifies the second
  connection is accepted as 0-RTT.
- SUBSCRIBE/FETCH/TRACK_STATUS are allowed; side-effectful requests wait for
  `authenticated()`. (M16 later deferred every 0-RTT request.)
- Result: `zero_rtt=true` and SUBSCRIBE_OK with a publisher; without the
  flag, the probe reports no resumption.
- Full scope and result: [relay-m14.md](../research/relay-m14.md).

### M15: 0-RTT upstream reconnect (implemented)

- Share the upstream client config and TLS resumption store across M12
  reconnect attempts.
- Try 0-RTT first, then fall back to 1-RTT when setup is rejected or the
  upstream is still down.
- Result: the same downstream subscription resumed after an upstream restart:
  30 frames before GOAWAY and 168 after reconnect.
- Full scope and result: [relay-m15.md](../research/relay-m15.md).

### M16: 0-RTT replay and cache hardening (implemented)

- Read 0-RTT requests, data streams and datagrams only after
  `Connection::authenticated()`.
- Keep `(group, object)` deduplication before cache insertion; the replay
  window is at least the cache size, and a cached location is always a
  duplicate. Add regression tests for that behavior.
- Result: the M14 probe and M15 reconnect still pass, and no 0-RTT data is
  applied before authentication.
- Full scope and result: [relay-m16.md](../research/relay-m16.md).

## Transport follow-up

WebTransport and 0-RTT are investigated separately in
[transport-investigation.md](../research/transport-investigation.md). M13 implements the
host-only gateway; direct MOQT-over-WebTransport requires a transport
abstraction, and WebTransport is not practical on the ESP32. M14-M16 added an
experimental native QUIC 0-RTT path for the relay and host reconnect behind
`--enable-0rtt`; firmware 0-RTT remains out of scope.

## Test plan

- Unit tests for cache selection, alias allocation, request parity and filter
  matching.
- Host integration: relay + `video-tool publish` + `video-tool subscribe`.
- Host control: track-status, fetch, discovery, request updates.
- ESP32 integration: FETCH, datagram video, pause/resume, GOAWAY reconnect.
- Interop client: run the interop TAP cases against the new relay.
- Soak test: multiple publishers/subscribers, cache eviction and reconnect.
- Performance: bench-publish/bench-subscribe before and after stream batching.

## Resolved design questions

- Upstream federation is implemented in M5 as an on-demand per-track client,
  with namespace discovery and namespace-only publisher SUBSCRIBE.
- The cache uses both an object count and a byte limit so the host has a
  predictable memory cap.
- M2 stayed cache-only; upstream request state lives in M5.
- The relay accepts explicit certificate paths; `demo.sh` supplies defaults.
- Subgroup stream batching was measured in M8. M10 added `--frames-per-group`
  to the live video path; one object per group remains the default.
