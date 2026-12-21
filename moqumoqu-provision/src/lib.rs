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
/// Written last so a partial NVS write is never loaded as a valid config.
pub const NVS_KEY_READY: &str = "ready";

pub const MAX_SSID_BYTES: usize = 32;
pub const MAX_PASSWORD_BYTES: usize = 64;
pub const MAX_CERT_DER_BYTES: usize = 4096;
/// Maximum accepted provisioning input line, including `set cert <hex>`.
pub const MAX_LINE_BYTES: usize = MAX_CERT_DER_BYTES * 2 + 32;

pub const READY_LINE: &str = "MOQUMOQU_PROVISION_READY";
pub const RESPONSE_OK: &str = "MOQUMOQU_OK";
pub const RESPONSE_ERR: &str = "MOQUMOQU_ERR";
pub const RESPONSE_COMMITTED: &str = "MOQUMOQU_COMMITTED";

/// Device configuration loaded from NVS or staged through provisioning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceConfig {
    pub wifi_ssid: String,
    pub wifi_password: String,
    pub relay_addr: SocketAddr,
    pub relay_cert_der: Vec<u8>,
}

impl DeviceConfig {
    pub fn new(
        wifi_ssid: impl Into<String>,
        wifi_password: impl Into<String>,
        relay_addr: SocketAddr,
        relay_cert_der: impl Into<Vec<u8>>,
    ) -> Result<Self, ProvisionError> {
        let config = Self {
            wifi_ssid: wifi_ssid.into(),
            wifi_password: wifi_password.into(),
            relay_addr,
            relay_cert_der: relay_cert_der.into(),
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
        validate_certificate_der(&self.relay_cert_der)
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

/// Rebuilds and validates a configuration from NVS blob fields.
///
/// `ready` is the commit marker written last. Missing marker or any missing
/// field returns `Ok(None)` (incomplete provisioning); an invalid marker or
/// field returns an error. This mirrors the NVS layer without depending on
/// ESP-IDF, so partial/corrupt storage handling can be tested on the host.
pub fn decode_stored_config(
    ready: Option<&[u8]>,
    ssid: Option<&[u8]>,
    password: Option<&[u8]>,
    relay: Option<&[u8]>,
    cert: Option<&[u8]>,
) -> Result<Option<DeviceConfig>, ProvisionError> {
    let Some(ready) = ready else {
        return Ok(None);
    };
    if ready != [1] {
        return Err(ProvisionError::InvalidStoredConfig);
    }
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
    let config = DeviceConfig::new(ssid, password, relay_addr, cert.to_vec())?;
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
                "commands: status, set ssid <ssid>, set password <password>, set relay <ip:port>, set cert <hex DER>, commit, clear"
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
        format!("status ssid={ssid} password={password} relay={relay} cert={cert}")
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
        DeviceConfig::new(ssid, password, relay, cert_der)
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
                "status ssid=unset password=unset relay=unset cert=unset".into()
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
            "status ssid=set password=set relay=192.0.2.1:14434 cert=2 bytes"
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
                "status ssid=set password=set relay=unset cert=2 bytes".into()
            )))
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

    #[test]
    fn stored_blob_decoding_handles_partial_and_corrupt_nvs() {
        let relay = b"192.0.2.1:14434";
        let cert = valid_der();
        let ssid = encode_text_blob("home");
        let password = encode_text_blob("");
        assert_eq!(
            decode_stored_config(None, Some(&ssid), Some(&password), Some(relay), Some(&cert)),
            Ok(None)
        );
        assert_eq!(
            decode_stored_config(
                Some(&[2]),
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&cert)
            ),
            Err(ProvisionError::InvalidStoredConfig)
        );
        // Partial writes without a ready marker/field are incomplete, not valid.
        assert_eq!(
            decode_stored_config(Some(&[1]), Some(&ssid), None, Some(relay), Some(&cert)),
            Ok(None)
        );
        let config = decode_stored_config(
            Some(&[1]),
            Some(&ssid),
            Some(&password),
            Some(relay),
            Some(&cert),
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.wifi_ssid, "home");
        assert_eq!(config.wifi_password, "");
        assert_eq!(config.relay_addr, "192.0.2.1:14434".parse().unwrap());
        assert_eq!(config.relay_cert_der, cert);

        assert_eq!(
            decode_stored_config(
                Some(&[1]),
                Some(&ssid),
                Some(b"\xff"),
                Some(relay),
                Some(&cert)
            ),
            Err(ProvisionError::InvalidText)
        );
        assert_eq!(
            decode_stored_config(
                Some(&[1]),
                Some(&ssid),
                Some(b"bad\0pass"),
                Some(relay),
                Some(&cert)
            ),
            Err(ProvisionError::ControlCharacter)
        );
        assert_eq!(
            decode_stored_config(
                Some(&[1]),
                Some(&ssid),
                Some(&password),
                Some(b"bad"),
                Some(&cert)
            ),
            Err(ProvisionError::InvalidRelayAddress)
        );
        assert_eq!(
            decode_stored_config(
                Some(&[1]),
                Some(&ssid),
                Some(&password),
                Some(relay),
                Some(&[0x31])
            ),
            Err(ProvisionError::InvalidCertificateDer)
        );
        assert_eq!(
            decode_stored_config(
                Some(&[1]),
                Some(&vec![b'x'; MAX_SSID_BYTES + 1]),
                Some(&password),
                Some(relay),
                Some(&cert)
            ),
            Err(ProvisionError::SsidTooLong)
        );
    }
}
