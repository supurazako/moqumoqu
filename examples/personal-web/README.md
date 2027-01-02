# Personal web stream example

Minimal browser frontend for the Moqumoqu TypeScript SDK over WebTransport.
It speaks MOQT draft-22 through `bindings/web` (Rust codecs compiled to WASM),
publishes and subscribes to `moqumoqu/text`, and shows messages from other
tabs/devices connected to the same relay.

## Run

From the repository root:

```sh
(cd bindings/web && npm install && npm run build)
./tools/dev-personal-web.sh
```

Open the printed URL (default
`http://127.0.0.1:8080/examples/personal-web/?wt=https://127.0.0.1:14435/`)
in two tabs.

The launcher generates a temporary ECDSA P-256 certificate for the local
WebTransport gateway and serves it as `cert.der`; the page hashes it for
`serverCertificateHashes`, so no local CA install is needed. It removes the
generated `cert.der` on exit.

Query parameters:

- `?wt=https://host:port/`: WebTransport gateway URL (default:
  `https://<page-host>:14435/`).
- `?namespace=...&track=...`: use another track (default `moqumoqu/text`).

The local `cert.der` is optional; the page skips certificate-hash checking
when it is absent (for example behind a normal HTTPS certificate).
