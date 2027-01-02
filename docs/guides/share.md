# Share a stream over the internet

This guide covers the first small-group internet sharing path: a browser loads
static files over HTTPS, then speaks MOQT draft-22 over WebTransport (HTTP/3)
through `webtransport-gateway` to a loopback relay. It is a small self-hosted
setup, not a public CDN or account service.

## Access modes

Choose one mode per deployment:

- **Private invite**: relay started with `--auth-file`. Every PUBLISH and
  SUBSCRIBE requires a scoped `AUTHORIZATION_TOKEN`. Use a publish token for
  the host/device and a subscribe-only invite token for viewers.
- **Public viewing (explicit opt-in)**: relay started with both `--auth-file`
  and `--public-view moqumoqu`. Anonymous viewers can subscribe to tracks in
  the `moqumoqu` namespace; publishing and namespace discovery still require a
  token. Anonymous publishing is never allowed when `--auth-file` is active.

`--public-view` requires `--auth-file`. Without `--auth-file`, the relay's
anonymous local-demo mode allows anonymous publishing and must not be exposed
publicly.

## Tokens

Generate 16-256 visible ASCII bytes per token, for example:

```sh
openssl rand -hex 16
```

Create a policy file (regular file, `chmod 600`):

```text
# label token operations namespace-prefix track-prefix
host host-token-0123456789 publish,subscribe moqumoqu text
viewer viewer-token-0123456789 subscribe moqumoqu *
device device-token-0123456789 publish moqumoqu text
```

Use separate tokens for each person/device or role. To rotate, add a new rule,
send `SIGHUP` to the relay, update clients/devices, remove the old rule and send
`SIGHUP` again. The relay's startup or reload log should say
`scoped token authorization enabled`.

For local public-view testing:

```sh
AUTH_FILE=/tmp/moqumoqu-auth.txt PUBLIC_VIEW=moqumoqu ./tools/dev-personal-web.sh
```

Open the host URL with `&token=host-token-0123456789` and the viewer URL with
`&role=viewer` and no token. The viewer receives messages; anonymous publishing
is rejected by the relay.

## Build the static bundle

The development launcher serves the whole repository. For sharing, build only
the runtime files:

```sh
npm --prefix bindings/web run build
node tools/build-share.mjs
# or: make web-share
```

This creates `dist/share/` containing:

- `bindings/web/dist/` (Web SDK and WASM)
- `examples/personal-web/` and `examples/live-video/` runtime pages
- a root `index.html` redirecting to the personal page while preserving the
  query string

Deploy only `dist/share/`; do not expose the repository root, credentials,
`.env`, keys or build caches.

## VPS + HTTPS + WebTransport recipe

The first production-style layout uses one host and two listeners:

```text
Browser -- HTTPS / TCP 443 --> Caddy or another HTTPS server --> dist/share
Browser -- WebTransport / UDP 4443 --> webtransport-gateway
webtransport-gateway -- QUIC --> relay on 127.0.0.1:14434
```

1. Point a DNS name at the host and obtain a publicly trusted certificate and
   private key for that name. Both the HTTPS static server and the gateway must
   use a certificate valid for the same hostname.
2. Open inbound TCP 80/443 for the static HTTPS page and inbound UDP 4443 for
   the WebTransport gateway. Keep relay port 14434 bound to loopback only.
3. Copy `dist/share/` to the host, for example `/opt/moqumoqu/share`.
4. Serve it over HTTPS, for example with Caddy:

   ```caddyfile
   share.example.com {
       root * /opt/moqumoqu/share
       file_server
   }
   ```

   If Caddy obtains certificates automatically, arrange for the current
   `fullchain.pem` and `privkey.pem` to be available at a stable path (copy or
   deploy hook) and reload the gateway when certificates renew.
5. Build the host binaries and start the relay on loopback:

   ```sh
   cargo build --release -p relay -p webtransport-gateway

   ./target/release/relay \
     --bind 127.0.0.1:14434 \
     --identity-dir /var/lib/moqumoqu/relay \
     --no-cert-http \
     --auth-file /etc/moqumoqu/auth.txt
     # Add --public-view moqumoqu for explicit public viewing.
   ```

6. Start the gateway with the public certificate on UDP 4443:

   ```sh
   ./target/release/webtransport-gateway \
     --bind 0.0.0.0:4443 \
     --cert-file /etc/moqumoqu/tls/fullchain.pem \
     --key-file /etc/moqumoqu/tls/privkey.pem \
     --relay 127.0.0.1:14434 \
     --relay-cert-file /var/lib/moqumoqu/relay/relay-cert.der
   ```

   The relay certificate DER is created next to the relay identity files.

7. Share the URLs. The root page redirects to the personal web page:

   - Host (publisher and participant):
     `https://share.example.com/?wt=https://share.example.com:4443/&token=<host-token>`
   - Private viewer:
     `https://share.example.com/?wt=https://share.example.com:4443/&role=viewer&token=<viewer-token>`
   - Public viewer (only when `--public-view moqumoqu` is set):
     `https://share.example.com/?wt=https://share.example.com:4443/&role=viewer`
   - Live video publisher/viewer:
     `/examples/live-video/?wt=https://share.example.com:4443/&role=publisher&token=<host-token>`
     and `/examples/live-video/embed.html?wt=https://share.example.com:4443/&token=<viewer-token>`

## Manual external acceptance checklist

Run this once from a different network or a phone on cellular data:

1. `https://share.example.com/` loads with a valid certificate warning-free.
2. Private mode: viewer URL without a token is rejected by the relay; the
   viewer invite URL receives messages; a viewer token cannot publish; the
   host token can publish.
3. Public mode: the viewer URL works without a token; an anonymous publish
   attempt is rejected; the host token still publishes.
4. Browser status shows `connected`; if WebTransport fails, check that UDP
   4443 is reachable through every firewall/NAT and that the gateway
   certificate matches the hostname.
5. Rotate a token in `auth.txt` and send `SIGHUP`; confirm old sessions using
   that token are closed and new invite works.

## Current limits

- WebTransport needs UDP/HTTP3 reachability. A WSS/MOQT fallback is not
  implemented yet; networks blocking UDP will not connect.
- The relay and gateway are still small-group tools; no account system,
  billing, clustering or per-user quotas exist.
- Tokens in URLs are visible in browser history; use viewer tokens for guests
  and rotate/revoke them as needed.
- This guide has been exercised locally with split host/viewer tokens and the
  public-view mode; the VPS/domain/certificate step remains the final manual
  gate.
