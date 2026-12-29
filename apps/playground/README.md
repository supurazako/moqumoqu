# Moqumoqu playground (spike)

Minimal local playground foundation for the TypeScript beginner-facing layer.

```text
Rust core (moqumoqu-client) → napi-rs addon (moqumoqu-node)
        → Node/TS server (apps/playground/src/server.ts)
        → browser UI (Canvas over SSE)
```

The Node server starts a local relay, connects a publisher and a subscriber
through the TypeScript API, publishes a generated 64x36 RGB frame as one MOQT
Object at 10 fps, and forwards received frames to the browser.

## Run (Linux spike)

From the repository root:

```sh
cargo build -p relay -p moqumoqu-node
(cd bindings/node && npm install && npm run build:native && npm run build)
(cd apps/playground && npm install && npm run build)
(cd apps/playground && npm start)
```

Open <http://127.0.0.1:8090/>.

Environment overrides:

- `PLAYGROUND_HTTP_BIND` (default `127.0.0.1:8090`)
- `PLAYGROUND_RELAY_PORT` (default `14600`)
- `RELAY_BIN` (default `target/debug/relay` from the repository root)

The current page is only a technical foundation: it shows a generated frame,
publish/receive counters, and a Pause/Resume button. The learner-facing API
and learning path will be designed on top of this.
