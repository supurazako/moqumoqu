mod moq_client;

use esp_idf_svc::hal::{
    delay::FreeRtos,
    gpio::{AnyIOPin, AnyInputPin, PinDriver, Pull},
    peripherals::Peripherals,
    spi::{SpiDeviceDriver, SpiDriver, SpiDriverConfig, config},
    uart::{UartConfig, UartDriver},
    units::Hertz,
};

use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    nvs::EspDefaultNvsPartition,
    wifi::{
        AuthMethod,
        BlockingWifi,
        ClientConfiguration,
        Configuration,
        EspWifi,
        WifiEvent
    },
};

use moqumoqu_esp::provisioning::load_or_provision;
use mipidsi::{
    Builder,
    interface::SpiInterface,
    models::ILI9342CRgb565,
    options::{ColorInversion, ColorOrder}
};
use embedded_graphics::{
    mono_font::{ascii::FONT_10X20, MonoTextStyle},
    text::Text,
    pixelcolor::Rgb565,
    prelude::*
};

fn main() {
    // It is necessary to call this function once. Otherwise, some patches to the runtime
    // implemented by esp-idf-sys might not link properly. See https://github.com/esp-rs/esp-idf-template/issues/71
    esp_idf_svc::sys::link_patches();

    // Bind the log crate to the ESP Logging facilities
    esp_idf_svc::log::EspLogger::initialize_default();

    log::info!("Hello, world!");

    let peripherals = Peripherals::take().expect("Failed to take peripherals");

    let event_loop = EspSystemEventLoop::take()
        .expect("Failed to get system event loop");
    let _wifi_events = event_loop
        .subscribe::<WifiEvent, _>(|event| {
            if let WifiEvent::StaDisconnected(info) = event {
                log::warn!("Wi-Fi disconnect reason: {}", info.reason());
            }
        })
        .expect("Failed to subscribe to Wi-Fi events");
    let nvs = EspDefaultNvsPartition::take()
        .expect("Failed to get NVS partition");
    let mut uart_config = UartConfig::new();
    uart_config.baudrate = Hertz(115_200);
    uart_config.rx_fifo_size = 16384;
    uart_config.tx_fifo_size = 4096;
    let device_config = load_or_provision(&nvs, move || {
        let uart = UartDriver::new(
            peripherals.uart0,
            peripherals.pins.gpio1,
            peripherals.pins.gpio3,
            Option::<AnyIOPin>::None,
            Option::<AnyIOPin>::None,
            &uart_config,
        )
        .expect("Failed to initialize provisioning UART");
        esp_idf_svc::io::vfs::BlockingStdIo::uart(uart)
            .expect("Failed to install provisioning console")
    })
    .expect("Failed to load or provision device config");

    let wifi = EspWifi::new(peripherals.modem, event_loop.clone(), Some(nvs))
        .expect("Failed to initialize Wi-Fi");

    let mut wifi = BlockingWifi::wrap(wifi, event_loop)
        .expect("Failed to prepare Wi-Fi");

    let config = Configuration::Client(ClientConfiguration {
        ssid: device_config
            .wifi_ssid
            .as_str()
            .try_into()
            .expect("Wi-Fi SSID is too long"),
        password: device_config
            .wifi_password
            .as_str()
            .try_into()
            .expect("Wi-Fi password is too long"),
        auth_method: AuthMethod::WPA2Personal,
        ..Default::default()
    });

    wifi.set_configuration(&config)
        .expect("Failed to set Wi-Fi configuration");

    wifi.start().expect("Failed to start Wi-Fi");
    wifi.connect().expect("Failed to connect to Wi-Fi");
    wifi.wait_netif_up().expect("Network interface did not come up");

    let ip_info = wifi.wifi().sta_netif().get_ip_info()
        .expect("Failed to read IP address");
    log::info!("Wi-Fi IP address: {}", ip_info.ip);

    std::thread::Builder::new()
        .name("moq-client".into())
        .stack_size(48 * 1024)
        .spawn(move || loop {
            if let Err(error) = moq_client::run(&device_config) {
                log::error!("MOQ client failed: {error}");
            }
            log::warn!("Reconnecting in 5 s");
            std::thread::sleep(std::time::Duration::from_secs(5));
        })
        .expect("Failed to start the MOQ client thread");

    // Basic's A button has an external pull-up; pressing it drives GPIO39 low.
    let button = PinDriver::input(peripherals.pins.gpio39, Pull::Floating)
        .expect("Failed to configure button A");
    let mut was_pressed = false;

    let spi = SpiDriver::new(
        peripherals.spi2,
        peripherals.pins.gpio18,
        peripherals.pins.gpio23,
        None::<AnyInputPin>,
        &SpiDriverConfig::default(),
    )
    .expect("Failed to initialize SPI");

    let display_config = config::Config::new()
        .baudrate(Hertz(10_000_000));

    let display_spi = SpiDeviceDriver::new(
        spi,
        Some(peripherals.pins.gpio14),
        &display_config,
    )
    .expect("Failed to configure display SPI");

    let dc = PinDriver::output(peripherals.pins.gpio27)
        .expect("Failed to configure display DC");

    let mut display_buffer = [0_u8; 512];
    let interface = SpiInterface::new(display_spi, dc, &mut display_buffer);

    let reset = PinDriver::output(peripherals.pins.gpio33)
        .expect("Failed to configure display reset");

    let mut display = Builder::new(ILI9342CRgb565, interface)
        .reset_pin(reset)
        .invert_colors(ColorInversion::Inverted)
        .color_order(ColorOrder::Bgr)
        .init(&mut FreeRtos)
        .expect("Failed to initialize display");

    display.clear(Rgb565::BLUE)
        .expect("Failed to clear display");

    let text_style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);

    Text::new("Waiting for MOQT text...", Point::new(10, 40), text_style)
        .draw(&mut display)
        .expect("Failed to draw text");


    let mut backlight = PinDriver::output(peripherals.pins.gpio32)
        .expect("Failed to configure backlight");
    backlight.set_high().expect("Failed to enable backlight");

    log::info!("Waiting for MOQT text");
    let mut shown = String::new();
    loop {
        let pressed = button.is_low();
        if pressed != was_pressed {
            // Confirm the new level after the mechanical contacts settle.
            FreeRtos::delay_ms(30);
            if button.is_low() == pressed {
                was_pressed = pressed;
                if pressed {
                    log::info!("Button A pressed");
                    moq_client::publish_text("Button A pressed");
                }
            }
        }

        let latest = moq_client::LAST_MESSAGE
            .lock()
            .map(|message| message.clone())
            .unwrap_or_default();
        if !latest.is_empty() && latest != shown {
            draw_message(&mut display, &latest, text_style);
            shown = latest;
        }


        FreeRtos::delay_ms(100);
    }
}

/// Draws the latest message, wrapping at 30 characters and showing at most 9 lines.
fn draw_message<D>(display: &mut D, message: &str, style: MonoTextStyle<'_, Rgb565>)
where
    D: DrawTarget<Color = Rgb565>,
{
    display.clear(Rgb565::BLUE).ok();
    for (line_number, line) in message
        .chars()
        .collect::<Vec<_>>()
        .chunks(30)
        .take(9)
        .enumerate()
    {
        let text: String = line.iter().collect();
        Text::new(&text, Point::new(10, 30 + 20 * line_number as i32), style)
            .draw(display)
            .ok();
    }
}
