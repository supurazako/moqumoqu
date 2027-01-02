# Local MOQT relay

Demo relay for MOQT draft-22 over native QUIC: the message set, multiple
publishers, deduplication, held subscriptions, token policy, cache/TTL,
discovery, filters, fill, pull/push federation, upstream failover/reconnect and
the nine interop cases are covered. Host-only WebTransport
(`crates/webtransport-gateway`) and experimental 0-RTT (`--enable-0rtt`) are
separate spikes; request migration is not implemented.

The media/video walkthroughs below use `video-tool` from the private companion
`moqumoqu-demos` checkout. Reusable relay tests and the local interop client
live in this repository.

This is **not** yet a fully conformant relay. See
[`docs/design/relay-design.md`](../../docs/design/relay-design.md) and
[`docs/research/relay-goal.md`](../../docs/research/relay-goal.md).

## Build and run

```sh
cargo build -p relay

# Auto-generate relay-key.pem, relay-cert.pem and relay-cert.der on first run
RUST_LOG=info cargo run -p relay -- \
  --bind 0.0.0.0:14434 \
  --identity-dir ~/moqumoqu-relay
```

If the identity files already exist, they are reused. The default identity
directory is `./relay-identity`; pass `--cert-ip <lan-ip>` to choose the IP
SAN when the bind address is `0.0.0.0` and automatic detection is not right.
Explicit `--cert-file`/`--key-file` paths are still supported (and are also
generated if both files are missing).

The relay also serves the public certificate over plain HTTP on the same
port over TCP (`GET /relay-cert.der`, with CORS enabled) and hosts the browser
setup pages (`GET /provision` and `GET /config-generator`) so browser setup
tools can be opened from the relay's printed localhost URL without finding
files in the Arduino library folder. At startup it logs a setup code
derived from the certificate's SHA-256 fingerprint (for example
`certificate setup code: 4F2A9-C1D7B`); browser tools on another computer
require this code and verify the fetched certificate against it before use,
while tools on the same computer can fetch over localhost. Use
`--cert-http <addr:port>` to bind a different TCP address or `--no-cert-http`
to disable it. The private key is never served.

## Scoped token authorization

Pass `--auth-file <path>` to enable application-layer authorization. Without
that flag the relay keeps the anonymous local-demo behavior. With it, every
request must carry a matching MOQT `AUTHORIZATION_TOKEN` and the policy is
default-deny.

The file must be a regular file readable only by its owner (`chmod 600`);
group/other permission bits are rejected on startup and reload. Policy lines
are whitespace-separated (lines starting with `#` are comments):

```text
# label token operations namespace-prefix track-prefix
pub-video video-pub-token-0123 publish moqumoqu video
sub-video video-sub-token-0123 subscribe moqumoqu video
demo demo-token-0123456789 publish,subscribe moqumoqu *
```

- `token`: 16-256 visible non-whitespace ASCII bytes; use a random value such
  as `openssl rand -hex 32`. Shorter tokens are rejected by relay policy,
  provisioning and host tools.
- The policy file must be regular and `chmod 600`; group/other permission bits
  are rejected on startup and SIGHUP reload (the previous policy is kept).
- `operations`: comma-separated `publish` and/or `subscribe`.
- `namespace-prefix`: `*` or `/`-separated namespace fields (field-wise prefix).
- `track-prefix`: `*` or a byte prefix. Namespace-wide requests
  (`PUBLISH_NAMESPACE`, `SUBSCRIBE_NAMESPACE`, `SUBSCRIBE_TRACKS`) require
  `*`.

The relay never logs token values.

Multiple rules/tokens can be active at once. Rotate without restarting the
relay: add a new token line, send `SIGHUP` to reload the policy, reprovision
devices with the new token, remove the old line, then send `SIGHUP` again.
Reload is atomic; a malformed, unreadable or group/world-readable file logs
an error and keeps the previous policy. Sessions whose token rule was removed
or changed are closed with code 0 / `AUTHORIZATION_RELOAD`; unaffected
sessions stay connected.

Abuse limits: a session is closed with code 0 / `TOO_MANY_AUTH_FAILURES` after
8 failed authorizations within 5 seconds. Authorization failure warnings are
rate-limited to one per second (with suppressed counts). `--max-sessions`
defaults to 32; extra connections are closed with code 0 / `TOO_MANY_SESSIONS`
until a session disconnects. `--enable-0rtt` cannot be combined with
`--auth-file` until managed 0-RTT replay gating exists.

Tokens use MOQT token type 0 and `USE_VALUE`; the per-session alias cache
(`REGISTER` / `USE_ALIAS`) is also resolved through the same policy.

### Public viewing mode

For public viewing as an explicit opt-in, combine `--auth-file` with
`--public-view <namespace-prefix>` (for example `--public-view moqumoqu`).
Requests without a token are then allowed only for track-scoped read requests
(`SUBSCRIBE`, `TRACK_STATUS`, `FETCH`) whose namespace starts with that prefix.
Publishing, namespace-wide discovery and all other namespaces still require a
matching token. Previously invalid tokens are still rejected. `--public-view`
requires `--auth-file`; without a policy file the relay already allows
anonymous local-demo access and must not be exposed publicly.

Federation is optional. Start a downstream relay with an upstream address and
the upstream certificate in DER form:

```sh
RUST_LOG=info cargo run -p relay -- \
  --bind 127.0.0.1:14441 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem \
  --upstream 127.0.0.1:14440 \
  --upstream-cert-file ~/moqumoqu-relay-cert.der \
  --publish-upstream
```

`--publish-upstream` enables the M6 push direction. Repeat `--upstream` to
configure ordered failover; all upstreams share the certificate and authority.
Cache limits can be adjusted with `--cache-objects`, `--cache-bytes`,
`--cache-ttl-ms` (`0` disables expiry) and `--max-sessions` (default 32). The
certificate must contain the name the client validates. `--enable-0rtt` is
experimental and off by default (see
[`docs/research/relay-m14.md`](../../docs/research/relay-m14.md)); it cannot be combined with
`--auth-file`. The host tools
connect with TLS name `localhost`, and the demo certificate includes
`DNS:localhost`.

## What the relay supports

- SETUP exchange and ALPN `moqt-22`, including MAX_AUTH_TOKEN_CACHE_SIZE,
  MAX_FILTER_RANGES, MOQT_IMPLEMENTATION and MAX_REQUEST_UPDATES.
- Request ID validation: wrong parity or duplicate client Request IDs close
  the session with INVALID_REQUEST_ID.
- Malformed or incomplete SETUP/control frames, out-of-order control messages,
  non-request-first messages on request streams and malformed request frames
  close the session with PROTOCOL_VIOLATION. Duplicate Track Aliases close
  with DUPLICATE_TRACK_ALIAS.
- PUBLISH_NAMESPACE and PUBLISH, with REQUEST_OK.
- Multiple publishers for the same track. PUBLISH_DONE is sent downstream
  only after the last publisher ends.
- SUBSCRIBE with a relay-assigned downstream Track Alias and SUBSCRIBE_OK.
- A SUBSCRIBE for a not-yet-published track is held when a matching
  PUBLISH_NAMESPACE exists, then released by the first PUBLISH.
- RENDEZVOUS_TIMEOUT holds a SUBSCRIBE and returns TIMEOUT when no publisher
  appears.
- When a publisher announced a namespace but not the track, the relay sends
  SUBSCRIBE for the requested track to that publisher.
- Subgroup stream forwarding with the Track Alias rewritten.
- Object datagram forwarding with the Track Alias rewritten.
- A bounded per-track cache (default 600 objects / 4 MiB) with a 30-second
  TTL; expired objects are hidden from FETCH and fill.
- TRACK_STATUS with LARGEST_OBJECT.
- Track properties included in PUBLISH, SUBSCRIBE_OK, TRACK_STATUS_OK and
  FETCH_OK.
- FETCH and FETCH_OK served from the cache, including fetch streams.
- PUBLISH_DONE forwarded to subscribers.
- Multiple publishers and subscribers with independent downstream aliases.
- Object deduplication across multiple publishers, with a bounded history.
- Subgroup and Object ID Range Filters, Priority Filters and Object Property
  Filters, evaluated per subscription and per FETCH.
- SUBSCRIBE_NAMESPACE with NAMESPACE/NAMESPACE_DONE updates, mirrored
  upstream when federation is configured.
- SUBSCRIBE_TRACKS with pushed PUBLISH, PUBLISH_SKIPPED and future track
  announcements, mirrored upstream when federation is configured.
- Upstream federation for SUBSCRIBE, FETCH and TRACK_STATUS on tracks that are
  not local, plus upstream namespace and track discovery. `--upstream` can be
  repeated for ordered failover; discovery stays on the first upstream.
- Publish federation: local PUBLISH_NAMESPACE and PUBLISH can be forwarded to
  an upstream relay with `--publish-upstream`, including subgroup/datagram
  forwarding, PUBLISH_DONE and PUBLISH_STATE_NOTIFY.
- FILL_PARAMETERS with a fill fetch stream served from the cache; with
  federation, the missing fill range is fetched upstream and merged into the
  local cache first.
- AUTHORIZATION_TOKEN processing with a per-session alias cache; the server
  advertises MAX_AUTH_TOKEN_CACHE_SIZE = 4096. `--auth-file` adds scoped
  bearer-token authorization (default-deny, publish/subscribe and
  namespace/track prefix ACLs, multiple tokens for rotation overlap).
- PUBLISH_STATE_NOTIFY forwarding to subscribers.
- OBJECT_DELIVERY_TIMEOUT parameters/track properties, checked before
  forwarding and when selecting fill objects.
- SUBGROUP_DELIVERY_TIMEOUT using `noq::SendStream::stopped()` after FIN; a
  timeout resets the stream with DELIVERY_TIMEOUT (0x2).
- Track Property Filters applied during SUBSCRIBE_TRACKS and future PUBLISH.
- Padding streams and datagrams are accepted and discarded.
- REQUEST_UPDATE `FORWARD`, `SUBSCRIBER_PRIORITY` and `GROUP_ORDER` handling.
- Prefix-overlap rejection for SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS.
- Range filter count validation against MAX_FILTER_RANGES.
- Unknown messages close the session; unsupported known requests get
  REQUEST_ERROR NOT_SUPPORTED.
- Experimental native QUIC 0-RTT behind `--enable-0rtt`; 0-RTT requests,
  streams and datagrams wait for authentication before being applied. M12
  pull reconnect tries 0-RTT first and falls back to 1-RTT. See
  [`docs/research/relay-m16.md`](../../docs/research/relay-m16.md).
- Ctrl-C sends GOAWAY and closes the endpoint.

## What the demo still needs

- WebTransport, 0-RTT and request migration are assessed in
  [`docs/research/transport-investigation.md`](../../docs/research/transport-investigation.md).
  A host-only WebTransport gateway spike is in
  [`crates/webtransport-gateway/`](../webtransport-gateway/README.md); it does not
  change the relay. WebTransport is not practical on the ESP32; native QUIC
  0-RTT needs replay gating and a resumable client session store.
- M11 tries upstreams in order for per-track requests; discovery stays on the
  first upstream. M12 reconnects pull subscriptions after GOAWAY, but push and
  discovery sessions are not reconnected. A full relay mesh is not
  implemented.

## ESP32 compatibility

The M5Stack firmware's crypto provider is stripped to X25519 and
TLS13_AES_128_GCM_SHA256. The relay filters its own rustls provider to the same
two algorithms; without that, the ESP32 handshake times out.

The firmware completes its TRACK_STATUS + FETCH cache join against this relay:
it draws one cached frame, subscribes to the live track and continues with
datagram video. Control pause/resume works through REQUEST_UPDATE. The firmware
sends its NVS-provisioned bearer token when configured (`Managed` profile);
fill and other host tool paths are exercised by the host tools.

## Test with the host tools

Terminal 1:

```sh
cargo run -p relay -- \
  --bind 127.0.0.1:14440 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem
```

Terminal 2:

```sh
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --file test.bar --fps 10 --loop --delivery-mode datagram
```

Terminal 3:

```sh
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool track-status \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 --track video

./video-tool/target/debug/video-tool fetch \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --track video --group <group-from-track-status>

./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --filter next --out /tmp/relay-m2

# Range filter: only video objects with priority 190-210.
./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --filter next --range-filter priority:190-210 --out /tmp/relay-m3

# Discovery.
./video-tool/target/debug/video-tool subscribe-namespace \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --prefix moqumoqu

./video-tool/target/debug/video-tool subscribe-tracks \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --prefix moqumoqu

# Announce a namespace and wait, to exercise a held SUBSCRIBE.
./video-tool/target/debug/video-tool publish-namespace \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --prefix moqumoqu

# Track property filter: only tracks with OBJECT_DELIVERY_TIMEOUT 500.
./video-tool/target/debug/video-tool subscribe-tracks \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --prefix moqumoqu --range-filter track-property:0x02:500-500

# Fill, auth token and padding.
./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --filter next --fill --out /tmp/relay-m4-fill

./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --filter next --auth-token video-sub-token-0123 --out /tmp/relay-m4-auth

./video-tool/target/debug/video-tool padding \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --bytes 64 --padding-datagram
```

Repeat the publisher with `--delivery-mode subgroup` for subgroup forwarding.
The host subscriber handles both delivery modes.

## Test federation

Terminal 1 (upstream relay) and Terminal 2 (downstream relay) as shown above.
Terminal 3 publishes to the upstream relay; Terminal 4 subscribes through the
downstream relay:

```sh
cd ~/workspace/moqumoqu-demos/bad-apple
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --file test.bar --fps 10 --loop --delivery-mode datagram

./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14441 \
  --out /tmp/federated

./video-tool/target/debug/video-tool track-status \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14441 --track video
```

The downstream relay subscribes upstream for `moqumoqu/video`, rewrites the
upstream alias and forwards both subgroup streams and datagrams.

For the interop cases:

Use the local wrapper from the repository root:

```sh
./crates/interop-client/run-local.sh
```

Or against a separately started relay:

```sh
cargo run -q -p interop-client -- \
  -r moqt://127.0.0.1:14442 --tls-disable-verify
```

All nine cases pass against this relay; see
[`crates/interop-client/README.md`](../interop-client/README.md) for the case list.

### Push federation

Start the upstream relay on `14440`, then the edge relay on `14441` with
`--publish-upstream`. Publish to the edge and subscribe on the upstream relay:

```sh
./video-tool/target/debug/video-tool publish \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14441 \
  --file test.bar --fps 10 --loop --delivery-mode datagram

./video-tool/target/debug/video-tool subscribe \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --out /tmp/push-federated
```

The edge relay re-sends PUBLISH_NAMESPACE and PUBLISH upstream, then copies
the publisher's objects with the upstream alias. `PUBLISH_DONE` propagates back
to the upstream subscriber. The subscriber can also test pause/resume with
`--pause-after 2 --pause-for 2`; the edge relay receives the update and stops
or resumes forwarding.

## Expected relay log

```text
relay listening on 127.0.0.1:14440 (ALPN moqt-22)
session 1: PUBLISH_NAMESPACE moqumoqu/* (request 0)
session 1: PUBLISH moqumoqu/video alias 1
session 2: TRACK_STATUS moqumoqu/video -> Some(Some((1796..., 0)))
session 2: FETCH moqumoqu/video -> 1 objects, end 1796...:0
session 3: SUBSCRIBE moqumoqu/video alias 10
session 4: SUBSCRIBE_NAMESPACE prefix ["moqumoqu"]
session 5: SUBSCRIBE_TRACKS prefix ["moqumoqu"]
session 5: pushed PUBLISH moqumoqu/video accepted
session 6: fill moqumoqu/video request 0: 1 objects
```

`cargo test -p relay` covers state, cache, filters, request dispatch, duplicate
objects and object expiry, plus real-QUIC negative endpoint tests in
`tests/endpoint_security.rs` (odd/duplicate request IDs, duplicate track
aliases, malformed SETUP/control/request frames, GOAWAY ordering, invalid
filters and auth-token errors). The media, cache, fill, auth, discovery,
notification, federation and padding paths are exercised by the host tools
above.
