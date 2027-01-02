# Live video over MOQT + WebTransport

Smallest local live-video demo for Moqumoqu: one browser tab publishes a
silent, generated 160x120 monochrome moving canvas to the existing local
relay; a separate browser tab subscribes and renders the frames. No media
files, audio, VPL or internet deployment are required.

To embed the viewer in your own page, start with the minimal standalone
[`embed.html`](embed.html) and follow the
[embedding quickstart](embedding.md).

## Quickstart

From the repository root, run `make web-setup` once if you still need the
WASM tools and npm dependencies. Then run:

```sh
make web-demo
```

If port 8080 is in use, run `make web-demo WEB_PORT=18080` and use the URLs it prints.

The launcher starts the Rust relay, the WebTransport gateway and a local static
HTTP server, then prints the page URLs. Open the publisher, then open the
viewer in another tab or browser window:

- Publisher:
  `http://127.0.0.1:8080/examples/live-video/?wt=https://127.0.0.1:14435/&role=publisher`
- Viewer:
  `http://127.0.0.1:8080/examples/live-video/?wt=https://127.0.0.1:14435/&role=viewer`

The viewer retries every second if it is opened before the publisher appears.
The publisher has an optional **Use camera** button (`getUserMedia`, video
only) in addition to the generated canvas.

For the demo, put the publisher and viewer in separate visible windows.
On macOS, the publisher sent frames more slowly when its tab was in the
background. Browsers can throttle the timers that pace frame publishing
in background tabs.

The launcher writes the temporary WebTransport certificate as `cert.der` next
to this page and removes it on exit. Browser WebTransport with the `moqt-22`
subprotocol is required (Chromium 143+ or Firefox 155+).

## Frame format and tradeoffs

- Track: namespace `moqumoqu`, track `video` (the same `moqumoqu/video` track
  used by the native `.bar`/`video-tool` demo).
- One frame is one MOQT Object: one Group per frame, one Object per
  unidirectional subgroup stream. The group ID advances per frame.
- Payload: the native `.bar` frame payload format. Each frame is 160x120
  1-bit pixels, row-major packed rows with a 20-byte stride, most-significant
  bit first (1 = white, 0 = black), compressed as byte-level RLE pairs
  `(count, value)` where `count` is 1..255. There is no per-frame header; both
  sides agree on 160x120.
- The payload bytes stay binary end to end. The Web SDK keeps its existing
  text API (`publish`, `text`) unchanged and adds `publishBytes(Uint8Array)`
  plus `bytes` on received messages, so frames do not need base64 or JSON.

Reusing the native `.bar` RLE payload means the same frame bytes can be used by
the native `video-tool subscribe --width 160 --height 120` and a browser viewer
can decode frames from a native publisher on the same track, without adding a
media codec or relay changes. The tradeoff is fixed 160x120 monochrome video
with no audio, no partial updates and no per-frame header; noisy frames can
expand from 2400 raw bytes to at most 4800 encoded bytes. The generated moving
canvas compresses to small frames.

## Query parameters

- `role=publisher|viewer` (default `publisher`)
- `wt=https://host:port/` (default `https://<page-host>:14435/`)
- `channel=video` (default `video`, mapped to `moqumoqu/<channel>`)
- `token=<token>` (optional bearer token when the relay uses `--auth-file`)

## Boundaries

- Local trusted-LAN development demo only; the launcher serves the repository
  on loopback and uses a temporary self-signed certificate through
  `serverCertificateHashes`.
- Text chat remains in [`../personal-web/`](../personal-web/README.md).
- No copyrighted media or audio is included. The native `.bar` files and
  `video-tool` live in the separate demo repository.

## Tests

From `bindings/web`:

```sh
npm test
```

The tests cover text API compatibility, raw binary SDK publish/receive, and
the 1-bit frame pack/unpack/RLE codec including malformed payload rejection.
