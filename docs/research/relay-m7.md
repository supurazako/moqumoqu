# Demo M7 goal: make the local relay the default

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Make the in-repo relay the normal path for the Bad Apple demo and keep the
external MOQtail relay as an explicit override.

M5 and M6 implemented the protocol features, but `demo.sh` still started the
external relay by default. M7 closes that gap and turns the implemented paths
into repeatable smoke tests.

## Scope

- `demo.sh` builds and runs `../moqumoqu/target/debug/relay` by default.
- `RELAY_BIN` still selects an external MOQtail relay when set.
- One host smoke test covers:
  - datagram and subgroup delivery,
  - TRACK_STATUS,
  - FETCH from the cache,
  - SUBSCRIBE_NAMESPACE and SUBSCRIBE_TRACKS discovery,
  - fill from the cache,
  - at least 10 live frames per delivery mode.
- A federation smoke test covers:
  - push: edge publisher -> upstream subscriber,
  - pull: upstream publisher -> edge subscriber,
  - at least 10 frames in each direction.
- Update the demo README and environment overrides.
- Build the ESP32 firmware against the same local relay path.

## Non-goals

- WebTransport, 0-RTT and request migration.
- Cache TTL.
- A persistent multi-relay mesh.
- Replacing the external relay in CI; `RELAY_BIN` remains the escape hatch.

## Acceptance criteria

1. `./demo.sh check` succeeds with the local relay binary or source.
2. `./demo.sh smoke` passes without MOQtail installed.
3. `./demo.sh smoke-federation` passes pull and push directions.
4. `cargo test` and interop 7/7 still pass.
5. The firmware builds with the local relay configuration.
6. Setting `RELAY_BIN` to an external relay still works.

## Result

- `demo.sh` now defaults to the sibling `moqumoqu` relay and builds it on
  demand.
- `./demo.sh smoke` passed datagram and subgroup modes, each with 49 frames,
  plus track-status, fetch, namespace/track discovery and fill.
- `./demo.sh smoke-federation` passed 49 push frames and 49 pull frames.
- `RELAY_BIN`, `RELAY_ROOT`, `UPSTREAM`, `UPSTREAM_CERT` and
  `PUBLISH_UPSTREAM` remain available as overrides.
- The ESP32 firmware still builds; hardware verification remains a manual
  device step.
