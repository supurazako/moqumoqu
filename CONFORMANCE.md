# Draft-22 conformance notes

Reference: `draft-ietf-moq-transport-22` (1 October 2026), fetched from
`https://www.ietf.org/archive/id/draft-ietf-moq-transport-22.txt`.

This is an audit of the wire formats and behaviours used by `moqumoqu` and the
M5Stack demo. The project remains a subset aimed at live low-rate media; it does
not implement every draft-22 feature.

## What matches

| Area | Draft-22 | Status |
|---|---|---|
| Variable-length integers | Section 8.1: leading-one length, 1-9 bytes, `0xFF` + 8 bytes | conformant |
| Control framing | Section 9: type (vi64) + 16-bit length + body | conformant |
| Message types | Table 5 | conformant for implemented messages |
| SETUP | Section 9.1: PATH 0x01, AUTHORITY 0x05, KVP deltas | conformant for native QUIC |
| Request IDs | Section 6.4.2.1: client even, +2 per request | conformant |
| SUBSCRIBE / SUBSCRIBE_OK | Sections 9.6-9.7 | conformant, including LARGEST_OBJECT |
| PUBLISH / PUBLISH_DONE | Sections 9.8-9.9 | conformant, including Stream Count |
| TRACK_STATUS | Section 9.13 | conformant, including LARGEST_OBJECT |
| REQUEST_UPDATE | Section 9.5 | conformant, including FORWARD and LARGEST_OBJECT |
| FETCH / FETCH_OK | Sections 9.11-9.12 | conformant for cached ascending ranges |
| FETCH_CANCEL | Section 12.5: stream reset CANCELLED 0x1 | conformant |
| PUBLISH_NAMESPACE | Section 9.14 | conformant |
| SUBSCRIBE_NAMESPACE / TRACKS | Sections 9.15, 9.18 | conformant on the host |
| NAMESPACE / NAMESPACE_DONE | Sections 9.16-9.17 | NAMESPACE conformant |
| Message parameters | Section 9.20 | types and shapes conformant |
| Location filters | Section 9.20.9 | types 0-5, checked EndGroupDelta |
| Subgroup header/object | Section 11.3.1 | flags, fields and all Subgroup ID modes |
| Object Status | Section 11.1.1 | exposed; unknown values rejected |
| Object datagram | Section 11.2.1 | flags, fields and properties conformant |
| Fetch header/objects | Section 11.4 | ascending and descending forms |
| Properties | Section 8.3 | parity (even varint, odd bytes) conformant |
| Protocol violations | Section 12 | `DecodeError::Invalid`; the firmware closes with 0x3 |

## Fixes applied during the audit

1. **Request ID parity and sequence** (Section 6.4.2.1). The client must use
   even Request IDs and increment by 2. Fixed:
   - firmware: TRACK_STATUS 0, FETCH 2, subscriptions 4/6/8/10; video update 4;
   - video publisher: PUBLISH_NAMESPACE 0, PUBLISH 2/4/6;
   - bench publisher: PUBLISH 0.

2. **PUBLISH_DONE Stream Count** (Section 9.9). The bench publisher sent 0 after
   opening streams; it now reports the exact number. The video publisher sends
   `2^64-1`, which the draft allows when the exact count is unknown.

3. **LARGEST_OBJECT** (Sections 9.7, 9.13, 9.20.17). The publisher tracks the
   largest Location per track and includes it in SUBSCRIBE_OK,
   TRACK_STATUS_OK and REQUEST_UPDATE_OK.

4. **Object Status** (Section 11.1.1). `parse_object` now returns
   `status: Option<u64>` for Normal, End of Group (0x3) and End of Track
   (0x4); unknown values and properties on non-Normal statuses are rejected.

5. **Subgroup ID mode 0b01** (Section 11.3.1). The parser records the mode and
   `resolved_subgroup_id(first_object_id)` resolves "Subgroup ID is the first
   Object ID".

6. **Protocol violation handling** (Section 12). `DecodeResult` now uses
   `DecodeError::{NeedMore, Invalid}`. Invalid type bits, reserved values,
   overflow and malformed status/property combinations return `Invalid`. The
   firmware closes the session with PROTOCOL_VIOLATION (0x3) for invalid
   subgroup, object and datagram data.

7. **Filter overflow** (Section 9.20.9). Filter and fetch encoders return
   `InvalidData` when End Group precedes Start Group instead of silently
   writing a zero delta.

8. **Fetch flags and order** (Section 11.4.1). Unknown flag values 128-255 are
   rejected, and `parse_fetch_object_with_order` handles descending Group
   Order.

## Remaining scope

These draft-22 features are not implemented and are outside the current demo:

- PUBLISH_STATE_NOTIFY (0x22) and PUBLISH_SKIPPED (0xF);
- fill semantics (Section 3.4) and delivery timeouts (Section 5.2);
- range filters (SUBGROUP/OBJECTID/PRIORITY/PROPERTY);
- padding, authorization tokens, WebTransport, 0-RTT and GOAWAY request
  migration.

The host tools are deliberately lenient: they skip malformed data rather than
closing the session. The library and the M5Stack firmware enforce the
PROTOCOL_VIOLATION path.

LOC Timestamp (property 0x10) is a provisional registration from
`draft-ietf-moq-loc`, not a core draft-22 property. Unknown properties must be
ignored by peers, so using it is compatible with the extension model. The
firmware has no synchronized clock, so it logs the publisher timestamp and the
inter-frame delta; end-to-end latency is measured on the host.

## Second pass

The fixed areas were re-checked against Sections 6.4.2.1, 9.7, 9.9, 9.13,
11.1.1, 11.2.1, 11.3.1, 11.4.1 and 12. No remaining wire-format mismatches were
found in the implemented subset. The remaining items are the unimplemented
features listed above and the deliberate host-side leniency.

## Regression

After the fixes:

- `cargo test -p moqumoqu`: 58 passed;
- interop client: 7/7 cases against the MOQtail relay;
- M5Stack: cache FETCH, live datagram video, telemetry/control, and
  SUBSCRIBE_UPDATE pause/resume all work.
