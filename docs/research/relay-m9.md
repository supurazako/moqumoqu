# Relay M9 goal: cache lifetime and limits

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Bound both the size and the lifetime of each track's object cache, and reclaim
tracks that no longer have a publisher, subscriber or cached object.

M8 measured forwarding throughput; M9 handles the long-running relay's memory
and stale-object behaviour.

## Scope

- Add a TTL to `ObjectCache`.
- Do not serve expired objects from FETCH or fill.
- Evict expired objects on insert and during periodic pruning.
- Make per-track cache limits configurable:
  - `--cache-objects` (default 600),
  - `--cache-bytes` (default 4 MiB),
  - `--cache-ttl-ms` (default 30000; `0` disables expiry).
- Periodically remove empty tracks after their cache expires.
- Keep cache limits per track; this is not a global memory allocator.

## Non-goals

- Per-subscriber cache quotas.
- Disk-backed cache.
- Cache admission policy or replacement other than oldest-first.
- Transport extensions and relay meshes.

## Result

- `ObjectCache` now filters and evicts by TTL.
- The relay prunes expired objects and empty tracks every five seconds.
- The default per-track limits remain 600 objects and 4 MiB, with a 30-second
  TTL.
- `--cache-ttl-ms 0` keeps the previous no-expiry behaviour.
- `cargo test -p relay` has 21 tests, including TTL selection, TTL eviction
  and empty-track pruning.

## Acceptance criteria

1. An object older than the TTL is absent from FETCH and fill.
2. `--cache-ttl-ms 0` disables expiry.
3. A track with no publisher, subscriber or live cache is removed.
4. `./demo.sh smoke` still passes.
5. Interop remains 7/7.
