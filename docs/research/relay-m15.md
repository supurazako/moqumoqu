# Relay M15 goal: 0-RTT upstream reconnect

Status: implemented as an experimental path. Parent design:
[relay-design.md](../design/relay-design.md). Background:
[relay-m12.md](relay-m12.md) and [relay-m14.md](relay-m14.md).

## Goal

Use the M14 native QUIC 0-RTT support when M12 reconnects a pull
subscription, so an upstream GOAWAY can be recovered with one round trip less.

## Scope

- Share one upstream `noq::ClientConfig` across all reconnect attempts for an
  upstream address. The config contains the rustls resumption store.
- Enable early data in that client config.
- Initial pull connections use normal 1-RTT setup.
- The M12 reconnect worker first attempts `into_0rtt()`.
- If 0-RTT setup fails or is rejected, retry the same upstream with 1-RTT.
- Keep the existing reconnect backoff and subscriber-preservation behavior.
- The upstream relay must run with `--enable-0rtt`.

## Non-goals

- Persisting TLS tickets across relay restarts.
- ESP32 0-RTT.
- 0-RTT for push, discovery or FETCH.
- Full replay/cache policy for 0-RTT object data. Closed by
  [relay-m16.md](relay-m16.md).

## Result

With the upstream relay restarted and a publisher running, the M12 reconnect
probe continued the same downstream subscription:

```text
before GOAWAY: 30 frame(s)
after reconnect: 168 frame(s)
```

The edge relay log showed:

```text
upstream: GOAWAY
upstream reconnect for moqumoqu/video
upstream 127.0.0.1:14440: attempting 0-RTT
upstream 127.0.0.1:14440: 0-RTT accepted
upstream reconnect complete for moqumoqu/video
```

The subscriber received no PUBLISH_DONE during the outage.

## Limitations

- The first reconnect attempt while the upstream is still down times out and
  then falls back to the existing retry loop.
- TLS resumption is in memory; a restarted relay must issue a new ticket.
- The upstream relay's `--enable-0rtt` flag is still experimental.
- Host tools and firmware reconnect paths are not changed by this milestone.

## Acceptance criteria

1. A GOAWAY reconnect attempts 0-RTT first.
2. A rejecting/down upstream falls back to 1-RTT.
3. A successful reconnect resumes the existing downstream subscription.
4. M12 reconnect, smoke and interop tests remain green.
