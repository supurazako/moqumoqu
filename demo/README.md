# Text demo

Legacy development demo using an external MOQtail relay. For the in-repository
demo relay and current host tools, see
[`docs/guides/relay.md`](../docs/guides/relay.md).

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

## 3. Firmware configuration and provisioning

Copy `firmware/.env.example` to `firmware/.env` and fill in:

- `WIFI_SSID`, `WIFI_PASSWORD`: the 2.4 GHz network
- `QUIC_SERVER_ADDR`: `<relay-ip>:14434`
- `QUIC_SERVER_CERT_PATH`: absolute path to `relay-identity/relay-cert.der`

These values are **not compiled into the firmware**. They are sent to the
device's NVS over the serial console during first-boot provisioning (or after
`--reset`). Build and flash from `firmware/`:

```sh
make build
espflash flash --non-interactive -p /dev/ttyACM0 \
    target/xtensa-esp32-espidf/debug/firmware
```

Then provision the waiting device. The browser Web Serial page
`arduino/Moqumoqu/tools/provision.html` works without installing Python. For a
scripted development setup, the repository also includes a Python CLI:

```sh
./tools/provision.py --port /dev/ttyACM0 --env-file firmware/.env
```

Fresh firmware without a complete NVS config prints
`MOQUMOQU_PROVISION_READY` and waits on the console. To re-provision an
already configured device, add `--reset` (erases NVS region `0x9000`/`0x6000`
via espflash, then writes the new values). The password is not printed or
logged. The cert file is sent as hex DER and pinned by the device exactly as
before.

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
