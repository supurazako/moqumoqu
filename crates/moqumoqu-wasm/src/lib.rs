//! Minimal browser/WASM bridge to the Moqumoqu MOQT draft-22 codecs.
//!
//! The TypeScript client owns the WebTransport session and stream plumbing.
//! This crate encodes outgoing messages and parses incoming bytes so the
//! browser speaks the same protocol as the native Rust clients.

use moqumoqu::{auth, control, data, params};
use wasm_bindgen::prelude::*;

fn invalid(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&format!("MOQT decode error: {error}"))
}

fn encode_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&format!("MOQT encode error: {error}"))
}

/// Encodes the client SETUP message sent on the control stream.
#[wasm_bindgen]
pub fn encode_setup(path: &[u8], authority: &[u8]) -> Vec<u8> {
    control::encode_setup(path, authority)
}

/// Encodes a SUBSCRIBE message for a single-field namespace.
///
/// A non-empty `token` is attached as an AUTHORIZATION_TOKEN parameter.
#[wasm_bindgen]
pub fn encode_subscribe(
    request_id: u64,
    namespace: &[u8],
    track: &[u8],
    token: &[u8],
) -> Result<Vec<u8>, JsValue> {
    let mut parameters =
        control::subscribe_parameters(control::LocationFilter::NextObject, &[], 0, 0, None)
            .map_err(encode_error)?;
    auth::add_bearer_parameter(&mut parameters, token).map_err(encode_error)?;
    control::encode_subscribe_with_parameters(request_id, &[namespace], track, &parameters)
        .map_err(encode_error)
}

/// Encodes a PUBLISH message for a single-field namespace.
///
/// A non-empty `token` is attached as an AUTHORIZATION_TOKEN parameter.
#[wasm_bindgen]
pub fn encode_publish(
    request_id: u64,
    namespace: &[u8],
    track: &[u8],
    track_alias: u64,
    token: &[u8],
) -> Result<Vec<u8>, JsValue> {
    let mut parameters = vec![params::Entry {
        kind: params::FORWARD,
        value: params::Value::Uint8(1),
    }];
    auth::add_bearer_parameter(&mut parameters, token).map_err(encode_error)?;
    control::encode_publish_with_parameters(
        request_id,
        &[namespace],
        track,
        track_alias,
        &parameters,
        &[],
    )
    .map_err(encode_error)
}

/// Encodes a one-object subgroup stream (header followed by one object).
///
/// This matches the text publisher's wire format for simple data streams.
#[wasm_bindgen]
pub fn encode_object_stream(track_alias: u64, group_id: u64, payload: &[u8]) -> Vec<u8> {
    let mut bytes = data::encode_subgroup_header(track_alias, group_id, 128, true);
    bytes.extend_from_slice(&data::encode_object(0, payload));
    bytes
}

/// Result of parsing one control message from the front of a stream buffer.
///
/// `status` is 0 when more bytes are needed, 1 for invalid data, and 2 when a
/// complete message was parsed.
#[wasm_bindgen]
pub struct ControlFrame {
    status: u8,
    kind: u64,
    consumed: usize,
    payload: Vec<u8>,
}

#[wasm_bindgen]
impl ControlFrame {
    pub fn status(&self) -> u8 {
        self.status
    }

    pub fn kind(&self) -> u64 {
        self.kind
    }

    pub fn consumed(&self) -> usize {
        self.consumed
    }

    pub fn payload(&self) -> Vec<u8> {
        self.payload.clone()
    }
}

/// Parses the first complete MOQT control message from `input`.
#[wasm_bindgen]
pub fn parse_control_frame(input: &[u8]) -> ControlFrame {
    match control::parse_message(input) {
        Ok(message) => ControlFrame {
            status: 2,
            kind: message.kind,
            consumed: message.consumed,
            payload: message.payload.to_vec(),
        },
        Err(moqumoqu::DecodeError::NeedMore) => ControlFrame {
            status: 0,
            kind: 0,
            consumed: 0,
            payload: Vec::new(),
        },
        Err(moqumoqu::DecodeError::Invalid) => ControlFrame {
            status: 1,
            kind: 0,
            consumed: 0,
            payload: Vec::new(),
        },
    }
}

/// Reads the track alias from a SUBSCRIBE_OK payload.
#[wasm_bindgen]
pub fn parse_subscribe_ok(payload: &[u8]) -> Result<u64, JsValue> {
    control::parse_subscribe_ok(payload).map_err(invalid)
}

/// Decoded REQUEST_ERROR payload for displaying subscribe/publish failures.
#[wasm_bindgen]
pub struct RequestErrorInfo {
    code: u64,
    retry_interval: u64,
    reason: String,
}

#[wasm_bindgen]
impl RequestErrorInfo {
    pub fn code(&self) -> u64 {
        self.code
    }

    pub fn retry_interval(&self) -> u64 {
        self.retry_interval
    }

    pub fn reason(&self) -> String {
        self.reason.clone()
    }
}

/// Parses a REQUEST_ERROR payload for UI diagnostics.
#[wasm_bindgen]
pub fn parse_request_error(payload: &[u8]) -> Result<RequestErrorInfo, JsValue> {
    let parsed = control::parse_request_error(payload).map_err(invalid)?;
    Ok(RequestErrorInfo {
        code: parsed.code,
        retry_interval: parsed.retry_interval,
        reason: parsed.reason,
    })
}

/// Decoded payloads from one complete subgroup data stream.
#[wasm_bindgen]
pub struct DataStreamSummary {
    track_alias: u64,
    group_id: u64,
    payloads: Vec<Vec<u8>>,
}

#[wasm_bindgen]
impl DataStreamSummary {
    pub fn track_alias(&self) -> u64 {
        self.track_alias
    }

    pub fn group_id(&self) -> u64 {
        self.group_id
    }

    pub fn object_count(&self) -> usize {
        self.payloads.len()
    }

    pub fn payload(&self, index: usize) -> Option<Vec<u8>> {
        self.payloads.get(index).cloned()
    }
}

/// Parses a complete subgroup stream buffer into its object payloads.
#[wasm_bindgen]
pub fn parse_data_stream(input: &[u8]) -> Result<DataStreamSummary, JsValue> {
    let (header, mut offset) = data::parse_subgroup_header(input).map_err(invalid)?;
    let mut previous = None;
    let mut payloads = Vec::new();
    while offset < input.len() {
        let (object, used) = data::parse_object(&input[offset..], previous, header.has_properties)
            .map_err(invalid)?;
        if let Some(payload) = object.payload {
            payloads.push(payload.to_vec());
        }
        previous = Some(object.object_id);
        offset += used;
    }
    Ok(DataStreamSummary {
        track_alias: header.track_alias,
        group_id: header.group_id,
        payloads,
    })
}
