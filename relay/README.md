# Local MOQT relay

M5 in progress: the demo relay now covers the draft-22 message set, multiple
publishers, held subscriptions and the main relay rules. Upstream federation
and the full interop suite are still ahead.

This is **not** yet a conformant relay. See
[`docs/relay-design.md`](../docs/relay-design.md) and
[`docs/relay-goal.md`](../docs/relay-goal.md).

## Build and run

```sh
cargo build -p relay

RUST_LOG=info cargo run -p relay -- \
  --bind 127.0.0.1:14434 \
  --cert-file ~/moqumoqu-relay/relay-cert.pem \
  --key-file ~/moqumoqu-relay/relay-key.pem
```

The certificate must contain the name the client validates. The host tools
connect with TLS name `localhost`, and the demo certificate includes
`DNS:localhost`.

## What the relay supports

- SETUP exchange and ALPN `moqt-22`, including MAX_AUTH_TOKEN_CACHE_SIZE,
  MAX_FILTER_RANGES, MOQT_IMPLEMENTATION and MAX_REQUEST_UPDATES.
- Request ID validation: wrong parity or duplicate client Request IDs close
  the session with INVALID_REQUEST_ID.
- PUBLISH_NAMESPACE and PUBLISH, with REQUEST_OK.
- Multiple publishers for the same track. PUBLISH_DONE is sent downstream
  only after the last publisher ends.
- SUBSCRIBE with a relay-assigned downstream Track Alias and SUBSCRIBE_OK.
- A SUBSCRIBE for a not-yet-published track is held when a matching
  PUBLISH_NAMESPACE exists, then released by the first PUBLISH.
- Subgroup stream forwarding with the Track Alias rewritten.
- Object datagram forwarding with the Track Alias rewritten.
- A bounded per-track cache (600 objects / 4 MiB).
- TRACK_STATUS with LARGEST_OBJECT.
- Track properties included in PUBLISH, SUBSCRIBE_OK, TRACK_STATUS_OK and
  FETCH_OK.
- FETCH and FETCH_OK served from the cache, including fetch streams.
- PUBLISH_DONE forwarded to subscribers.
- Multiple publishers and subscribers with independent downstream aliases.
- Subgroup and Object ID Range Filters, Priority Filters and Object Property
  Filters, evaluated per subscription and per FETCH.
- SUBSCRIBE_NAMESPACE with NAMESPACE/NAMESPACE_DONE updates.
- SUBSCRIBE_TRACKS with pushed PUBLISH, PUBLISH_SKIPPED and future track
  announcements.
- FILL_PARAMETERS with a fill fetch stream served from the cache.
- AUTHORIZATION_TOKEN processing with a per-session alias cache; the server
  advertises MAX_AUTH_TOKEN_CACHE_SIZE = 4096.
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
- Ctrl-C sends GOAWAY and closes the endpoint.

## What M5 still needs

- Upstream relay federation: sending SUBSCRIBE/FETCH to publishers that only
  announced a namespace, and connecting relays to other relays.
- Object deduplication across multiple publishers (SHOULD).
- The full draft-22 interop suite and the final conformance report.
- Cache eviction is count/byte bounded but has no TTL.

## ESP32 compatibility

The M5Stack firmware's crypto provider is stripped to X25519 and
TLS13_AES_128_GCM_SHA256. The relay filters its own rustls provider to the same
two algorithms; without that, the ESP32 handshake times out.

The firmware completes its TRACK_STATUS + FETCH cache join against this relay:
it draws one cached frame, subscribes to the live track and continues with
datagram video. Control pause/resume works through REQUEST_UPDATE. The firmware
does not request fill or send auth tokens; those paths are exercised by the
host tools.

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
  --filter next --auth-token secret --out /tmp/relay-m4-auth

./video-tool/target/debug/video-tool padding \
  --cert ~/moqumoqu-relay-cert.der --server 127.0.0.1:14440 \
  --bytes 64 --padding-datagram
```

Repeat the publisher with `--delivery-mode subgroup` for subgroup forwarding.
The host subscriber handles both delivery modes.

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

`cargo test -p relay` covers state, cache, filters, request dispatch and object
expiry. The media, cache, fill, auth, discovery, notification and padding
paths are exercised by the host tools above.
