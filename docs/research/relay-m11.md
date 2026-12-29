# Relay M11 goal: multiple upstream failover

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Allow the relay to be configured with several upstream relays and try them in
order when a local subscriber asks for a track that is not cached locally.

## Scope

- Make `--upstream` repeatable; all upstreams share `--upstream-cert-file` and
  `--upstream-authority`.
- Per-track pull (`SUBSCRIBE`), `FETCH`, `TRACK_STATUS` and fill try upstreams
  in configuration order and stop at the first success.
- Push (`--publish-upstream`) announces a local namespace to the first upstream
  that accepts it; tracks use that stored namespace session.
- Keep discovery (`SUBSCRIBE_NAMESPACE`, `SUBSCRIBE_TRACKS`) on the first
  configured upstream.
- Add a host failover smoke test with an empty primary and a publisher on the
  secondary.

## Non-goals

- Active reconnection after an established upstream connection is lost.
- Prefix-based upstream routing.
- Aggregating discovery from all upstreams.
- Full relay mesh.
- WebTransport / 0-RTT.

## Result

- `--upstream` can be repeated.
- A subscriber on the downstream relay received 58 frames when the first
  upstream had no `moqumoqu/video` and the second had the publisher.
- TRACK_STATUS and FETCH for a track absent on the first upstream were served
  by the second.
- Federated fill skipped the rejecting upstream and cached 31 objects from the
  second.
- `./demo.sh smoke-failover` covers the basic failover path.

## Acceptance criteria

1. A track available only on the second upstream is delivered normally.
2. TRACK_STATUS, FETCH and fill use the second upstream when the first rejects.
3. Existing single-upstream pull/push tests and interop still pass.
4. `./demo.sh smoke-failover` passes.
5. Discovery remains explicitly documented as first-upstream-only.
