# Relay M13 goal: WebTransport gateway spike

Status: implemented as a host-only spike. Parent design:
[relay-design.md](../design/relay-design.md). Background:
[transport-investigation.md](transport-investigation.md).

## Goal

Prove that a WebTransport client can reach the local MOQT relay without
changing the relay or firmware.

## Scope

- Add a `webtransport-gateway` crate using `web-transport-noq`.
- Accept WebTransport over HTTP/3 with ALPN `h3` and the `moqt-22`
  subprotocol.
- Open one native QUIC connection to the relay per WebTransport session.
- Bridge unidirectional streams, bidirectional streams and datagrams 1:1.
- Add a Rust `wt-probe` that sends SETUP and SUBSCRIBE and counts video frames.
- Test datagram and subgroup delivery.

## Non-goals

- Browser JavaScript MOQT implementation.
- Production HTTPS certificates or browser deployment.
- Full close/reset/backpressure fidelity.
- ESP32 WebTransport.
- Making WebTransport a required transport for the relay.

## Result

- The gateway accepted a WebTransport session with protocol `moqt-22`.
- The probe completed MOQT SETUP and SUBSCRIBE through the gateway.
- Datagram mode: 41 video datagrams through the gateway.
- Subgroup mode: 40 video frames through bridged unidirectional streams.
- The relay and firmware code were not changed for this spike.

## Acceptance criteria

1. The gateway builds with `web-transport-noq` and `ring`.
2. A WebTransport client can send SETUP/SUBSCRIBE through the gateway.
3. Video frames arrive in datagram and subgroup modes.
4. The gateway remains optional and host-only.

## Next

If browser access becomes a requirement, add a JavaScript/WASM MOQT client and
a trusted HTTPS certificate on top of this gateway. The next transport
milestone can also evaluate native QUIC 0-RTT independently.
