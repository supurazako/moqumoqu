# Embed the live video viewer in your own page

First-time quickstart for embedding the experimental Moqumoqu live video viewer
in a page you control. The minimal copyable page is
[`embed.html`](embed.html). It reuses the existing browser SDK and the exact
160x120 monochrome frame codec from [`frames.js`](frames.js).

Scope: local browser demo only, fixed 160x120 1-bit video with no audio or
media codec, and a temporary loopback certificate from the local launcher. No
deployment or publication step is needed or covered.

## 1. Install dependencies once

From the repository root:

```sh
make web-setup
```

This adds the Rust `wasm32-unknown-unknown` target, installs
`wasm-bindgen-cli` 0.2.130 and installs the `bindings/web` npm dependencies.
You need Rust/Cargo, Node.js/npm and OpenSSL. `make web-demo` runs
`make web-build` every time, so you only need `make web-setup` when setting up
or changing the toolchain.

## 2. Start the local stack

```sh
make web-demo
```

Keep it running. It builds the Rust relay and WebTransport gateway, creates a
temporary ECDSA certificate, starts the static server for the repository root
on port 8080 and prints the page URLs. If port 8080 is busy:

```sh
make web-demo WEB_PORT=18080
```

Then use the port it prints below.

## 3. Open a publisher

Open this URL in a separate visible browser tab or window:

```text
http://127.0.0.1:8080/examples/live-video/?wt=https://127.0.0.1:14435/&role=publisher
```

The publisher generates a 160x120 monochrome moving canvas (camera optional)
and publishes binary frames on the `moqumoqu/video` track. Keep it visible;
browsers can throttle timers in background tabs.

## 4. Open the embeddable viewer

```text
http://127.0.0.1:8080/examples/live-video/embed.html?wt=https://127.0.0.1:14435/
```

On success the status changes to `connected`, the canvas shows the moving
1-bit frame, and the stats line updates with frame count, last frame size and
Group ID. If the viewer starts before the publisher, it retries every second
and shows a waiting message until the publisher track appears. Append
`&channel=name` to both URLs to use a channel other than `video`.
The `wt` query parameter defaults to `https://<page-host>:14435/`. If the relay
runs with `--auth-file`, append `&token=<token>` to both the publisher and
viewer URLs.

## How serving and imports resolve

`make web-demo` runs `tools/dev-personal-web.sh`, which serves the entire
repository root with the dependency-free Node static server
(`tools/serve-static.mjs`), not just `examples/live-video/`. That is what makes
the relative ES module imports in `embed.html` resolve:

- `../../bindings/web/dist/index.js` is the built SDK from `make web-build`.
  The WASM glue and `.wasm` file are loaded from `bindings/web/dist/wasm/`
  relative to that module.
- `./frames.js` is the existing live-video frame codec: packed 160x120 1-bit
  rows, byte RLE `(count, value)` pairs, decoded with `decodeRle` and
  `unpackRgba`.

For loopback pages and endpoints, the SDK automatically fetches `./cert.der`
relative to the **page URL** and uses its SHA-256 hash for WebTransport. The
launcher writes `examples/live-video/cert.der` and deletes it on exit. Because
`embed.html` lives in `examples/live-video/`, that path resolves to the
launcher's certificate automatically.

To copy the example, the simplest path is to save your page as another file in
`examples/live-video/` next to `frames.js` and the running launcher's
`cert.der`; the relative imports and certificate lookup then stay unchanged.
If you place the page in another directory under the repository root, adjust
the two import paths for that location, and make sure the current `cert.der`
from the running launcher is available next to the page. Copy it there while
the stack runs and remove the copy afterward. Opening the
page directly with `file://` does not work because ES modules, WASM and
`cert.der` are fetched over HTTP.

## Common failures

- **WebTransport unavailable or `Cannot connect`:** use Chromium 143+ or
  Firefox 155+ with the `moqt-22` WebTransport subprotocol, open the page from
  `http://127.0.0.1:8080/` (loopback), and check that `wt` matches the
  launcher's printed `WT:` URL.
- **Certificate or connection handshake failure:** `cert.der` is missing,
  stale, or not next to the page. Keep the page in `examples/live-video/` or
  copy the launcher's current `examples/live-video/cert.der` next to your
  page; restart `make web-demo` after a gateway restart so a fresh certificate
  is generated.
- **`Waiting for publisher on video`:** start the publisher URL above, or make
  both pages use the same `channel`, gateway `wt` URL and running stack.
- **404, blocked module import, or `Web SDK is not built yet`:** open the page
  through `make web-demo` (or another server rooted at the repository root),
  run `make web-setup` if dependencies are missing, and run `make web-build`
  or `make web-demo` to create `bindings/web/dist/index.js`.
- **Canvas stays black after connecting or shows `Ignoring invalid frame`:**
  the publisher must send 160x120 1-bit RLE payloads on `moqumoqu/<channel>`
  (for example the publisher URL above). Check the stats line for frames and
  keep both windows visible.
- **Port already in use:** use `make web-demo WEB_PORT=18080` and the printed
  URLs. If the relay or WebTransport port is busy, override them too, for
  example `make web-demo WEB_PORT=18080 WT_PORT=14436`, and use
  `?wt=https://127.0.0.1:14436/`.
- **`make web-demo` fails while building the SDK:** run `make web-setup` so the
  WASM target, matching `wasm-bindgen-cli` 0.2.130 and npm packages are
  present.
