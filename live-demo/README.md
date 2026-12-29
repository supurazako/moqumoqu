# Moqumoqu live streaming demo (host / browser)

First beginner-friendly recipe for the MOQT **live streaming** use case.
It runs entirely on ordinary machines:

```text
live-publisher (PC, generated JPEG test pattern)
        │ MOQT PUBLISH on demo/live
        ▼
relay
        │ MOQT SUBSCRIBE on demo/live
        ▼
live-viewer (PC) ---> browser MJPEG stream at http://127.0.0.1:8090/
```

The publisher generates a copyright-free moving test pattern, encodes each
frame as JPEG, and publishes it as one MOQT object. The viewer subscribes,
keeps the latest frame, and serves it to browsers as a simple MJPEG stream.
No M5Stack or camera is required for this first recipe; a Tab5 viewer can be
added later on the same track.

## Quick start

Build the tools from the repository root:

```sh
cargo build -p relay -p live-demo
```

Terminal 1 — start a local relay (auto-generates its identity on first run):

```sh
RUST_LOG=info ./target/debug/relay \
  --bind 127.0.0.1:14434 \
  --identity-dir ~/moqumoqu-relay
```

Terminal 2 — start the browser viewer:

```sh
RUST_LOG=info ./target/debug/live-viewer \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der
```

Open <http://127.0.0.1:8090/> in a browser. (Until a publisher starts, the
viewer logs `waiting for demo/live: ... track not found` and keeps retrying.)

Terminal 3 — start the publisher:

```sh
RUST_LOG=info ./target/debug/live-publisher \
  --relay 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay/relay-cert.der
```

The browser should now show the moving color-bar test pattern. The page
footer shows `frames=...` from `/stats`. `http://127.0.0.1:8090/frame.jpg`
returns the latest JPEG.

### Options

`live-publisher`:

- `--relay <host:port>` / `QUIC_SERVER_ADDR`
- `--cert <der>` / `QUIC_SERVER_CERT_PATH`
- `--namespace <name>` (default `demo`)
- `--track <name>` (default `live`)
- `--width`, `--height` (default `320x180`)
- `--fps` (default `10`)
- `--frames <n>` (stop after N frames; useful for smoke tests)

`live-viewer`:

- same `--relay` / `--cert` / `--namespace` / `--track` options
- `--http-bind <addr:port>` (default `127.0.0.1:8090`)

If the relay uses `--auth-file`, set `QUIC_AUTH_TOKEN` for both tools.

## What this demonstrates

- One publisher object per frame on a named MOQT track.
- Viewer joins late and starts when the publisher appears (subscribe retry).
- Browser playback without any browser-side MOQT implementation: the host
  viewer bridges MOQT to MJPEG/HTTP.
- Low-friction entry to the live streaming use case before adding hardware.

## Current limits

- Host-only: no M5Stack viewer yet, no audio, no camera input.
- One JPEG object per frame; no batching, codec negotiation, or adaptive
  quality.
- The viewer's local HTTP endpoint is unauthenticated and intended for
  `127.0.0.1` demos. The relay connection uses the same pinned-certificate
  (or managed token) profile as the other tools.
- Uses up to 64 KiB per object and 256 KiB receive buffer on the host.
