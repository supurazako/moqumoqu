# Relay M8 goal: subgroup benchmark and forwarding fast path

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Measure the cost of one-object-per-stream subgroup delivery, and remove
unnecessary object re-encoding on the relay's common forwarding path.

M8 does not change the video/firmware media model. The existing bench tools
already support multiple objects per subgroup stream, so they can measure
batching without changing Bad Apple frame semantics.

## Scope

- Add `./demo.sh bench` using the local relay.
- Compare subgroup `--objects-per-stream 1` and `8`.
- Include the datagram path as a reference.
- Add a relay fast path: when no filter, timeout or duplicate removal changed
  the object set, rewrite only the subgroup header and copy the remaining
  object bytes verbatim.
- Re-run host smoke and interop.

## Non-goals

- Changing video frames to multiple objects per group.
- Firmware multi-frame subgroup decoding.
- Cache TTL, transport extensions or relay meshes.

## Result

`./demo.sh bench` runs subgroup and datagram modes with one and eight objects
per stream. In an unlimited-rate local run:

```text
subgroup, objects_per_stream=1: 4104 obj/s, 2.00 MiB/s
subgroup, objects_per_stream=8: 11966 obj/s, 5.84 MiB/s
datagram, objects_per_stream=1:  374 obj/s
datagram, objects_per_stream=8:  373 obj/s
```

Subgroup batching improved object throughput by roughly 3x on this host.
Datagram delivery is unchanged because `objects-per-stream` does not apply to
datagrams. The numbers vary with QUIC loss and host load; the benchmark command
is the reproducible reference.

The forwarding fast path avoids parsing and re-encoding object metadata when
the relay can copy the original object bytes, while cache population and
deduplication still run.

## Acceptance criteria

1. `./demo.sh bench` completes and prints both delivery modes.
2. Subgroup batch 8 is faster than batch 1 on the same host.
3. `./demo.sh smoke` still passes.
4. Interop remains 7/7.
5. `cargo test` and clippy remain clean for the relay.
