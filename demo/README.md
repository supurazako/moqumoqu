# Text demo

Publishes text from the M5Stack Basic and shows it on a PC.

```
Basic (A button) --MOQT--> relay <--MOQT-- PC subscriber
```

## 1. Certificates

```sh
cd demo
./make-certs.sh <relay-ip>
```

Use the IP address the Basic will connect to. The script writes
`relay-identity/relay-cert.pem` and `relay-identity/relay-cert.der`.

## 2. Relay

Set `RELAY_BIN` to a MOQtail relay binary (0.19 or later, MOQT draft-22):

```sh
RELAY_BIN=/path/to/moqtail/target/debug/relay ./run-relay.sh
```

## 3. Firmware configuration

Copy `firmware/.env.example` to `firmware/.env` and fill in:

- `WIFI_SSID`, `WIFI_PASSWORD`: the 2.4 GHz network
- `QUIC_SERVER_ADDR`: `<relay-ip>:14434`
- `QUIC_SERVER_CERT_PATH`: absolute path to `relay-identity/relay-cert.der`

Then build and flash from `firmware/`:

```sh
make build
espflash flash --non-interactive -p /dev/ttyACM0 \
    target/xtensa-esp32-espidf/debug/firmware
```

## 4. Run

Build the PC tool once from the repository root:

```sh
cargo build -p text-publisher
```

Power on or reset the Basic first. It announces the text track as soon as it
connects, so the relay can route a subscriber to it.

Then start the PC subscriber:

```sh
./subscribe.sh <relay-ip>
```

Press the A button on the Basic. The text appears in the subscriber output
and on the Basic's display.

If the subscriber starts before the Basic has announced the track, the relay
rejects the subscription; restart the subscriber after the Basic is up.
