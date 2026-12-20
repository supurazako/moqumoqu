//! Control-message framing over `noq` receive streams.

use std::{
    fmt,
    time::{Duration, Instant},
};

/// Owned control message read from a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug)]
pub enum ReadMessageError {
    Closed,
    Timeout,
    Read(noq::ReadError),
    InvalidType,
}

impl fmt::Display for ReadMessageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => formatter.write_str("control stream closed"),
            Self::Timeout => formatter.write_str("timed out waiting for a control message"),
            Self::Read(error) => write!(formatter, "{error}"),
            Self::InvalidType => formatter.write_str("invalid message type"),
        }
    }
}

impl std::error::Error for ReadMessageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            _ => None,
        }
    }
}

async fn read_exact(
    recv: &mut noq::RecvStream,
    buffer: &mut [u8],
    deadline: Option<Instant>,
) -> Result<(), ReadMessageError> {
    let mut filled = 0;
    while filled < buffer.len() {
        let target = &mut buffer[filled..];
        let result = match deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(ReadMessageError::Timeout);
                }
                match tokio::time::timeout(remaining, recv.read(target)).await {
                    Ok(result) => result,
                    Err(_) => return Err(ReadMessageError::Timeout),
                }
            }
            None => recv.read(target).await,
        };
        match result {
            Ok(Some(n)) if n > 0 => filled += n,
            Ok(_) => return Err(ReadMessageError::Closed),
            Err(error) => return Err(ReadMessageError::Read(error)),
        }
    }
    Ok(())
}

async fn read_message_inner(
    recv: &mut noq::RecvStream,
    timeout: Option<Duration>,
) -> Result<Message, ReadMessageError> {
    // The timeout covers the whole message, not each individual read.
    let deadline = timeout.map(|timeout| Instant::now() + timeout);
    // Read the type one byte at a time so a read that returns two messages
    // cannot discard the second one.
    let mut kind_bytes = [0u8; 8];
    let mut kind_len = 0;
    let kind = loop {
        read_exact(recv, &mut kind_bytes[kind_len..kind_len + 1], deadline).await?;
        kind_len += 1;
        if let Ok((kind, _)) = moqumoqu::varint::get(&kind_bytes[..kind_len]) {
            break kind;
        }
        if kind_len == kind_bytes.len() {
            return Err(ReadMessageError::InvalidType);
        }
    };

    let mut length = [0u8; 2];
    read_exact(recv, &mut length, deadline).await?;
    let length = u16::from_be_bytes(length) as usize;
    let mut payload = vec![0u8; length];
    read_exact(recv, &mut payload, deadline).await?;
    Ok(Message { kind, payload })
}

/// Reads one control message with a 10 second timeout.
pub async fn read_message(recv: &mut noq::RecvStream) -> Result<Message, ReadMessageError> {
    read_message_timeout(recv, Some(Duration::from_secs(10))).await
}

/// Reads one control message without a timeout.
pub async fn read_message_wait(recv: &mut noq::RecvStream) -> Result<Message, ReadMessageError> {
    read_message_timeout(recv, None).await
}

/// Reads one control message with an optional timeout.
pub async fn read_message_timeout(
    recv: &mut noq::RecvStream,
    timeout: Option<Duration>,
) -> Result<Message, ReadMessageError> {
    read_message_inner(recv, timeout).await
}
