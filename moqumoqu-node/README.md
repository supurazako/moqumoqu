# moqumoqu-node (napi-rs spike)

Minimal Node.js native addon over `moqumoqu-client`, used to verify the
Rust core -> napi-rs -> TypeScript/Node path for the local playground.

Current API is a spike, not the final learner-facing API:

- `connect(relay, certPath, authToken?)` -> `Relay`
- `Relay.publishTrack(namespace, track)` -> `Publisher`
- `Relay.subscribe(namespace, track)` -> `Subscription`
- `Publisher.publish(buffer)` -> group id string
- `Subscription.next(timeoutMs?)` -> `Buffer | null`

Build on Linux:

```sh
cargo build -p moqumoqu-node
cp target/debug/libmoqumoqu_node.so /tmp/moqumoqu_node.node
```

Then load `/tmp/moqumoqu_node.node` from Node.js. TypeScript types and package
distribution will be added separately.
