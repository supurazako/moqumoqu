# interop-client

TAP version 14 test client for the
[moq-interop-runner](https://github.com/englishm/moq-interop-runner) test
catalog. It speaks MOQT draft-22 over native QUIC (`moqt-22` ALPN) and prints
one TAP result per case with YAML diagnostic metadata (`implementation_version`,
`test_spec_revision` where applicable, and `sessions` with `moqt_version`,
`transport`, and `alpn`).

## Cases

| Case | Roles |
|---|---|
| `setup-only` | `client` |
| `announce-only` | `publisher` |
| `publish-namespace-done` | `publisher` |
| `subscribe-namespace-lifecycle` | `subscriber`, `publisher` |
| `publish-namespace-multi-publisher-retention` | `observer`, `publisher_1`, `publisher_2`, `subscriber_1`, `subscriber_2` |
| `subscribe-error` | `subscriber` |
| `rendezvous-timeout` | `subscriber` |
| `announce-subscribe` | `publisher`, `subscriber` |
| `subscribe-before-announce` | `publisher`, `subscriber` |

`--list` prints the case names, `--test <name>` (or `TESTCASE=<name>`) runs one
case, and `-r <moqt://host:port>` (or `RELAY_URL`) selects the relay.
`--tls-disable-verify` / `TLS_DISABLE_VERIFY=1` selects the feature-gated
`InsecureDev` profile and is only for local self-signed test relays; build
with `cargo run -p interop-client --features insecure-dev -- ...`. Without the
feature the flag fails with a rebuild hint, and with it the client prints a
prominent warning. `run-local.sh` builds and runs with that feature because
its ephemeral relay certificate is self-signed.

## Run against the local relay

From the repository root:

```sh
./crates/interop-client/run-local.sh
./crates/interop-client/run-local.sh --test subscribe-namespace-lifecycle
SKIP_BUILD=1 ./crates/interop-client/run-local.sh
```

The script builds `relay` and `interop-client`, generates an ephemeral
self-signed certificate with `openssl` (or uses `TLS_CERT`/`TLS_KEY`), starts
the relay on `127.0.0.1:${PORT:-14434}` with `RUST_LOG=info`, and stops it on
exit. Set `RELAY_URL=moqt://host:port` to run the client against an external
relay instead; for a relay with a publicly trusted certificate, invoke
`cargo run -q -p interop-client -- -r moqt://host:port` directly without
verification disabled or the `insecure-dev` feature.

The local relay enforces draft-22 client request ID parity and increments
(even IDs starting at 0), so the namespace cases use request IDs 0 and 2.

## Scope

These TAP cases cover interop of the control plane only. The moq-interop-runner
does not test malformed input, security behavior, or media performance; those
live in the separate draft-22 conformance, parser robustness and security tests
and in the device benchmark harness in the demo repository.
