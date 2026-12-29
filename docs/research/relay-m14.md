# Relay M14 goal: native QUIC 0-RTT spike

Status: implemented as a spike. Parent design:
[relay-design.md](../design/relay-design.md). Background:
[transport-investigation.md](transport-investigation.md).

## Goal

Validate native QUIC 0-RTT for the relay and host reconnect path without
enabling it by default or changing the ESP32 transport.

## Scope

- Add `--enable-0rtt` to the relay.
- Set the rustls server `max_early_data_size` and accept connections through
  `Connecting::into_0rtt()` only when the flag is set.
- Add a `relay/examples/zero_rtt_probe.rs` that reuses one client config and
  endpoint for two connections.
- The first connection obtains a TLS resumption ticket; the second uses
  `into_0rtt()`.
- Allow SUBSCRIBE/FETCH/TRACK_STATUS in 0-RTT. Defer PUBLISH,
  PUBLISH_NAMESPACE, SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS until
  `Connection::authenticated()` succeeds. (M16 later deferred every 0-RTT
  request until authentication.)
- Keep the default behavior unchanged.

## Non-goals

- ESP32 0-RTT or persistent TLS session storage.
- WebTransport 0-RTT (draft-22 does not expect it).
- Integrate 0-RTT into M12 upstream reconnect or host tools yet.
- Full replay handling for data streams and cache reinsertion.
- Production session-ticket storage across relay restarts.

## Result

With a publisher running:

```text
first connection SETUP=0x2f00
zero_rtt=true server_SETUP=0x2f00 SUBSCRIBE_response=0x4
```

Without `--enable-0rtt`, the same probe reports:

```text
first connection SETUP=0x2f00
zero_rtt=unavailable (no resumption ticket)
```

The probe's second connection reused the client TLS session store. The
SUBSCRIBE succeeded on that connection, and the response was 0-RTT-safe.

## Limitations

- The relay's server-side resumption state is in memory and is lost on
  restart.
- The probe waits briefly for the server ticket and uses a local pinned
  certificate.
- At M14 time, 0-RTT object data was accepted without a cache/replay policy;
  M16 closes this by waiting for authentication before reading 0-RTT data.
- The deferred side-effectful requests block in their request tasks until the
  handshake is authenticated, rather than being buffered outside the task.
- The flag is experimental and off by default.

## M16 update

M16 changed the original request policy: every 0-RTT request is now read only
after `Connection::authenticated()`, not just side-effectful requests. It also
gates data streams and datagrams. See [relay-m16.md](relay-m16.md).

## Acceptance criteria

1. `--enable-0rtt` plus the probe reports `zero_rtt=true`.
2. The 0-RTT connection completes SETUP and SUBSCRIBE.
3. Without the flag, the probe reports no 0-RTT.
4. Existing smoke, federation and interop tests remain green.
5. The normal demo and ESP32 paths do not enable 0-RTT.
