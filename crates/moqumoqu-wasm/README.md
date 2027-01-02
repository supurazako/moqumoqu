# moqumoqu-wasm

Small WebAssembly wrapper around the `moqumoqu` draft-22 codecs for the browser
SDK (`bindings/web`). It exposes SETUP/SUBSCRIBE/PUBLISH encoding, control frame
parsing, SUBSCRIBE_OK/REQUEST_ERROR parsing, and simple subgroup data stream
encoding and parsing. WebTransport session and stream handling stay in
TypeScript.

Build it directly:

```sh
cargo build -p moqumoqu-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir /tmp/moqumoqu-wasm \
  target/wasm32-unknown-unknown/release/moqumoqu_wasm.wasm
```

`bindings/web/scripts/build-wasm.sh` does this automatically; `npm run build`
in `bindings/web` generates the glue and copies it into the SDK output.

The wrapper currently supports single-field namespaces and one-object subgroup
streams, enough for the text SDK path; it is not yet the full browser SDK.
