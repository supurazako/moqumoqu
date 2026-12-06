# moqumoqu

## Goal

Run a publisher and a subscriber on M5Stack Basic (ESP32).

A relay may be implemented as part of this project, but using an existing relay
implementation is also an option if time or effort is limited.

The detailed requirements and implementation approach are still to be discussed.

## Layout

- `moqumoqu/`: the MOQT draft-22 implementation
- `firmware/`: ESP32 application for M5Stack Basic (built outside the workspace)
- `text-publisher/`: PC tool for publishing and subscribing to text tracks
- `quic-probe/`: small QUIC connectivity probe
- `interop-client/`: TAP test client for the MoQ interop runner

## Demo

See `demo/README.md` for the repeatable text demo (relay, certificate setup,
firmware configuration, and the PC subscriber).

## Status

MOQT draft-22 over raw QUIC. The M5Stack Basic publishes and subscribes to one
text track through an external MOQtail relay.

Measured envelope (M5Stack Basic, display and client threads running):

| Object size | Publish time | Notes |
|---|---|---|
| up to 1 KiB | a few ms | recommended for interactive use |
| 8 KiB | about 350 ms | limited by the QUIC send window |
| 16 KiB | about 750 ms | free heap falls to about 11 KiB |
| larger | rejected | received objects over 16 KiB are dropped with a log |

Known limitations:

- The relay certificate is pinned and its validity period is not checked, so
  the device does not need a synchronized clock.
- The relay is an external implementation (MOQtail); no relay is included.
- WebTransport, media, FETCH and datagrams are not implemented.
- One track (`moqumoqu/text`), one object per subgroup stream.
- The device starts one MOQT session at boot; reconnection is not implemented.
