//! Endpoint-level negative tests against the real relay binary.
//!
//! Each test starts an ephemeral local relay with a test-only pinned
//! certificate, completes a real QUIC/TLS handshake using `moqumoqu-client`,
//! and drives malformed or out-of-order MOQT requests over actual streams.
//! Close codes and `REQUEST_ERROR` responses are checked at the wire level.

use std::{
    fs,
    io::{BufRead, BufReader},
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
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
    auth_file: Option<PathBuf>,
    log_lines: Arc<Mutex<Vec<String>>>,
}

static NEXT_AUTH_FILE: AtomicU64 = AtomicU64::new(0);

impl TestRelay {
    fn start() -> Self {
        Self::start_inner(None, &[])
    }

    fn start_with_auth(policy: &str) -> Self {
        Self::start_with_auth_and_args(policy, &[])
    }

    fn start_with_args(extra_args: &[&str]) -> Self {
        Self::start_inner(None, extra_args)
    }

    fn start_with_auth_and_args(policy: &str, extra_args: &[&str]) -> Self {
        let path = std::env::temp_dir().join(format!(
            "moqumoqu-auth-test-{}-{}.txt",
            std::process::id(),
            NEXT_AUTH_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, policy).expect("write auth policy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .expect("set auth policy permissions");
        }
        Self::start_inner(Some(path), extra_args)
    }

    fn start_inner(auth_file: Option<PathBuf>, extra_args: &[&str]) -> Self {
        let fixture = fixture();
        let socket = UdpSocket::bind("127.0.0.1:0").expect("reserve a local UDP port");
        let addr = socket.local_addr().expect("read local UDP address");
        drop(socket);

        let mut command = Command::new(env!("CARGO_BIN_EXE_relay"));
        command
            .arg("--bind")
            .arg(addr.to_string())
            .arg("--cert-file")
            .arg(&fixture.cert_pem)
            .arg("--key-file")
            .arg(&fixture.key_pem);
        if let Some(path) = &auth_file {
            command.arg("--auth-file").arg(path);
        }
        command.args(extra_args);
        let mut child = command
            .env("RUST_LOG", "info")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn relay binary");
        let stderr = child.stderr.take().expect("relay stderr");
        let log_lines = Arc::new(Mutex::new(Vec::new()));
        let captured_logs = log_lines.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut ready = Some(ready_tx);
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                captured_logs.lock().unwrap().push(line.clone());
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
            auth_file,
            log_lines,
        }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    fn rewrite_auth_file(&self, policy: &str) {
        let path = self.auth_file.as_ref().expect("relay started without auth");
        fs::write(path, policy).expect("rewrite auth policy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .expect("set auth policy permissions");
        }
    }

    #[cfg(unix)]
    fn set_auth_file_mode(&self, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.auth_file.as_ref().expect("relay started without auth");
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .expect("set auth policy permissions");
    }

    #[cfg(unix)]
    fn send_sighup(&self) {
        let status = Command::new("kill")
            .arg("-HUP")
            .arg(self.child.id().to_string())
            .status()
            .expect("send SIGHUP to relay");
        assert!(status.success(), "kill -HUP failed");
    }

    fn log_count(&self, needle: &str) -> usize {
        self.log_lines
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.contains(needle))
            .count()
    }

    fn wait_for_log_count(&self, needle: &str, expected: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if self.log_count(needle) >= expected {
                return;
            }
            if Instant::now() >= deadline {
                let logs = self.log_lines.lock().unwrap().clone();
                panic!("timed out waiting for {expected} log lines containing {needle:?}: {logs:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(path) = &self.auth_file {
            let _ = fs::remove_file(path);
        }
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

fn token_entry(token: &[u8]) -> Entry {
    auth::bearer_parameter(token).expect("valid bearer token")
}

fn publish_namespace_request(
    request_id: u64,
    namespace: &[&[u8]],
    token: Option<&[u8]>,
) -> Vec<u8> {
    let mut parameters = Vec::new();
    if let Some(token) = token {
        parameters.push(token_entry(token));
    }
    control::encode_publish_namespace_with_parameters(request_id, namespace, &parameters)
        .unwrap()
}

fn publish_request(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    track_alias: u64,
    token: Option<&[u8]>,
) -> Vec<u8> {
    let mut parameters = vec![Entry {
        kind: params::FORWARD,
        value: Value::Uint8(1),
    }];
    if let Some(token) = token {
        parameters.push(token_entry(token));
    }
    control::encode_publish_with_parameters(
        request_id,
        namespace,
        track,
        track_alias,
        &parameters,
        &[],
    )
    .unwrap()
}

fn subscribe_request(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    token: Option<&[u8]>,
) -> Vec<u8> {
    let mut parameters = control::subscribe_parameters(
        control::LocationFilter::NextObject,
        &[],
        0,
        0,
        None,
    )
    .unwrap();
    if let Some(token) = token {
        parameters.push(token_entry(token));
    }
    control::encode_subscribe_with_parameters(request_id, namespace, track, &parameters).unwrap()
}

fn track_status_request(
    request_id: u64,
    namespace: &[&[u8]],
    track: &[u8],
    token: Option<&[u8]>,
) -> Vec<u8> {
    let mut parameters = Vec::new();
    if let Some(token) = token {
        parameters.push(token_entry(token));
    }
    control::encode_track_status_with_parameters(request_id, namespace, track, &parameters)
        .unwrap()
}

fn subscribe_namespace_request(
    request_id: u64,
    prefix: &[&[u8]],
    token: Option<&[u8]>,
) -> Vec<u8> {
    let mut parameters = Vec::new();
    if let Some(token) = token {
        parameters.push(token_entry(token));
    }
    control::encode_subscribe_namespace_with_parameters(request_id, prefix, &parameters).unwrap()
}

async fn request_response(client: &TestClient, message: &[u8]) -> Message {
    let (_send, mut recv) = open_request(&client.connection, message).await;
    read_response(&mut recv).await
}

fn assert_request_error(response: &Message, expected_code: u64) {
    assert_eq!(response.kind, control::REQUEST_ERROR);
    assert_eq!(
        control::parse_request_error(&response.payload)
            .unwrap()
            .code,
        expected_code
    );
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

#[tokio::test]
async fn managed_policy_enforces_tokens_scopes_and_alias_cache() {
    let relay = TestRelay::start_with_auth(
        "# rotation-style overlapping tokens are allowed\n\
         pub-video video-pub-token-0123 publish moqumoqu video\n\
         sub-video video-sub-token-0123 subscribe moqumoqu video\n\
         sub-audio audio-sub-token-0123 subscribe moqumoqu *\n\
         overlap overlap-secret-012345 publish moqumoqu video\n",
    );

    // Default-deny, malformed and unknown tokens.
    let client = TestClient::connect(&relay).await;
    let response = request_response(
        &client,
        &track_status_request(0, &[b"moqumoqu"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);

    let malformed = control::encode_subscribe_with_parameters(
        2,
        &[b"moqumoqu"],
        b"video",
        &[Entry {
            kind: params::AUTHORIZATION_TOKEN,
            value: Value::Bytes(vec![0x09]),
        }],
    )
    .unwrap();
    let response = request_response(&client, &malformed).await;
    assert_request_error(
        &response,
        control::request_error_code::MALFORMED_AUTH_TOKEN,
    );

    let response = request_response(
        &client,
        &track_status_request(4, &[b"moqumoqu"], b"video", Some(b"unknown-token-012345")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    client.close().await;

    // Scoped authorization, legacy track checks, and publish/subscribe ACLs.
    let publisher = TestClient::connect(&relay).await;
    let response = request_response(
        &publisher,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);
    let response = request_response(
        &publisher,
        &track_status_request(2, &[b"other"], b"video", Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let response = request_response(
        &publisher,
        &track_status_request(4, &[b"moqumoqu"], b"audio", Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let response = request_response(
        &publisher,
        &track_status_request(6, &[b"moqumoqu"], b"audio", Some(b"audio-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    // A track-scoped token cannot publish namespace-wide requests.
    let response = request_response(
        &publisher,
        &publish_namespace_request(8, &[b"moqumoqu"], Some(b"video-pub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let (publish_send, mut publish_recv) = open_request(
        &publisher.connection,
        &publish_request(10, &[b"moqumoqu"], b"video", 1, Some(b"video-pub-token-0123")),
    )
    .await;
    assert_eq!(read_response(&mut publish_recv).await.kind, control::REQUEST_OK);
    // A second, independently scoped token overlaps during rotation.
    let (overlap_send, mut overlap_recv) = open_request(
        &publisher.connection,
        &publish_request(12, &[b"moqumoqu"], b"video", 2, Some(b"overlap-secret-012345")),
    )
    .await;
    assert_eq!(read_response(&mut overlap_recv).await.kind, control::REQUEST_OK);

    let response = request_response(
        &publisher,
        &publish_request(14, &[b"moqumoqu"], b"video", 3, Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let response = request_response(
        &publisher,
        &publish_namespace_request(16, &[b"moqumoqu"], Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);

    // Track-scoped subscriber cannot widen to a namespace subscription.
    let response = request_response(
        &publisher,
        &subscribe_namespace_request(18, &[b"moqumoqu"], Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    // Wildcard operations namespaces work for the wildcard-track token.
    let (namespace_sub_send, mut namespace_sub_recv) = open_request(
        &publisher.connection,
        &subscribe_namespace_request(20, &[b"moqumoqu"], Some(b"audio-sub-token-0123")),
    )
    .await;
    assert_eq!(
        read_response(&mut namespace_sub_recv).await.kind,
        control::REQUEST_OK
    );

    let (subscribe_send, mut subscribe_recv) = open_request(
        &publisher.connection,
        &subscribe_request(22, &[b"moqumoqu"], b"video", Some(b"video-sub-token-0123")),
    )
    .await;
    assert_eq!(read_response(&mut subscribe_recv).await.kind, control::SUBSCRIBE_OK);
    let response = request_response(
        &publisher,
        &subscribe_request(24, &[b"moqumoqu"], b"audio", Some(b"video-sub-token-0123")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);

    // Token alias cache: register once, then authorize later requests with
    // USE_ALIAS in a fresh session without resending the token value.
    let alias_client = TestClient::connect(&relay).await;
    let mut register_parameters = control::subscribe_parameters(
        control::LocationFilter::NextObject,
        &[],
        0,
        0,
        None,
    )
    .unwrap();
    register_parameters.push(Entry {
        kind: params::AUTHORIZATION_TOKEN,
        value: Value::Bytes(
            auth::Token::register(9, auth::TOKEN_TYPE_BEARER, b"video-sub-token-0123")
                .encode()
                .unwrap(),
        ),
    });
    let subscribe = control::encode_subscribe_with_parameters(
        0,
        &[b"moqumoqu"],
        b"video",
        &register_parameters,
    )
    .unwrap();
    let (alias_sub_send, mut alias_sub_recv) = open_request(&alias_client.connection, &subscribe).await;
    assert_eq!(
        read_response(&mut alias_sub_recv).await.kind,
        control::SUBSCRIBE_OK
    );
    let use_alias = Entry {
        kind: params::AUTHORIZATION_TOKEN,
        value: Value::Bytes(auth::Token::use_alias(9).encode().unwrap()),
    };
    let status = control::encode_track_status_with_parameters(
        2,
        &[b"moqumoqu"],
        b"video",
        &[use_alias],
    )
    .unwrap();
    let response = request_response(&alias_client, &status).await;
    assert_eq!(response.kind, control::REQUEST_OK);

    let _ = (
        publish_send,
        overlap_send,
        namespace_sub_send,
        subscribe_send,
        alias_sub_send,
    );
    alias_client.close().await;
    publisher.close().await;
}

#[tokio::test]
async fn public_view_allows_anonymous_subscribe_only_in_configured_namespace() {
    let relay = TestRelay::start_with_auth_and_args(
        "publisher host-token-0123456789 publish moqumoqu *\n",
        &["--public-view", "moqumoqu"],
    );
    let anonymous = TestClient::connect(&relay).await;

    // Anonymous track-scoped read requests pass authorization but fail with
    // DOES_NOT_EXIST because no publisher has announced the track yet.
    let response = request_response(
        &anonymous,
        &subscribe_request(0, &[b"moqumoqu"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);
    let response = request_response(
        &anonymous,
        &track_status_request(2, &[b"moqumoqu"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    // Public viewing does not widen to other namespaces, namespace discovery,
    // publishing, or previously invalid tokens.
    let response = request_response(
        &anonymous,
        &subscribe_request(4, &[b"other"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let response = request_response(
        &anonymous,
        &subscribe_namespace_request(6, &[b"moqumoqu"], None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    let response = request_response(
        &anonymous,
        &publish_request(8, &[b"moqumoqu"], b"video", 1, None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);

    // A valid publish token still publishes normally.
    let response = request_response(
        &anonymous,
        &publish_request(
            10,
            &[b"moqumoqu"],
            b"video",
            2,
            Some(b"host-token-0123456789"),
        ),
    )
    .await;
    assert_eq!(response.kind, control::REQUEST_OK);

    anonymous.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn sighup_reloads_policy_and_closes_only_changed_token_sessions() {
    let relay =
        TestRelay::start_with_auth("old old-token-0123456789 publish,subscribe moqumoqu *\n");
    let old_client = TestClient::connect(&relay).await;
    let response = request_response(
        &old_client,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"old-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    // Adding an independent rotation token leaves the existing session alone.
    relay.rewrite_auth_file(
        "old old-token-0123456789 publish,subscribe moqumoqu *\n\
         new new-token-0123456789 publish,subscribe moqumoqu *\n",
    );
    relay.send_sighup();
    relay.wait_for_log_count("reloaded auth policy", 1, Duration::from_secs(2));
    let response = request_response(
        &old_client,
        &track_status_request(2, &[b"moqumoqu"], b"video", Some(b"old-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    let new_client = TestClient::connect(&relay).await;
    let response = request_response(
        &new_client,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"new-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    // Removing the old rule closes its existing session but keeps the new one.
    relay.rewrite_auth_file("new new-token-0123456789 publish,subscribe moqumoqu *\n");
    relay.send_sighup();
    relay.wait_for_log_count("reloaded auth policy", 2, Duration::from_secs(2));
    assert_closed(&old_client.connection, 0, b"AUTHORIZATION_RELOAD").await;
    let response = request_response(
        &new_client,
        &track_status_request(2, &[b"moqumoqu"], b"video", Some(b"new-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    let stale_client = TestClient::connect(&relay).await;
    let response = request_response(
        &stale_client,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"old-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    stale_client.close().await;

    // A malformed reload keeps the previous policy active.
    relay.rewrite_auth_file("this is not a valid policy line\n");
    relay.send_sighup();
    relay.wait_for_log_count("auth policy reload failed", 1, Duration::from_secs(2));

    let fresh_client = TestClient::connect(&relay).await;
    let response = request_response(
        &fresh_client,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"new-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);
    let stale_after_failure = TestClient::connect(&relay).await;
    let response = request_response(
        &stale_after_failure,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"old-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::UNAUTHORIZED);

    fresh_client.close().await;
    stale_after_failure.close().await;
    new_client.close().await;

    // A policy file readable by other users is rejected on reload too, while
    // the previous valid policy stays active.
    relay.rewrite_auth_file("new new-token-0123456789 publish,subscribe moqumoqu *\n");
    relay.set_auth_file_mode(0o644);
    relay.send_sighup();
    relay.wait_for_log_count("auth policy reload failed", 2, Duration::from_secs(2));
    let after_mode_failure = TestClient::connect(&relay).await;
    let response = request_response(
        &after_mode_failure,
        &track_status_request(0, &[b"moqumoqu"], b"video", Some(b"new-token-0123456789")),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);
    after_mode_failure.close().await;
}

#[tokio::test]
async fn auth_failure_window_closes_session_after_limit() {
    let relay = TestRelay::start_with_auth(
        "demo demo-token-0123456789 subscribe moqumoqu *\n",
    );
    let client = TestClient::connect(&relay).await;
    let wrong_token = b"wrong-token-0123456789";
    for index in 0..7u64 {
        let response = request_response(
            &client,
            &track_status_request(index * 2, &[b"moqumoqu"], b"video", Some(wrong_token)),
        )
        .await;
        assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    }
    // The eighth failure within the window triggers session close. The
    // offline close can race the final REQUEST_ERROR, so accept either.
    let (_last_send, mut last_recv) = open_request(
        &client.connection,
        &track_status_request(14, &[b"moqumoqu"], b"video", Some(wrong_token)),
    )
    .await;
    if let Ok(response) =
        read_message_timeout(&mut last_recv, Some(Duration::from_secs(2))).await
    {
        assert_request_error(&response, control::request_error_code::UNAUTHORIZED);
    }
    assert_closed(&client.connection, 0, b"TOO_MANY_AUTH_FAILURES").await;
}

#[tokio::test]
async fn max_sessions_rejects_extra_connections_and_frees_slots() {
    let relay = TestRelay::start_with_args(&["--max-sessions", "1"]);
    let first = TestClient::connect(&relay).await;
    let response = request_response(
        &first,
        &track_status_request(0, &[b"moqumoqu"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);

    let extra = raw_connect(&relay).await;
    assert_closed(&extra.connection, 0, b"TOO_MANY_SESSIONS").await;

    first.close().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let third = TestClient::connect(&relay).await;
    let response = request_response(
        &third,
        &track_status_request(0, &[b"moqumoqu"], b"video", None),
    )
    .await;
    assert_request_error(&response, control::request_error_code::DOES_NOT_EXIST);
    third.close().await;
}

#[test]
fn managed_auth_rejects_experimental_0rtt() {
    let fixture = fixture();
    let path = std::env::temp_dir().join(format!(
        "moqumoqu-auth-0rtt-{}-{}.txt",
        std::process::id(),
        NEXT_AUTH_FILE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(
        &path,
        "demo demo-token-0123456789 publish,subscribe moqumoqu *\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_relay"))
        .arg("--bind")
        .arg("127.0.0.1:0")
        .arg("--cert-file")
        .arg(&fixture.cert_pem)
        .arg("--key-file")
        .arg(&fixture.key_pem)
        .arg("--auth-file")
        .arg(&path)
        .arg("--enable-0rtt")
        .output()
        .expect("run relay with conflicting flags");
    let _ = fs::remove_file(&path);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot be combined"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
