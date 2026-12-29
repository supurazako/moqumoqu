# WebTransport and 0-RTT investigation

Status: historical investigation note. WebTransport gateway and native QUIC
0-RTT were later prototyped in M13-M16 (see [relay-m13.md](relay-m13.md) to
[relay-m16.md](relay-m16.md)); firmware 0-RTT and direct WebTransport remain
out of scope.

This note evaluates the two transport items left after M12. It is based on
draft-ietf-moq-transport-22, the current `noq` 1.5/1.6 APIs, and the
`web-transport-noq` 0.5 crate. The recommendation is at the end.

## Draft-22 requirements

- MOQT can run over native QUIC or WebTransport. WebTransport uses an HTTPS
  URI and an extended CONNECT request; native QUIC uses the MOQT ALPN and
  carries PATH/AUTHORITY in SETUP. See Sections 6.2, 6.2.1 and 6.2.2.
- WebTransport over HTTP/3 requires the QUIC DATAGRAM extension. WebTransport
  over HTTP/2 has reliable, ordered datagrams and very different latency.
  See Section 6.2.
- WebTransport uses `WT-Available-Protocols` for MOQT version negotiation;
  native QUIC uses ALPN (`moqt-22` here). See Section 6.2.
- PATH and AUTHORITY Setup Options MUST NOT be used with WebTransport.
  See Sections 9.1.1 and 9.1.2.
- 0-RTT is defined for QUIC. The draft says WebTransport over QUIC is not
  expected to use 0-RTT because its CONNECT request is not replay-safe.
  See Section 6.3.1.
- MOQT messages are mostly replay-safe, but PUBLISH_NAMESPACE and
  SUBSCRIBE_TRACKS can cause new upstream subscriptions. Relays MAY defer
  upstream subscriptions until the handshake is authenticated, or reject
  0-RTT entirely. See Section 6.3.1.

## Current implementation

- The relay and host tools use native QUIC with ALPN `moqt-22`.
- `relay/src/session.rs` is written against concrete `noq::Connection`,
  `SendStream` and `RecvStream`; it has no transport abstraction.
- The relay's rustls provider is deliberately restricted to X25519 and
  TLS13_AES_128_GCM_SHA256 for the ESP32.
- The relay's custom `rustls::ServerConfig` leaves `max_early_data_size` at 0,
  so it cannot accept 0-RTT.
- Host client TLS configs set ALPN but leave `enable_early_data` at the rustls
  default (false), and are recreated per connection. The default resumption
  cache is not reused across processes or reconnect attempts.
- M12's upstream reconnect creates a new endpoint/client config per attempt,
  so it does not resume the previous TLS session.
- The firmware uses `noq` with `rustls-rustcrypto`, recreates its TLS config
  for each reconnect, and has no persistent TLS session store.

## WebTransport

### Available Rust support

`web-transport-noq` 0.5.0 is the closest fit:

- It wraps `noq` with the HTTP/3 CONNECT handshake for a single WebTransport
  session per QUIC connection.
- It exposes streams and datagrams with a QUIC-like API and uses ALPN `h3`.
- It re-exports `noq` 1.x and has client and server builders.
- It can use ring instead of aws-lc-rs.
- Current docs note that one WebTransport session owns the whole QUIC
  connection; multiple sessions should use separate connections.

The crate was compile-checked in a scratch project with `noq` 1.6 and the
`ring` feature. It builds, but its stream wrappers are private-field wrappers
around `noq` streams rather than `noq::SendStream`/`noq::RecvStream`.

`wtransport` 0.7.2 is a mature alternative built on Quinn. It would introduce
a second QUIC/TLS stack, duplicate configuration, and does not reuse the
existing noq code. It is not the first choice for this repository.

### Direct MOQT-over-WebTransport integration

A direct implementation would need:

1. A second listener with ALPN `h3`, separate from the native `moqt-22`
   listener. The two ALPNs cannot share the current `handle_connection`
   dispatch without an ALPN-aware accept path.
2. An abstraction for connections and streams. The relay and codecs currently
   take concrete `noq` types; WebTransport streams are wrapper types. The clean
   fix is a transport trait used by `moqumoqu` and the relay, or a parallel
   WebTransport session handler.
3. WebTransport-specific setup handling: no PATH/AUTHORITY options, HTTPS
   CONNECT path, `WT-Available-Protocols`, and a certificate the browser
   trusts.
4. A browser client and certificate plan. A self-signed certificate may work
   in development with certificate hashes, but production browsers need a
   trusted HTTPS origin.
5. Datagram and stream lifecycle mapping, including WebTransport close
   capsules and HTTP/3 error codes.

This is a large refactor. It is more than adding a dependency.

### Gateway option

A separate host-only WebTransport gateway is much smaller:

- The gateway terminates WebTransport with `web-transport-noq`.
- It opens one native noq connection to the local relay per WebTransport
  session.
- It maps unidirectional streams, bidirectional streams and datagrams 1:1 in
  both directions.
- The relay and firmware remain unchanged.
- Browser -> gateway -> relay adds one hop, but keeps the MOQT implementation
  in one place.

Risks: stream lifecycle/close propagation, flow-control backpressure, mapping
WebTransport close codes, certificate/HTTPS setup, and a second process to run.
The gateway does not help the ESP32 because the firmware has no HTTP/3/browser
requirement.

## 0-RTT

### What noq provides

- `Connecting::into_0rtt()` for clients and `Incoming::accept()?.into_0rtt()`
  for servers.
- A `ZeroRttAccepted` future that reports whether the server accepted early
  data.
- Server 0-RTT requires `rustls::ServerConfig::max_early_data_size = u32::MAX`.
- Client 0-RTT requires `rustls::ClientConfig::enable_early_data = true` and a
  resumption store that recognizes the server name.
- noq's default server config already sets `max_early_data_size` to
  `u32::MAX`; the relay's custom config does not.
- noq's convenient client config enables early data, but the repository's
  custom configs do not.

TLS resumption state is in memory by default (256 sessions on both sides).
Server resumption state is lost when the process restarts, so 0-RTT after a
relay restart needs a persistent/custom session store. Client resumption state
is lost when a new `ClientConfig` is built or a process exits.

### What the relay needs

1. Accept the server connection with `into_0rtt` instead of awaiting the
   handshake before creating the connection.
2. Set `max_early_data_size` on the relay's rustls server config.
3. Reuse a client config/session store in host tools and the M12 upstream
   reconnect worker; call `into_0rtt` and handle rejection by retrying 1-RTT.
4. Buffer pre-SETUP streams until the control streams are complete, or reset
   them. The draft requires data that arrives before SETUP to be buffered or
   reset; the current relay assumes the first uni stream is SETUP.
5. Gate side effects. M16 waits for `connection.authenticated()` before
   reading any 0-RTT request, data stream or datagram. This is stricter than
   the original plan to allow SUBSCRIBE/FETCH/TRACK_STATUS early.
6. Deduplicate replayed objects. M16 waits for authentication before cache
   insertion, keeps the replay window at least as large as the cache, and
   rejects a location that is still cached. A replay after both the cache and
   the bounded replay window have evicted the object still needs a persistent
   replay cache.
7. Add tests for accepted 0-RTT, rejected 0-RTT, pre-SETUP streams, replay of
   PUBLISH, and reconnect with a shared session store.

### Firmware

The ESP32 uses a stripped rustls-rustcrypto provider and recreates its runtime
and TLS configuration on reconnect. 0-RTT would require:

- retaining a client config/resumption store across reconnect attempts;
- a persistent or boot-scoped session cache;
- handling `ZeroRttAccepted` rejection and replay safely;
- preserving the existing memory budget.

This is possible in principle but is not a small change. It should be a
separate firmware milestone with hardware testing, not bundled with a host
relay change.

## Recommendation

1. **Do not combine WebTransport and 0-RTT.** The draft does not expect 0-RTT
   with WebTransport.
2. If browser access is required, implement **M13: WebTransport gateway**
   first. It is host-only, keeps the relay unchanged, and can be tested with
   `web-transport-noq` plus a browser client.
3. If startup/reconnect latency is the priority, implement **M14: native QUIC
   0-RTT** for the relay, host tools and M12 upstream reconnect first. Defer
   firmware 0-RTT until the host path is stable.
4. Do not refactor the whole MOQT core to a generic transport trait yet; the
   gateway avoids that until direct WebTransport is a hard requirement.

## Rough effort

| Item | Host effort | Risk |
|---|---|---|
| WebTransport gateway | 3-5 days | Medium; bridge lifecycle and certificates |
| Direct WebTransport in relay | 1-2 weeks | High; transport abstraction and setup differences |
| Native QUIC 0-RTT (relay + host) | 3-5 days | Medium; replay gating and rejection paths |
| Firmware 0-RTT | 1-2 weeks | High; memory, persistence, hardware test |
| WebTransport for ESP32 | Not recommended | HTTP/3 stack and flash budget |

## References

- draft-ietf-moq-transport-22 Sections 6.2, 6.2.1, 6.2.2, 6.3, 6.3.1,
  9.1.1, 9.1.2 and 9.1.3.
- `noq` 1.5/1.6 `Connecting::into_0rtt`, `Incoming::accept`,
  `Connection::authenticated`.
- `rustls` 0.23 `ServerConfig::max_early_data_size`,
  `ClientConfig::enable_early_data`, and resumption stores.
- `web-transport-noq` 0.5.0 documentation and source
  (`https://docs.rs/web-transport-noq`).
- `wtransport` 0.7.2 as a Quinn-based alternative.
