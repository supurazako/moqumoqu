# Relay M6 goal: publish federation

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Let an edge relay forward tracks from its local publishers to an upstream
relay, so subscribers attached to the upstream relay can receive them.

M5 federation is pull-only: a downstream relay subscribes to an upstream relay
when one of its own clients asks for a track. M6 adds the opposite direction.

## Why this milestone

The two directions have different failure modes:

- Pull federation is driven by downstream SUBSCRIBE/FETCH requests.
- Push federation is driven by local PUBLISH_NAMESPACE/PUBLISH requests and
  must rewrite aliases in the upstream direction.

Keeping them separate avoids mixing upstream request state with the subscriber
state that M5 already validates.

## Scope

- Reuse `--upstream` and `--upstream-cert-file`; add a `--publish-upstream`
  switch that enables the push direction.
- When a local publisher sends PUBLISH_NAMESPACE, forward an equivalent
  PUBLISH_NAMESPACE to the upstream relay and keep the request stream open.
- When a local publisher sends PUBLISH, forward PUBLISH upstream with a
  relay-assigned upstream Track Alias.
- Forward subgroup streams and object datagrams upstream with that alias,
  preserving group/object IDs, subgroup ID, priority, properties and
  end-of-group flags.
- Forward PUBLISH_DONE and PUBLISH_STATE_NOTIFY upstream.
- Apply upstream REQUEST_UPDATE `FORWARD`, `SUBSCRIBER_PRIORITY` and
  `GROUP_ORDER` to the upstream publish path.
- Remove upstream publishes when the local publisher or upstream session ends.
- Test with one edge publisher, one upstream relay and one subscriber attached
  to the upstream relay, in both datagram and subgroup modes.
- Re-run the seven interop cases and the M5 pull-federation tests.

## Non-goals

- WebTransport, 0-RTT and request migration.
- Multiple upstream relays or a full mesh.
- Forwarding local SUBSCRIBE_TRACKS discoveries upstream as PUBLISH streams.
- Cache TTL and cache eviction policy changes.
- Authorization policy decisions beyond forwarding existing tokens.

## Acceptance criteria

1. A publisher connects to the edge relay and announces `moqumoqu`.
2. The edge relay announces `moqumoqu` to the upstream relay.
3. The edge publisher's `video` track is visible to a subscriber on the
   upstream relay.
4. Datagram and subgroup video both arrive with the upstream relay's alias.
5. PUBLISH_DONE reaches the upstream subscriber when the edge publisher ends.
6. Disabling `--publish-upstream` leaves the M5 pull path unchanged.
7. `cargo test -p relay`, the seven interop cases and the ESP32 cache join
   still pass.

## Design notes

- The edge relay is a client on the upstream session and a server on the local
  session. Reuse the M5 client TLS setup, but keep a separate upstream session
  per announced namespace.
- Store the upstream publish alias per local track in `RelayState` so the
  existing subgroup/datagram forwarding paths can also emit an upstream copy.
- Do not hold the state lock while writing to the upstream connection.
- The upstream relay remains responsible for deduplication when more than one
  edge publishes the same track.

## M6 result

Implemented:

- `--publish-upstream` creates one upstream client session per local
  PUBLISH_NAMESPACE.
- Local PUBLISH requests are re-sent upstream with relay-assigned aliases and
  the original track properties.
- Subgroup streams and datagrams are copied upstream with the upstream alias;
  properties, priority, subgroup ID and end-of-group flags are preserved.
- PUBLISH_DONE and PUBLISH_STATE_NOTIFY are forwarded upstream.
- Upstream REQUEST_UPDATE updates the edge publish `forward` flag, and local
  subscriber REQUEST_UPDATE is forwarded to publishers.
- Namespace and track cleanup close the upstream session.

Host verification:

- Edge publisher on `14441` -> upstream subscriber on `14440` received 49
  datagram frames and 40 subgroup frames.
- PUBLISH_DONE with status `2` and reason `video complete` reached the
  upstream subscriber.
- The M5 pull federation and the seven interop cases still pass.
- `video-tool subscribe --pause-after 2 --pause-for 2` paused and resumed the
  stream through the edge relay; the edge log showed `forward=false` then
  `forward=true`, and 49 frames arrived over seven seconds (about 2 seconds of
  frames were suppressed).

## Definition of done

M6 is done when an upstream subscriber receives both delivery modes from an
edge publisher, PUBLISH_DONE propagates, and the M5 pull tests and interop
suite still pass. The relay is still not described as fully conformant until
the transport and external interop scope is settled.
