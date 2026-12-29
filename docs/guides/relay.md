# Local relay and host tools

The in-repository `relay` is a demo relay for local development and LAN use.
It is not advertised as a fully conformant relay. For relay internals,
authorization, federation and test commands, see
[`crates/relay/README.md`](../../crates/relay/README.md).

## Build and start the relay

From the repository root:

```sh
cargo build -p relay -p text-publisher

RUST_LOG=info ./target/debug/relay \
  --bind 0.0.0.0:14434 \
  --identity-dir ~/moqumoqu-relay
```

On first run the relay generates `relay-key.pem`, `relay-cert.pem` and
`relay-cert.der` in the identity directory. It serves the public certificate
over HTTP on the same port (`GET /relay-cert.der`) and hosts the browser setup
pages (`/provision`, `/config-generator`). The startup log prints a setup code
derived from the certificate fingerprint. Browser tools on another computer
need that code; tools on the same computer can fetch the certificate over
localhost.

Explicit `--cert-file`/`--key-file` options are still supported. Use
`--cert-http <addr:port>` to change the setup HTTP address or `--no-cert-http`
to disable it.

## Publish and subscribe to text

```sh
./target/debug/text-publisher publish \
  --server 127.0.0.1:14434 --cert ~/moqumoqu-relay/relay-cert.der \
  --namespace demo --track message

./target/debug/text-publisher subscribe \
  --server 127.0.0.1:14434 --cert ~/moqumoqu-relay/relay-cert.der \
  --namespace demo --track message
```

The default relay configuration is for a trusted local LAN. To require scoped
bearer tokens, start the relay with `--auth-file`; see the
[relay README](../../crates/relay/README.md#scoped-token-authorization).
For security assumptions and limits, read the
[security model](../design/security-model.md).
