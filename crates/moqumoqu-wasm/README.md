# moqumoqu-wasm

Small WebAssembly wrapper around the `moqumoqu` draft-22 codecs for the browser
T1 spike. It exposes SETUP/SUBSCRIBE/PUBLISH encoding, control frame parsing,
SUBSCRIBE_OK/REQUEST_ERROR parsing, and simple subgroup data stream encoding
and parsing. WebTransport session and stream handling stay in JavaScript.

Build for the browser:

```sh
cargo build -p moqumoqu-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir /tmp/moqumoqu-wasm \
  target/wasm32-unknown-unknown/release/moqumoqu_wasm.wasm
```

`tools/dev-webtransport-spike.sh` does this automatically for the sample page.
The wrapper currently supports single-field namespaces and one-object subgroup
streams, which is enough for the text spike; it is not yet the full browser SDK.
