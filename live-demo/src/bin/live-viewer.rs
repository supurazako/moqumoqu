//! Subscribe to a JPEG MOQT track and view it in a browser as MJPEG.

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use live_demo::{NAMESPACE, TRACK, connect_session, env_value};
use moqumoqu_client::session::{Session, SessionState};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::sleep,
};

#[derive(Clone)]
struct Frame {
    bytes: Vec<u8>,
}

struct Stats {
    frames: AtomicU64,
    last_bytes: AtomicU64,
    stream_clients: AtomicU64,
}

struct AppState {
    frames: watch::Sender<Option<Arc<Frame>>>,
    stats: Stats,
}

struct Args {
    relay: SocketAddr,
    cert: String,
    namespace: String,
    track: String,
    http_bind: SocketAddr,
}

fn parse_args() -> Result<Args, String> {
    let mut relay = env_value("QUIC_SERVER_ADDR");
    let mut cert = env_value("QUIC_SERVER_CERT_PATH");
    let mut namespace = NAMESPACE.to_string();
    let mut track = TRACK.to_string();
    let mut http_bind = "127.0.0.1:8090".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--relay" => relay = Some(value("--relay")?),
            "--cert" => cert = Some(value("--cert")?),
            "--namespace" => namespace = value("--namespace")?,
            "--track" => track = value("--track")?,
            "--http-bind" => http_bind = value("--http-bind")?,
            "--help" | "-h" => {
                println!(
                    "usage: live-viewer --relay <host:port> --cert <der> \
                     [--namespace demo] [--track live] [--http-bind 127.0.0.1:8090]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Args {
        relay: relay
            .ok_or("--relay or QUIC_SERVER_ADDR is required")?
            .parse()
            .map_err(|_| "invalid relay address")?,
        cert: cert.ok_or("--cert or QUIC_SERVER_CERT_PATH is required")?,
        namespace,
        track,
        http_bind: http_bind.parse().map_err(|_| "invalid --http-bind")?,
    })
}

async fn subscribe_loop(args: &Args, state: Arc<AppState>) {
    let cert_der = match std::fs::read(&args.cert) {
        Ok(cert) => cert,
        Err(error) => {
            log::error!("cannot read certificate: {error}");
            return;
        }
    };
    let auth_token = env_value("QUIC_AUTH_TOKEN").unwrap_or_default();
    let mut seq = 0u64;
    loop {
        let session: Session =
            match connect_session(args.relay, cert_der.clone(), &auth_token).await {
                Ok(session) => session,
                Err(error) => {
                    log::warn!("relay connect failed: {error}; retrying");
                    sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
        let subscription = loop {
            match session
                .subscribe(&[args.namespace.as_bytes()], args.track.as_bytes())
                .await
            {
                Ok(subscription) => break Some(subscription),
                Err(error) => {
                    if session.state() == SessionState::Disconnected {
                        log::warn!("session disconnected while subscribing: {error}");
                        break None;
                    }
                    log::info!("waiting for {}/{}: {error}", args.namespace, args.track);
                    sleep(Duration::from_millis(500)).await;
                }
            }
        };
        let Some(mut subscription) = subscription else {
            sleep(Duration::from_secs(1)).await;
            continue;
        };
        log::info!("subscribed to {}/{}", args.namespace, args.track);
        loop {
            match subscription.next_object().await {
                Ok(object) => {
                    seq += 1;
                    let frame = Arc::new(Frame {
                        bytes: object.payload,
                    });
                    state.stats.frames.store(seq, Ordering::Relaxed);
                    state
                        .stats
                        .last_bytes
                        .store(frame.bytes.len() as u64, Ordering::Relaxed);
                    let _ = state.frames.send(Some(frame));
                }
                Err(error) => {
                    log::warn!("subscription ended: {error}; retrying");
                    break;
                }
            }
        }
        sleep(Duration::from_secs(1)).await;
    }
}

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Moqumoqu live viewer</title>
<style>
body { margin: 0; background: #111; color: #eee; font-family: system-ui, sans-serif; text-align: center; }
h1 { font-size: 1.2rem; font-weight: 600; margin: 1rem; }
img { max-width: 95vw; max-height: 75vh; border: 1px solid #444; background: #000; }
#status { margin: 0.7rem; color: #9ca3af; font-variant-numeric: tabular-nums; }
</style>
</head>
<body>
<h1>Moqumoqu live viewer</h1>
<img src="/stream" alt="live stream">
<div id="status">waiting for frames...</div>
<script>
setInterval(async () => {
  try {
    const response = await fetch("/stats");
    document.getElementById("status").textContent = await response.text();
  } catch (_) {}
}, 1000);
</script>
</body>
</html>
"#;

async fn handle_stream(mut stream: TcpStream, state: Arc<AppState>) {
    state.stats.stream_clients.fetch_add(1, Ordering::Relaxed);
    let mut receiver = state.frames.subscribe();
    let header = "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).await.is_err() {
        state.stats.stream_clients.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    let mut current = receiver.borrow().clone();
    loop {
        if let Some(frame) = current.take() {
            let part_header = format!(
                "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                frame.bytes.len()
            );
            if stream.write_all(part_header.as_bytes()).await.is_err()
                || stream.write_all(&frame.bytes).await.is_err()
                || stream.write_all(b"\r\n").await.is_err()
                || stream.flush().await.is_err()
            {
                break;
            }
        }
        match tokio::time::timeout(Duration::from_secs(30), receiver.changed()).await {
            Ok(Ok(())) => current = receiver.borrow_and_update().clone(),
            _ => break,
        }
    }
    state.stats.stream_clients.fetch_sub(1, Ordering::Relaxed);
}

async fn handle_connection(mut stream: TcpStream, state: Arc<AppState>) {
    let mut buf = [0u8; 2048];
    let read = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
        Ok(Ok(read)) if read > 0 => read,
        _ => return,
    };
    let request = String::from_utf8_lossy(&buf[..read]);
    let mut parts = request.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");
    if method != "GET" {
        let _ = write_response(&mut stream, 405, "text/plain", b"method not allowed\n").await;
        return;
    }
    match path {
        "/" | "/index.html" => {
            let _ = write_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
            )
            .await;
        }
        "/stream" => handle_stream(stream, state).await,
        "/frame.jpg" => {
            let frame = state.frames.borrow().clone();
            match frame {
                Some(frame) => {
                    let _ = write_response(&mut stream, 200, "image/jpeg", &frame.bytes).await;
                }
                None => {
                    let _ = write_response(&mut stream, 503, "text/plain", b"no frame yet\n").await;
                }
            }
        }
        "/stats" => {
            let frames = state.stats.frames.load(Ordering::Relaxed);
            let last_bytes = state.stats.last_bytes.load(Ordering::Relaxed);
            let clients = state.stats.stream_clients.load(Ordering::Relaxed);
            let body = format!("frames={frames} last_bytes={last_bytes} clients={clients}\n");
            let _ = write_response(&mut stream, 200, "text/plain", body.as_bytes()).await;
        }
        _ => {
            let _ = write_response(&mut stream, 404, "text/plain", b"not found\n").await;
        }
    }
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    env_logger::init();
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("live-viewer: {error}");
            std::process::exit(1);
        }
    };
    let (frames, _) = watch::channel(None);
    let state = Arc::new(AppState {
        frames,
        stats: Stats {
            frames: AtomicU64::new(0),
            last_bytes: AtomicU64::new(0),
            stream_clients: AtomicU64::new(0),
        },
    });
    let listener = match TcpListener::bind(args.http_bind).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("live-viewer: cannot bind {}: {error}", args.http_bind);
            std::process::exit(1);
        }
    };
    log::info!("live viewer: http://{}/", args.http_bind);
    let subscribe_args = Args {
        relay: args.relay,
        cert: args.cert.clone(),
        namespace: args.namespace.clone(),
        track: args.track.clone(),
        http_bind: args.http_bind,
    };
    let subscribe_state = state.clone();
    tokio::spawn(async move {
        subscribe_loop(&subscribe_args, subscribe_state).await;
    });
    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                let state = state.clone();
                tokio::spawn(handle_connection(stream, state));
            }
            Err(error) => log::warn!("accept failed: {error}"),
        }
    }
}
