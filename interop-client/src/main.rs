//! A small test client for the moq-interop-runner interface.
//!
//! Speaks MOQT draft-22 over raw QUIC and prints TAP version 14 results.
//! Only `moqt://` relays are supported; WebTransport is not implemented.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use noq::{Connection, Endpoint, RecvStream, SendStream};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use tokio::time::timeout;

const TESTS: [&str; 7] = [
    "setup-only",
    "announce-only",
    "publish-namespace-done",
    "subscribe-error",
    "rendezvous-timeout",
    "announce-subscribe",
    "subscribe-before-announce",
];

const TEST_NAMESPACE: [&[u8]; 2] = [b"moq-test", b"interop"];
const TEST_TRACK: &[u8] = b"test-track";

struct Args {
    relay: String,
    test: Option<String>,
    list: bool,
    tls_disable_verify: bool,
}

fn parse_args() -> Args {
    let mut relay = std::env::var("RELAY_URL").unwrap_or_else(|_| "https://localhost:4443".into());
    let mut test = std::env::var("TESTCASE").ok();
    let mut list = false;
    let mut tls_disable_verify = std::env::var("TLS_DISABLE_VERIFY").is_ok_and(|value| value == "1");

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-r" | "--relay" => relay = args.next().expect("--relay needs a URL"),
            "-t" | "--test" => test = Some(args.next().expect("--test needs a name")),
            "-l" | "--list" => list = true,
            "-v" | "--verbose" => {}
            "--tls-disable-verify" => tls_disable_verify = true,
            other => panic!("unknown argument: {other}"),
        }
    }

    Args {
        relay,
        test,
        list,
        tls_disable_verify,
    }
}

#[derive(Clone)]
struct Relay {
    authority: String,
    host: String,
    port: u16,
}

fn parse_relay(url: &str) -> Result<Relay, String> {
    let rest = url
        .strip_prefix("moqt://")
        .ok_or("only moqt:// relays are supported (WebTransport is not implemented)")?;
    let authority = rest.split('/').next().unwrap_or(rest);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| "invalid relay port")?),
        None => (authority, 443),
    };
    if host.is_empty() {
        return Err("missing relay host".into());
    }
    Ok(Relay {
        authority: authority.to_string(),
        host: host.to_string(),
        port,
    })
}

struct Session {
    endpoint: Endpoint,
    connection: Connection,
    _control_send: SendStream,
    _control_recv: RecvStream,
}

impl Session {
    async fn close(self) {
        self.connection.close(0u32.into(), b"done");
        let _ = timeout(Duration::from_secs(1), self.endpoint.wait_idle()).await;
    }
}

async fn connect(relay: &Relay, insecure: bool) -> Result<Session, String> {
    // ring is enough for the interop relays; post-quantum key exchange is not required.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = if insecure {
        rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|error| error.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerification(provider)))
            .with_no_client_auth()
    } else {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|error| error.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth()
    };
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];

    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let client_config = noq::ClientConfig::new(Arc::new(quic));

    let endpoint = Endpoint::client("0.0.0.0:0".parse().unwrap()).map_err(|e| e.to_string())?;
    endpoint.set_default_client_config(client_config);

    let address = format!("{}:{}", relay.host, relay.port)
        .parse()
        .map_err(|_| "invalid relay address")?;
    let connecting = endpoint
        .connect(address, &relay.host)
        .map_err(|error| error.to_string())?;
    let connection = timeout(Duration::from_secs(5), connecting)
        .await
        .map_err(|_| "connection timed out".to_string())?
        .map_err(|error| error.to_string())?;

    let mut control_send = connection
        .open_uni()
        .await
        .map_err(|error| error.to_string())?;
    control_send
        .write_all(&moqumoqu::control::encode_setup(
            b"/",
            relay.authority.as_bytes(),
        ))
        .await
        .map_err(|error| error.to_string())?;

    let mut control_recv = timeout(Duration::from_secs(2), connection.accept_uni())
        .await
        .map_err(|_| "timed out waiting for the server control stream".to_string())?
        .map_err(|error| error.to_string())?;
    let setup = read_message(&mut control_recv, Duration::from_secs(2)).await?;
    if setup.kind != moqumoqu::control::SETUP {
        return Err(format!("expected SETUP, got {:#x}", setup.kind));
    }

    Ok(Session {
        endpoint,
        connection,
        _control_send: control_send,
        _control_recv: control_recv,
    })
}

struct Message {
    kind: u64,
    payload: Vec<u8>,
}

async fn read_message(recv: &mut RecvStream, limit: Duration) -> Result<Message, String> {
    let mut buffer = Vec::new();
    let deadline = Instant::now() + limit;
    loop {
        if let Ok(message) = moqumoqu::control::parse_message(&buffer) {
            return Ok(Message {
                kind: message.kind,
                payload: message.payload.to_vec(),
            });
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("timed out waiting for a message".into());
        }
        let mut chunk = [0u8; 512];
        match timeout(remaining, recv.read(&mut chunk)).await {
            Ok(Ok(Some(n))) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            Ok(Ok(_)) => return Err("stream closed".into()),
            Ok(Err(error)) => return Err(error.to_string()),
            Err(_) => return Err("timed out waiting for a message".into()),
        }
    }
}

struct Outcome {
    passed: bool,
    message: Option<String>,
    duration_ms: u128,
}

async fn run_test(name: &str, relay: &Relay, insecure: bool) -> Outcome {
    let start = Instant::now();
    let result = timeout(Duration::from_secs(6), execute(name, relay, insecure)).await;
    let (passed, message) = match result {
        Ok(Ok(())) => (true, None),
        Ok(Err(error)) => (false, Some(error)),
        Err(_) => (false, Some("test timed out".into())),
    };
    Outcome {
        passed,
        message,
        duration_ms: start.elapsed().as_millis(),
    }
}

async fn execute(name: &str, relay: &Relay, insecure: bool) -> Result<(), String> {
    match name {
        "setup-only" => {
            let session = connect(relay, insecure).await?;
            session.close().await;
            Ok(())
        }
        "announce-only" => {
            let session = connect(relay, insecure).await?;
            let (mut send, mut recv) = session
                .connection
                .open_bi()
                .await
                .map_err(|error| error.to_string())?;
            send.write_all(&moqumoqu::control::encode_publish_namespace(
                0,
                &TEST_NAMESPACE,
            ))
            .await
            .map_err(|error| error.to_string())?;
            let response = read_message(&mut recv, Duration::from_secs(2)).await?;
            session.close().await;
            if response.kind != moqumoqu::control::REQUEST_OK {
                return Err(format!("expected REQUEST_OK, got {:#x}", response.kind));
            }
            moqumoqu::control::parse_request_ok(&response.payload)
                .map_err(|_| "malformed REQUEST_OK".to_string())?;
            Ok(())
        }
        "publish-namespace-done" => {
            let session = connect(relay, insecure).await?;
            let (mut send, mut recv) = session
                .connection
                .open_bi()
                .await
                .map_err(|error| error.to_string())?;
            send.write_all(&moqumoqu::control::encode_publish_namespace(
                0,
                &TEST_NAMESPACE,
            ))
            .await
            .map_err(|error| error.to_string())?;
            let response = read_message(&mut recv, Duration::from_secs(2)).await?;
            if response.kind != moqumoqu::control::REQUEST_OK {
                return Err(format!("expected REQUEST_OK, got {:#x}", response.kind));
            }
            send.reset(0u32.into()).map_err(|error| error.to_string())?;
            session.close().await;
            Ok(())
        }
        "subscribe-error" => {
            let session = connect(relay, insecure).await?;
            let (mut send, mut recv) = session
                .connection
                .open_bi()
                .await
                .map_err(|error| error.to_string())?;
            send.write_all(&moqumoqu::control::encode_subscribe(
                0,
                &[b"nonexistent", b"namespace"],
                TEST_TRACK,
            ))
            .await
            .map_err(|error| error.to_string())?;
            let response = read_message(&mut recv, Duration::from_secs(2)).await?;
            session.close().await;
            if response.kind == moqumoqu::control::REQUEST_ERROR {
                Ok(())
            } else {
                Err(format!(
                    "expected REQUEST_ERROR, got {:#x}",
                    response.kind
                ))
            }
        }
        "rendezvous-timeout" => {
            let session = connect(relay, insecure).await?;
            let (mut send, mut recv) = session
                .connection
                .open_bi()
                .await
                .map_err(|error| error.to_string())?;
            send.write_all(&moqumoqu::control::encode_subscribe_with_rendezvous_timeout(
                0,
                &[b"nonexistent", b"rendezvous"],
                TEST_TRACK,
                500,
            ))
            .await
            .map_err(|error| error.to_string())?;
            let response = read_message(&mut recv, Duration::from_secs(2)).await?;
            session.close().await;
            if response.kind != moqumoqu::control::REQUEST_ERROR {
                return Err(format!(
                    "expected REQUEST_ERROR, got {:#x}",
                    response.kind
                ));
            }
            let error = moqumoqu::control::parse_request_error(&response.payload)
                .map_err(|_| "malformed REQUEST_ERROR")?;
            if error.code == 0x02 {
                Ok(())
            } else {
                Err(format!(
                    "expected TIMEOUT (0x2), got {:#x} ({})",
                    error.code, error.reason
                ))
            }
        }
        "announce-subscribe" => announce_subscribe(relay, insecure).await,
        "subscribe-before-announce" => subscribe_before_announce(relay, insecure).await,
        other => Err(format!("unknown test: {other}")),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = parse_args();

    if args.list {
        for name in TESTS {
            println!("{name}");
        }
        return;
    }

    let selected: Vec<&str> = match &args.test {
        Some(name) if TESTS.contains(&name.as_str()) => vec![name.as_str()],
        Some(name) => {
            eprintln!("unsupported test: {name}");
            std::process::exit(127);
        }
        None => TESTS.to_vec(),
    };

    let relay = match parse_relay(&args.relay) {
        Ok(relay) => relay,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(127);
        }
    };

    println!("TAP version 14");
    println!("# moqumoqu interop-client {}", env!("CARGO_PKG_VERSION"));
    println!("# Relay: {}", args.relay);
    println!("1..{}", selected.len());

    let mut failed = 0;
    for (index, name) in selected.iter().enumerate() {
        let outcome = run_test(name, &relay, args.tls_disable_verify).await;
        let status = if outcome.passed { "ok" } else { "not ok" };
        println!("{status} {} - {name}", index + 1);
        println!("  ---");
        println!("  duration_ms: {}", outcome.duration_ms);
        if let Some(message) = &outcome.message {
            println!("  message: \"{}\"", yaml_escape(message));
        }
        println!("  ...");
        if !outcome.passed {
            failed += 1;
        }
    }

    std::process::exit(if failed == 0 { 0 } else { 1 });
}

async fn announce_subscribe(relay: &Relay, insecure: bool) -> Result<(), String> {
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();

    let publisher_relay = relay.clone();
    let publisher = tokio::spawn(async move {
        let session = connect(&publisher_relay, insecure).await?;
        let (mut send, mut recv) = session
            .connection
            .open_bi()
            .await
            .map_err(|error| error.to_string())?;
        send.write_all(&moqumoqu::control::encode_publish_namespace(
            0,
            &TEST_NAMESPACE,
        ))
        .await
        .map_err(|error| error.to_string())?;
        let response = read_message(&mut recv, Duration::from_secs(2)).await?;
        if response.kind != moqumoqu::control::REQUEST_OK {
            return Err(format!("expected REQUEST_OK, got {:#x}", response.kind));
        }
        let _ = ready_tx.send(());

        loop {
            let (mut send, mut recv) = match session.connection.accept_bi().await {
                Ok(streams) => streams,
                Err(_) => return Ok(()),
            };
            tokio::spawn(async move {
                if let Ok(message) = read_message(&mut recv, Duration::from_secs(2)).await {
                    if message.kind == moqumoqu::control::SUBSCRIBE {
                        let _ = send
                            .write_all(&moqumoqu::control::encode_subscribe_ok(1))
                            .await;
                        let mut buffer = [0u8; 64];
                        while let Ok(Some(n)) = recv.read(&mut buffer).await {
                            if n == 0 {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });

    let ready = timeout(Duration::from_secs(2), ready_rx)
        .await
        .map_err(|_| "publisher did not announce the namespace".to_string())?
        .map_err(|_| "publisher task stopped".to_string())?;
    let _ = ready;

    let session = connect(relay, insecure).await?;
    let (mut send, mut recv) = session
        .connection
        .open_bi()
        .await
        .map_err(|error| error.to_string())?;
    send.write_all(&moqumoqu::control::encode_subscribe(
        0,
        &TEST_NAMESPACE,
        TEST_TRACK,
    ))
    .await
    .map_err(|error| error.to_string())?;
    let response = read_message(&mut recv, Duration::from_secs(2)).await?;
    session.close().await;
    publisher.abort();

    match response.kind {
        moqumoqu::control::SUBSCRIBE_OK => Ok(()),
        moqumoqu::control::REQUEST_ERROR => {
            let error = moqumoqu::control::parse_request_error(&response.payload)
                .map_err(|_| "malformed REQUEST_ERROR".to_string())?;
            Err(format!(
                "SUBSCRIBE rejected: code {:#x} ({})",
                error.code, error.reason
            ))
        }
        kind => Err(format!("expected SUBSCRIBE_OK, got {kind:#x}")),
    }
}

async fn subscribe_before_announce(relay: &Relay, insecure: bool) -> Result<(), String> {
    let publisher_relay = relay.clone();
    let publisher = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let session = connect(&publisher_relay, insecure).await?;
        let (mut send, mut recv) = session
            .connection
            .open_bi()
            .await
            .map_err(|error| error.to_string())?;
        send.write_all(&moqumoqu::control::encode_publish_namespace(
            0,
            &TEST_NAMESPACE,
        ))
        .await
        .map_err(|error| error.to_string())?;
        let _ = read_message(&mut recv, Duration::from_secs(2)).await?;
        // Keep the announcement alive until the test ends.
        tokio::time::sleep(Duration::from_secs(4)).await;
        session.close().await;
        Ok::<(), String>(())
    });

    let session = connect(relay, insecure).await?;
    let (mut send, mut recv) = session
        .connection
        .open_bi()
        .await
        .map_err(|error| error.to_string())?;
    send.write_all(&moqumoqu::control::encode_subscribe(
        0,
        &TEST_NAMESPACE,
        TEST_TRACK,
    ))
    .await
    .map_err(|error| error.to_string())?;
    let response = read_message(&mut recv, Duration::from_secs(4)).await;
    session.close().await;
    publisher.abort();

    let response = response?;
    match response.kind {
        moqumoqu::control::SUBSCRIBE_OK => Ok(()),
        // The relay may reject instead of holding the subscription.
        moqumoqu::control::REQUEST_ERROR => Ok(()),
        kind => Err(format!("unexpected response {kind:#x}")),
    }
}

fn yaml_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ")
}

// Accepts any certificate. Only used with --tls-disable-verify for test relays.
#[derive(Debug)]
struct NoVerification(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for NoVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0
            .signature_verification_algorithms
            .supported_schemes()
    }
}
