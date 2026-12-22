//! NVS-backed device configuration and serial provisioning.
//!
//! Wi-Fi credentials, relay address and pinned relay DER certificate are
//! stored in the default NVS partition under the `moqumoqu` namespace instead
//! of being compiled into firmware. If no complete configuration exists, the
//! caller enables a blocking console (`BlockingStdIo` with UART0 or
//! USB-Serial-JTAG) and `provision_device` speaks the line protocol from
//! `moqumoqu-provision`.
//!
//! NVS values other than the certificate are stored as raw UTF-8 blobs and
//! validated on load; an empty string is stored as a single NUL byte sentinel
//! (NUL itself is rejected by validation) so zero-length NVS blobs are never
//! needed. A final `ready` blob is written last, so a partial write does not
//! load as a valid configuration. NVS encryption is not enabled yet; this
//! protects against secrets compiled into the application image but not
//! against physical flash reads.

use std::{
    fmt,
    io::{Read, Write},
    time::Duration,
};

use esp_idf_svc::nvs::{EspDefaultNvs, EspDefaultNvsPartition, EspNvs};
pub use moqumoqu_provision::{DeliveryMode, DeviceConfig, RuntimeOptions, VideoFilter};
use moqumoqu_provision::{
    MAX_AUTH_TOKEN_BYTES, MAX_CERT_DER_BYTES, MAX_LINE_BYTES, MAX_PASSWORD_BYTES, MAX_SSID_BYTES,
    NVS_KEY_AUDIO_ONLY, NVS_KEY_AUTH_TOKEN, NVS_KEY_CERT, NVS_KEY_DELIVERY_MODE, NVS_KEY_PASSWORD,
    NVS_KEY_READY, NVS_KEY_RELAY, NVS_KEY_SSID, NVS_KEY_VERSION, NVS_KEY_VIDEO_END_GROUP,
    NVS_KEY_VIDEO_END_OBJECT, NVS_KEY_VIDEO_FILTER, NVS_KEY_VIDEO_START_GROUP,
    NVS_KEY_VIDEO_START_OBJECT, NVS_NAMESPACE, ProvisionError, ProvisionEvent, Provisioner,
    READY_LINE, RESPONSE_COMMITTED, RESPONSE_ERR, RESPONSE_OK, StoredConfigBlobs,
    decode_stored_config, encode_stored_config,
};

#[derive(Debug)]
pub enum DeviceConfigError {
    Nvs(esp_idf_svc::sys::EspError),
    Invalid(ProvisionError),
    Io(std::io::Error),
}

impl fmt::Display for DeviceConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nvs(error) => write!(formatter, "NVS error: {error}"),
            Self::Invalid(error) => write!(formatter, "{error}"),
            Self::Io(error) => write!(formatter, "serial I/O error: {error}"),
        }
    }
}

impl std::error::Error for DeviceConfigError {}

impl From<std::io::Error> for DeviceConfigError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ProvisionError> for DeviceConfigError {
    fn from(error: ProvisionError) -> Self {
        Self::Invalid(error)
    }
}

fn open_nvs(partition: &EspDefaultNvsPartition) -> Result<EspDefaultNvs, DeviceConfigError> {
    EspNvs::new(partition.clone(), NVS_NAMESPACE, true).map_err(DeviceConfigError::Nvs)
}

fn read_blob(
    nvs: &EspDefaultNvs,
    key: &str,
    max: usize,
    too_large: ProvisionError,
) -> Result<Option<Vec<u8>>, DeviceConfigError> {
    let Some(len) = nvs.blob_len(key).map_err(DeviceConfigError::Nvs)? else {
        return Ok(None);
    };
    if len > max {
        return Err(DeviceConfigError::Invalid(too_large));
    }
    let mut buffer = vec![0u8; len];
    let blob = nvs
        .get_blob(key, &mut buffer)
        .map_err(DeviceConfigError::Nvs)?;
    Ok(blob.map(|bytes| bytes.to_vec()))
}

/// Loads and validates the stored configuration, or returns `Ok(None)` when
/// no complete configuration has been provisioned.
pub fn load_device_config(
    partition: &EspDefaultNvsPartition,
) -> Result<Option<DeviceConfig>, DeviceConfigError> {
    let nvs = open_nvs(partition)?;
    let ready = read_blob(&nvs, NVS_KEY_READY, 1, ProvisionError::InvalidStoredConfig)?;
    if ready.is_none() {
        return Ok(None);
    }
    let ssid = read_blob(
        &nvs,
        NVS_KEY_SSID,
        MAX_SSID_BYTES + 1,
        ProvisionError::SsidTooLong,
    )?;
    let password = read_blob(
        &nvs,
        NVS_KEY_PASSWORD,
        MAX_PASSWORD_BYTES + 1,
        ProvisionError::PasswordTooLong,
    )?;
    let relay = read_blob(&nvs, NVS_KEY_RELAY, 64, ProvisionError::InvalidRelayAddress)?;
    let cert_der = read_blob(
        &nvs,
        NVS_KEY_CERT,
        MAX_CERT_DER_BYTES,
        ProvisionError::CertificateTooLarge,
    )?;
    let version = read_blob(
        &nvs,
        NVS_KEY_VERSION,
        1,
        ProvisionError::InvalidStoredConfig,
    )?;
    let delivery_mode = read_blob(
        &nvs,
        NVS_KEY_DELIVERY_MODE,
        8,
        ProvisionError::InvalidStoredConfig,
    )?;
    let audio_only = read_blob(
        &nvs,
        NVS_KEY_AUDIO_ONLY,
        1,
        ProvisionError::InvalidStoredConfig,
    )?;
    let video_filter = read_blob(
        &nvs,
        NVS_KEY_VIDEO_FILTER,
        9,
        ProvisionError::InvalidStoredConfig,
    )?;
    let video_start_group = read_blob(
        &nvs,
        NVS_KEY_VIDEO_START_GROUP,
        20,
        ProvisionError::InvalidStoredConfig,
    )?;
    let video_start_object = read_blob(
        &nvs,
        NVS_KEY_VIDEO_START_OBJECT,
        20,
        ProvisionError::InvalidStoredConfig,
    )?;
    let video_end_group = read_blob(
        &nvs,
        NVS_KEY_VIDEO_END_GROUP,
        20,
        ProvisionError::InvalidStoredConfig,
    )?;
    let video_end_object = read_blob(
        &nvs,
        NVS_KEY_VIDEO_END_OBJECT,
        20,
        ProvisionError::InvalidStoredConfig,
    )?;
    let auth_token = read_blob(
        &nvs,
        NVS_KEY_AUTH_TOKEN,
        MAX_AUTH_TOKEN_BYTES,
        ProvisionError::InvalidAuthToken,
    )?;
    decode_stored_config(StoredConfigBlobs {
        ready: ready.as_deref(),
        version: version.as_deref(),
        ssid: ssid.as_deref(),
        password: password.as_deref(),
        relay: relay.as_deref(),
        cert: cert_der.as_deref(),
        delivery_mode: delivery_mode.as_deref(),
        audio_only: audio_only.as_deref(),
        video_filter: video_filter.as_deref(),
        video_start_group: video_start_group.as_deref(),
        video_start_object: video_start_object.as_deref(),
        video_end_group: video_end_group.as_deref(),
        video_end_object: video_end_object.as_deref(),
        auth_token: auth_token.as_deref(),
    })
    .map_err(DeviceConfigError::Invalid)
}

/// Validates and writes all schema v3 configuration keys, with `ready`
/// written last.
pub fn save_device_config(
    partition: &EspDefaultNvsPartition,
    config: &DeviceConfig,
) -> Result<(), DeviceConfigError> {
    let encoded = encode_stored_config(config)?;
    let nvs = open_nvs(partition)?;
    nvs.remove(NVS_KEY_READY).map_err(DeviceConfigError::Nvs)?;
    for (key, value) in encoded.blobs() {
        nvs.set_blob(key, value).map_err(DeviceConfigError::Nvs)?;
    }
    nvs.set_blob(NVS_KEY_READY, &[1])
        .map_err(DeviceConfigError::Nvs)?;
    Ok(())
}

enum LineRead {
    Text(String),
    TooLong,
    InvalidUtf8,
}

fn read_line_bounded_from<R: Read>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<LineRead> {
    let mut bytes = Vec::with_capacity(128);
    let mut too_long = false;
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => {
                // Keep waiting for a provisioning host; USB/UART may not be
                // connected yet when the device boots.
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(_) => match byte[0] {
                b'\n' => {
                    if too_long {
                        return Ok(LineRead::TooLong);
                    }
                    return Ok(match String::from_utf8(bytes) {
                        Ok(text) => LineRead::Text(text),
                        Err(_) => LineRead::InvalidUtf8,
                    });
                }
                b'\r' => {}
                value => {
                    if too_long {
                        continue;
                    }
                    if bytes.len() >= max_bytes {
                        bytes.clear();
                        too_long = true;
                    } else {
                        bytes.push(value);
                    }
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error),
        }
    }
}

fn write_line_to<W: Write>(writer: &mut W, text: &str) -> std::io::Result<()> {
    writer.write_all(text.as_bytes())?;
    writer.write_all(b"\r\n")?;
    writer.flush()
}

/// Runs the serial provisioning loop until a valid `commit` is saved to NVS.
///
/// The caller must configure blocking console stdio (for example
/// `BlockingStdIo::uart` on Basic or `BlockingStdIo::usb_serial` on Tab5)
/// around this call and drop that guard afterwards so normal logging resumes.
pub fn provision_device_with_io<R: Read, W: Write>(
    partition: &EspDefaultNvsPartition,
    reader: &mut R,
    writer: &mut W,
) -> Result<DeviceConfig, DeviceConfigError> {
    write_line_to(writer, READY_LINE)?;
    write_line_to(writer, "MOQUMOQU_PROVISION type `help` for commands")?;
    let mut provisioner = Provisioner::new();
    loop {
        match read_line_bounded_from(reader, MAX_LINE_BYTES)? {
            LineRead::TooLong => {
                write_line_to(writer, &format!("{RESPONSE_ERR} line too long"))?;
            }
            LineRead::InvalidUtf8 => {
                write_line_to(writer, &format!("{RESPONSE_ERR} invalid UTF-8 input"))?;
            }
            LineRead::Text(line) => match provisioner.handle_line(&line) {
                Ok(None) => {}
                Ok(Some(ProvisionEvent::Reply(detail))) => {
                    write_line_to(writer, &format!("{RESPONSE_OK} {detail}"))?;
                }
                Ok(Some(ProvisionEvent::Committed(config))) => {
                    match save_device_config(partition, &config) {
                        Ok(()) => {
                            write_line_to(writer, RESPONSE_COMMITTED)?;
                            // Let the USB/UART TX buffer drain before the
                            // caller drops the blocking console guard.
                            std::thread::sleep(Duration::from_millis(250));
                            return Ok(config);
                        }
                        Err(error) => {
                            write_line_to(writer, &format!("{RESPONSE_ERR} save failed: {error}"))?;
                        }
                    }
                }
                Err(error) => {
                    write_line_to(writer, &format!("{RESPONSE_ERR} {error}"))?;
                }
            },
        }
    }
}

pub fn provision_device(
    partition: &EspDefaultNvsPartition,
) -> Result<DeviceConfig, DeviceConfigError> {
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    provision_device_with_io(partition, &mut stdin, &mut stdout)
}

/// Loads the NVS configuration or runs provisioning over the supplied I/O.
/// Used by the Arduino Tab5 library, whose USB Serial/JTAG console is owned
/// by the Arduino core rather than the ESP-IDF VFS console driver.
pub fn load_or_provision_with_io<R: Read, W: Write>(
    partition: &EspDefaultNvsPartition,
    reader: &mut R,
    writer: &mut W,
) -> Result<DeviceConfig, DeviceConfigError> {
    match load_device_config(partition) {
        Ok(Some(config)) => Ok(config),
        Ok(None) => {
            log::warn!("no device config in NVS; entering serial provisioning");
            provision_device_with_io(partition, reader, writer)
        }
        Err(DeviceConfigError::Invalid(error)) => {
            log::warn!("stored device config is invalid ({error}); entering serial provisioning");
            provision_device_with_io(partition, reader, writer)
        }
        Err(error) => Err(error),
    }
}

/// Loads the NVS configuration, or enters serial provisioning if missing or
/// invalid; `enable_console` must install a blocking console driver and return
/// its guard, which is dropped before normal firmware logging resumes.
pub fn load_or_provision<G>(
    partition: &EspDefaultNvsPartition,
    enable_console: impl FnOnce() -> G,
) -> Result<DeviceConfig, DeviceConfigError> {
    match load_device_config(partition) {
        Ok(Some(config)) => {
            log::info!(
                "loaded device config from NVS: relay {} ({} DER bytes), delivery_mode {}, audio_only {}, video_filter {}, auth_token {}",
                config.relay_addr,
                config.relay_cert_der.len(),
                config.options.delivery_mode,
                config.options.audio_only,
                config.options.video_filter.describe(),
                if config.auth_token.is_empty() { "unset" } else { "set" }
            );
            Ok(config)
        }
        Ok(None) => {
            log::warn!("no device config in NVS; entering serial provisioning");
            let _console = enable_console();
            provision_device(partition)
        }
        Err(DeviceConfigError::Invalid(error)) => {
            log::warn!("stored device config is invalid ({error}); entering serial provisioning");
            let _console = enable_console();
            provision_device(partition)
        }
        Err(error) => Err(error),
    }
}
