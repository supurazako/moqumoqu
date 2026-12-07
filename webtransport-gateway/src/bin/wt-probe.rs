//! Minimal MOQT-over-WebTransport probe for the local gateway.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use moqumoqu::{control, data, datagram, varint};
use web_transport_noq::proto::ConnectRequest;
use web_transport_noq::{ClientBuilder, RecvStream};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    env_logger::init();
    let mut url = "https://127.0.0.1:14435/".to_string();
    let mut seconds = 4u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--url" => url = args.next().ok_or("--url needs a value")?,
            "--seconds" => {
                seconds = args
                    .next()
                    .ok_or("--seconds needs a value")?
                    .parse()
                    .map_err(|_| "--seconds needs an integer")?
            }
            "--help" | "-h" => {
                println!("usage: wt-probe [--url https://127.0.0.1:14435/] [--seconds 4]");
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }

    let client = ClientBuilder::new()
        .dangerous()
        .with_no_certificate_verification()?;
    let request =
        ConnectRequest::new(url::Url::parse(&url)?).with_protocol("moqt-22");
    let session = client.connect(request).await?;
    println!(
        "WebTransport connected, protocol {:?}",
        session.protocol()
    );

    let mut control = session.open_uni().await?;
    control
        .write_all(&control::encode_setup(b"/", b"localhost"))
        .await?;
    let mut server_control = session.accept_uni().await?;
    let (kind, _) = read_message(&mut server_control).await?;
    if kind != control::SETUP {
        return Err(format!("expected SETUP, got {kind:#x}").into());
    }
    println!("MOQT SETUP ok");

    let (mut send, mut recv) = session.open_bi().await?;
    send.write_all(&control::encode_subscribe(0, &[b"moqumoqu"], b"video"))
        .await?;
    let (kind, payload) = read_message(&mut recv).await?;
    if kind != control::SUBSCRIBE_OK {
        return Err(format!("SUBSCRIBE rejected: {kind:#x}").into());
    }
    let alias = control::parse_subscribe_ok(&payload)?;
    println!("SUBSCRIBE_OK alias {alias}");

    let stream_frames = Arc::new(AtomicU64::new(0));
    let counter_session = session.clone();
    let counter_frames = stream_frames.clone();
    tokio::spawn(async move {
        loop {
            let Ok(mut recv) = counter_session.accept_uni().await else {
                break;
            };
            let count = read_subgroup_stream(&mut recv, alias).await;
            if count > 0 {
                counter_frames.fetch_add(count, Ordering::Relaxed);
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut datagram_frames = 0u64;
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), session.read_datagram()).await {
            Ok(Ok(data)) => {
                if let Ok((parsed, _)) = datagram::parse_datagram(&data)
                    && parsed.track_alias == alias
                    && parsed.payload.is_some()
                {
                    datagram_frames += 1;
                }
            }
            Ok(Err(_)) => break,
            Err(_) => {}
        }
    }
    let stream_frames = stream_frames.load(Ordering::Relaxed);
    let frames = datagram_frames + stream_frames;
    println!(
        "received {frames} video frame(s) ({datagram_frames} datagram, {stream_frames} stream)"
    );
    if frames == 0 {
        return Err("no video frames arrived through the gateway".into());
    }
    let _ = control.finish();
    Ok(())
}

async fn read_subgroup_stream(recv: &mut RecvStream, alias: u64) -> u64 {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match recv.read(&mut chunk).await {
            Ok(Some(n)) if n > 0 => buffer.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    let Ok((header, header_len)) = data::parse_subgroup_header(&buffer) else {
        return 0;
    };
    if header.track_alias != alias {
        return 0;
    }
    let mut offset = header_len;
    let mut previous = None;
    let mut count = 0;
    while offset < buffer.len() {
        let Ok((object, used)) = data::parse_object(&buffer[offset..], previous, header.has_properties)
        else {
            break;
        };
        if object.payload.is_some() {
            count += 1;
        }
        previous = Some(object.object_id);
        offset += used;
    }
    if count > 0 {
        println!("subgroup stream alias {alias}: {count} object(s)");
    }
    count
}

async fn read_message(
    recv: &mut RecvStream,
) -> Result<(u64, Vec<u8>), Box<dyn Error + Send + Sync>> {
    let mut kind_bytes = Vec::new();
    let kind = loop {
        let mut byte = [0u8; 1];
        recv.read_exact(&mut byte).await?;
        kind_bytes.push(byte[0]);
        if let Ok((kind, _)) = varint::get(&kind_bytes) {
            break kind;
        }
        if kind_bytes.len() >= 9 {
            return Err("invalid message type".into());
        }
    };
    let mut length = [0u8; 2];
    recv.read_exact(&mut length).await?;
    let length = u16::from_be_bytes(length) as usize;
    let mut payload = vec![0u8; length];
    recv.read_exact(&mut payload).await?;
    Ok((kind, payload))
}
