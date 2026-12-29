//! Publish a generated JPEG test pattern to a MOQT track.

use std::{error::Error, net::SocketAddr, time::Duration};

use live_demo::{NAMESPACE, TRACK, connect_session, encode_test_frame, env_value};
use moqumoqu_client::session::{Session, TrackPublisher};
use tokio::time::{Instant, MissedTickBehavior};

struct Args {
    relay: SocketAddr,
    cert: String,
    namespace: String,
    track: String,
    width: u32,
    height: u32,
    fps: f64,
    frames: Option<u64>,
}

fn parse_args() -> Result<Args, String> {
    let mut relay = env_value("QUIC_SERVER_ADDR");
    let mut cert = env_value("QUIC_SERVER_CERT_PATH");
    let mut namespace = NAMESPACE.to_string();
    let mut track = TRACK.to_string();
    let mut width = 320u32;
    let mut height = 180u32;
    let mut fps = 10.0f64;
    let mut frames = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--relay" => relay = Some(value("--relay")?),
            "--cert" => cert = Some(value("--cert")?),
            "--namespace" => namespace = value("--namespace")?,
            "--track" => track = value("--track")?,
            "--width" => width = value("--width")?.parse().map_err(|_| "invalid --width")?,
            "--height" => height = value("--height")?.parse().map_err(|_| "invalid --height")?,
            "--fps" => fps = value("--fps")?.parse().map_err(|_| "invalid --fps")?,
            "--frames" => {
                frames = Some(value("--frames")?.parse().map_err(|_| "invalid --frames")?)
            }
            "--help" | "-h" => {
                println!(
                    "usage: live-publisher --relay <host:port> --cert <der> \
                     [--namespace demo] [--track live] [--width 320] [--height 180] \
                     [--fps 10] [--frames n]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if width == 0 || height == 0 {
        return Err("width and height must be positive".to_string());
    }
    if !(fps > 0.0 && fps <= 60.0) {
        return Err("fps must be in (0, 60]".to_string());
    }
    Ok(Args {
        relay: relay
            .ok_or("--relay or QUIC_SERVER_ADDR is required")?
            .parse()
            .map_err(|_| "invalid relay address")?,
        cert: cert.ok_or("--cert or QUIC_SERVER_CERT_PATH is required")?,
        namespace,
        track,
        width,
        height,
        fps,
        frames,
    })
}

async fn run(args: Args) -> Result<(), Box<dyn Error + Send + Sync>> {
    let cert_der = std::fs::read(&args.cert)?;
    let auth_token = env_value("QUIC_AUTH_TOKEN").unwrap_or_default();
    let session: Session = connect_session(args.relay, cert_der, &auth_token).await?;
    let publisher: TrackPublisher = session
        .publish_track(&[args.namespace.as_bytes()], args.track.as_bytes())
        .await?;
    log::info!(
        "publishing {}x{} at {} fps on {}/{} to {}",
        args.width,
        args.height,
        args.fps,
        args.namespace,
        args.track,
        args.relay
    );
    let mut interval = tokio::time::interval(Duration::from_secs_f64(1.0 / args.fps));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let started = Instant::now();
    let mut published = 0u64;
    loop {
        interval.tick().await;
        if args.frames.is_some_and(|limit| published >= limit) {
            break;
        }
        let jpeg = encode_test_frame(args.width, args.height, published)?;
        let group = publisher.publish_object(&jpeg).await?;
        published += 1;
        if published == 1 || published % (args.fps.max(1.0) as u64) == 0 {
            log::info!(
                "frame {published} ({} bytes, group {group}, {:.1}s)",
                jpeg.len(),
                started.elapsed().as_secs_f64()
            );
        }
    }
    log::info!("published {published} frames");
    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    env_logger::init();
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("live-publisher: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = run(args).await {
        eprintln!("live-publisher: {error}");
        std::process::exit(1);
    }
}
