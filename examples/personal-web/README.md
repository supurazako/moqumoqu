# Personal web stream example

Minimal browser frontend for the Moqumoqu L0 app API over WebTransport/MOQT.
It opens a channel, publishes messages with a random local name, and shows
incoming messages from other tabs/devices connected to the same relay.

The page itself uses only the L0 API (`connect`, `client.channel`,
`channel.onMessage`, `channel.publish`); MOQT tracks, request IDs, WebTransport
plumbing and the local dev certificate hash stay inside the SDK.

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
WebTransport gateway and serves it as `cert.der`. On loopback URLs the SDK
finds `cert.der` next to the page automatically, so no local CA install or
certificate code is needed in the app. It removes the generated `cert.der` on
exit.

Query parameters:

- `?wt=https://host:port/`: WebTransport gateway URL (default:
  `https://<page-host>:14435/`).
- `?channel=...`: channel name (default `text`, mapped to
  `moqumoqu/text` on the relay).
