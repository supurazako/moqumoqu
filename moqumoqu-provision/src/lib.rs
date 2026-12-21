//! Runtime device configuration and serial provisioning protocol.
//!
//! Firmware stores Wi-Fi credentials, relay address and pinned relay
//! certificate in NVS instead of compiling them in. On a fresh or invalid
//! configuration, the device waits on its serial console and speaks the
//! line-oriented protocol implemented by [`Provisioner`]; a host tool sends
//! values, reads `MOQUMOQU_OK` / `MOQUMOQU_ERR` responses, and finishes with
//! `commit` / `MOQUMOQU_COMMITTED`.
//!
//! This crate is dependency-free and host-testable. The ESP-IDF layer in
//! `moqumoqu-esp` owns NVS and console I/O.

use std::{fmt, net::SocketAddr};

pub const NVS_NAMESPACE: &str = "moqumoqu";
pub const NVS_KEY_SSID: &str = "ssid";
pub const NVS_KEY_PASSWORD: &str = "password";
pub const NVS_KEY_RELAY: &str = "relay";
pub const NVS_KEY_CERT: &str = "cert";
/// NVS keys are limited to 15 bytes by ESP-IDF; schema v2 uses short names.
pub const NVS_KEY_VERSION: &str = "cfg_version";
pub const NVS_KEY_DELIVERY_MODE: &str = "delivery";
pub const NVS_KEY_AUDIO_ONLY: &str = "audio_only";
pub const NVS_KEY_VIDEO_FILTER: &str = "vid_filter";
pub const NVS_KEY_VIDEO_START_GROUP: &str = "vid_start_grp";
pub const NVS_KEY_VIDEO_START_OBJECT: &str = "vid_start_obj";
pub const NVS_KEY_VIDEO_END_GROUP: &str = "vid_end_grp";
pub const NVS_KEY_VIDEO_END_OBJECT: &str = "vid_end_obj";
/// Optional relay bearer token; empty means no application-layer token.
pub const NVS_KEY_AUTH_TOKEN: &str = "auth_token";
/// Written last so a partial NVS write is never loaded as a valid config.
pub const NVS_KEY_READY: &str = "ready";

/// Stored schema version. v1 had no version/options; v2 added runtime
/// options; v3 adds the optional relay auth token.
pub const CONFIG_SCHEMA_VERSION: u8 = 3;
pub const MAX_SSID_BYTES: usize = 32;
pub const MAX_PASSWORD_BYTES: usize = 64;
pub const MAX_CERT_DER_BYTES: usize = 4096;
pub const MIN_AUTH_TOKEN_BYTES: usize = 16;
pub const MAX_AUTH_TOKEN_BYTES: usize = 256;
/// Maximum accepted provisioning input line, including `set cert <hex>`.
pub const MAX_LINE_BYTES: usize = MAX_CERT_DER_BYTES * 2 + 32;

pub const READY_LINE: &str = "MOQUMOQU_PROVISION_READY";
pub const RESPONSE_OK: &str = "MOQUMOQU_OK";
pub const RESPONSE_ERR: &str = "MOQUMOQU_ERR";
pub const RESPONSE_COMMITTED: &str = "MOQUMOQU_COMMITTED";

/// How the video client receives video and bench objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliveryMode {
    #[default]
    Subgroup,
    Datagram,
}

impl DeliveryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subgroup => "subgroup",
            Self::Datagram => "datagram",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ProvisionError> {
        match value {
            "subgroup" => Ok(Self::Subgroup),
            "datagram" => Ok(Self::Datagram),
            _ => Err(ProvisionError::InvalidDeliveryMode),
        }
    }
}

impl fmt::Display for DeliveryMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Video subscription location filter, stored as runtime configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoFilter {
    #[default]
    NextObject,
    None,
    RelativeStart {
        start_group: u64,
    },
    AbsoluteStart {
        group: u64,
        object: u64,
    },
    AbsoluteStartGroupEnd {
        start_group: u64,
        start_object: u64,
        end_group: u64,
    },
    AbsoluteRange {
        start_group: u64,
        start_object: u64,
        end_group: u64,
        end_object: u64,
    },
}

impl VideoFilter {
    pub fn validate(self) -> Result<(), ProvisionError> {
        match self {
            Self::AbsoluteStartGroupEnd {
                start_group,
                end_group,
                ..
            } if end_group < start_group => Err(ProvisionError::InvalidFilterRange),
            Self::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            } => {
                if end_group < start_group
                    || (end_group == start_group && end_object < start_object)
                {
                    return Err(ProvisionError::InvalidFilterRange);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::NextObject => "next".to_string(),
            Self::None => "none".to_string(),
            Self::RelativeStart { start_group } => format!("relative({start_group})"),
            Self::AbsoluteStart { group, object } => format!("absolute({group},{object})"),
            Self::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group,
            } => format!("group-end({start_group},{start_object},{end_group})"),
            Self::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            } => format!("range({start_group},{start_object},{end_group},{end_object})"),
        }
    }

    fn describe_kind(self) -> &'static str {
        match self {
            Self::NextObject => "next",
            Self::None => "none",
            Self::RelativeStart { .. } => "relative",
            Self::AbsoluteStart { .. } => "absolute",
            Self::AbsoluteStartGroupEnd { .. } => "group-end",
            Self::AbsoluteRange { .. } => "range",
        }
    }

    fn stored_fields(self) -> (u64, u64, u64, u64) {
        match self {
            Self::NextObject | Self::None => (0, 0, 0, 0),
            Self::RelativeStart { start_group } => (start_group, 0, 0, 0),
            Self::AbsoluteStart { group, object } => (group, object, 0, 0),
            Self::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group,
            } => (start_group, start_object, end_group, 0),
            Self::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            } => (start_group, start_object, end_group, end_object),
        }
    }

    fn from_stored_fields(
        kind: &str,
        start_group: u64,
        start_object: u64,
        end_group: u64,
        end_object: u64,
    ) -> Result<Self, ProvisionError> {
        let filter = match kind {
            "next" => Self::NextObject,
            "none" => Self::None,
            "relative" => Self::RelativeStart { start_group },
            "absolute" => Self::AbsoluteStart {
                group: start_group,
                object: start_object,
            },
            "group-end" => Self::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group,
            },
            "range" => Self::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            },
            _ => return Err(ProvisionError::InvalidVideoFilter),
        };
        filter.validate()?;
        Ok(filter)
    }

    fn parse_parts(kind: &str, args: &[&str]) -> Result<Self, ProvisionError> {
        let mut values = [0u64; 4];
        let expected = match kind {
            "next" | "none" => 0,
            "relative" => 1,
            "absolute" => 2,
            "group-end" => 3,
            "range" => 4,
            _ => return Err(ProvisionError::InvalidVideoFilter),
        };
        if args.len() != expected {
            return Err(ProvisionError::InvalidVideoFilter);
        }
        for (slot, text) in values.iter_mut().zip(args) {
            if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(ProvisionError::InvalidVideoFilter);
            }
            *slot = text
                .parse()
                .map_err(|_| ProvisionError::InvalidVideoFilter)?;
        }
        Self::from_stored_fields(kind, values[0], values[1], values[2], values[3])
    }
}

/// Runtime behavior stored with the device configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuntimeOptions {
    pub delivery_mode: DeliveryMode,
    pub audio_only: bool,
    pub video_filter: VideoFilter,
}

impl RuntimeOptions {
    pub fn validate(&self) -> Result<(), ProvisionError> {
        self.video_filter.validate()
    }
}

/// Device configuration loaded from NVS or staged through provisioning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceConfig {
    pub wifi_ssid: String,
    pub wifi_password: String,
    pub relay_addr: SocketAddr,
    pub relay_cert_der: Vec<u8>,
    pub options: RuntimeOptions,
    pub auth_token: String,
}

impl DeviceConfig {
    pub fn new(
        wifi_ssid: impl Into<String>,
        wifi_password: impl Into<String>,
        relay_addr: SocketAddr,
        relay_cert_der: impl Into<Vec<u8>>,
    ) -> Result<Self, ProvisionError> {
        Self::with_options(
            wifi_ssid,
            wifi_password,
            relay_addr,
            relay_cert_der,
            RuntimeOptions::default(),
        )
    }

    pub fn with_options(
        wifi_ssid: impl Into<String>,
        wifi_password: impl Into<String>,
        relay_addr: SocketAddr,
        relay_cert_der: impl Into<Vec<u8>>,
        options: RuntimeOptions,
    ) -> Result<Self, ProvisionError> {
        Self::with_options_and_auth_token(
            wifi_ssid,
            wifi_password,
            relay_addr,
            relay_cert_der,
            options,
            "",
        )
    }

    pub fn with_options_and_auth_token(
        wifi_ssid: impl Into<String>,
        wifi_password: impl Into<String>,
        relay_addr: SocketAddr,
        relay_cert_der: impl Into<Vec<u8>>,
        options: RuntimeOptions,
        auth_token: impl Into<String>,
    ) -> Result<Self, ProvisionError> {
        let config = Self {
            wifi_ssid: wifi_ssid.into(),
            wifi_password: wifi_password.into(),
            relay_addr,
            relay_cert_der: relay_cert_der.into(),
            options,
            auth_token: auth_token.into(),
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ProvisionError> {
        validate_ssid(&self.wifi_ssid)?;
        validate_password(&self.wifi_password)?;
        if self.relay_addr.port() == 0 {
            return Err(ProvisionError::InvalidRelayAddress);
        }
        validate_certificate_der(&self.relay_cert_der)?;
        self.options.validate()?;
        validate_auth_token(&self.auth_token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionError {
    EmptySsid,
    SsidTooLong,
    PasswordTooLong,
    ControlCharacter,
    InvalidRelayAddress,
    EmptyCertificate,
    CertificateTooLarge,
    InvalidCertificateDer,
    InvalidText,
    InvalidHex,
    InvalidDeliveryMode,
    InvalidAudioOnly,
    InvalidVideoFilter,
    InvalidFilterRange,
    InvalidAuthToken,
    MissingField(&'static str),
    UnknownCommand,
    InvalidStoredConfig,
}

impl ProvisionError {
    fn field_name(field: &'static str) -> &'static str {
        field
    }

    fn missing(field: &'static str) -> Self {
        Self::MissingField(Self::field_name(field))
    }
}

impl fmt::Display for ProvisionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySsid => formatter.write_str("ssid must not be empty"),
            Self::SsidTooLong => write!(formatter, "ssid exceeds {MAX_SSID_BYTES} bytes"),
            Self::PasswordTooLong => {
                write!(formatter, "password exceeds {MAX_PASSWORD_BYTES} bytes")
            }
            Self::ControlCharacter => formatter.write_str("control characters are not allowed"),
            Self::InvalidRelayAddress => {
                formatter.write_str("relay must be an ip:port socket address")
            }
            Self::EmptyCertificate => formatter.write_str("certificate must not be empty"),
            Self::CertificateTooLarge => {
                write!(
                    formatter,
                    "certificate exceeds {MAX_CERT_DER_BYTES} DER bytes"
                )
            }
            Self::InvalidCertificateDer => {
                formatter.write_str("certificate is not a single DER certificate sequence")
            }
            Self::InvalidText => formatter.write_str("value is not valid UTF-8 text"),
            Self::InvalidHex => formatter.write_str("certificate hex is malformed"),
            Self::InvalidDeliveryMode => {
                formatter.write_str("delivery_mode must be subgroup or datagram")
            }
            Self::InvalidAudioOnly => formatter.write_str("audio_only must be 0 or 1"),
            Self::InvalidVideoFilter => formatter.write_str(
                "video_filter must be next, none, relative SG, absolute SG SO, group-end SG SO EG or range SG SO EG EO",
            ),
            Self::InvalidFilterRange => {
                formatter.write_str("video filter end range is before start")
            }
            Self::InvalidAuthToken => {
                write!(
                    formatter,
                    "auth_token must be empty or {MIN_AUTH_TOKEN_BYTES}-{MAX_AUTH_TOKEN_BYTES} visible non-whitespace ASCII characters"
                )
            }
            Self::MissingField(field) => write!(formatter, "missing required field: {field}"),
            Self::UnknownCommand => formatter.write_str("unknown command (try: help)"),
            Self::InvalidStoredConfig => {
                formatter.write_str("stored device configuration is invalid")
            }
        }
    }
}

impl std::error::Error for ProvisionError {}

fn validate_text(value: &str, max_bytes: usize) -> Result<(), ProvisionError> {
    if value.len() > max_bytes {
        return Err(ProvisionError::InvalidText);
    }
    if value.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(ProvisionError::ControlCharacter);
    }
    Ok(())
}

pub fn validate_ssid(ssid: &str) -> Result<(), ProvisionError> {
    if ssid.is_empty() {
        return Err(ProvisionError::EmptySsid);
    }
    if ssid.len() > MAX_SSID_BYTES {
        return Err(ProvisionError::SsidTooLong);
    }
    validate_text(ssid, MAX_SSID_BYTES)
}

pub fn validate_password(password: &str) -> Result<(), ProvisionError> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(ProvisionError::PasswordTooLong);
    }
    validate_text(password, MAX_PASSWORD_BYTES)
}

/// An empty token disables application-layer relay authorization. Non-empty
/// tokens are 16-256 visible, non-whitespace ASCII so they fit the
/// provisioning line protocol and relay policy files without quoting.
pub fn validate_auth_token(token: &str) -> Result<(), ProvisionError> {
    if !token.is_empty()
        && (token.len() < MIN_AUTH_TOKEN_BYTES || token.len() > MAX_AUTH_TOKEN_BYTES)
    {
        return Err(ProvisionError::InvalidAuthToken);
    }
    if !token
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && !byte.is_ascii_whitespace())
    {
        return Err(ProvisionError::InvalidAuthToken);
    }
    Ok(())
}

fn der_length(der: &[u8]) -> Option<usize> {
    let first = *der.get(1)?;
    if first < 0x80 {
        return Some(2 + first as usize);
    }
    let count = (first & 0x7f) as usize;
    if count == 0 || count > 4 || der.len() < 2 + count {
        return None;
    }
    let mut length = 0usize;
    for byte in &der[2..2 + count] {
        length = length.checked_mul(256)?.checked_add(usize::from(*byte))?;
    }
    if length < 0x80 {
        return None;
    }
    2usize.checked_add(count)?.checked_add(length)
}

pub fn validate_certificate_der(der: &[u8]) -> Result<(), ProvisionError> {
    if der.is_empty() {
        return Err(ProvisionError::EmptyCertificate);
    }
    if der.len() > MAX_CERT_DER_BYTES {
        return Err(ProvisionError::CertificateTooLarge);
    }
    if der[0] != 0x30 || der_length(der) != Some(der.len()) {
        return Err(ProvisionError::InvalidCertificateDer);
    }
    Ok(())
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Decodes uppercase or lowercase hexadecimal DER bytes.
pub fn decode_hex(input: &str) -> Result<Vec<u8>, ProvisionError> {
    let bytes = input.as_bytes();
    if bytes.len() % 2 != 0 || bytes.len() / 2 > MAX_CERT_DER_BYTES {
        return Err(ProvisionError::InvalidHex);
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let high = hex_nibble(pair[0]).ok_or(ProvisionError::InvalidHex)?;
        let low = hex_nibble(pair[1]).ok_or(ProvisionError::InvalidHex)?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

/// Encodes bytes as lowercase hexadecimal.
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Encodes a string for NVS storage as a raw UTF-8 blob. Empty strings use a
/// single NUL sentinel so NVS never receives a zero-length blob; validated
/// text rejects NUL itself, so the sentinel is unambiguous.
pub fn encode_text_blob(value: &str) -> Vec<u8> {
    if value.is_empty() {
        vec![0]
    } else {
        value.as_bytes().to_vec()
    }
}

/// Decodes a text blob written by [`encode_text_blob`] and checks its length
/// and control-character rules.
pub fn decode_text_blob(bytes: &[u8], max_bytes: usize) -> Result<String, ProvisionError> {
    if bytes == [0] {
        return Ok(String::new());
    }
    if bytes.len() > max_bytes {
        return Err(ProvisionError::InvalidText);
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| ProvisionError::InvalidText)
}

/// NVS blobs read for one stored configuration. Schema v1 devices have
/// `version`/option fields as `None`; schema v2 devices have all of them.
#[derive(Debug, Clone, Copy, Default)]
pub struct StoredConfigBlobs<'a> {
    pub ready: Option<&'a [u8]>,
    pub version: Option<&'a [u8]>,
    pub ssid: Option<&'a [u8]>,
    pub password: Option<&'a [u8]>,
    pub relay: Option<&'a [u8]>,
    pub cert: Option<&'a [u8]>,
    pub delivery_mode: Option<&'a [u8]>,
    pub audio_only: Option<&'a [u8]>,
    pub video_filter: Option<&'a [u8]>,
    pub video_start_group: Option<&'a [u8]>,
    pub video_start_object: Option<&'a [u8]>,
    pub video_end_group: Option<&'a [u8]>,
    pub video_end_object: Option<&'a [u8]>,
    pub auth_token: Option<&'a [u8]>,
}

/// Encoded NVS blobs for a schema v3 configuration. The caller writes
/// [`blobs`](Self::blobs) in order and writes `ready` last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedStoredConfig {
    pub version: Vec<u8>,
    pub ssid: Vec<u8>,
    pub password: Vec<u8>,
    pub relay: Vec<u8>,
    pub cert: Vec<u8>,
    pub delivery_mode: Vec<u8>,
    pub audio_only: Vec<u8>,
    pub video_filter: Vec<u8>,
    pub video_start_group: Vec<u8>,
    pub video_start_object: Vec<u8>,
    pub video_end_group: Vec<u8>,
    pub video_end_object: Vec<u8>,
    pub auth_token: Vec<u8>,
}

impl EncodedStoredConfig {
    pub fn blobs(&self) -> [(&'static str, &[u8]); 13] {
        [
            (NVS_KEY_VERSION, &self.version),
            (NVS_KEY_SSID, &self.ssid),
            (NVS_KEY_PASSWORD, &self.password),
            (NVS_KEY_RELAY, &self.relay),
            (NVS_KEY_CERT, &self.cert),
            (NVS_KEY_DELIVERY_MODE, &self.delivery_mode),
            (NVS_KEY_AUDIO_ONLY, &self.audio_only),
            (NVS_KEY_VIDEO_FILTER, &self.video_filter),
            (NVS_KEY_VIDEO_START_GROUP, &self.video_start_group),
            (NVS_KEY_VIDEO_START_OBJECT, &self.video_start_object),
            (NVS_KEY_VIDEO_END_GROUP, &self.video_end_group),
            (NVS_KEY_VIDEO_END_OBJECT, &self.video_end_object),
            (NVS_KEY_AUTH_TOKEN, &self.auth_token),
        ]
    }
}

/// Validates and encodes a configuration for schema v3 NVS storage.
pub fn encode_stored_config(config: &DeviceConfig) -> Result<EncodedStoredConfig, ProvisionError> {
    config.validate()?;
    let (start_group, start_object, end_group, end_object) =
        config.options.video_filter.stored_fields();
    Ok(EncodedStoredConfig {
        version: vec![CONFIG_SCHEMA_VERSION],
        ssid: encode_text_blob(&config.wifi_ssid),
        password: encode_text_blob(&config.wifi_password),
        relay: config.relay_addr.to_string().into_bytes(),
        cert: config.relay_cert_der.clone(),
        delivery_mode: encode_text_blob(config.options.delivery_mode.as_str()),
        audio_only: encode_text_blob(if config.options.audio_only { "1" } else { "0" }),
        video_filter: encode_text_blob(config.options.video_filter.describe_kind()),
        video_start_group: encode_text_blob(&start_group.to_string()),
        video_start_object: encode_text_blob(&start_object.to_string()),
        video_end_group: encode_text_blob(&end_group.to_string()),
        video_end_object: encode_text_blob(&end_object.to_string()),
        auth_token: encode_text_blob(&config.auth_token),
    })
}

fn parse_stored_u64(blob: &[u8]) -> Result<u64, ProvisionError> {
    let text = decode_text_blob(blob, 20).map_err(|_| ProvisionError::InvalidVideoFilter)?;
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ProvisionError::InvalidVideoFilter);
    }
    text.parse().map_err(|_| ProvisionError::InvalidVideoFilter)
}

fn decode_runtime_options(blobs: &StoredConfigBlobs<'_>) -> Result<RuntimeOptions, ProvisionError> {
    let (
        Some(delivery),
        Some(audio),
        Some(filter),
        Some(start_group),
        Some(start_object),
        Some(end_group),
        Some(end_object),
    ) = (
        blobs.delivery_mode,
        blobs.audio_only,
        blobs.video_filter,
        blobs.video_start_group,
        blobs.video_start_object,
        blobs.video_end_group,
        blobs.video_end_object,
    )
    else {
        return Err(ProvisionError::InvalidStoredConfig);
    };
    let delivery_mode = DeliveryMode::parse(&decode_text_blob(delivery, 8)?)?;
    let audio_only = match decode_text_blob(audio, 1)?.as_str() {
        "0" => false,
        "1" => true,
        _ => return Err(ProvisionError::InvalidAudioOnly),
    };
    let filter_kind = decode_text_blob(filter, 9)?;
    let video_filter = VideoFilter::from_stored_fields(
        &filter_kind,
        parse_stored_u64(start_group)?,
        parse_stored_u64(start_object)?,
        parse_stored_u64(end_group)?,
        parse_stored_u64(end_object)?,
    )?;
    Ok(RuntimeOptions {
        delivery_mode,
        audio_only,
        video_filter,
    })
}

/// Rebuilds and validates a configuration from NVS blob fields.
///
/// `ready` is the commit marker written last. Missing marker or any missing
/// field returns `Ok(None)` (incomplete provisioning); an invalid marker or
/// field returns an error. Schema v1 configurations (no `version`/option
/// blobs) migrate to default runtime options and no auth token. Schema v2
/// adds required runtime option blobs and migrates with no auth token.
/// Schema v3 requires all option blobs and an `auth_token` blob (possibly the
/// empty sentinel) once `ready` is present. This mirrors the NVS layer
/// without depending on ESP-IDF, so partial/corrupt handling is host-testable.
pub fn decode_stored_config(
    blobs: StoredConfigBlobs<'_>,
) -> Result<Option<DeviceConfig>, ProvisionError> {
    let StoredConfigBlobs {
        ready,
        version,
        ssid,
        password,
        relay,
        cert,
        auth_token,
        ..
    } = blobs;
    let Some(ready) = ready else {
        return Ok(None);
    };
    if ready != [1] {
        return Err(ProvisionError::InvalidStoredConfig);
    }
    let schema = match version {
        None | Some([1]) => 1,
        Some([2]) => 2,
        Some([3]) => CONFIG_SCHEMA_VERSION,
        Some(_) => return Err(ProvisionError::InvalidStoredConfig),
    };
    let (Some(ssid), Some(password), Some(relay), Some(cert)) = (ssid, password, relay, cert)
    else {
        return Ok(None);
    };
    if ssid.len() > MAX_SSID_BYTES {
        return Err(ProvisionError::SsidTooLong);
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(ProvisionError::PasswordTooLong);
    }
    if relay.len() > 64 {
        return Err(ProvisionError::InvalidRelayAddress);
    }
    if cert.len() > MAX_CERT_DER_BYTES {
        return Err(ProvisionError::CertificateTooLarge);
    }
    let ssid = decode_text_blob(ssid, MAX_SSID_BYTES)?;
    let password = decode_text_blob(password, MAX_PASSWORD_BYTES)?;
    let relay_text = decode_text_blob(relay, 64)?;
    let relay_addr: SocketAddr = relay_text
        .parse()
        .map_err(|_| ProvisionError::InvalidRelayAddress)?;
    let options = if schema == 1 {
        RuntimeOptions::default()
    } else {
        decode_runtime_options(&blobs)?
    };
    let auth_token = if schema < 3 {
        String::new()
    } else {
        let Some(blob) = auth_token else {
            return Err(ProvisionError::InvalidStoredConfig);
        };
        let token = decode_text_blob(blob, MAX_AUTH_TOKEN_BYTES)
            .map_err(|_| ProvisionError::InvalidAuthToken)?;
        validate_auth_token(&token)?;
        token
    };
    let config = DeviceConfig::with_options_and_auth_token(
        ssid,
        password,
        relay_addr,
        cert.to_vec(),
        options,
        auth_token,
    )?;
    Ok(Some(config))
}

/// Result of applying one provisioning line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionEvent {
    Reply(String),
    Committed(DeviceConfig),
}

/// Staged provisioning state.
#[derive(Debug, Default)]
pub struct Provisioner {
    ssid: Option<String>,
    password: Option<String>,
    relay: Option<SocketAddr>,
    cert_der: Option<Vec<u8>>,
    delivery_mode: Option<DeliveryMode>,
    audio_only: Option<bool>,
    video_filter: Option<VideoFilter>,
    auth_token: Option<String>,
}

impl Provisioner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn handle_line(&mut self, line: &str) -> Result<Option<ProvisionEvent>, ProvisionError> {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            return Ok(None);
        }
        if line == "status" {
            return Ok(Some(ProvisionEvent::Reply(self.status())));
        }
        if line == "help" {
            return Ok(Some(ProvisionEvent::Reply(
                "commands: status, set ssid <ssid>, set password <password>, set relay <ip:port>, set cert <hex DER>, set delivery_mode <subgroup|datagram>, set audio_only <0|1>, set video_filter <next|none|relative SG|absolute SG SO|group-end SG SO EG|range SG SO EG EO>, set auth_token <token> (empty clears), commit, clear"
                    .to_string(),
            )));
        }
        if line == "clear" {
            *self = Self::default();
            return Ok(Some(ProvisionEvent::Reply("cleared".to_string())));
        }
        if line == "commit" {
            return self
                .commit()
                .map(|config| Some(ProvisionEvent::Committed(config)));
        }
        if let Some(value) = command_value(line, "set ssid") {
            validate_ssid(value)?;
            self.ssid = Some(value.to_string());
            return Ok(Some(ProvisionEvent::Reply(format!(
                "ssid set ({} bytes)",
                value.len()
            ))));
        }
        if let Some(value) = command_value(line, "set password") {
            validate_password(value)?;
            self.password = Some(value.to_string());
            return Ok(Some(ProvisionEvent::Reply(format!(
                "password set ({} bytes)",
                value.len()
            ))));
        }
        if let Some(value) = command_value(line, "set relay") {
            let address: SocketAddr = value
                .parse()
                .map_err(|_| ProvisionError::InvalidRelayAddress)?;
            if address.port() == 0 {
                return Err(ProvisionError::InvalidRelayAddress);
            }
            self.relay = Some(address);
            return Ok(Some(ProvisionEvent::Reply(format!(
                "relay set to {address}"
            ))));
        }
        if let Some(value) = command_value(line, "set cert") {
            let cert_der = decode_hex(value)?;
            validate_certificate_der(&cert_der)?;
            let len = cert_der.len();
            self.cert_der = Some(cert_der);
            return Ok(Some(ProvisionEvent::Reply(format!(
                "cert set ({len} DER bytes)"
            ))));
        }
        if let Some(value) = command_value(line, "set delivery_mode") {
            let mode = DeliveryMode::parse(value.trim())?;
            self.delivery_mode = Some(mode);
            return Ok(Some(ProvisionEvent::Reply(format!(
                "delivery_mode set to {mode}"
            ))));
        }
        if let Some(value) = command_value(line, "set audio_only") {
            let audio_only = match value.trim() {
                "0" => false,
                "1" => true,
                _ => return Err(ProvisionError::InvalidAudioOnly),
            };
            self.audio_only = Some(audio_only);
            return Ok(Some(ProvisionEvent::Reply(format!(
                "audio_only set to {}",
                u8::from(audio_only)
            ))));
        }
        if let Some(value) = command_value(line, "set video_filter") {
            let mut parts = value.split_ascii_whitespace();
            let kind = parts.next().ok_or(ProvisionError::InvalidVideoFilter)?;
            let args: Vec<&str> = parts.collect();
            let filter = VideoFilter::parse_parts(kind, &args)?;
            self.video_filter = Some(filter);
            return Ok(Some(ProvisionEvent::Reply(format!(
                "video_filter set to {}",
                filter.describe()
            ))));
        }
        if let Some(value) = command_value(line, "set auth_token") {
            validate_auth_token(value)?;
            let len = value.len();
            self.auth_token = Some(value.to_string());
            return Ok(Some(ProvisionEvent::Reply(format!(
                "auth_token set ({len} bytes)"
            ))));
        }
        Err(ProvisionError::UnknownCommand)
    }

    fn status(&self) -> String {
        let ssid = if self.ssid.is_some() { "set" } else { "unset" };
        let password = if self.password.is_some() {
            "set"
        } else {
            "unset"
        };
        let relay = self
            .relay
            .map_or_else(|| "unset".to_string(), |address| address.to_string());
        let cert = self
            .cert_der
            .as_ref()
            .map_or_else(|| "unset".to_string(), |der| format!("{} bytes", der.len()));
        let delivery_mode = self
            .delivery_mode
            .map_or_else(|| "unset".to_string(), |mode| mode.to_string());
        let audio_only = match self.audio_only {
            Some(value) => u8::from(value).to_string(),
            None => "unset".to_string(),
        };
        let video_filter = self
            .video_filter
            .map_or_else(|| "unset".to_string(), |filter| filter.describe());
        let auth_token = if self.auth_token.as_deref().is_some_and(|token| !token.is_empty()) {
            "set"
        } else {
            "unset"
        };
        format!(
            "status ssid={ssid} password={password} relay={relay} cert={cert} delivery_mode={delivery_mode} audio_only={audio_only} video_filter={video_filter} auth_token={auth_token}"
        )
    }

    fn commit(&self) -> Result<DeviceConfig, ProvisionError> {
        let ssid = self
            .ssid
            .clone()
            .ok_or_else(|| ProvisionError::missing("ssid"))?;
        let password = self
            .password
            .clone()
            .ok_or_else(|| ProvisionError::missing("password"))?;
        let relay = self.relay.ok_or_else(|| ProvisionError::missing("relay"))?;
        let cert_der = self
            .cert_der
            .clone()
            .ok_or_else(|| ProvisionError::missing("cert"))?;
        let options = RuntimeOptions {
            delivery_mode: self.delivery_mode.unwrap_or_default(),
            audio_only: self.audio_only.unwrap_or_default(),
            video_filter: self.video_filter.unwrap_or_default(),
        };
        DeviceConfig::with_options_and_auth_token(
            ssid,
            password,
            relay,
            cert_der,
            options,
            self.auth_token.clone().unwrap_or_default(),
        )
    }
}

fn command_value<'a>(line: &'a str, command: &str) -> Option<&'a str> {
    if line == command {
        Some("")
    } else {
        line.strip_prefix(command)?.strip_prefix(' ')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_der() -> Vec<u8> {
        // Minimal DER SEQUENCE (0x30 0x00) is structurally valid for testing.
        vec![0x30, 0x00]
    }

    #[test]
    fn serde_like_hex_roundtrip() {
        let bytes = vec![0x00, 0x0f, 0x10, 0xa5, 0xff, 0x30, 0x82];
        let text = encode_hex(&bytes);
        assert_eq!(text, "000f10a5ff3082");
        assert_eq!(decode_hex(&text), Ok(bytes.clone()));
        assert_eq!(decode_hex(&text.to_uppercase()), Ok(bytes));
        assert_eq!(decode_hex("0"), Err(ProvisionError::InvalidHex));
        assert_eq!(decode_hex("zz"), Err(ProvisionError::InvalidHex));
        assert_eq!(
            decode_hex(&"00".repeat(MAX_CERT_DER_BYTES + 1)),
            Err(ProvisionError::InvalidHex)
        );
    }

    #[test]
    fn certificate_der_outer_sequence_is_checked() {
        assert_eq!(
            validate_certificate_der(&[]),
            Err(ProvisionError::EmptyCertificate)
        );
        assert_eq!(validate_certificate_der(&[0x30, 0x01, 0x00]), Ok(()));
        assert_eq!(
            validate_certificate_der(&[0x30, 0x02, 0x00]),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            validate_certificate_der(&[0x31, 0x00]),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            validate_certificate_der(&[0x30, 0x80, 0x00]),
            Err(ProvisionError::InvalidCertificateDer)
        );
        let long = vec![0x30, 0x82, 0x01, 0x00].into_iter().chain(vec![0; 256]);
        assert_eq!(validate_certificate_der(&long.collect::<Vec<_>>()), Ok(()));
        let mut trailing = vec![0x30, 0x03, 0x02, 0x01, 0x00, 0x00];
        assert_eq!(
            validate_certificate_der(&trailing),
            Err(ProvisionError::InvalidCertificateDer)
        );
        trailing.pop();
        assert_eq!(validate_certificate_der(&trailing), Ok(()));
        assert_eq!(
            validate_certificate_der(&vec![0; MAX_CERT_DER_BYTES + 1]),
            Err(ProvisionError::CertificateTooLarge)
        );
    }

    #[test]
    fn config_validation_limits() {
        let relay: SocketAddr = "192.0.2.1:14434".parse().unwrap();
        assert!(DeviceConfig::new("home wifi", "password", relay, valid_der()).is_ok());
        assert_eq!(
            DeviceConfig::new("", "password", relay, valid_der()),
            Err(ProvisionError::EmptySsid)
        );
        assert_eq!(
            DeviceConfig::new("x".repeat(33), "password", relay, valid_der()),
            Err(ProvisionError::SsidTooLong)
        );
        assert_eq!(
            DeviceConfig::new("line\nbreak", "password", relay, valid_der()),
            Err(ProvisionError::ControlCharacter)
        );
        assert_eq!(
            DeviceConfig::new("ssid", "x".repeat(65), relay, valid_der()),
            Err(ProvisionError::PasswordTooLong)
        );
        assert_eq!(
            DeviceConfig::new("ssid", "pass\x00word", relay, valid_der()),
            Err(ProvisionError::ControlCharacter)
        );
        assert_eq!(
            DeviceConfig::new(
                "ssid",
                "password",
                "192.0.2.1:0".parse().unwrap(),
                valid_der()
            ),
            Err(ProvisionError::InvalidRelayAddress)
        );
    }

    #[test]
    fn provisioning_flow_stages_masks_and_commits() {
        let mut provisioner = Provisioner::new();
        assert_eq!(provisioner.handle_line(""), Ok(None));
        assert_eq!(
            provisioner.handle_line("status"),
            Ok(Some(ProvisionEvent::Reply(
                "status ssid=unset password=unset relay=unset cert=unset delivery_mode=unset audio_only=unset video_filter=unset auth_token=unset".into()
            )))
        );
        assert!(matches!(
            provisioner.handle_line("help"),
            Ok(Some(ProvisionEvent::Reply(detail))) if detail.starts_with("commands:")
        ));
        assert_eq!(
            provisioner.handle_line("set ssid home wifi"),
            Ok(Some(ProvisionEvent::Reply("ssid set (9 bytes)".into())))
        );
        assert_eq!(
            provisioner.handle_line("set password secret pass"),
            Ok(Some(ProvisionEvent::Reply(
                "password set (11 bytes)".into()
            )))
        );
        assert_eq!(
            provisioner.handle_line("set relay 192.0.2.1:14434"),
            Ok(Some(ProvisionEvent::Reply(
                "relay set to 192.0.2.1:14434".into()
            )))
        );
        let cert_hex = encode_hex(&valid_der());
        assert_eq!(
            provisioner.handle_line(&format!("set cert {cert_hex}")),
            Ok(Some(ProvisionEvent::Reply("cert set (2 DER bytes)".into())))
        );
        let status = match provisioner.handle_line("status").unwrap().unwrap() {
            ProvisionEvent::Reply(detail) => detail,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            status,
            "status ssid=set password=set relay=192.0.2.1:14434 cert=2 bytes delivery_mode=unset audio_only=unset video_filter=unset auth_token=unset"
        );
        assert!(!status.contains("secret"));
        let config = match provisioner.handle_line("commit").unwrap().unwrap() {
            ProvisionEvent::Committed(config) => config,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(config.wifi_ssid, "home wifi");
        assert_eq!(config.wifi_password, "secret pass");
        assert_eq!(config.relay_addr, "192.0.2.1:14434".parse().unwrap());
        assert_eq!(config.relay_cert_der, valid_der());
        assert_eq!(config.options, RuntimeOptions::default());
        assert_eq!(config.auth_token, "");

        assert_eq!(
            provisioner.handle_line("clear").unwrap(),
            Some(ProvisionEvent::Reply("cleared".into()))
        );
        assert_eq!(
            provisioner.handle_line("commit"),
            Err(ProvisionError::MissingField("ssid"))
        );
    }

    #[test]
    fn provisioning_rejects_bad_commands_and_values() {
        let mut provisioner = Provisioner::new();
        assert_eq!(
            provisioner.handle_line("set sail"),
            Err(ProvisionError::UnknownCommand)
        );
        assert_eq!(
            provisioner.handle_line("set ssid"),
            Err(ProvisionError::EmptySsid)
        );
        assert_eq!(
            provisioner.handle_line("set ssid x"),
            Ok(Some(ProvisionEvent::Reply("ssid set (1 bytes)".into())))
        );
        assert_eq!(
            provisioner.handle_line("set relay not-an-address"),
            Err(ProvisionError::InvalidRelayAddress)
        );
        assert_eq!(
            provisioner.handle_line("set relay 192.0.2.1:0"),
            Err(ProvisionError::InvalidRelayAddress)
        );
        assert_eq!(
            provisioner.handle_line("set cert"),
            Err(ProvisionError::EmptyCertificate)
        );
        assert_eq!(
            provisioner.handle_line("set cert 3000"),
            Ok(Some(ProvisionEvent::Reply("cert set (2 DER bytes)".into())))
        );
        assert_eq!(
            provisioner.handle_line("set cert 3100"),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            provisioner.handle_line("set cert 3"),
            Err(ProvisionError::InvalidHex)
        );
        assert_eq!(
            provisioner.handle_line("set password"),
            Ok(Some(ProvisionEvent::Reply("password set (0 bytes)".into())))
        );
        // A later invalid value must not replace the staged one.
        assert_eq!(
            provisioner.handle_line("set ssid "),
            Err(ProvisionError::EmptySsid)
        );
        assert_eq!(
            provisioner.handle_line("status"),
            Ok(Some(ProvisionEvent::Reply(
                "status ssid=set password=set relay=unset cert=2 bytes delivery_mode=unset audio_only=unset video_filter=unset auth_token=unset".into()
            )))
        );
    }

    #[test]
    fn runtime_option_commands_validate_and_commit() {
        let mut provisioner = Provisioner::new();
        assert_eq!(
            provisioner.handle_line("set delivery_mode carrier"),
            Err(ProvisionError::InvalidDeliveryMode)
        );
        assert_eq!(
            provisioner.handle_line("set delivery_mode datagram"),
            Ok(Some(ProvisionEvent::Reply(
                "delivery_mode set to datagram".into()
            )))
        );
        assert_eq!(
            provisioner.handle_line("set audio_only yes"),
            Err(ProvisionError::InvalidAudioOnly)
        );
        assert_eq!(
            provisioner.handle_line("set audio_only 1"),
            Ok(Some(ProvisionEvent::Reply("audio_only set to 1".into())))
        );
        assert_eq!(
            provisioner.handle_line("set audio_only 0"),
            Ok(Some(ProvisionEvent::Reply("audio_only set to 0".into())))
        );
        assert_eq!(
            provisioner.handle_line("set video_filter sideways"),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter range 0 0 1"),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter range 0 x 1 0"),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter range 5 0 4 0"),
            Err(ProvisionError::InvalidFilterRange)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter range 5 5 5 4"),
            Err(ProvisionError::InvalidFilterRange)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter group-end 5 0 4"),
            Err(ProvisionError::InvalidFilterRange)
        );
        assert_eq!(
            provisioner.handle_line("set video_filter range 1 2 3 4"),
            Ok(Some(ProvisionEvent::Reply(
                "video_filter set to range(1,2,3,4)".into()
            )))
        );
        assert_eq!(
            provisioner.handle_line("set video_filter relative 7"),
            Ok(Some(ProvisionEvent::Reply(
                "video_filter set to relative(7)".into()
            )))
        );
        assert_eq!(
            provisioner.handle_line("set video_filter next"),
            Ok(Some(ProvisionEvent::Reply(
                "video_filter set to next".into()
            )))
        );

        provisioner.handle_line("set ssid x").unwrap();
        provisioner.handle_line("set password p").unwrap();
        provisioner
            .handle_line("set relay 192.0.2.1:14434")
            .unwrap();
        let cert_hex = encode_hex(&valid_der());
        provisioner
            .handle_line(&format!("set cert {cert_hex}"))
            .unwrap();
        provisioner
            .handle_line("set delivery_mode datagram")
            .unwrap();
        provisioner
            .handle_line("set video_filter range 1 2 3 4")
            .unwrap();
        assert_eq!(
            provisioner.handle_line("set auth_token has space"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            provisioner.handle_line("set auth_token secret-token-1234"),
            Ok(Some(ProvisionEvent::Reply(
                "auth_token set (17 bytes)".into()
            )))
        );
        assert_eq!(
            provisioner.handle_line("set auth_token short-token"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            provisioner.handle_line("status"),
            Ok(Some(ProvisionEvent::Reply(
                "status ssid=set password=set relay=192.0.2.1:14434 cert=2 bytes delivery_mode=datagram audio_only=0 video_filter=range(1,2,3,4) auth_token=set".into()
            )))
        );
        let status = match provisioner.handle_line("status").unwrap().unwrap() {
            ProvisionEvent::Reply(status) => status,
            other => panic!("unexpected {other:?}"),
        };
        assert!(!status.contains("secret-token-1234"));
        let config = match provisioner.handle_line("commit").unwrap().unwrap() {
            ProvisionEvent::Committed(config) => config,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(config.auth_token, "secret-token-1234");
        assert_eq!(config.options.delivery_mode, DeliveryMode::Datagram);
        assert!(!config.options.audio_only);
        assert_eq!(
            config.options.video_filter,
            VideoFilter::AbsoluteRange {
                start_group: 1,
                start_object: 2,
                end_group: 3,
                end_object: 4,
            }
        );
    }

    #[test]
    fn provisioner_state_sequence_preserves_valid_values_and_clears_token() {
        let mut provisioner = Provisioner::new();
        provisioner.handle_line("set ssid home").unwrap();
        provisioner
            .handle_line("set auth_token token-one-0123456789")
            .unwrap();
        let status = match provisioner.handle_line("status").unwrap().unwrap() {
            ProvisionEvent::Reply(status) => status,
            other => panic!("unexpected {other:?}"),
        };
        assert!(status.contains("ssid=set"));
        assert!(status.contains("auth_token=set"));
        assert!(!status.contains("token-one-0123456789"));

        assert_eq!(
            provisioner.handle_line("set ssid"),
            Err(ProvisionError::EmptySsid)
        );
        assert_eq!(
            provisioner.handle_line("set auth_token bad token"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            provisioner.handle_line("set auth_token"),
            Ok(Some(ProvisionEvent::Reply(
                "auth_token set (0 bytes)".into()
            )))
        );
        let status = match provisioner.handle_line("status").unwrap().unwrap() {
            ProvisionEvent::Reply(status) => status,
            other => panic!("unexpected {other:?}"),
        };
        assert!(status.contains("ssid=set"));
        assert!(status.contains("auth_token=unset"));
        assert!(!status.contains("token-one-0123456789"));

        assert_eq!(
            provisioner.handle_line("clear").unwrap(),
            Some(ProvisionEvent::Reply("cleared".into()))
        );
        assert_eq!(
            provisioner.handle_line("commit"),
            Err(ProvisionError::MissingField("ssid"))
        );

        for line in [
            "set ssid home",
            "set password",
            "set relay 192.0.2.1:14434",
            "set cert 3000",
        ] {
            assert!(provisioner.handle_line(line).is_ok(), "line {line}");
        }
        let config = match provisioner.handle_line("commit").unwrap().unwrap() {
            ProvisionEvent::Committed(config) => config,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(config.options, RuntimeOptions::default());
        assert_eq!(config.auth_token, "");
    }

    #[test]
    fn video_filter_parse_describe_and_validate_all_forms() {
        let cases = [
            ("next", vec![], VideoFilter::NextObject),
            ("none", vec![], VideoFilter::None),
            (
                "relative",
                vec!["7"],
                VideoFilter::RelativeStart { start_group: 7 },
            ),
            (
                "absolute",
                vec!["2", "3"],
                VideoFilter::AbsoluteStart {
                    group: 2,
                    object: 3,
                },
            ),
            (
                "group-end",
                vec!["2", "3", "2"],
                VideoFilter::AbsoluteStartGroupEnd {
                    start_group: 2,
                    start_object: 3,
                    end_group: 2,
                },
            ),
            (
                "range",
                vec!["2", "3", "2", "3"],
                VideoFilter::AbsoluteRange {
                    start_group: 2,
                    start_object: 3,
                    end_group: 2,
                    end_object: 3,
                },
            ),
        ];
        for (kind, args, expected) in cases {
            assert_eq!(VideoFilter::parse_parts(kind, &args), Ok(expected));
            assert!(expected.validate().is_ok());
        }
        let max = u64::MAX.to_string();
        assert_eq!(
            VideoFilter::parse_parts("relative", &[&max]),
            Ok(VideoFilter::RelativeStart {
                start_group: u64::MAX
            })
        );
        assert_eq!(
            VideoFilter::parse_parts("relative", &["+1"]),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            VideoFilter::parse_parts("range", &["1", "2", "3", "4"])
                .unwrap()
                .describe(),
            "range(1,2,3,4)"
        );
    }

    #[test]
    fn boundary_lengths_and_der_shapes() {
        let max_ssid = "x".repeat(MAX_SSID_BYTES);
        assert!(validate_ssid(&max_ssid).is_ok());
        assert_eq!(
            validate_ssid(&"x".repeat(MAX_SSID_BYTES + 1)),
            Err(ProvisionError::SsidTooLong)
        );
        let max_password = "p".repeat(MAX_PASSWORD_BYTES);
        assert!(validate_password(&max_password).is_ok());
        assert_eq!(
            validate_password(&"p".repeat(MAX_PASSWORD_BYTES + 1)),
            Err(ProvisionError::PasswordTooLong)
        );
        assert!(validate_ssid("é".repeat(16).as_str()).is_ok());
        assert_eq!(
            validate_ssid("é".repeat(17).as_str()),
            Err(ProvisionError::SsidTooLong)
        );
        assert!(decode_hex(&"00".repeat(MAX_CERT_DER_BYTES)).is_ok());
        assert_eq!(
            decode_hex(&"00".repeat(MAX_CERT_DER_BYTES + 1)),
            Err(ProvisionError::InvalidHex)
        );
        assert!(validate_auth_token("").is_ok());
        assert_eq!(
            validate_auth_token(&"t".repeat(MIN_AUTH_TOKEN_BYTES - 1)),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert!(validate_auth_token(&"t".repeat(MIN_AUTH_TOKEN_BYTES)).is_ok());
        assert!(validate_auth_token(&"t".repeat(MAX_AUTH_TOKEN_BYTES)).is_ok());
        assert_eq!(
            validate_auth_token(&"t".repeat(MAX_AUTH_TOKEN_BYTES + 1)),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            validate_auth_token("bad token"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            validate_auth_token("bad\ntoken"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            validate_auth_token("tökén"),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            provisioner_handle_auth_token(""),
            Ok(Some(ProvisionEvent::Reply(
                "auth_token set (0 bytes)".into()
            )))
        );
        // A DER sequence using the maximum permitted byte count.
        let mut max_cert = vec![0x30, 0x82, 0x0f, 0xfc];
        max_cert.resize(MAX_CERT_DER_BYTES, 0);
        assert_eq!(validate_certificate_der(&max_cert), Ok(()));
        max_cert.push(0);
        assert_eq!(
            validate_certificate_der(&max_cert),
            Err(ProvisionError::CertificateTooLarge)
        );
        // Non-minimal long-form lengths are rejected.
        assert_eq!(
            validate_certificate_der(&[0x30, 0x81, 0x01, 0x00]),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            validate_certificate_der(&[0x30, 0x84, 0x00, 0x00, 0x00, 0x00]),
            Err(ProvisionError::InvalidCertificateDer)
        );
        // Exact maximum provisioning line size fits the parser constant.
        let line = format!("set cert {}", "00".repeat(MAX_CERT_DER_BYTES));
        assert!(line.len() <= MAX_LINE_BYTES);
    }

    fn provisioner_handle_auth_token(value: &str) -> Result<Option<ProvisionEvent>, ProvisionError> {
        let mut provisioner = Provisioner::new();
        if value.is_empty() {
            provisioner.handle_line("set auth_token")
        } else {
            provisioner.handle_line(&format!("set auth_token {value}"))
        }
    }

    fn legacy_blobs<'a>(
        ready: Option<&'a [u8]>,
        ssid: Option<&'a [u8]>,
        password: Option<&'a [u8]>,
        relay: Option<&'a [u8]>,
        cert: Option<&'a [u8]>,
    ) -> StoredConfigBlobs<'a> {
        StoredConfigBlobs {
            ready,
            ssid,
            password,
            relay,
            cert,
            ..Default::default()
        }
    }

    fn v2_blobs<'a>(
        encoded: &'a EncodedStoredConfig,
        ready: Option<&'a [u8]>,
    ) -> StoredConfigBlobs<'a> {
        StoredConfigBlobs {
            ready,
            version: Some(encoded.version.as_slice()),
            ssid: Some(encoded.ssid.as_slice()),
            password: Some(encoded.password.as_slice()),
            relay: Some(encoded.relay.as_slice()),
            cert: Some(encoded.cert.as_slice()),
            delivery_mode: Some(encoded.delivery_mode.as_slice()),
            audio_only: Some(encoded.audio_only.as_slice()),
            video_filter: Some(encoded.video_filter.as_slice()),
            video_start_group: Some(encoded.video_start_group.as_slice()),
            video_start_object: Some(encoded.video_start_object.as_slice()),
            video_end_group: Some(encoded.video_end_group.as_slice()),
            video_end_object: Some(encoded.video_end_object.as_slice()),
            auth_token: Some(encoded.auth_token.as_slice()),
        }
    }

    #[test]
    fn stored_blob_decoding_handles_partial_and_corrupt_nvs() {
        let relay = b"192.0.2.1:14434";
        let cert = valid_der();
        let ssid = encode_text_blob("home");
        let password = encode_text_blob("");
        assert_eq!(
            decode_stored_config(legacy_blobs(
                None,
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&cert)
            )),
            Ok(None)
        );
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[2]),
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&cert)
            )),
            Err(ProvisionError::InvalidStoredConfig)
        );
        // Partial writes without a ready marker/field are incomplete, not valid.
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                None,
                Some(relay),
                Some(&cert)
            )),
            Ok(None)
        );
        // Schema v1 configs have no version/option blobs and migrate to defaults.
        let config = decode_stored_config(legacy_blobs(
            Some(&[1]),
            Some(&ssid),
            Some(&password),
            Some(relay),
            Some(&cert),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(config.wifi_ssid, "home");
        assert_eq!(config.wifi_password, "");
        assert_eq!(config.relay_addr, "192.0.2.1:14434".parse().unwrap());
        assert_eq!(config.relay_cert_der, cert);
        assert_eq!(config.options, RuntimeOptions::default());
        let explicit_v1 = StoredConfigBlobs {
            version: Some(&[1]),
            ..legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&cert),
            )
        };
        assert_eq!(
            decode_stored_config(explicit_v1).unwrap().unwrap().options,
            RuntimeOptions::default()
        );

        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                Some(b"\xff"),
                Some(relay),
                Some(&cert)
            )),
            Err(ProvisionError::InvalidText)
        );
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                Some(b"bad\0pass"),
                Some(relay),
                Some(&cert)
            )),
            Err(ProvisionError::ControlCharacter)
        );
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                Some(&password),
                Some(b"bad"),
                Some(&cert)
            )),
            Err(ProvisionError::InvalidRelayAddress)
        );
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&[0x31])
            )),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            decode_stored_config(legacy_blobs(
                Some(&[1]),
                Some(&vec![b'x'; MAX_SSID_BYTES + 1]),
                Some(&password),
                Some(relay),
                Some(&cert)
            )),
            Err(ProvisionError::SsidTooLong)
        );
    }

    #[test]
    fn schema_v2_config_migrates_without_auth_token() {
        let relay = b"192.0.2.1:14434";
        let cert = valid_der();
        let ssid = encode_text_blob("home");
        let password = encode_text_blob("");
        let version = [2u8];
        let delivery_mode = encode_text_blob("datagram");
        let audio_only = encode_text_blob("1");
        let video_filter = encode_text_blob("range");
        let start_group = encode_text_blob("2");
        let start_object = encode_text_blob("3");
        let end_group = encode_text_blob("4");
        let end_object = encode_text_blob("5");
        let blobs = StoredConfigBlobs {
            ready: Some(&[1]),
            version: Some(&version),
            ssid: Some(&ssid),
            password: Some(&password),
            relay: Some(relay),
            cert: Some(&cert),
            delivery_mode: Some(&delivery_mode),
            audio_only: Some(&audio_only),
            video_filter: Some(&video_filter),
            video_start_group: Some(&start_group),
            video_start_object: Some(&start_object),
            video_end_group: Some(&end_group),
            video_end_object: Some(&end_object),
            auth_token: None,
        };
        let config = decode_stored_config(blobs).unwrap().unwrap();
        assert_eq!(config.options.delivery_mode, DeliveryMode::Datagram);
        assert!(config.options.audio_only);
        assert_eq!(
            config.options.video_filter,
            VideoFilter::AbsoluteRange {
                start_group: 2,
                start_object: 3,
                end_group: 4,
                end_object: 5,
            }
        );
        assert_eq!(config.auth_token, "");
    }

    #[test]
    fn schema_v3_encodes_and_roundtrips_all_fields() {
        let relay: SocketAddr = "192.0.2.1:14434".parse().unwrap();
        let filters = [
            VideoFilter::NextObject,
            VideoFilter::None,
            VideoFilter::RelativeStart { start_group: 7 },
            VideoFilter::AbsoluteStart {
                group: 2,
                object: 3,
            },
            VideoFilter::AbsoluteStartGroupEnd {
                start_group: 2,
                start_object: 3,
                end_group: 4,
            },
            VideoFilter::AbsoluteRange {
                start_group: 2,
                start_object: 3,
                end_group: 4,
                end_object: 5,
            },
        ];
        for filter in filters {
            let config = DeviceConfig::with_options_and_auth_token(
                "home",
                "password",
                relay,
                valid_der(),
                RuntimeOptions {
                    delivery_mode: DeliveryMode::Datagram,
                    audio_only: true,
                    video_filter: filter,
                },
                "relay-token-0123456789",
            )
            .unwrap();
            let encoded = encode_stored_config(&config).unwrap();
            assert_eq!(encoded.version, vec![CONFIG_SCHEMA_VERSION]);
            assert_eq!(encoded.blobs().len(), 13);
            let blobs = v2_blobs(&encoded, Some(&[1]));
            let decoded = decode_stored_config(blobs).unwrap().unwrap();
            assert_eq!(decoded, config);
            assert_eq!(decoded.auth_token, "relay-token-0123456789");
        }
    }

    #[test]
    fn schema_v3_rejects_missing_or_corrupt_options_and_token() {
        let relay: SocketAddr = "192.0.2.1:14434".parse().unwrap();
        let config = DeviceConfig::new("home", "password", relay, valid_der()).unwrap();
        let encoded = encode_stored_config(&config).unwrap();
        let blobs = v2_blobs(&encoded, Some(&[1]));

        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                version: Some(&[4]),
                ..blobs
            }),
            Err(ProvisionError::InvalidStoredConfig)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                delivery_mode: None,
                ..blobs
            }),
            Err(ProvisionError::InvalidStoredConfig)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                delivery_mode: Some(b"carrier"),
                ..blobs
            }),
            Err(ProvisionError::InvalidDeliveryMode)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                audio_only: Some(b"2"),
                ..blobs
            }),
            Err(ProvisionError::InvalidAudioOnly)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                video_filter: Some(b"sideways"),
                ..blobs
            }),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                video_start_group: Some(b"x"),
                ..blobs
            }),
            Err(ProvisionError::InvalidVideoFilter)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                auth_token: None,
                ..blobs
            }),
            Err(ProvisionError::InvalidStoredConfig)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                auth_token: Some(b"has space"),
                ..blobs
            }),
            Err(ProvisionError::InvalidAuthToken)
        );
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                auth_token: Some(b"\xff"),
                ..blobs
            }),
            Err(ProvisionError::InvalidAuthToken)
        );
        let bad_range = encode_stored_config(
            &DeviceConfig::with_options(
                "home",
                "password",
                relay,
                valid_der(),
                RuntimeOptions {
                    delivery_mode: DeliveryMode::Subgroup,
                    audio_only: false,
                    video_filter: VideoFilter::AbsoluteStart {
                        group: 5,
                        object: 0,
                    },
                },
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            decode_stored_config(StoredConfigBlobs {
                video_filter: Some(b"range"),
                video_start_group: Some(bad_range.video_start_group.as_slice()),
                video_start_object: Some(bad_range.video_start_object.as_slice()),
                video_end_group: Some(bad_range.video_end_group.as_slice()),
                video_end_object: Some(bad_range.video_end_object.as_slice()),
                ..blobs
            }),
            Err(ProvisionError::InvalidFilterRange)
        );
    }

    #[test]
    fn nvs_keys_fit_esp_idf_limit() {
        for key in [
            NVS_KEY_VERSION,
            NVS_KEY_SSID,
            NVS_KEY_PASSWORD,
            NVS_KEY_RELAY,
            NVS_KEY_CERT,
            NVS_KEY_DELIVERY_MODE,
            NVS_KEY_AUDIO_ONLY,
            NVS_KEY_VIDEO_FILTER,
            NVS_KEY_VIDEO_START_GROUP,
            NVS_KEY_VIDEO_START_OBJECT,
            NVS_KEY_VIDEO_END_GROUP,
            NVS_KEY_VIDEO_END_OBJECT,
            NVS_KEY_AUTH_TOKEN,
            NVS_KEY_READY,
        ] {
            assert!(key.len() <= 15, "NVS key {key:?} exceeds 15 bytes");
        }
        assert!(NVS_NAMESPACE.len() <= 15);
    }
}
