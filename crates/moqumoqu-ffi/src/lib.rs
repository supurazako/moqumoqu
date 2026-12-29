//! C API for the M5Stack Basic and Tab5 C++ / Arduino libraries.
//!
//! C++ keeps the main task for the application loop. The C++ app runs its
//! display/button loop in a small thread, while the main task enters
//! `moq_run` and continuously drives the Rust Tokio runtime. C++ calls
//! enqueue commands and drain a bounded receive queue on the application
//! thread, so display and button callbacks never run inside the runtime.
use esp_idf_svc::io::vfs::MountedEventfs;
use moqumoqu_client::session::{Session, Subscription, TrackPublisher};
use moqumoqu_esp::{m5stack::Result, provisioning::DeviceConfig, Device};
use std::{
    collections::VecDeque,
    ffi::{c_char, CStr},
    net::SocketAddr,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const RECEIVE_QUEUE: usize = 4;
// A mutex-protected queue is used instead of std::sync::mpsc: the lock-free
// channel can livelock when the higher-priority UI thread preempts the main
// task between reserving a slot and writing its stamp.
const STATE_CONNECTED: i32 = 0;
const STATE_DISCONNECTED: i32 = -1;

enum Command {
    Subscribe {
        ns: Vec<u8>,
        track: Vec<u8>,
        reply: SyncSender<i32>,
    },
    PublishTrack {
        ns: Vec<u8>,
        track: Vec<u8>,
        reply: SyncSender<i32>,
    },
    Publish {
        payload: Vec<u8>,
        reply: SyncSender<i32>,
    },
    Reconnect {
        reply: SyncSender<i32>,
    },
    Shutdown,
}

enum WorkerEvent {
    Command(Option<Command>),
    Object(std::result::Result<Option<Vec<u8>>, String>),
    Disconnected(noq::ConnectionError),
}

struct RuntimeState {
    _device: Device,
    _eventfs: MountedEventfs,
    runtime: tokio::runtime::Runtime,
    session: Option<Session>,
    subscription: Option<Subscription>,
    publisher: Option<TrackPublisher>,
    subscription_target: Option<(Vec<u8>, Vec<u8>)>,
    publish_target: Option<(Vec<u8>, Vec<u8>)>,
    commands: UnboundedReceiver<Command>,
    messages: Arc<Mutex<VecDeque<Vec<u8>>>>,
}

pub struct MoqClient {
    commands: UnboundedSender<Command>,
    messages: Arc<Mutex<VecDeque<Vec<u8>>>>,
    state: Arc<AtomicI32>,
    overflow: Arc<AtomicBool>,
    runtime_state: Mutex<Option<RuntimeState>>,
}

fn open() -> Result<MoqClient> {
    use esp_idf_svc::hal::peripherals::Peripherals;
    #[cfg(not(feature = "tab5"))]
    use esp_idf_svc::hal::{
        gpio::AnyIOPin,
        uart::{UartConfig, UartDriver},
        units::Hertz,
    };
    #[cfg(all(feature = "tab5", not(feature = "arduino")))]
    use esp_idf_svc::hal::usb_serial::{UsbSerialConfig, UsbSerialDriver};

    esp_idf_svc::sys::link_patches();
    esp_idf_svc::sys::restore_posix_stdio_fds();
    let peripherals = Peripherals::take()?;

    #[cfg(not(feature = "tab5"))]
    let device = {
        let mut uart_config = UartConfig::new();
        uart_config.baudrate = Hertz(115_200);
        uart_config.rx_fifo_size = 16384;
        uart_config.tx_fifo_size = 4096;
        Device::start(peripherals.modem, move || {
            let uart = UartDriver::new(
                peripherals.uart0,
                peripherals.pins.gpio1,
                peripherals.pins.gpio3,
                Option::<AnyIOPin>::None,
                Option::<AnyIOPin>::None,
                &uart_config,
            )
            .expect("Failed to initialize provisioning UART");
            esp_idf_svc::io::vfs::BlockingStdIo::uart(uart)
                .expect("Failed to install provisioning console")
        })?
    };

    #[cfg(all(feature = "tab5", not(feature = "arduino")))]
    let device = {
        let usb_config = UsbSerialConfig::new()
            .tx_buffer_size(2048)
            .rx_buffer_size(16384);
        Device::start(peripherals.modem, move || {
            let usb = UsbSerialDriver::new(
                peripherals.usb_serial,
                peripherals.pins.gpio24,
                peripherals.pins.gpio25,
                &usb_config,
            )
            .expect("Failed to initialize provisioning USB serial");
            esp_idf_svc::io::vfs::BlockingStdIo::usb_serial(usb)
                .expect("Failed to install provisioning console")
        })?
    };

    #[cfg(all(feature = "tab5", feature = "arduino"))]
    let device = {
        struct ArduinoSerial;
        extern "C" {
            fn moq_arduino_console_read(buf: *mut u8, len: usize) -> i32;
            fn moq_arduino_console_write(buf: *const u8, len: usize) -> i32;
        }
        impl std::io::Read for ArduinoSerial {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let count = unsafe { moq_arduino_console_read(buf.as_mut_ptr(), buf.len()) };
                if count < 0 {
                    return Err(std::io::Error::other("Arduino serial read failed"));
                }
                Ok(count as usize)
            }
        }
        impl std::io::Write for ArduinoSerial {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let count = unsafe { moq_arduino_console_write(buf.as_ptr(), buf.len()) };
                if count < 0 {
                    return Err(std::io::Error::other("Arduino serial write failed"));
                }
                Ok(count as usize)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let nvs = esp_idf_svc::nvs::EspDefaultNvsPartition::take()?;
        let mut reader = ArduinoSerial;
        let mut writer = ArduinoSerial;
        let config =
            moqumoqu_esp::provisioning::load_or_provision_with_io(&nvs, &mut reader, &mut writer)?;
        drop(nvs);
        Device::start_configured(peripherals.modem, config)?
    };

    finish_open(device)
}

fn finish_open(device: Device) -> Result<MoqClient> {
    let eventfs = MountedEventfs::mount(1)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let session = runtime.block_on(device.connect())?;
    let (commands, command_rx) = unbounded_channel();
    let messages = Arc::new(Mutex::new(VecDeque::with_capacity(RECEIVE_QUEUE)));
    let state = Arc::new(AtomicI32::new(STATE_CONNECTED));
    let overflow = Arc::new(AtomicBool::new(false));
    Ok(MoqClient {
        commands,
        messages: messages.clone(),
        state,
        overflow,
        runtime_state: Mutex::new(Some(RuntimeState {
            _device: device,
            _eventfs: eventfs,
            runtime,
            session: Some(session),
            subscription: None,
            publisher: None,
            subscription_target: None,
            publish_target: None,
            commands: command_rx,
            messages,
        })),
    })
}

async fn next_event(
    commands: &mut UnboundedReceiver<Command>,
    subscription: &mut Option<Subscription>,
    session: &Option<Session>,
) -> WorkerEvent {
    tokio::select! {
        command = commands.recv() => WorkerEvent::Command(command),
        object = next_object(subscription) => WorkerEvent::Object(object),
        reason = wait_disconnected(session) => WorkerEvent::Disconnected(reason),
    }
}

async fn next_object(
    subscription: &mut Option<Subscription>,
) -> std::result::Result<Option<Vec<u8>>, String> {
    match subscription {
        Some(track) => match track.next_object().await {
            Ok(object) => Ok(Some(object.payload)),
            Err(error) => Err(error.to_string()),
        },
        None => std::future::pending().await,
    }
}

async fn wait_disconnected(session: &Option<Session>) -> noq::ConnectionError {
    match session {
        Some(session) => session.wait_disconnected().await,
        None => std::future::pending().await,
    }
}

fn disconnect(
    session: &mut Option<Session>,
    subscription: &mut Option<Subscription>,
    publisher: &mut Option<TrackPublisher>,
    state: &AtomicI32,
) {
    *subscription = None;
    *publisher = None;
    *session = None;
    state.store(STATE_DISCONNECTED, Ordering::Relaxed);
}

async fn reconnect(
    device: &Device,
    session: &mut Option<Session>,
    subscription: &mut Option<Subscription>,
    publisher: &mut Option<TrackPublisher>,
    subscription_target: &Option<(Vec<u8>, Vec<u8>)>,
    publish_target: &Option<(Vec<u8>, Vec<u8>)>,
    state: &AtomicI32,
) -> i32 {
    *subscription = None;
    *publisher = None;
    *session = None;
    state.store(STATE_DISCONNECTED, Ordering::Relaxed);
    let new_session = match device.connect().await {
        Ok(session) => session,
        Err(error) => {
            println!("MOQ reconnect error: {error}");
            return -1;
        }
    };
    let new_subscription = match subscription_target {
        Some((ns, track)) => {
            match new_session.subscribe(&[ns.as_slice()], track).await {
                Ok(track) => Some(track),
                Err(error) => {
                    println!("MOQ reconnect subscribe error: {error}");
                    return -1;
                }
            }
        }
        None => None,
    };
    let new_publisher = match publish_target {
        Some((ns, track)) => match new_session.publish_track(&[ns.as_slice()], track).await {
            Ok(track) => Some(track),
            Err(error) => {
                println!("MOQ reconnect publish error: {error}");
                return -1;
            }
        },
        None => None,
    };
    *session = Some(new_session);
    *subscription = new_subscription;
    *publisher = new_publisher;
    state.store(STATE_CONNECTED, Ordering::Relaxed);
    0
}

#[allow(clippy::too_many_arguments)]
async fn run_loop(
    device: Device,
    mut session: Option<Session>,
    mut subscription: Option<Subscription>,
    mut publisher: Option<TrackPublisher>,
    mut subscription_target: Option<(Vec<u8>, Vec<u8>)>,
    mut publish_target: Option<(Vec<u8>, Vec<u8>)>,
    mut commands: UnboundedReceiver<Command>,
    messages: Arc<Mutex<VecDeque<Vec<u8>>>>,
    state: Arc<AtomicI32>,
    overflow: Arc<AtomicBool>,
) -> Device {
    loop {
        match next_event(&mut commands, &mut subscription, &session).await {
            WorkerEvent::Command(command) => match command {
                None | Some(Command::Shutdown) => break,
                Some(Command::Subscribe { ns, track, reply }) => {
                    let result = if subscription.is_some() {
                        println!("MOQ subscribe error: subscription already open");
                        -1
                    } else if let Some(current) = session.as_ref() {
                        match current.subscribe(&[&ns], &track).await {
                            Ok(track_handle) => {
                                subscription = Some(track_handle);
                                subscription_target = Some((ns, track));
                                0
                            }
                            Err(error) => {
                                println!("MOQ subscribe error: {error}");
                                -1
                            }
                        }
                    } else {
                        println!("MOQ subscribe error: session not connected");
                        -1
                    };
                    let _ = reply.send(result);
                }
                Some(Command::PublishTrack { ns, track, reply }) => {
                    let result = if publisher.is_some() {
                        println!("MOQ publish error: publisher already open");
                        -1
                    } else if let Some(current) = session.as_ref() {
                        match current.publish_track(&[&ns], &track).await {
                            Ok(track_handle) => {
                                publisher = Some(track_handle);
                                publish_target = Some((ns, track));
                                0
                            }
                            Err(error) => {
                                println!("MOQ publish error: {error}");
                                -1
                            }
                        }
                    } else {
                        println!("MOQ publish error: session not connected");
                        -1
                    };
                    let _ = reply.send(result);
                }
                Some(Command::Publish { payload, reply }) => {
                    let result = match publisher.as_ref() {
                        Some(current) => match current.publish_object(&payload).await {
                            Ok(_) => 0,
                            Err(error) => {
                                println!("MOQ publish error: {error}");
                                -1
                            }
                        },
                        None => {
                            println!("MOQ publish error: publisher not open");
                            -1
                        }
                    };
                    let _ = reply.send(result);
                }
                Some(Command::Reconnect { reply }) => {
                    let result = reconnect(
                        &device,
                        &mut session,
                        &mut subscription,
                        &mut publisher,
                        &subscription_target,
                        &publish_target,
                        &state,
                    )
                    .await;
                    let _ = reply.send(result);
                }
            },
            WorkerEvent::Object(Ok(Some(payload))) => {
                let mut queue = messages.lock().unwrap();
                if queue.len() < RECEIVE_QUEUE {
                    queue.push_back(payload);
                } else {
                    overflow.store(true, Ordering::Relaxed);
                }
            }
            WorkerEvent::Object(Ok(None)) => {}
            WorkerEvent::Object(Err(error)) => {
                println!("MOQ subscription ended: {error}");
                disconnect(&mut session, &mut subscription, &mut publisher, &state);
            }
            WorkerEvent::Disconnected(reason) => {
                println!("MOQ disconnected: {reason}");
                disconnect(&mut session, &mut subscription, &mut publisher, &state);
            }
        }
    }
    drop(subscription);
    drop(publisher);
    drop(session);
    device
}

fn request(
    commands: &UnboundedSender<Command>,
    make: impl FnOnce(SyncSender<i32>) -> Command,
) -> i32 {
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    if commands.send(make(reply_tx)).is_err() {
        return -1;
    }
    reply_rx.recv().unwrap_or(-1)
}

unsafe fn c_bytes<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        None
    } else {
        Some(CStr::from_ptr(ptr).to_bytes())
    }
}

/// # Safety
/// Call on the main task. The returned handle must be closed with `moq_close`
/// after `moq_run` returns.
#[no_mangle]
pub unsafe extern "C" fn moq_open() -> *mut MoqClient {
    match open() {
        Ok(client) => Box::into_raw(Box::new(client)),
        Err(error) => {
            println!("MOQ error: {error}");
            ptr::null_mut()
        }
    }
}

/// In-memory configuration for development sketches. Strings must be valid
/// UTF-8 NUL-terminated C strings; `cert_der` must point to `cert_len` bytes.
#[repr(C)]
pub struct MoqConfig {
    pub ssid: *const c_char,
    pub password: *const c_char,
    pub relay: *const c_char,
    pub cert_der: *const u8,
    pub cert_len: usize,
}

/// # Safety
/// `config` and all referenced buffers must be valid for the duration of the
/// call. Returns null on invalid or failed configuration.
#[no_mangle]
pub unsafe extern "C" fn moq_open_config(config: *const MoqConfig) -> *mut MoqClient {
    if config.is_null() {
        return ptr::null_mut();
    }
    let config = &*config;
    let (Some(ssid), Some(password), Some(relay)) = (
        c_bytes(config.ssid),
        c_bytes(config.password),
        c_bytes(config.relay),
    ) else {
        return ptr::null_mut();
    };
    if config.cert_len != 0 && config.cert_der.is_null() {
        return ptr::null_mut();
    }
    let (Ok(ssid), Ok(password), Ok(relay)) = (
        std::str::from_utf8(ssid),
        std::str::from_utf8(password),
        std::str::from_utf8(relay),
    ) else {
        println!("MOQ error: configuration is not UTF-8");
        return ptr::null_mut();
    };
    let Ok(relay) = relay.parse::<SocketAddr>() else {
        println!("MOQ error: invalid relay address");
        return ptr::null_mut();
    };
    let cert_der = if config.cert_len == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(config.cert_der, config.cert_len).to_vec()
    };
    let config = match DeviceConfig::new(ssid, password, relay, cert_der) {
        Ok(config) => config,
        Err(error) => {
            println!("MOQ error: invalid configuration: {error}");
            return ptr::null_mut();
        }
    };
    match open_configured(config) {
        Ok(client) => Box::into_raw(Box::new(client)),
        Err(error) => {
            println!("MOQ error: {error}");
            ptr::null_mut()
        }
    }
}

fn open_configured(config: DeviceConfig) -> Result<MoqClient> {
    use esp_idf_svc::hal::peripherals::Peripherals;
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::sys::restore_posix_stdio_fds();
    let peripherals = Peripherals::take()?;
    let device = Device::start_configured(peripherals.modem, config)?;
    finish_open(device)
}

/// # Safety
/// Call on the main task after spawning the application loop. Drives Tokio
/// continuously until `moq_stop` is called.
#[no_mangle]
pub unsafe extern "C" fn moq_run(client: *mut MoqClient) -> i32 {
    if client.is_null() {
        return -1;
    }
    let client = &*client;
    let state = match client.runtime_state.lock().unwrap().take() {
        Some(state) => state,
        None => return -1,
    };
    let RuntimeState {
        _device,
        _eventfs,
        runtime,
        session,
        subscription,
        publisher,
        subscription_target,
        publish_target,
        commands,
        messages,
    } = state;
    let client_state = client.state.clone();
    let overflow = client.overflow.clone();
    let device = runtime.block_on(async move {
        run_loop(
            _device,
            session,
            subscription,
            publisher,
            subscription_target,
            publish_target,
            commands,
            messages,
            client_state,
            overflow,
        )
        .await
    });
    drop(runtime);
    drop(_eventfs);
    drop(device);
    0
}

/// # Safety
/// Call from the application loop to stop `moq_run`.
#[no_mangle]
pub unsafe extern "C" fn moq_stop(client: *mut MoqClient) {
    if !client.is_null() {
        let _ = (*client).commands.send(Command::Shutdown);
    }
}

/// # Safety
/// Both names must be valid C strings for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn moq_subscribe(
    client: *mut MoqClient,
    ns: *const c_char,
    name: *const c_char,
) -> i32 {
    if client.is_null() {
        return -1;
    }
    let (Some(ns), Some(name)) = (c_bytes(ns), c_bytes(name)) else {
        return -1;
    };
    request(&(*client).commands, |reply| Command::Subscribe {
        ns: ns.to_vec(),
        track: name.to_vec(),
        reply,
    })
}

/// # Safety
/// Both names must be valid C strings for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn moq_publish_track(
    client: *mut MoqClient,
    ns: *const c_char,
    name: *const c_char,
) -> i32 {
    if client.is_null() {
        return -1;
    }
    let (Some(ns), Some(name)) = (c_bytes(ns), c_bytes(name)) else {
        return -1;
    };
    request(&(*client).commands, |reply| Command::PublishTrack {
        ns: ns.to_vec(),
        track: name.to_vec(),
        reply,
    })
}

/// # Safety
/// Use a live handle on its application task after a disconnect.
#[no_mangle]
pub unsafe extern "C" fn moq_reconnect(client: *mut MoqClient) -> i32 {
    if client.is_null() {
        return -1;
    }
    request(&(*client).commands, |reply| Command::Reconnect { reply })
}

/// # Safety
/// `data` must be readable for `len` bytes when `len` is nonzero.
#[no_mangle]
pub unsafe extern "C" fn moq_publish(
    client: *mut MoqClient,
    data: *const u8,
    len: usize,
) -> i32 {
    if client.is_null() || (len != 0 && data.is_null()) {
        return -1;
    }
    let payload = if len == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(data, len).to_vec()
    };
    request(&(*client).commands, |reply| Command::Publish {
        payload,
        reply,
    })
}

/// # Safety
/// Use the live handle exclusively on its application task. Output regions
/// must be disjoint, writable and valid for capacity bytes and one usize.
#[no_mangle]
pub unsafe extern "C" fn moq_poll(
    client: *mut MoqClient,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    if client.is_null() || out.is_null() || length.is_null() {
        return -1;
    }
    *length = 0;
    let client = &*client;
    if client.overflow.swap(false, Ordering::Relaxed) {
        return -3;
    }
    if let Some(payload) = client.messages.lock().unwrap().pop_front() {
        *length = payload.len();
        if *length > capacity {
            return -2;
        }
        ptr::copy_nonoverlapping(payload.as_ptr(), out, *length);
        1
    } else if client.state.load(Ordering::Relaxed) == STATE_DISCONNECTED {
        -1
    } else {
        0
    }
}

/// # Safety
/// Call on the main task after `moq_run` returns and the application task
/// has finished.
#[no_mangle]
pub unsafe extern "C" fn moq_close(client: *mut MoqClient) {
    if !client.is_null() {
        drop(Box::from_raw(client));
    }
}
