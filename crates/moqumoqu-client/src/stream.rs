//! Incremental MOQT subgroup/object stream decoding.

use std::fmt;

use moqumoqu::{
    DecodeError,
    data::{self, Object, SubgroupHeader},
};

/// One decoded object from a subgroup stream.
pub struct StreamObject<'a> {
    pub track_alias: u64,
    pub group_id: u64,
    pub object: Object<'a>,
}

#[derive(Debug)]
pub enum StreamReadError {
    Read(noq::ReadError),
    Decode(DecodeError),
    ObjectTooLarge { len: usize, limit: usize },
    BufferLimit { limit: usize },
}

impl fmt::Display for StreamReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(formatter, "{error}"),
            Self::Decode(error) => write!(formatter, "{error}"),
            Self::ObjectTooLarge { len, limit } => {
                write!(
                    formatter,
                    "object of {len} bytes exceeds the {limit} byte limit"
                )
            }
            Self::BufferLimit { limit } => {
                write!(formatter, "stream buffer exceeds the {limit} byte limit")
            }
        }
    }
}

impl std::error::Error for StreamReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            Self::Decode(DecodeError::Invalid) => None,
            Self::Decode(DecodeError::NeedMore) => None,
            _ => None,
        }
    }
}

impl From<DecodeError> for StreamReadError {
    fn from(error: DecodeError) -> Self {
        Self::Decode(error)
    }
}

/// Reads a subgroup data stream, invoking `on_object` for each decoded object.
///
/// Padding streams are drained and ignored. `max_object_bytes` limits a single
/// object payload; `max_buffer_bytes` limits the incremental receive buffer.
pub async fn read_stream_objects<F>(
    stream: &mut noq::RecvStream,
    max_object_bytes: usize,
    max_buffer_bytes: usize,
    mut on_object: F,
) -> Result<(), StreamReadError>
where
    F: for<'a> FnMut(StreamObject<'a>),
{
    let mut buffer = Vec::new();
    let mut header: Option<SubgroupHeader> = None;
    let mut previous_object_id = None;

    loop {
        if header.is_none() {
            if let Ok((kind, _)) = moqumoqu::varint::get(&buffer) {
                if data::is_padding_stream(kind) {
                    let mut chunk = [0u8; 512];
                    loop {
                        match stream.read(&mut chunk).await {
                            Ok(Some(n)) if n > 0 => {}
                            Ok(_) => return Ok(()),
                            Err(error) => return Err(StreamReadError::Read(error)),
                        }
                    }
                }
            }
            match data::parse_subgroup_header(&buffer) {
                Ok((parsed, consumed)) => {
                    buffer.drain(..consumed);
                    header = Some(parsed);
                }
                Err(DecodeError::NeedMore) => {}
                Err(error) => return Err(error.into()),
            }
        }

        if let Some(parsed) = &header {
            if let Ok(object_header) =
                data::parse_object_header(&buffer, previous_object_id, parsed.has_properties)
            {
                if let Some(len) = object_header.payload_len {
                    if len > max_object_bytes {
                        return Err(StreamReadError::ObjectTooLarge {
                            len,
                            limit: max_object_bytes,
                        });
                    }
                }
            }

            loop {
                match data::parse_object(&buffer, previous_object_id, parsed.has_properties) {
                    Ok((object, consumed)) => {
                        let object_id = object.object_id;
                        on_object(StreamObject {
                            track_alias: parsed.track_alias,
                            group_id: parsed.group_id,
                            object,
                        });
                        previous_object_id = Some(object_id);
                        buffer.drain(..consumed);
                    }
                    Err(DecodeError::NeedMore) => break,
                    Err(error) => return Err(error.into()),
                }
            }
        }

        let mut chunk = [0u8; 512];
        match stream.read(&mut chunk).await {
            Ok(Some(n)) if n > 0 => {
                if buffer.len() + n > max_buffer_bytes {
                    return Err(StreamReadError::BufferLimit {
                        limit: max_buffer_bytes,
                    });
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
            Ok(_) => break,
            Err(error) => return Err(StreamReadError::Read(error)),
        }
    }
    Ok(())
}
