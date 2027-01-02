//! Local MOQT relay for the Bad Apple demo. The demo covers the draft-22
//! message set, cache/FETCH/discovery, multiple publishers, deduplication and
//! per-track upstream federation.

mod cache;
mod config;
mod filters;
mod policy;
mod session;
mod state;
mod upstream;

use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    env_logger::init();

    // The M5Stack crypto provider is stripped to X25519 and AES-128-GCM.
    // Match that profile so the ESP32 and the host tools use the same suite.
    #[allow(deprecated)]
    let mut provider = rustls::crypto::ring::default_provider();
    provider
        .cipher_suites
        .retain(|suite| suite.suite() == rustls::CipherSuite::TLS13_AES_128_GCM_SHA256);
    provider
        .kx_groups
        .retain(|group| group.name() == rustls::NamedGroup::X25519);
    provider
        .install_default()
        .expect("could not install the relay crypto provider");

    let mut bind = "0.0.0.0:14434".to_string();
    let mut cert_file = None;
    let mut key_file = None;
    let mut identity_dir = None;
    let mut cert_ip = None;
    let mut cert_http = None;
    let mut no_cert_http = false;
    let mut auth_file = None;
    let mut public_view = None;
    let mut upstream_addrs = Vec::new();
    let mut upstream_cert_file = None;
    let mut upstream_authority = "localhost".to_string();
    let mut publish_upstream = false;
    let mut enable_0rtt = false;
    let mut cache_objects = 600usize;
    let mut cache_bytes = 4 * 1024 * 1024usize;
    let mut cache_ttl_ms = 30_000u64;
    let mut max_sessions = 32usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs a value")?,
            "--cert-file" => cert_file = Some(args.next().ok_or("--cert-file needs a value")?),
            "--key-file" => key_file = Some(args.next().ok_or("--key-file needs a value")?),
            "--identity-dir" => {
                identity_dir = Some(PathBuf::from(
                    args.next().ok_or("--identity-dir needs a value")?,
                ));
            }
            "--cert-ip" => cert_ip = Some(args.next().ok_or("--cert-ip needs a value")?),
            "--cert-http" => {
                cert_http = Some(
                    args.next()
                        .ok_or("--cert-http needs an addr:port")?
                        .parse()
                        .map_err(|_| "--cert-http needs an addr:port")?,
                );
            }
            "--no-cert-http" => no_cert_http = true,
            "--auth-file" => auth_file = Some(args.next().ok_or("--auth-file needs a value")?),
            "--public-view" => {
                let value = args.next().ok_or("--public-view needs a namespace")?;
                public_view = Some(
                    policy::parse_public_view_namespace(&value)
                        .map_err(|error| format!("invalid --public-view: {error}"))?,
                );
            }
            "--upstream" => {
                upstream_addrs.push(
                    args.next()
                        .ok_or("--upstream needs a value")?
                        .parse()
                        .map_err(|_| "--upstream needs an addr:port")?,
                );
            }
            "--upstream-cert-file" => {
                upstream_cert_file = Some(args.next().ok_or("--upstream-cert-file needs a value")?);
            }
            "--upstream-authority" => {
                upstream_authority = args.next().ok_or("--upstream-authority needs a value")?;
            }
            "--publish-upstream" => publish_upstream = true,
            "--enable-0rtt" => enable_0rtt = true,
            "--cache-objects" => {
                cache_objects = args
                    .next()
                    .ok_or("--cache-objects needs a value")?
                    .parse()
                    .map_err(|_| "--cache-objects needs an integer")?;
            }
            "--cache-bytes" => {
                cache_bytes = args
                    .next()
                    .ok_or("--cache-bytes needs a value")?
                    .parse()
                    .map_err(|_| "--cache-bytes needs an integer")?;
            }
            "--cache-ttl-ms" => {
                cache_ttl_ms = args
                    .next()
                    .ok_or("--cache-ttl-ms needs a value")?
                    .parse()
                    .map_err(|_| "--cache-ttl-ms needs an integer")?;
            }
            "--max-sessions" => {
                max_sessions = args
                    .next()
                    .ok_or("--max-sessions needs a value")?
                    .parse()
                    .map_err(|_| "--max-sessions needs a positive integer")?;
            }
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }
    let bind_addr: SocketAddr = bind.parse()?;
    let identity_dir = identity_dir.or_else(|| {
        if cert_file.is_none() && key_file.is_none() {
            Some(PathBuf::from("relay-identity"))
        } else {
            None
        }
    });
    let (cert_file, key_file, _cert_der_file) = resolve_identity(
        cert_file.map(PathBuf::from),
        key_file.map(PathBuf::from),
        identity_dir,
        cert_ip.as_deref(),
        bind_addr,
    )?;
    let auth_policy = match auth_file.as_deref() {
        Some(path) => Some(Arc::new(
            policy::AuthPolicy::load(std::path::Path::new(path))
                .map_err(|error| format!("invalid --auth-file: {error}"))?,
        )),
        None => None,
    };
    if enable_0rtt && auth_file.is_some() {
        return Err(
            "--enable-0rtt cannot be combined with --auth-file (managed 0-RTT replay gating is not implemented)"
                .into(),
        );
    }
    if public_view.is_some() && auth_file.is_none() {
        return Err("--public-view requires --auth-file".into());
    }
    if publish_upstream && upstream_addrs.is_empty() {
        return Err("--publish-upstream requires --upstream".into());
    }
    if cache_objects == 0 || cache_bytes == 0 {
        return Err("--cache-objects and --cache-bytes must be greater than zero".into());
    }
    if max_sessions == 0 {
        return Err("--max-sessions must be greater than zero".into());
    }
    let cache_config = config::CacheConfig {
        max_objects: cache_objects,
        max_bytes: cache_bytes,
        ttl: (cache_ttl_ms > 0).then(|| std::time::Duration::from_millis(cache_ttl_ms)),
    };
    let upstreams = if upstream_addrs.is_empty() {
        Vec::new()
    } else {
        let cert_file =
            upstream_cert_file.ok_or("--upstream-cert-file is required with --upstream")?;
        let cert = CertificateDer::from(std::fs::read(cert_file)?);
        let client_config = upstream_client_config(cert)?;
        upstream_addrs
            .into_iter()
            .map(|addr| {
                Arc::new(config::UpstreamConfig {
                    addr,
                    authority: upstream_authority.clone(),
                    publish: publish_upstream,
                    client_config: client_config.clone(),
                })
            })
            .collect()
    };

    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(&cert_file)?.collect::<Result<_, _>>()?;
    let cert_der = Arc::new(
        certs
            .first()
            .ok_or("relay certificate file contains no certificate")?
            .as_ref()
            .to_vec(),
    );
    let key = PrivateKeyDer::from_pem_file(&key_file)?;
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    if enable_0rtt {
        tls.max_early_data_size = u32::MAX;
    }

    let quic = noq::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let server_config = noq::ServerConfig::with_crypto(Arc::new(quic));
    let endpoint = noq::Endpoint::server(server_config, bind_addr)?;
    let local_addr = endpoint.local_addr()?;
    log::info!(
        "relay listening on {} (ALPN {}, max sessions {})",
        local_addr,
        String::from_utf8_lossy(moqumoqu::ALPN),
        max_sessions
    );
    if !no_cert_http {
        let http_addr =
            cert_http.unwrap_or_else(|| SocketAddr::new(bind_addr.ip(), local_addr.port()));
        log::info!(
            "certificate setup code: {} (compare this in browser setup tools when the relay is on another computer)",
            setup_code(&cert_der)
        );
        match tokio::net::TcpListener::bind(http_addr).await {
            Ok(listener) => {
                log::info!(
                    "certificate HTTP on {} (GET /relay-cert.der)",
                    listener.local_addr()?
                );
                let display_ip = if http_addr.ip().is_unspecified() {
                    detect_local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
                } else {
                    http_addr.ip()
                };
                log::info!(
                    "certificate download URL: http://{}:{}/relay-cert.der",
                    display_ip,
                    http_addr.port()
                );
                if http_addr.ip().is_unspecified() || http_addr.ip().is_loopback() {
                    log::info!(
                        "provisioner (open on this computer): http://127.0.0.1:{}/provision",
                        http_addr.port()
                    );
                }
                tokio::spawn(serve_cert_http(listener, cert_der));
            }
            Err(error) => {
                log::warn!(
                    "certificate HTTP listener on {http_addr} failed: {error} (pass --cert-http <addr:port> or --no-cert-http)"
                );
            }
        }
    }

    let state = Arc::new(tokio::sync::RwLock::new(state::RelayState::new()));
    {
        let mut state = state.write().await;
        state.set_upstreams(upstreams);
        state.set_cache_config(cache_config);
        state.set_max_sessions(max_sessions);
        if let Some(policy) = auth_policy {
            log::info!(
                "scoped token authorization enabled: {} rules, default deny",
                policy.rule_count()
            );
            state.set_auth_policy(Some(policy));
        } else {
            log::info!("no --auth-file: anonymous local demo mode");
        }
        if let Some(prefix) = public_view {
            let label = prefix
                .iter()
                .map(|field| String::from_utf8_lossy(field).into_owned())
                .collect::<Vec<_>>()
                .join("/");
            log::info!(
                "public viewing enabled: anonymous subscribe allowed for namespace prefix {label}"
            );
            state.set_public_view(Some(prefix));
        }
    }
    if let Some(path) = auth_file.as_ref() {
        spawn_auth_reload(PathBuf::from(path), state.clone());
    }
    let (reconnect_tx, mut reconnect_rx) = tokio::sync::mpsc::unbounded_channel();
    state.write().await.set_reconnect_sender(reconnect_tx);
    let reconnect_state = state.clone();
    tokio::spawn(async move {
        while let Some((track, session_id)) = reconnect_rx.recv().await {
            upstream::reconnect_track(reconnect_state.clone(), track, session_id).await;
        }
    });
    let prune_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            prune_state.write().await.prune_caches();
        }
    });
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                log::info!("connection from {}", incoming.remote_address());
                let connecting = match incoming.accept() {
                    Ok(connecting) => connecting,
                    Err(error) => {
                        log::warn!("QUIC accept failed: {error}");
                        continue;
                    }
                };
                let (connection, zero_rtt) = if enable_0rtt {
                    match connecting.into_0rtt() {
                        Ok((connection, accepted)) => {
                            tokio::spawn(async move {
                                log::debug!("0-RTT early data accepted={}", accepted.await);
                            });
                            (connection, true)
                        }
                        Err(connecting) => match connecting.await {
                            Ok(connection) => (connection, false),
                            Err(error) => {
                                log::warn!("QUIC handshake failed: {error}");
                                continue;
                            }
                        },
                    }
                } else {
                    match connecting.await {
                        Ok(connection) => (connection, false),
                        Err(error) => {
                            log::warn!("QUIC handshake failed: {error}");
                            continue;
                        }
                    }
                };
                let state = state.clone();
                tokio::spawn(async move {
                    if let Err(error) = session::handle_connection(connection, state, zero_rtt).await {
                        log::warn!("session ended: {error}");
                    }
                });
            }
            _ = &mut shutdown => {
                log::info!("shutting down: sending GOAWAY");
                state::send_goaway_all(&state).await;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                endpoint.close(0u32.into(), b"shutdown");
                break;
            }
        }
    }

    Ok(())
}

#[cfg(unix)]
fn spawn_auth_reload(path: PathBuf, state: state::Shared) {
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};

        let mut hangup = match signal(SignalKind::hangup()) {
            Ok(signal) => signal,
            Err(error) => {
                log::warn!("cannot listen for SIGHUP auth policy reload: {error}");
                return;
            }
        };
        while hangup.recv().await.is_some() {
            let new_policy = match policy::AuthPolicy::load(&path) {
                Ok(policy) => Arc::new(policy),
                Err(error) => {
                    log::warn!("auth policy reload failed: {error}; keeping existing policy");
                    continue;
                }
            };
            let old_policy = state.read().await.auth_policy();
            {
                let mut guard = state.write().await;
                guard.set_auth_policy(Some(new_policy.clone()));
            }
            if let Some(old_policy) = old_policy {
                let sessions = state.read().await.auth_sessions();
                for (session_id, connection, tokens) in sessions {
                    let tokens = tokens.lock().await.clone();
                    let still_allowed = tokens
                        .iter()
                        .all(|token| old_policy.same_token_rule(&new_policy, token));
                    if !still_allowed {
                        log::info!(
                            "session {session_id}: closing because its auth token rule changed or was removed"
                        );
                        connection.close(0u32.into(), b"AUTHORIZATION_RELOAD");
                    }
                }
            }
            log::info!(
                "reloaded auth policy from {}: {} rules",
                path.display(),
                new_policy.rule_count()
            );
        }
    });
}

#[cfg(not(unix))]
fn spawn_auth_reload(path: PathBuf, state: state::Shared) {
    let _ = (path, state);
    log::warn!("SIGHUP auth policy reload is only supported on Unix");
}

fn setup_code(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(der);
    let hex: String = digest[..5]
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    format!("{}-{}", &hex[..5], &hex[5..])
}

const PROVISION_HTML: &str =
    include_str!("../../../arduino/Moqumoqu/tools/provision.html");
const CONFIG_GENERATOR_HTML: &str =
    include_str!("../../../arduino/Moqumoqu/tools/moqumoqu-config-generator.html");
const TOOLS_INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Moqumoqu relay tools</title>
<h1>Moqumoqu relay tools</h1>
<ul>
<li><a href="/provision">USB provisioner</a> (open on the relay computer)</li>
<li><a href="/config-generator">Sketch generator</a></li>
<li><a href="/relay-cert.der">Relay certificate (DER)</a></li>
</ul>
</html>
"#;

async fn serve_cert_http(listener: tokio::net::TcpListener, der: Arc<Vec<u8>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    loop {
        let Ok((mut stream, _peer)) = listener.accept().await else {
            break;
        };
        let der = der.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            let read =
                tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut buf))
                    .await;
            let Ok(Ok(n)) = read else {
                return;
            };
            let request = String::from_utf8_lossy(&buf[..n]);
            let mut parts = request.lines().next().unwrap_or("").split_whitespace();
            let method = parts.next().unwrap_or("");
            let path = parts.next().unwrap_or("");
            let path = path.split('?').next().unwrap_or("");
            let (status, content_type, body): (&str, &str, &[u8]) = match (method, path) {
                ("GET", "/relay-cert.der") => {
                    ("200 OK", "application/pkix-cert", der.as_slice())
                }
                ("GET", "/provision" | "/provision.html") => (
                    "200 OK",
                    "text/html; charset=utf-8",
                    PROVISION_HTML.as_bytes(),
                ),
                (
                    "GET",
                    "/config-generator"
                    | "/config-generator.html"
                    | "/moqumoqu-config-generator.html",
                ) => (
                    "200 OK",
                    "text/html; charset=utf-8",
                    CONFIG_GENERATOR_HTML.as_bytes(),
                ),
                ("GET", "/") => (
                    "200 OK",
                    "text/html; charset=utf-8",
                    TOOLS_INDEX_HTML.as_bytes(),
                ),
                ("OPTIONS", _) => ("204 No Content", "text/plain", b""),
                _ => ("404 Not Found", "text/plain", b"not found\n"),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nAccess-Control-Allow-Private-Network: true\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.shutdown().await;
        });
    }
}

async fn shutdown_signal() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        log::error!("could not listen for Ctrl-C: {error}");
    }
}

fn upstream_client_config(
    cert: CertificateDer<'static>,
) -> Result<noq::ClientConfig, Box<dyn Error + Send + Sync>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert)?;
    let mut tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![moqumoqu::ALPN.to_vec()];
    tls.enable_early_data = true;
    let quic = noq::crypto::rustls::QuicClientConfig::try_from(tls)?;
    Ok(noq::ClientConfig::new(Arc::new(quic)))
}

fn resolve_identity(
    cert_file: Option<PathBuf>,
    key_file: Option<PathBuf>,
    identity_dir: Option<PathBuf>,
    cert_ip: Option<&str>,
    bind_addr: SocketAddr,
) -> Result<(PathBuf, PathBuf, Option<PathBuf>), Box<dyn Error + Send + Sync>> {
    let (cert_path, key_path, der_path) = match (cert_file, key_file, identity_dir) {
        (Some(cert), Some(key), _) => (cert, key, None),
        (None, None, Some(dir)) => (
            dir.join("relay-cert.pem"),
            dir.join("relay-key.pem"),
            Some(dir.join("relay-cert.der")),
        ),
        (Some(_), None, _) | (None, Some(_), _) => {
            return Err("--cert-file and --key-file must be provided together".into());
        }
        (None, None, None) => {
            return Err("--cert-file/--key-file or --identity-dir is required".into());
        }
    };
    let cert_exists = cert_path.exists();
    let key_exists = key_path.exists();
    if cert_exists && key_exists {
        let der_path = der_path.or_else(|| Some(cert_path.with_extension("der")));
        if let Some(der_path) = der_path.as_ref() {
            if !der_path.exists() {
                let certs: Vec<CertificateDer<'static>> =
                    CertificateDer::pem_file_iter(&cert_path)?.collect::<Result<_, _>>()?;
                let first = certs
                    .first()
                    .ok_or("relay certificate file contains no certificate")?;
                write_identity_file(der_path, first.as_ref(), false)?;
            }
        }
        return Ok((cert_path, key_path, der_path));
    }
    if cert_exists || key_exists {
        return Err(format!(
            "incomplete relay identity: both {} and {} must exist",
            cert_path.display(),
            key_path.display()
        )
        .into());
    }
    let ip = if let Some(value) = cert_ip {
        value
            .parse::<IpAddr>()
            .map_err(|_| format!("invalid --cert-ip: {value}"))?
    } else if !bind_addr.ip().is_unspecified() {
        bind_addr.ip()
    } else {
        detect_local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
    };
    let names = vec!["localhost".to_string(), ip.to_string()];
    // Keep the auto-generated identity ECDSA P-256: the ESP32/Tab5 client
    // provider is built with rustls-rustcrypto's `p256` feature only.
    let signing_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let params = rcgen::CertificateParams::new(names)?;
    let cert = params.self_signed(&signing_key)?;
    write_identity_file(&key_path, signing_key.serialize_pem().as_bytes(), true)?;
    write_identity_file(&cert_path, cert.pem().as_bytes(), false)?;
    let der_path = der_path.or_else(|| Some(cert_path.with_extension("der")));
    if let Some(der_path) = der_path.as_ref() {
        write_identity_file(der_path, cert.der().as_ref(), false)?;
    }
    log::info!(
        "generated relay identity: {} and {} (SAN DNS:localhost, IP:{})",
        key_path.display(),
        cert_path.display(),
        ip
    );
    if let Some(der_path) = der_path.as_ref() {
        log::info!("device pin certificate: {}", der_path.display());
    }
    Ok((cert_path, key_path, der_path))
}

fn detect_local_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

fn write_identity_file(path: &Path, contents: &[u8], private: bool) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, contents)?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn print_usage() {
    eprintln!(
        "usage: relay [--cert-file <pem> --key-file <pem> | --identity-dir <dir>] \
         [--cert-ip <ip>] [--bind <addr:port>] \
         [--cert-http <addr:port>] [--no-cert-http] \
         [--auth-file <path>] [--public-view <namespace>] \
         [--upstream <addr:port>]... --upstream-cert-file <der> \
         [--upstream-authority <name>] [--publish-upstream] \
         [--cache-objects <n>] [--cache-bytes <n>] [--cache-ttl-ms <ms>] \
         [--max-sessions <n>] [--enable-0rtt]"
    );
}

#[cfg(test)]
mod tests {
    use super::resolve_identity;
    use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256};

    #[test]
    fn generated_identity_uses_p256_for_esp_clients() {
        let dir = std::env::temp_dir().join(format!(
            "moqumoqu-relay-identity-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (_cert_path, key_path, _der_path) = resolve_identity(
            None,
            None,
            Some(dir.clone()),
            Some("127.0.0.1"),
            "127.0.0.1:14434".parse().expect("valid bind address"),
        )
        .expect("generate relay identity");
        let pem = std::fs::read_to_string(&key_path).expect("read generated key");
        let key = KeyPair::from_pem(&pem).expect("parse generated key");
        assert_eq!(key.algorithm(), &PKCS_ECDSA_P256_SHA256);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
