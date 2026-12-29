//! Integration tests for the high-level `moqumoqu_client::session` API
//! against the real relay binary.

use std::{
    fs,
    io::{BufRead, BufReader},
    net::{SocketAddr, UdpSocket},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

use moqumoqu::control;
use moqumoqu_client::{
    connect::ConnectOptions,
    session::{Session, SessionError, SessionState},
    ClientProfile,
};
use noq::TransportConfig;
use rustls::pki_types::{pem::PemObject, CertificateDer};
use tokio::time::{sleep, timeout};

static NEXT_AUTH_FILE: AtomicU64 = AtomicU64::new(0);

struct TestRelay {
    child: Child,
    addr: SocketAddr,
    cert_der: Vec<u8>,
    auth_file: Option<PathBuf>,
}

impl TestRelay {
    fn start(auth_policy: Option<&str>) -> Self {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let cert_pem = fixture.join("test-cert.pem");
        let key_pem = fixture.join("test-only-key.pem");
        let cert_der = CertificateDer::from_pem_file(&cert_pem)
            .expect("load certificate")
            .as_ref()
            .to_vec();
        let socket = UdpSocket::bind("127.0.0.1:0").expect("reserve UDP port");
        let addr = socket.local_addr().expect("read UDP address");
        drop(socket);

        let auth_file = auth_policy.map(|policy| {
            let path = std::env::temp_dir().join(format!(
                "moqumoqu-session-auth-{}-{}.txt",
                std::process::id(),
                NEXT_AUTH_FILE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::write(&path, policy).expect("write auth policy");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                    .expect("set auth permissions");
            }
            path
        });
        let mut command = Command::new(env!("CARGO_BIN_EXE_relay"));
        command
            .arg("--bind")
            .arg(addr.to_string())
            .arg("--cert-file")
            .arg(&cert_pem)
            .arg("--key-file")
            .arg(&key_pem);
        if let Some(path) = &auth_file {
            command.arg("--auth-file").arg(path);
        }
        let mut child = command
            .env("RUST_LOG", "info")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn relay");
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
            panic!("relay did not start on {addr}");
        }
        Self {
            child,
            addr,
            cert_der,
            auth_file,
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

async fn connect_session(relay: &TestRelay, profile: ClientProfile<'_>) -> Session {
    Session::connect(ConnectOptions {
        server_addr: relay.addr,
        server_name: "localhost",
        profile,
        provider: ring_provider(),
        transport: TransportConfig::default(),
        handshake_timeout: Duration::from_secs(5),
    })
    .await
    .expect("connect session")
}

async fn receive_after_publish(
    publisher: &moqumoqu_client::session::TrackPublisher,
    subscription: &mut moqumoqu_client::session::Subscription,
    payload: &[u8],
) -> moqumoqu_client::session::ReceivedObject {
    timeout(Duration::from_secs(3), async {
        loop {
            publisher
                .publish_object(payload)
                .await
                .expect("publish object");
            if let Ok(Ok(object)) =
                timeout(Duration::from_millis(200), subscription.next_object()).await
            {
                return object;
            }
        }
    })
    .await
    .expect("timed out receiving published object")
}

#[tokio::test]
async fn session_publishes_and_subscribes_objects() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"vpl")
        .await
        .expect("publish track");
    assert_eq!(publisher.track_alias(), 1);

    let subscriber_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"vpl")
        .await
        .expect("subscribe track");
    let alias = subscription.track_alias();
    let object = receive_after_publish(&publisher, &mut subscription, b"hello session").await;
    assert_eq!(object.track_alias, alias);
    assert_eq!(object.payload, b"hello session");
}

#[tokio::test]
async fn session_routes_multiple_publishers_and_subscriptions() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let text_publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"vpl-text")
        .await
        .expect("publish text track");
    let audio_publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"vpl-audio")
        .await
        .expect("publish audio track");
    assert_ne!(text_publisher.track_alias(), audio_publisher.track_alias());

    let subscriber_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut text_subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"vpl-text")
        .await
        .expect("subscribe text track");
    let mut audio_subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"vpl-audio")
        .await
        .expect("subscribe audio track");
    assert_ne!(
        text_subscription.track_alias(),
        audio_subscription.track_alias()
    );

    let text_object =
        receive_after_publish(&text_publisher, &mut text_subscription, b"text payload").await;
    let audio_object =
        receive_after_publish(&audio_publisher, &mut audio_subscription, b"audio payload").await;
    assert_eq!(text_object.payload, b"text payload");
    assert_eq!(audio_object.payload, b"audio payload");
}

#[tokio::test]
async fn session_reports_disconnect_and_closes_subscriptions() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let _publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"vpl")
        .await
        .expect("publish track");
    let session = connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut subscription = session
        .subscribe(&[b"moqumoqu"], b"vpl")
        .await
        .expect("subscribe track");
    assert_eq!(session.state(), SessionState::Connected);

    session.close(1, b"test close");
    let reason = timeout(Duration::from_secs(2), session.wait_disconnected())
        .await
        .expect("disconnect notification");
    assert!(
        matches!(reason, noq::ConnectionError::LocallyClosed),
        "unexpected close reason: {reason:?}"
    );
    assert_eq!(session.state(), SessionState::Disconnected);

    let object = timeout(Duration::from_secs(2), subscription.next_object())
        .await
        .expect("subscription close notification");
    assert!(
        matches!(object, Err(SessionError::Closed)),
        "unexpected subscription result: {object:?}"
    );
}

#[tokio::test]
async fn session_supports_managed_tokens_and_rejects_unknown_scopes() {
    let relay = TestRelay::start(Some(
        "pub pub-token-0123456789 publish moqumoqu vpl\n\
         sub sub-token-0123456789 subscribe moqumoqu vpl\n",
    ));
    let publisher_session = connect_session(
        &relay,
        ClientProfile::managed(&relay.cert_der, b"pub-token-0123456789"),
    )
    .await;
    let publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"vpl")
        .await
        .expect("authorized publish");
    let subscriber_session = connect_session(
        &relay,
        ClientProfile::managed(&relay.cert_der, b"sub-token-0123456789"),
    )
    .await;
    let mut subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"vpl")
        .await
        .expect("authorized subscribe");
    let object = receive_after_publish(&publisher, &mut subscription, b"hello session").await;
    assert_eq!(object.payload, b"hello session");

    let wrong_session = connect_session(
        &relay,
        ClientProfile::managed(&relay.cert_der, b"wrong-token-0123456789"),
    )
    .await;
    let error = wrong_session
        .subscribe(&[b"moqumoqu"], b"vpl")
        .await
        .err()
        .expect("unknown token rejected");
    match error {
        SessionError::Rejected { code, .. } => {
            assert_eq!(code, control::request_error_code::UNAUTHORIZED);
        }
        other => panic!("expected Rejected(UNAUTHORIZED), got {other:?}"),
    }
}

#[tokio::test]
async fn session_publish_enforces_object_size_limit() {
    let relay = TestRelay::start(None);
    let options = ConnectOptions {
        server_addr: relay.addr,
        server_name: "localhost",
        profile: ClientProfile::local_pinned(&relay.cert_der),
        provider: ring_provider(),
        transport: TransportConfig::default(),
        handshake_timeout: Duration::from_secs(5),
    };
    let session = Session::connect_with_limits(options, 4, 64)
        .await
        .expect("connect session");
    let publisher = session
        .publish_track(&[b"moqumoqu"], b"vpl")
        .await
        .expect("publish track");
    sleep(Duration::from_millis(50)).await;
    let error = publisher
        .publish_object(b"12345")
        .await
        .expect_err("oversized object rejected");
    assert!(matches!(
        error,
        SessionError::ObjectTooLarge { len: 5, limit: 4 }
    ));
}

#[tokio::test]
async fn session_publishes_and_receives_group_objects() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"groups")
        .await
        .expect("publish track");
    let subscriber_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"groups")
        .await
        .expect("subscribe track");

    let group_id = publisher
        .publish_group(&[b"first".as_slice(), b"second".as_slice()])
        .await
        .expect("publish group");
    let first = timeout(Duration::from_secs(3), subscription.next_object())
        .await
        .expect("first object timeout")
        .expect("first object");
    let second = timeout(Duration::from_secs(3), subscription.next_object())
        .await
        .expect("second object timeout")
        .expect("second object");

    assert_eq!(first.group_id, group_id);
    assert_eq!(first.object_id, 0);
    assert_eq!(first.payload, b"first");
    assert_eq!(second.group_id, group_id);
    assert_eq!(second.object_id, 1);
    assert_eq!(second.payload, b"second");
}

#[tokio::test]
async fn session_fetches_cached_group() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"cached-groups")
        .await
        .expect("publish track");
    let subscriber_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut live = subscriber_session
        .subscribe(&[b"moqumoqu"], b"cached-groups")
        .await
        .expect("subscribe track");

    let group_id = publisher
        .publish_group(&[b"cached first".as_slice(), b"cached second".as_slice()])
        .await
        .expect("publish group");
    for expected in [0u64, 1u64] {
        let object = timeout(Duration::from_secs(3), live.next_object())
            .await
            .expect("live object timeout")
            .expect("live object");
        assert_eq!(object.group_id, group_id);
        assert_eq!(object.object_id, expected);
    }

    let fetched = subscriber_session
        .fetch_group(&[b"moqumoqu"], b"cached-groups", group_id)
        .await
        .expect("fetch cached group");
    assert_eq!(fetched.len(), 2);
    assert_eq!(fetched[0].group_id, group_id);
    assert_eq!(fetched[0].object_id, 0);
    assert_eq!(fetched[0].payload, b"cached first");
    assert_eq!(fetched[1].group_id, group_id);
    assert_eq!(fetched[1].object_id, 1);
    assert_eq!(fetched[1].payload, b"cached second");
}

#[tokio::test]
async fn session_pauses_and_resumes_forwarding() {
    let relay = TestRelay::start(None);
    let publisher_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let publisher = publisher_session
        .publish_track(&[b"moqumoqu"], b"pause-resume")
        .await
        .expect("publish track");
    let subscriber_session =
        connect_session(&relay, ClientProfile::local_pinned(&relay.cert_der)).await;
    let mut subscription = subscriber_session
        .subscribe(&[b"moqumoqu"], b"pause-resume")
        .await
        .expect("subscribe track");

    publisher
        .publish_object(b"before pause")
        .await
        .expect("publish before pause");
    let before = timeout(Duration::from_secs(3), subscription.next_object())
        .await
        .expect("before pause timeout")
        .expect("before pause object");
    assert_eq!(before.payload, b"before pause");

    subscription.set_forward(false).await.expect("pause");
    publisher
        .publish_object(b"while paused")
        .await
        .expect("publish while paused");
    assert!(
        timeout(Duration::from_millis(300), subscription.next_object())
            .await
            .is_err(),
        "paused subscription should not receive objects"
    );

    subscription.set_forward(true).await.expect("resume");
    publisher
        .publish_object(b"after resume")
        .await
        .expect("publish after resume");
    let after = timeout(Duration::from_secs(3), subscription.next_object())
        .await
        .expect("after resume timeout")
        .expect("after resume object");
    assert_eq!(after.payload, b"after resume");
}
