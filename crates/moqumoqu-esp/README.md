# M5Stack networking

After ESP-IDF and board initialization, start one device on the main thread.
On Tab5, enable board Wi-Fi power first. Pass a closure that installs the
provisioning console (UART0 on Basic, USB Serial/JTAG on Tab5). The closure
only runs when provisioning is needed.

```rust
let device = moqumoqu_esp::Device::start(peripherals.modem, open_console)?;
```

Keep `device` alive. It owns the Wi-Fi driver and the configuration loaded
from NVS. Startup takes the default event loop and NVS partition, connects
to WPA2 Wi-Fi and requests that modem sleep be disabled for low latency.

With eventfd mounted and a Tokio runtime running, receive one message:

```rust
async fn receive(device: &moqumoqu_esp::Device) -> Result<(), Box<dyn std::error::Error>> {
    let session = device.connect().await?;
    let mut track = session.subscribe(&[b"moqumoqu"], b"vpl").await?;
    let object = track.next_object().await?;
    log::info!("Received {} bytes", object.payload.len());
    Ok(())
}
```

The relay certificate is pinned. A provisioned token selects managed access.
For relay reconnects, call `connect()` again and recreate subscriptions or
publishers. This does not reconnect a lost Wi-Fi association.

This profile accepts objects up to 2 KiB with an 8 KiB receive buffer.
Video applications can reuse `device.config()` with their own transport limits.

## M5Stack text notifications

The Basic and Tab5 adapters in the companion demo repository provide
`m5::begin(listen)`. They initialize the board, start Wi-Fi and run this
same application on a single-threaded Tokio runtime. The callback keeps
the Basic SPI buffer and backlight alive without a global allocation.

```rust
use moqumoqu_esp::m5stack::{M5Stack, Result};

async fn listen(mut m5: M5Stack<'_>) -> Result<()> {
    let session = m5.connect().await?;
    let mut track = session.subscribe("demo", "message").await?;
    loop {
        let message = track.next_text().await?;
        m5.display().print(&message)?;
        m5.speaker().beep()?;
    }
}
```

Each object must contain UTF-8. Use ASCII for the supplied font. Printing
replaces the screen and clips overflow. The synchronous beep is intended
for occasional notifications. Invalid UTF-8 and session loss end this example.
