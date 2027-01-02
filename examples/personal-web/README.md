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
- `?token=<token>`: bearer token when the relay runs with `--auth-file`.
- `?role=viewer`: open a read-only viewer channel (`publish: false`) and hide
  the send form. Without it the page uses a read/write participant channel.
  Use a viewer token with `role=viewer`; the relay rejects publishing with it
  even if the SDK restriction is bypassed.

## Local token check

Create a private policy file with a read/write host token and a subscribe-only
viewer token:

```sh
cat > /tmp/moqumoqu-auth.txt <<'EOF'
host host-token-0123456789 publish,subscribe moqumoqu text
viewer viewer-token-0123456789 subscribe moqumoqu *
EOF
chmod 600 /tmp/moqumoqu-auth.txt
AUTH_FILE=/tmp/moqumoqu-auth.txt ./tools/dev-personal-web.sh
```

Open the host page with
`?wt=https://127.0.0.1:14435/&token=host-token-0123456789` and the viewer page
with
`?wt=https://127.0.0.1:14435/&role=viewer&token=viewer-token-0123456789`.
The host can send messages; the viewer receives them but cannot publish.
Omitting the token or using the wrong token is rejected by the relay.

## LAN device check

To let an M5Stack on the same LAN reach the relay, bind the relay to all
interfaces:

```sh
RELAY_BIND=0.0.0.0 AUTH_FILE=/tmp/moqumoqu-auth.txt ./tools/dev-personal-web.sh
```

Provision the device with `<host LAN IP>:14434`, the relay certificate, and a
publish token for its track; then open the viewer URL above with a
subscribe-only token.

## Public viewing mode

To let viewers watch without a token while keeping publishing token-protected:

```sh
AUTH_FILE=/tmp/moqumoqu-auth.txt PUBLIC_VIEW=moqumoqu ./tools/dev-personal-web.sh
```

Open the host URL with its publish token and the viewer URL with
`&role=viewer` and no token. Anonymous viewers can subscribe to `moqumoqu/*`;
anonymous publishing and other namespaces are rejected by the relay.
