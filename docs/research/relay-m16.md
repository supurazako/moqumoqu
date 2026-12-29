# Relay M16 goal: 0-RTT replay and cache hardening

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).
Background: [relay-m14.md](relay-m14.md) and [relay-m15.md](relay-m15.md).

## Goal

Close the replay and cache holes in the experimental 0-RTT path before using
it more widely. The relay must not apply any 0-RTT object data or request to
its state until QUIC proves that the early data is fresh.

## Scope

- Read a 0-RTT request only after `Connection::authenticated()` succeeds.
  This applies to every request type, not only side-effectful requests.
- Wait for `Connection::authenticated()` before reading a 0-RTT data stream.
  A rejected early-data stream is closed by QUIC, so no replayed object can
  reach the cache or downstream subscribers.
- Wait for authentication before reading datagrams on a connection accepted
  through `Connecting::into_0rtt()`.
- Keep `(group, object)` deduplication before cache insertion. A duplicate
  object is rejected before it can replace a cached payload.
- Keep the replay window at least as large as the object cache and reject a
  location that is still cached, so a replay cannot refresh a cached object's
  timestamp.
- Add regression tests for duplicate-object cache behavior.
- Keep `--enable-0rtt` experimental and off by default.

## Non-goals

- Persistent TLS session tickets across relay restarts.
- ESP32 0-RTT.
- 0-RTT for push, discovery or FETCH.
- A QUIC-level replay cache for 0-RTT datagrams.

## Result

The 0-RTT probe still completes the handshake and subscription:

```text
first connection SETUP=0x2f00
zero_rtt=true server_SETUP=0x2f00 SUBSCRIBE_response=0x4
```

The relay log shows the request waiting for authentication before it is
processed:

```text
session 3: waiting for 0-RTT authentication before request
session 3: SUBSCRIBE moqumoqu/video alias 10
```

The M15 upstream reconnect still resumes the same downstream subscription
after a GOAWAY:

```text
before GOAWAY: 30 frame(s)
after reconnect: 168 frame(s)
```

No `PUBLISH_DONE` was sent to the subscriber during the outage. The same
probe exercised the rejection path: the first reconnect attempt logged
`0-RTT rejected`, and the M15 worker retried with 1-RTT before the next
0-RTT attempt succeeded.

## Policy

| Input | Before authentication | After authentication |
|---|---|---|
| Control SETUP | Read; no relay state change | -- |
| Request stream | Not read | Read, then normal request handling |
| Uni data stream | Not read | Read, dedup, cache and forward |
| Datagram | Not read | Read, dedup, cache and forward |

Deduplication uses a bounded `(group, object)` replay window. The window is
at least as large as the configured object cache, and a cached location is
always treated as a duplicate.

`Connection::authenticated()` is the boundary. Reads after it succeeds are
not replay data, including streams accepted during 0-RTT.

## Limitations

- Datagrams carry no per-packet "sent in 0-RTT" marker. The relay waits for
  authentication and deduplicates `(group, object)`, but a replayed 0-RTT
  datagram that was never seen before cannot be distinguished. Subgroup
  streams are the replay-safe delivery mode for 0-RTT publishing.
- The replay window is bounded. An object replayed only after it has left
  both the cache and the replay window is indistinguishable from a new
  object; a persistent replay cache remains future work.
- Early data is buffered by QUIC until authentication. Its memory bound is the
  QUIC receive buffer, not an application-level queue.
- A rejected 0-RTT request stream is closed; the client must retry it on a new
  stream or connection. The M15 reconnect path retries on 1-RTT.
- TLS tickets remain in memory and are lost on relay restart.
- The flag remains experimental and is not enabled in demos or firmware.

## Acceptance criteria

1. 0-RTT requests are not read before authentication.
2. 0-RTT data streams are not cached or forwarded before authentication.
3. Datagrams are not read before authentication on a 0-RTT connection.
4. A duplicate object does not replace the cached object.
5. The M14 probe and M15 reconnect still pass.
6. Existing tests, smoke and interop remain green.
