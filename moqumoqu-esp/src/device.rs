//! Shared networking for M5Stack Basic and Tab5.
use crate::{
    provisioning::{DeviceConfig, load_or_provision},
    quic_crypto_provider,
};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::modem::WifiModemPeripheral,
    nvs::EspDefaultNvsPartition,
    sys,
    wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi},
};
use moqumoqu_client::{
    ClientProfile,
    connect::ConnectOptions,
    session::{Session, SessionError},
};
use std::{sync::Arc, time::Duration};

/// Keep this alive while using any sessions. Dropping it releases Wi-Fi.
pub struct Device {
    _wifi: BlockingWifi<EspWifi<'static>>,
    config: DeviceConfig,
}

impl Device {
    /// Call once at boot. The board supplies its UART or USB console only
    /// when provisioning is needed. This blocks until the interface is up.
    pub fn start<G>(
        modem: impl WifiModemPeripheral + 'static,
        console: impl FnOnce() -> G,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let event_loop = EspSystemEventLoop::take()?;
        let nvs = EspDefaultNvsPartition::take()?;
        let config = load_or_provision(&nvs, console)?;
        Self::start_with_config(modem, event_loop, nvs, config)
    }

    /// Start Wi-Fi with an already loaded or provisioned configuration.
    pub fn start_configured(
        modem: impl WifiModemPeripheral + 'static,
        config: DeviceConfig,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let event_loop = EspSystemEventLoop::take()?;
        let nvs = EspDefaultNvsPartition::take()?;
        Self::start_with_config(modem, event_loop, nvs, config)
    }

    fn start_with_config(
        modem: impl WifiModemPeripheral + 'static,
        event_loop: EspSystemEventLoop,
        nvs: EspDefaultNvsPartition,
        config: DeviceConfig,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let driver = EspWifi::new(modem, event_loop.clone(), Some(nvs))?;
        let mut wifi = BlockingWifi::wrap(driver, event_loop)?;
        wifi.set_configuration(&Configuration::Client(ClientConfiguration {
            ssid: config
                .wifi_ssid
                .as_str()
                .try_into()
                .map_err(|_| "Wi-Fi SSID too long")?,
            password: config
                .wifi_password
                .as_str()
                .try_into()
                .map_err(|_| "Wi-Fi password too long")?,
            auth_method: AuthMethod::WPA2Personal,
            ..Default::default()
        }))?;
        wifi.start()?;
        wifi.connect()?;
        wifi.wait_netif_up()?;
        // SAFETY: the station driver is running and owned by wifi.
        let result = unsafe { sys::esp_wifi_set_ps(sys::wifi_ps_type_t_WIFI_PS_NONE) };
        if result != sys::ESP_OK {
            log::warn!("Cannot disable Wi-Fi power saving: {result}");
        }
        log::info!(
            "Wi-Fi IP address: {}",
            wifi.wifi().sta_netif().get_ip_info()?.ip
        );
        Ok(Self {
            _wifi: wifi,
            config,
        })
    }

    pub fn config(&self) -> &DeviceConfig {
        &self.config
    }

    /// Open a pinned session for small messages. Call again after disconnect.
    /// Limits are 2 KiB per object and 8 KiB per receive buffer.
    pub async fn connect(&self) -> Result<Session, SessionError> {
        let config = &self.config;
        const MAX_OBJECT_BYTES: usize = 2048;
        const MAX_RECEIVE_BUFFER: usize = 8192;
        let provider = Arc::new(quic_crypto_provider::provider());
        let mut transport = noq::TransportConfig::default();
        transport
            .max_concurrent_bidi_streams(2u32.into())
            .max_concurrent_uni_streams(4u32.into())
            .stream_receive_window(4096u32.into())
            .receive_window(8192u32.into())
            .send_window(8192);
        let profile = if config.auth_token.is_empty() {
            ClientProfile::local_pinned(&config.relay_cert_der)
        } else {
            ClientProfile::managed(&config.relay_cert_der, config.auth_token.as_bytes())
        };
        Session::connect_with_limits(
            ConnectOptions {
                server_addr: config.relay_addr,
                server_name: "localhost",
                profile,
                provider,
                transport,
                handshake_timeout: Duration::from_secs(10),
            },
            MAX_OBJECT_BYTES,
            MAX_RECEIVE_BUFFER,
        )
        .await
    }
}
