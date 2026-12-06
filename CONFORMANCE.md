# Draft-22 conformance notes

Reference: `draft-ietf-moq-transport-22` (1 October 2026), fetched from
`https://www.ietf.org/archive/id/draft-ietf-moq-transport-22.txt`.

This is an audit of the wire formats and behaviours used by `moqumoqu` and the
M5Stack demo, not a claim of complete draft-22 conformance. The project is a
subset aimed at live low-rate media.

## What matches

| Area | Draft-22 | Status |
|---|---|---|
| Variable-length integers | Section 8.1: leading-one length, 1-9 bytes, `0xFF` + 8 bytes | conformant |
| Control framing | Section 9: type (vi64) + 16-bit length + body | conformant |
| Message types | Table 5 | conformant for implemented messages |
| SETUP | Section 9.1: PATH 0x01, AUTHORITY 0x05, KVP deltas | conformant for native QUIC |
| Request IDs | Section 6.4.2.1: client even, +2 per request | fixed (see below) |
| SUBSCRIBE / SUBSCRIBE_OK | Sections 9.6-9.7 | format conformant; see gaps |
| PUBLISH / PUBLISH_DONE | Sections 9.8-9.9 | format conformant; stream count fixed |
| TRACK_STATUS | Section 9.13 | format conformant; see gaps |
| REQUEST_UPDATE | Section 9.5 | format and FORWARD update conformant |
| FETCH / FETCH_OK | Sections 9.11-9.12 | conformant for ascending cached ranges |
| FETCH_CANCEL | Section 12.5: stream reset CANCELLED 0x1 | conformant |
| PUBLISH_NAMESPACE | Section 9.14 | conformant |
| SUBSCRIBE_NAMESPACE / TRACKS | Sections 9.15, 9.18 | conformant on the host |
| NAMESPACE / NAMESPACE_DONE | Sections 9.16-9.17 | NAMESPACE conformant |
| Message parameters | Section 9.20 | types and shapes conformant |
| Location filters | Section 9.20.9 | types 0-5, EndGroupDelta conformant |
| Subgroup header/object | Sections 11.3.1 | type bits and fields conformant |
| Object datagram | Section 11.2.1 | type bits, fields and properties conformant |
| Fetch header/objects | Section 11.4 | ascending form conformant |
| Properties | Section 8.3 | parity (even varint, odd bytes) conformant |

The interop client passes all seven non-media cases against the MOQtail relay.

## Violations found and fixed

1. **Request ID parity and sequence** (Section 6.4.2.1). The client must use
   even Request IDs and increment by 2. The firmware used 0,1,2,3 and the video
   publisher used 2,3,4; the bench publisher used 1. Fixed:
   - firmware: TRACK_STATUS 0, FETCH 2, subscriptions 4,6,8,10; the video
     update uses 4;
   - video publisher: PUBLISH_NAMESPACE 0, PUBLISH 2,4,6;
   - bench publisher: PUBLISH 0.

2. **PUBLISH_DONE Stream Count** (Section 9.9). The bench publisher sent 0
   after opening data streams. It now counts the streams it opened. The video
   publisher sends `2^64-1`, which the draft explicitly allows when the exact
   count is unknown.

## Open gaps

1. **LARGEST_OBJECT in publisher responses** (Sections 9.7, 9.13, 9.20.17).
   If Objects have been published, SUBSCRIBE_OK and TRACK_STATUS_OK must carry
   LARGEST_OBJECT. The demo publisher responds with empty parameters; the
   relay's local track handler adds LARGEST_OBJECT for TRACK_STATUS, which is
   why the cache join works. A relay that forwards TRACK_STATUS upstream would
   not get it from this publisher.

2. **Object Status** (Section 11.1.1). `parse_object` reads the status varint
   when the payload length is zero but does not return it. End of Group (0x3)
   and End of Track (0x4) are therefore not visible to the application, and
   unknown status values are not rejected.

3. **Subgroup ID mode 0b01** (Section 11.3.1). The parser returns
   `subgroup_id: None` for "Subgroup ID is the first Object ID" and does not
   resolve it after parsing the first object. The demo publisher uses mode 0.

4. **Protocol violation handling** (Section 12). `DecodeResult` has only
   `NeedMore`; invalid types and values are treated as incomplete input rather
   than being mapped to PROTOCOL_VIOLATION and closing the session. The relay
   often enforces these rules, but the client does not.

5. **Filter overflow** (Section 9.20.9). `encode_subscribe_with_filter` uses
   `saturating_sub` for EndGroupDelta. An End Group before the Start Group has
   no encoding and must be rejected; the encoder silently writes 0.

6. **Fetch object flags** (Section 11.4.1). Values 128-255 that are not the
   three End-of-Range markers should be a PROTOCOL_VIOLATION; the parser may
   treat them as ordinary flags. Descending group order is also not parsed.

7. **Unimplemented draft-22 features**: PUBLISH_STATE_NOTIFY (0x22),
   PUBLISH_SKIPPED (0xF), fill semantics (Section 3.4), delivery timeouts
   (Section 5.2), range filters (SUBGROUP/OBJECTID/PRIORITY/PROPERTY), padding,
   authorization tokens, WebTransport, 0-RTT and GOAWAY request migration.
   These are outside the current demo scope.

## Notes

- LOC Timestamp (property 0x10) is a provisional registration from
  `draft-ietf-moq-loc`, not a core draft-22 property. Unknown properties must
  be ignored by peers, so using it is compatible with the extension model.
- The firmware has no synchronized clock, so it logs the publisher timestamp
  and the inter-frame delta; end-to-end latency is measured on the host.
