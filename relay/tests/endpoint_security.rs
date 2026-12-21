//! Endpoint-level negative tests against the real relay binary.
//!
//! Each test starts an ephemeral local relay with a test-only pinned
//! certificate, completes a real QUIC/TLS handshake using `moqumoqu-client`,
//! and drives malformed or out-of-order MOQT requests over actual streams.
//! Close codes and `REQUEST_ERROR` responses are checked at the wire level.

use std::{
    io::{BufRead, BufReader},
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    time::Duration,
};

use moqumoqu::{
    auth,
    control::{self},
    params::{self, Entry, Range, RangeFilter, Value},
};
use moqumoqu_client::{
    ClientProfile,
    connect::{ConnectOptions, connect},
    control::{Message, read_message_timeout},
    session::exchange_setup,
};
use noq::{Connection, ConnectionError, RecvStream, SendStream};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use tokio::time::timeout;

struct Fixture {
    cert_pem: PathBuf,
    key_pem: PathBuf,
    cert_der: Vec<u8>,
}

fn fixture() -> Fixture {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let cert_pem = dir.join("test-cert.pem");
    let key_pem = dir.join("test-only-key.pem");
    let cert = CertificateDer::from_pem_file(&cert_pem).expect("load test certificate");
    Fixture {
        cert_pem,
        key_pem,
        cert_der: cert.as_ref().to_vec(),
    }
}

struct TestRelay {
    child: Child,
    addr: SocketAddr,
    cert_der: Vec<u8>,
}

impl TestRelay {
    fn start() -> Self {
        let fixture = fixture();
        let socket = UdpSocket::bind("127.0.0.1:0").expect("reserve a local UDP port");
        let addr = socket.local_addr().expect("read local UDP address");
        drop(socket);

        let mut child = Command::new(env!("CARGO_BIN_EXE_relay"))
            .arg("--bind")
            .arg(addr.to_string())
            .arg("--cert-file")
            .arg(&fixture.cert_pem)
            .arg("--key-file")
            .arg(&fixture.key_pem)
            .env("RUST_LOG", "info")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn relay binary");
        let stderr = child.stderr.take().expect("relay stderr");
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut ready = Some(ready_tx);
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.contains("relay listening") {
                    if let Some(tx) = ready.take() {
                        let _ = tx.send(());
                    }
                }
            }
        });
        if ready_rx.recv_timeout(Duration::from_secs(10)).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("relay did not report listening on {addr}");
        }
        Self {
            child,
            addr,
            cert_der: fixture.cert_der,
        }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[allow(deprecated)]
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

struct RawClient {
    _endpoint: noq::Endpoint,
    connection: Connection,
}

async fn raw_connect(relay: &TestRelay) -> RawClient {
    let (endpoint, connection) = connect(ConnectOptions {
        server_addr: relay.addr(),
        server_name: "localhost",
        profile: ClientProfile::local_pinned(relay.cert_der()),
        provider: ring_provider(),
        transport: noq::TransportConfig::default(),
        handshake_timeout: Duration::from_secs(5),
    })
    .await
    .expect("QUIC handshake to relay");
    RawClient {
        _endpoint: endpoint,
        connection,
    }
}

struct TestClient {
    _endpoint: noq::Endpoint,
    connection: Connection,
    control_send: SendStream,
    _control_recv: RecvStream,
}

impl TestClient {
    async fn connect(relay: &TestRelay) -> Self {
        let RawClient {
            _endpoint: endpoint,
            connection,
        } = raw_connect(relay).await;
        let setup = control::encode_setup_with_options(b"/", b"localhost", 32, 4);
        let control = exchange_setup(&connection, &setup)
            .await
            .expect("SETUP exchange");
        assert_eq!(control.server_setup.kind, control::SETUP);
        Self {
            _endpoint: endpoint,
            connection,
            control_send: control.send,
            _control_recv: control.recv,
        }
    }

    async fn close(self) {
        self.connection.close(0u32.into(), b"done");
        let _ = timeout(Duration::from_secs(1), self._endpoint.wait_idle()).await;
    }
}

async fn open_request(connection: &Connection, message: &[u8]) -> (SendStream, RecvStream) {
    let (mut send, recv) = timeout(Duration::from_secs(2), connection.open_bi())
        .await
        .expect("open_bi timed out")
        .expect("open request stream");
    send.write_all(message)
        .await
        .expect("write request message");
    (send, recv)
}

async fn read_response(recv: &mut RecvStream) -> Message {
    read_message_timeout(recv, Some(Duration::from_secs(2)))
        .await
        .expect("read response")
}

async fn wait_close(connection: &Connection) -> (u64, Vec<u8>) {
    let error = timeout(Duration::from_secs(3), connection.closed())
        .await
        .expect("timed out waiting for relay close");
    match error {
        ConnectionError::ApplicationClosed(close) => {
            (close.error_code.into_inner(), close.reason.to_vec())
        }
        other => panic!("expected application close, got {other:?}"),
    }
}

async fn assert_closed(connection: &Connection, code: u64, reason: &[u8]) -> String {
    let (actual_code, actual_reason) = wait_close(connection).await;
    assert_eq!(actual_code, code, "close code (reason {actual_reason:?})");
    assert_eq!(actual_reason, reason, "close reason");
    String::from_utf8_lossy(&actual_reason).into_owned()
}

#[tokio::test]
async fn odd_request_ids_close_with_invalid_request_id() {
    let relay = TestRelay::start();
    let fetch = control::encode_fetch_with_parameters(1, &[b"ns"], b"track", &[]).unwrap();
    let messages = [
        control::encode_subscribe(1, &[b"ns"], b"track"),
        control::encode_publish(1, &[b"ns"], b"track", 1),
        control::encode_track_status(1, &[b"ns"], b"track"),
        fetch,
        control::encode_publish_namespace(1, &[b"ns"]),
        control::encode_subscribe_namespace(1, &[b"ns"]),
        control::encode_subscribe_tracks(1, &[b"ns"]),
    ];

    for (index, message) in messages.iter().enumerate() {
        let client = TestClient::connect(&relay).await;
        let (_send, _recv) = open_request(&client.connection, message).await;
        let reason = assert_closed(&client.connection, 4, b"INVALID_REQUEST_ID").await;
        assert_eq!(reason, "INVALID_REQUEST_ID", "request case {index}");
    }
}

#[tokio::test]
async fn duplicate_request_id_closes_with_invalid_request_id() {
    let relay = TestRelay::start();
    let client = TestClient::connect(&relay).await;

    let (first_send, mut first_recv) = open_request(
        &client.connection,
        &control::encode_track_status(0, &[b"ns"], b"track"),
    )
    .await;
    let response = read_response(&mut first_recv).await;
    assert_eq!(response.kind, control::REQUEST_ERROR);

    let (second_send, _second_recv) = open_request(
        &client.connection,
        &control::encode_subscribe(0, &[b"ns"], b"track"),
    )
    .await;
    assert_closed(&client.connection, 4, b"INVALID_REQUEST_ID").await;
    let _ = (first_send, second_send);
}

#[tokio::test]
async fn duplicate_track_alias_closes_with_code_5() {
    let relay = TestRelay::start();
    let client = TestClient::connect(&relay).await;

    let (first_send, mut first_recv) = open_request(
        &client.connection,
        &control::encode_publish(0, &[b"ns"], b"track", 1),
    )
    .await;
    let response = read_response(&mut first_recv).await;
    assert_eq!(response.kind, control::REQUEST_OK);

    let (second_send, _second_recv) = open_request(
        &client.connection,
        &control::encode_publish(2, &[b"ns"], b"other", 1),
    )
    .await;
    assert_closed(&client.connection, 5, b"DUPLICATE_TRACK_ALIAS").await;
    let _ = (first_send, second_send);
}

#[tokio::test]
async fn request_stream_rejects_non_request_first_and_unknown_messages() {
    let relay = TestRelay::start();
    let messages = [
        ("request_ok", control::encode_request_ok()),
        ("subscribe_ok", control::encode_subscribe_ok(1)),
        ("namespace", control::encode_namespace(&[b"ns"])),
        (
            "request_update",
            control::encode_request_update_priority(0, 1),
        ),
        ("unknown", control::encode_message(0x3F, &[])),
    ];

    for (name, message) in messages {
        let client = TestClient::connect(&relay).await;
        let (_send, _recv) = open_request(&client.connection, &message).await;
        assert_closed(&client.connection, 3, b"PROTOCOL_VIOLATION").await;
        let _ = name;
    }
}

#[tokio::test]
async fn control_stream_requires_setup_and_only_allows_goaway_afterwards() {
    let relay = TestRelay::start();

    let first_messages = [
        control::encode_subscribe(0, &[b"ns"], b"track"),
        control::encode_message(0x3F, &[]),
        // A SETUP frame whose options are truncated.
        control::encode_message(control::SETUP, &[0x01, 0x03, b'a']),
    ];
    for message in first_messages {
        let client = raw_connect(&relay).await;
        let mut send = timeout(Duration::from_secs(2), client.connection.open_uni())
            .await
            .expect("open_uni timed out")
            .expect("open control stream");
        send.write_all(&message).await.expect("write control");
        assert_closed(&client.connection, 3, b"PROTOCOL_VIOLATION").await;
        let _ = send;
    }

    // A control frame declaring a payload that never arrives.
    let client = raw_connect(&relay).await;
    let mut send = timeout(Duration::from_secs(2), client.connection.open_uni())
        .await
        .expect("open_uni timed out")
        .expect("open control stream");
    send.write_all(&[0xAF, 0x00, 0x00, 0x05, 0x01])
        .await
        .expect("write truncated SETUP");
    send.finish().expect("finish truncated SETUP");
    assert_closed(&client.connection, 3, b"PROTOCOL_VIOLATION").await;

    // After a valid SETUP, a request on the control stream is out of order.
    let mut client = TestClient::connect(&relay).await;
    client
        .control_send
        .write_all(&control::encode_subscribe(0, &[b"ns"], b"track"))
        .await
        .expect("write out-of-order control message");
    assert_closed(&client.connection, 3, b"PROTOCOL_VIOLATION").await;

    // GOAWAY on the control stream is the one valid post-SETUP message.
    let mut client = TestClient::connect(&relay).await;
    client
        .control_send
        .write_all(&control::encode_goaway(None, 0))
        .await
        .expect("write GOAWAY");
    assert_closed(&client.connection, 0, b"GOAWAY").await;
}

#[tokio::test]
async fn malformed_request_frames_close_with_protocol_violation() {
    let relay = TestRelay::start();
    let subscribe = control::encode_subscribe(0, &[b"ns"], b"track");
    let parsed = control::parse_message(&subscribe).unwrap();
    let mut trailing = parsed.payload.to_vec();
    trailing.push(0);
    let trailing_subscribe = control::encode_message(control::SUBSCRIBE, &trailing);

    let frames = [
        (
            "empty subscribe payload",
            control::encode_message(control::SUBSCRIBE, &[]),
            false,
        ),
        (
            "truncated subscribe payload",
            control::encode_message(control::SUBSCRIBE, &[0x00]),
            false,
        ),
        ("trailing subscribe payload", trailing_subscribe, false),
        (
            "malformed publish payload",
            control::encode_message(control::PUBLISH, &[0x00]),
            false,
        ),
        (
            "truncated request frame",
            vec![0x03, 0x00, 0x05, 0x00],
            true,
        ),
    ];

    for (name, message, finish_send) in frames {
        let client = TestClient::connect(&relay).await;
        let (mut send, _recv) = open_request(&client.connection, &message).await;
        if finish_send {
            send.finish().expect("finish truncated frame");
        }
        assert_closed(&client.connection, 3, b"PROTOCOL_VIOLATION").await;
        let _ = (name, send);
    }
}

#[tokio::test]
async fn invalid_filters_and_auth_tokens_return_request_errors() {
    let relay = TestRelay::start();
    let client = TestClient::connect(&relay).await;

    // 33 ranges exceed the relay's advertised MAX_FILTER_RANGES=32.
    let too_many = RangeFilter::new(
        1,
        None,
        (0..33)
            .map(|index| Range {
                start: index * 2,
                end: Some(index * 2 + 1),
            })
            .collect(),
    )
    .unwrap();
    let subscribe = control::encode_subscribe_with_parameters(
        0,
        &[b"ns"],
        b"track",
        &[Entry {
            kind: params::SUBGROUP_FILTER,
            value: Value::RangeFilter(too_many),
        }],
    )
    .unwrap();
    let (_send0, mut recv0) = open_request(&client.connection, &subscribe).await;
    let response = read_response(&mut recv0).await;
    assert_eq!(response.kind, control::REQUEST_ERROR);
    assert_eq!(
        control::parse_request_error(&response.payload)
            .unwrap()
            .code,
        control::request_error_code::INVALID_FILTER
    );

    // Malformed Authorization Token structure.
    let subscribe = control::encode_subscribe_with_parameters(
        2,
        &[b"ns"],
        b"track",
        &[Entry {
            kind: params::AUTHORIZATION_TOKEN,
            value: Value::Bytes(vec![0x09]),
        }],
    )
    .unwrap();
    let (_send2, mut recv2) = open_request(&client.connection, &subscribe).await;
    let response = read_response(&mut recv2).await;
    assert_eq!(response.kind, control::REQUEST_ERROR);
    assert_eq!(
        control::parse_request_error(&response.payload)
            .unwrap()
            .code,
        control::request_error_code::MALFORMED_AUTH_TOKEN
    );

    // Well-formed USE_ALIAS token for an alias that was never registered.
    let token_body = auth::Token::use_alias(77).encode().unwrap();
    let subscribe = control::encode_subscribe_with_parameters(
        4,
        &[b"ns"],
        b"track",
        &[Entry {
            kind: params::AUTHORIZATION_TOKEN,
            value: Value::Bytes(token_body),
        }],
    )
    .unwrap();
    let (_send4, mut recv4) = open_request(&client.connection, &subscribe).await;
    let response = read_response(&mut recv4).await;
    assert_eq!(response.kind, control::REQUEST_ERROR);
    assert_eq!(
        control::parse_request_error(&response.payload)
            .unwrap()
            .code,
        control::request_error_code::UNAUTHORIZED
    );

    // The session is still usable after request-level errors.
    let (send6, mut recv6) = open_request(
        &client.connection,
        &control::encode_track_status(6, &[b"ns"], b"track"),
    )
    .await;
    let response = read_response(&mut recv6).await;
    assert_eq!(response.kind, control::REQUEST_ERROR);
    assert_eq!(
        control::parse_request_error(&response.payload)
            .unwrap()
            .code,
        control::request_error_code::DOES_NOT_EXIST
    );
    let _ = send6;
    client.close().await;
}
