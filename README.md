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
