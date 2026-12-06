//! Minimal MOQT (draft-22) message encoding and decoding.
//!
//! The wire format follows draft-ietf-moq-transport-22. Control messages,
//! subgroup streams, object datagrams, and FETCH streams are covered.

pub mod auth;
pub mod control;
pub mod data;
pub mod datagram;
pub mod fetch;
pub mod params;
pub mod varint;

/// The MOQT version string used for ALPN.
pub const ALPN: &[u8] = b"moqt-22";

/// Returned when more bytes are needed to finish decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeedMore;

/// A decoding failure that is not just missing bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidData;

impl std::fmt::Display for InvalidData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid MOQT data")
    }
}

impl std::error::Error for InvalidData {}

/// A decoding failure: either more bytes are needed, or the bytes are a
/// protocol violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    NeedMore,
    Invalid,
}

pub type DecodeResult<T> = Result<T, DecodeError>;

impl From<NeedMore> for DecodeError {
    fn from(_: NeedMore) -> Self {
        DecodeError::NeedMore
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::NeedMore => f.write_str("not enough bytes to decode the message"),
            DecodeError::Invalid => f.write_str("protocol violation"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl std::fmt::Display for NeedMore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not enough bytes to decode the message")
    }
}

impl std::error::Error for NeedMore {}
