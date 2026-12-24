# UIFlow2 Basic sample

This is the first UIFlow2 spike for the host-bridge path:

```text
M5Stack Basic (UIFlow2, HTTP Request block)
        |  HTTP POST /command: {"command":"text ..."} or {"command":"clear"}
        v
vpl-bridge on PC (POST http://<pc-ip>:9002/command)
        |  MOQT PUBLISH on moqumoqu/vpl
        v
relay -> subscriber (host text-publisher or M5Stack VPL agent)
```

`moqumoqu_vpl_basic.m5f2` is a UIFlow2 project for M5Stack Basic:

- Button A sends `text Hello UIFlow`
- Button B sends `clear`
- The label shows the bridge response

## PC side

Start the relay and `vpl-bridge` on the PC. The bridge's HTTP listener defaults
to `0.0.0.0:9002`, so the device can reach it over Wi-Fi:

```sh
cargo build -p vpl-bridge

QUIC_SERVER_ADDR=192.168.1.100:14434 \
QUIC_SERVER_CERT_PATH=~/moqumoqu-relay-cert.der \
cargo run -p vpl-bridge -- --http-bind 0.0.0.0:9002
```

Replace `192.168.1.100` with the relay host address. Check the bridge:

```sh
curl http://127.0.0.1:9002/health
curl -X POST --data-binary 'text hello from curl' http://127.0.0.1:9002/command
```

To watch the published MOQT objects on the host:

```sh
cargo run -p text-publisher -- subscribe \
  --server 127.0.0.1:14434 \
  --cert ~/moqumoqu-relay-cert.der \
  --namespace moqumoqu --track vpl
```

## Basic side (UIFlow2)

1. Back up the board's full flash before replacing the firmware.
2. Open <https://burner.m5stack.com/> (WebBurner) in Chrome/Edge/Opera,
   connect Basic over USB, select the official UIFlow2 firmware for Basic,
   and enter the Wi-Fi SSID/password during burning. (M5Burner Desktop is
   being retired in favor of WebBurner.)
3. Open <https://uiflow2.m5stack.com/>, load
   `moqumoqu_vpl_basic.m5f2` (Open project), and edit both HTTP Request URL
   blocks so `192.168.1.100:9002` points to the PC's LAN IP.
4. Run the project on the Basic (USB or Wi-Fi) and make sure the UIFlow2
   status bar shows Wi-Fi connected.
5. Press button A. The bridge should log `HTTP POST /command -> 200` and the
   subscriber should print `text Hello UIFlow`. Button B sends `clear`.

Notes:

- The bridge accepts plain-text bodies (`text ...` or `clear`) and JSON
  `{"command":"text ..."}` / `{"command":"clear"}` bodies, so both the
  UIFlow2 HTTP Request block and `requests2.post(..., data="text ...")` work.
- This HTTP endpoint is a local demo convenience and has no authentication
  yet. Bind it to a trusted LAN only (`--http-bind`).
- UIFlow2 custom blocks (`.m5b2`) can wrap the same endpoint later. Note that
  importing a `.m5b2` file does not automatically upload its Python wrapper to
  the device, so the first spike uses the built-in HTTP Request block instead.
