# Moqumoqu playground

Local browser lesson environment for learning MOQT with TypeScript.

## Lesson 1: Publish / Subscribe / fan-out

The Node server starts a local relay and connects with the TypeScript
`connectLocal()` helper. It opens track `demo / chat`, creates one publisher
and two subscribers, then waits for messages from the page:

```text
Publisher card
  -> POST /api/publish
  -> Node server: publisher.send(text)
  -> local relay (one Object copied to each subscription)
  -> Subscriber A / Subscriber B receive loops
  -> SSE events -> browser cards
```

The page shows the message input, the relay, both subscriber message lists,
counters, and the equivalent short TypeScript snippet. The browser does not
speak MOQT directly yet; the Node server uses the Rust core through the
[napi-rs wrapper](../../bindings/node/README.md).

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

Lesson 2 (Track/Group/Object details, late join and caching) will build on this
foundation.
