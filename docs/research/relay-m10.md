# Relay M10 goal: live video batching

Status: implemented. Parent design: [relay-design.md](../design/relay-design.md).

## Goal

Let the live video publisher put several frames into one subgroup stream, so
the M8 batching gain applies to the actual demo and not only to `bench-publish`.

## Scope

- Add `--frames-per-group N` to `video-tool publish` for subgroup delivery.
- A group contains up to `N` frames; object IDs are the frame positions
  within that group.
- Keep one LOC timestamp property per frame.
- Update the host subscriber to write every object in a subgroup stream.
- Update the firmware `read_stream` path to return every frame in a stream and
  display them in order.
- Keep `N=1` as the default, preserving the existing behavior.

## Non-goals

- Batching datagrams; a datagram still carries one frame.
- Changing the MOQT group model beyond using object IDs within a group.
- Batching telemetry or control tracks.
- Hardware timing/latency tuning for a specific batch size.

## Result

- `publish --delivery-mode subgroup --frames-per-group 4` sends four objects
  per subgroup stream.
- The host subscriber writes each object and logs group/object IDs.
- The firmware builds with the multi-object `read_stream` path.
- The default `--frames-per-group 1` keeps the previous one-object streams.
- Datagram delivery is unchanged.

Host verification with a four-frame batch:

```text
group 1796613971987: 4 frames, 1016 bytes
frame 0 group 1796613971987 object 0
frame 1 group 1796613971987 object 1
frame 2 group 1796613971987 object 2
frame 3 group 1796613971987 object 3
```

## Acceptance criteria

1. Subgroup publish with `--frames-per-group 4` delivers the expected frame
   count through the relay.
2. `--frames-per-group 1` keeps the smoke test passing.
3. The firmware builds with the new stream reader.
4. Interop remains 7/7.
