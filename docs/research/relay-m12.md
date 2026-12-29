# Relay M12 goal: upstream reconnect

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Keep a downstream subscriber attached when an established upstream pull
connection goes away, instead of forwarding PUBLISH_DONE and ending the track.

## Scope

- Persist the upstream config list and SUBSCRIBE parameters for each pull
  subscription.
- On upstream request-stream failure or GOAWAY, detach only the upstream
  publisher, leave local subscriptions in place, and ask a reconnect worker to
  retry.
- Retry upstreams in their configured order with a short connection/setup
  timeout and a two-second backoff.
- Do not send PUBLISH_DONE to downstream subscribers during a transient
  upstream outage.
- Stop reconnecting when the last local subscriber leaves.
- Add a host smoke test that sends GOAWAY, restarts the upstream relay, and
  checks that video resumes on the same downstream subscription.

## Non-goals

- Reconnecting push PUBLISH_NAMESPACE/PUBLISH sessions.
- Reconnecting SUBSCRIBE_NAMESPACE or SUBSCRIBE_TRACKS discovery sessions.
- Following a GOAWAY New Session URI.
- WebTransport and 0-RTT.

## Result

- A GOAWAY from the upstream relay triggered `upstream reconnect for
  moqumoqu/video`.
- After the upstream relay was restarted, the downstream subscriber continued
  on the same stream: 29 frames before GOAWAY, 127 frames after reconnect.
- The subscriber did not receive PUBLISH_DONE during the outage.
- `./demo.sh smoke-reconnect` covers the path.

## Acceptance criteria

1. GOAWAY does not end the downstream subscription.
2. Video resumes after the upstream relay returns.
3. PUBLISH_DONE is not sent for the transient failure.
4. Reconnect stops when no local subscribers remain.
5. Existing failover, smoke and interop tests still pass.
