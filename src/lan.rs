//! One explicitly started LAN session, with a separately consented input stream.
use crate::security::{self, Identity};
use crate::{input, input_link};
use rustls::{pki_types::CertificateDer, ClientConnection, Connection, ServerConnection};
use serde::Serialize;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc,
};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 48800;
const MAGIC: &[u8; 8] = b"KVM-LAN4";
const DATA: u8 = 128;
pub const MAX_DATA: usize = 16384;

#[derive(Clone, Debug)]
pub struct Data {
    pub kind: u8,
    pub bytes: Vec<u8>,
}
enum Frame {
    Control(u8, u64),
    Data(Data),
}

fn decode_frames(buffer: &mut Vec<u8>) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    let mut offset = 0;
    while buffer.len() - offset >= 9 {
        let kind = buffer[offset];
        let value = u64::from_be_bytes(buffer[offset + 1..offset + 9].try_into().unwrap());
        if kind == DATA {
            let size = (value & 0xffff_ffff) as usize;
            if value >> 40 != 0 || size > MAX_DATA {
                return Err("Некорректная длина блока".into());
            }
            if buffer.len() - offset < 9 + size {
                break;
            }
            frames.push(Frame::Data(Data {
                kind: (value >> 32) as u8,
                bytes: buffer[offset + 9..offset + 9 + size].to_vec(),
            }));
            offset += 9 + size;
        } else {
            frames.push(Frame::Control(kind, value));
            offset += 9;
        }
    }
    buffer.drain(..offset);
    Ok(frames)
}
const MAX_CERT: usize = 4096;
const FRAME_SIZE: usize = 9;
const APPROVE: u8 = 1;
const REJECT: u8 = 2;
const PING: u8 = 3;
const PONG: u8 = 4;
const ALIVE: u8 = 5;
const STOP: u8 = 6;
const TICK: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy)]
pub enum Role {
    Listen,
    Connect,
}

#[derive(Debug, Clone, Copy)]
pub enum Command {
    Approve,
    Reject,
    Ping,
    AllowInput(bool),
    ReceiveOptions {
        block_local: bool,
        hotkeys: crate::config::Hotkeys,
    },
    Control,
    ControlExternal,
    Input(input::Packet),
    ControllerPulse,
    IndicateArrival(u64),
    PauseBanner(bool),
    EndInput,
    DiagnosticInput(input::Packet),
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Listening {
        address: String,
    },
    Handshake {
        local: String,
        peer: String,
    },
    Pairing {
        #[serde(skip_serializing)]
        code: String,
        peer_fingerprint: String,
        protocol: String,
        cipher: String,
    },
    LocalApproved,
    PeerStopped,
    PeerApproved,
    Connected,
    ProbeSent {
        count: u64,
    },
    ProbeReceived {
        count: u64,
    },
    Echo {
        count: u64,
        round_trip_ms: u128,
    },
    InputState {
        mode: String,
        local_ready: bool,
        peer_ready: bool,
        reason: String,
    },
    InputArrival {
        token: u64,
        receiving: bool,
    },
    PauseBanner {
        paused: bool,
    },
    InputStats {
        sent: u64,
        received: u64,
        injected: u64,
        released: u64,
        pending_release: u64,
        simulated: bool,
    },
    Finished {
        reason: String,
        error: bool,
    },
}

pub struct Session {
    wake: Option<Arc<crate::wake::Signal>>,
    pub events: Receiver<Event>,
    pub data: Receiver<Data>,
    bulk: SyncSender<Data>,
    commands: SyncSender<Command>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn connect(address: SocketAddrV4, identity: Arc<Identity>) -> Result<Self, String> {
        if !is_lan_ip(*address.ip()) || address.port() == 0 {
            return Err("Укажите частный IPv4 и порт 1–65535".into());
        }
        Ok(Self::spawn_with(
            Role::Connect,
            address,
            false,
            Limits::default(),
            Some(identity),
            None,
        ))
    }
    pub fn accepted(socket: TcpStream, identity: Arc<Identity>) -> Result<Self, String> {
        let SocketAddr::V4(address) = socket.peer_addr().map_err(|e| e.to_string())? else {
            return Err("Нужен IPv4".into());
        };
        if !is_lan_ip(*address.ip()) {
            return Err("Подключение вне локальной сети".into());
        }
        Ok(Self::spawn_with(
            Role::Listen,
            address,
            false,
            Limits::default(),
            Some(identity),
            Some(socket),
        ))
    }
    pub fn start(role: Role, address: SocketAddrV4) -> Result<Self, String> {
        if !is_lan_ip(*address.ip()) || address.port() == 0 {
            return Err(
                "Нужен частный IPv4 (10.x, 172.16–31.x, 192.168.x или 169.254.x) и порт 1–65535"
                    .into(),
            );
        }
        Ok(Self::spawn(role, address, false, Limits::default()))
    }

    /// Self-tests have no way to supply a LAN/public address or auto-approve it.
    pub fn loopback(role: Role, port: u16) -> Self {
        Self::spawn(
            role,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            true,
            Limits::default(),
        )
    }

    fn spawn(role: Role, address: SocketAddrV4, loopback: bool, limits: Limits) -> Self {
        Self::spawn_with(role, address, loopback, limits, None, None)
    }
    fn spawn_with(
        role: Role,
        address: SocketAddrV4,
        loopback: bool,
        limits: Limits,
        identity: Option<Arc<Identity>>,
        socket: Option<TcpStream>,
    ) -> Self {
        let wake = crate::wake::Signal::new();
        let worker_wake = wake.clone();
        let (commands, receiver) = mpsc::sync_channel(512);
        let (bulk, bulk_receiver) = mpsc::sync_channel(8);
        let (data_sender, data) = mpsc::sync_channel(32);
        let (sender, events) = mpsc::sync_channel(64);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = thread::spawn(move || {
            let result = run(
                role,
                address,
                loopback,
                &receiver,
                &sender,
                &worker_cancel,
                limits,
                &bulk_receiver,
                &data_sender,
                identity,
                socket,
                worker_wake.as_deref(),
            );
            let (reason, error) = match result {
                Ok(reason) => (reason, false),
                Err(error) if worker_cancel.load(Ordering::Relaxed) => {
                    let _ = error;
                    ("Соединение остановлено локально".into(), false)
                }
                Err(error) => (error, true),
            };
            let _ = sender.try_send(Event::Finished { reason, error });
        });
        Self {
            wake,
            events,
            data,
            bulk,
            commands,
            cancel,
            worker: Some(worker),
        }
    }

    pub fn send(&self, command: Command) -> bool {
        let sent = self.commands.try_send(command).is_ok();
        if sent {
            if let Some(wake) = &self.wake {
                wake.notify();
            }
        }
        sent
    }
    pub fn send_data(&self, data: Data) -> Result<(), Data> {
        if data.bytes.len() > MAX_DATA {
            return Err(data);
        }
        let sent = self.bulk.try_send(data).map_err(|e| match e {
            mpsc::TrySendError::Full(d) | mpsc::TrySendError::Disconnected(d) => d,
        });
        if sent.is_ok() {
            if let Some(wake) = &self.wake {
                wake.notify();
            }
        }
        sent
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }
    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn is_lan_ip(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

#[derive(Clone, Copy)]
struct Limits {
    handshake: Duration,
    pairing: Duration,
    heartbeat: Duration,
    idle: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(5),
            pairing: Duration::from_secs(90),
            heartbeat: Duration::from_millis(250),
            idle: Duration::from_secs(2),
        }
    }
}

fn emit(sender: &SyncSender<Event>, event: Event) -> Result<(), String> {
    sender
        .try_send(event)
        .map_err(|_| "Окно не обрабатывает события соединения".into())
}
fn waiting(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
fn check_wait(cancel: &AtomicBool, deadline: Instant) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Остановлено".into());
    }
    if Instant::now() >= deadline {
        return Err("Время ожидания соединения истекло".into());
    }
    Ok(())
}

fn write_raw(
    socket: &mut TcpStream,
    bytes: &[u8],
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(), String> {
    let mut sent = 0;
    while sent < bytes.len() {
        check_wait(cancel, deadline)?;
        match socket.write(&bytes[sent..]) {
            Ok(0) => return Err("Соединение закрыто при отправке".into()),
            Ok(n) => sent += n,
            Err(e) if waiting(&e) => thread::sleep(TICK),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
fn read_raw(
    socket: &mut TcpStream,
    bytes: &mut [u8],
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(), String> {
    let mut received = 0;
    while received < bytes.len() {
        check_wait(cancel, deadline)?;
        match socket.read(&mut bytes[received..]) {
            Ok(0) => return Err("Соседний ПК закрыл соединение".into()),
            Ok(n) => received += n,
            Err(e) if waiting(&e) => thread::sleep(TICK),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

fn bootstrap(
    socket: &mut TcpStream,
    identity: &Identity,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<CertificateDer<'static>, String> {
    let cert = identity.certificate.as_ref();
    let mut header = MAGIC.to_vec();
    header.extend_from_slice(&(cert.len() as u16).to_be_bytes());
    header.extend_from_slice(cert);
    write_raw(socket, &header, cancel, deadline)?;
    let mut header = [0u8; 10];
    read_raw(socket, &mut header, cancel, deadline)?;
    if &header[..8] != MAGIC {
        return Err("Несовместимый протокол ScreenLink LAN".into());
    }
    let size = u16::from_be_bytes([header[8], header[9]]) as usize;
    if size == 0 || size > MAX_CERT {
        return Err("Некорректный размер сертификата".into());
    }
    let mut peer = vec![0; size];
    read_raw(socket, &mut peer, cancel, deadline)?;
    Ok(CertificateDer::from(peer))
}

pub(crate) struct Wire {
    socket: TcpStream,
    tls: Connection,
    plaintext: Vec<u8>,
    closed: bool,
}
impl Wire {
    fn send_data(&mut self, data: Data) -> Result<(), String> {
        self.send(DATA, ((data.kind as u64) << 32) | data.bytes.len() as u64)?;
        self.tls
            .writer()
            .write_all(&data.bytes)
            .map_err(|e| e.to_string())
    }
    pub(crate) fn send(&mut self, kind: u8, number: u64) -> Result<(), String> {
        let mut frame = [0u8; FRAME_SIZE];
        frame[0] = kind;
        frame[1..].copy_from_slice(&number.to_be_bytes());
        self.tls
            .writer()
            .write_all(&frame)
            .map_err(|e| e.to_string())
    }

    fn flush(&mut self) -> Result<(), String> {
        for _ in 0..16 {
            if !self.tls.wants_write() {
                break;
            }
            match self.tls.write_tls(&mut self.socket) {
                Ok(0) => return Err("Соединение закрыто при отправке TLS".into()),
                Ok(_) => (),
                Err(e) if waiting(&e) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    fn pump(&mut self) -> Result<Vec<Frame>, String> {
        self.flush()?;
        // Bounded work per tick; neither a hostile peer nor a slow UI can grow buffers indefinitely.
        for _ in 0..4 {
            match self.tls.read_tls(&mut self.socket) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(_) => {
                    self.tls
                        .process_new_packets()
                        .map_err(|e| format!("TLS: {e}"))?;
                    self.drain_plaintext()?;
                }
                Err(e) if waiting(&e) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        let frames = decode_frames(&mut self.plaintext)?;
        if frames.is_empty() && self.closed {
            return Err("Соседний ПК закрыл соединение".into());
        }
        Ok(frames)
    }

    // rustls applies backpressure to read_tls while decoded records await its reader.
    fn drain_plaintext(&mut self) -> Result<(), String> {
        let mut buffer = [0u8; MAX_DATA];
        loop {
            match self.tls.reader().read(&mut buffer) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(n) => {
                    self.plaintext.extend_from_slice(&buffer[..n]);
                    if self.plaintext.len() > 262144 {
                        return Err("Превышен лимит сообщений".into());
                    }
                }
                Err(e) if waiting(&e) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    fn close(&mut self, kind: u8) {
        let _ = self.send(kind, 0);
        self.tls.send_close_notify();
        let deadline = Instant::now() + Duration::from_millis(100);
        while self.tls.wants_write() && Instant::now() < deadline {
            if self.flush().is_err() {
                break;
            }
            thread::sleep(TICK);
        }
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

#[derive(Default)]
struct Gate {
    local: bool,
    peer: bool,
}
impl Gate {
    fn open(&self) -> bool {
        self.local && self.peer
    }
    fn incoming(&mut self, kind: u8, value: u64) -> Result<(), String> {
        match kind {
            APPROVE if value == 0 && !self.peer => self.peer = true,
            REJECT | STOP if value == 0 => (),
            PING | PONG | ALIVE if self.open() => (),
            input_link::READY..=input_link::PAUSE_BANNER | input::MOVE..=input::ABSOLUTE
                if self.open() => {}
            _ => {
                return Err(
                    "Нарушение протокола: сообщение до подтверждения или неверный кадр".into(),
                )
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    role: Role,
    address: SocketAddrV4,
    loopback: bool,
    commands: &Receiver<Command>,
    events: &SyncSender<Event>,
    cancel: &AtomicBool,
    limits: Limits,
    bulk: &Receiver<Data>,
    data: &SyncSender<Data>,
    identity: Option<Arc<Identity>>,
    socket: Option<TcpStream>,
    command_wake: Option<&crate::wake::Signal>,
) -> Result<String, String> {
    let identity = match identity {
        Some(i) => i,
        None => Arc::new(Identity::generate("kvm-peer.local")?),
    };
    let mut socket = if let Some(socket) = socket {
        socket
    } else {
        match role {
            Role::Connect => TcpStream::connect_timeout(&SocketAddr::V4(address), limits.handshake)
                .map_err(|e| format!("Подключение к {address}: {e}"))?,
            Role::Listen => {
                let listener = TcpListener::bind(address)
                    .map_err(|e| format!("Не удалось слушать {address}: {e}"))?;
                listener.set_nonblocking(true).map_err(|e| e.to_string())?;
                emit(
                    events,
                    Event::Listening {
                        address: listener
                            .local_addr()
                            .map_err(|e| e.to_string())?
                            .to_string(),
                    },
                )?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok("Ожидание остановлено".into());
                    }
                    match listener.accept() {
                        Ok((socket, peer)) => {
                            let allowed = match peer {
                                SocketAddr::V4(a) => {
                                    is_lan_ip(*a.ip()) || (loopback && a.ip().is_loopback())
                                }
                                _ => false,
                            };
                            if allowed {
                                break socket;
                            }
                        }
                        Err(e) if waiting(&e) => thread::sleep(TICK),
                        Err(e) => return Err(e.to_string()),
                    }
                }
                // The listener is dropped after exactly one accepted peer.
            }
        }
    };
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    socket.set_nodelay(true).map_err(|e| e.to_string())?;
    emit(
        events,
        Event::Handshake {
            local: socket.local_addr().map_err(|e| e.to_string())?.to_string(),
            peer: socket.peer_addr().map_err(|e| e.to_string())?.to_string(),
        },
    )?;
    let deadline = Instant::now() + limits.handshake;
    let peer = bootstrap(&mut socket, &identity, cancel, deadline)?;
    let (server, client) = security::lan_configs(&identity, peer.clone())?;
    let tls = match role {
        Role::Listen => {
            Connection::Server(ServerConnection::new(server).map_err(|e| e.to_string())?)
        }
        Role::Connect => Connection::Client(
            ClientConnection::new(client, "kvm-peer.local".try_into().unwrap())
                .map_err(|e| e.to_string())?,
        ),
    };
    let mut wire = Wire {
        socket,
        tls,
        plaintext: Vec::with_capacity(1024),
        closed: false,
    };
    wire.tls.set_buffer_limit(Some(131072));
    let mut early_frames = Vec::new();
    while wire.tls.is_handshaking() {
        check_wait(cancel, deadline)?;
        early_frames.extend(wire.pump()?);
        if early_frames.len() > 32 {
            return Err("Превышен лимит ранних сообщений".into());
        }
        thread::sleep(TICK);
    }
    wire.flush()?;
    if wire.tls.peer_certificates().and_then(|certs| certs.first()) != Some(&peer)
        || wire.tls.alpn_protocol() != Some(b"kvm-lan/4")
        || wire.tls.protocol_version() != Some(rustls::ProtocolVersion::TLSv1_3)
    {
        return Err("Не совпадает сертификат, ALPN или версия TLS".into());
    }
    // RFC 9266 exporter channel binding; 96 displayed bits are the comparison code.
    let binding = wire
        .tls
        .export_keying_material([0u8; 32], b"EXPORTER-Channel-Binding", Some(&[]))
        .map_err(|e| e.to_string())?;
    let code = binding[..12]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| format!("{:02X}{:02X}", c[0], c[1]))
        .collect::<Vec<_>>()
        .join(" ");
    emit(
        events,
        Event::Pairing {
            code,
            peer_fingerprint: security::fingerprint(peer.as_ref()),
            protocol: "TLS 1.3".into(),
            cipher: format!(
                "{:?}",
                wire.tls
                    .negotiated_cipher_suite()
                    .ok_or("Нет TLS cipher")?
                    .suite()
            ),
        },
    )?;
    let socket_ready = crate::wake::SocketReady::new(&wire.socket);
    let mut gate = Gate::default();
    let pairing_deadline = Instant::now() + limits.pairing;
    let mut connected = false;
    let mut last_received = Instant::now();
    let mut last_heartbeat = Instant::now();
    let mut pending: Option<(u64, Instant)> = None;
    let (mut sent, mut received, mut echoes) = (0, 0, 0);
    let (mut rate_start, mut frame_count) = (Instant::now(), 0);
    let mut input = input_link::Link::new(loopback, events.clone());
    loop {
        if cancel.load(Ordering::Relaxed) {
            wire.close(STOP);
            return Ok("Соединение остановлено локально".into());
        }
        if !connected && Instant::now() >= pairing_deadline {
            wire.close(REJECT);
            return Err("Код не подтверждён за 90 секунд".into());
        }
        for command in commands.try_iter().take(256) {
            match command {
                Command::Reject => {
                    wire.close(REJECT);
                    return Ok("Доверие отклонено на этом ПК".into());
                }
                Command::Approve if !gate.local => {
                    gate.local = true;
                    wire.send(APPROVE, 0)?;
                    emit(events, Event::LocalApproved)?;
                }
                Command::Ping if gate.open() && pending.is_none() => {
                    sent += 1;
                    wire.send(PING, sent)?;
                    pending = Some((sent, Instant::now()));
                    emit(events, Event::ProbeSent { count: sent })?;
                }
                Command::AllowInput(enabled) if gate.open() => input.allow(enabled, &mut wire)?,
                Command::ReceiveOptions {
                    block_local,
                    hotkeys,
                } if gate.open() => input.receive_options(block_local, hotkeys)?,
                Command::Control if gate.open() => input.control(&mut wire)?,
                Command::ControlExternal if gate.open() => input.control_external(&mut wire)?,
                Command::Input(packet) if gate.open() => input.external_input(packet, &mut wire)?,
                Command::ControllerPulse if gate.open() => input.controller_pulse(),
                Command::IndicateArrival(token) if gate.open() => {
                    input.indicate_arrival(token, &mut wire)?
                }
                Command::PauseBanner(paused) if gate.open() => {
                    input.pause_banner(paused, &mut wire)?
                }
                Command::EndInput if gate.open() => input.end(&mut wire, "Возврат управления")?,
                Command::DiagnosticInput(packet) if gate.open() => {
                    input.diagnostic_input(packet, &mut wire)?
                }
                _ => (),
            }
        }
        let mut frames = std::mem::take(&mut early_frames);
        frames.extend(wire.pump()?);
        for frame in frames {
            if rate_start.elapsed() >= Duration::from_secs(1) {
                rate_start = Instant::now();
                frame_count = 0;
            }
            frame_count += 1;
            if frame_count > 4096 {
                return Err("Слишком много входящих сообщений".into());
            }
            let (kind, value) = match frame {
                Frame::Control(k, v) => (k, v),
                Frame::Data(block) => {
                    if !gate.open() {
                        return Err("Данные до подтверждения доверия".into());
                    }
                    data.try_send(block)
                        .map_err(|_| "Очередь данных переполнена")?;
                    last_received = Instant::now();
                    input.pulse();
                    continue;
                }
            };
            gate.incoming(kind, value)?;
            last_received = Instant::now();
            input.pulse();
            match kind {
                APPROVE => emit(events, Event::PeerApproved)?,
                REJECT => return Ok("Доверие отклонено на соседнем ПК".into()),
                STOP => {
                    emit(events, Event::PeerStopped)?;
                    return Ok("Соседний ПК остановлен; ожидаем запуска".into());
                }
                PING => {
                    if value != received + 1 {
                        return Err("Нарушен порядок тестовых сообщений".into());
                    }
                    received = value;
                    wire.send(PONG, value)?;
                    emit(events, Event::ProbeReceived { count: received })?;
                }
                PONG => {
                    let (sequence, started) = pending.take().ok_or("Незапрошенный ответ")?;
                    if value != sequence {
                        return Err("Неверный номер ответа".into());
                    }
                    echoes += 1;
                    emit(
                        events,
                        Event::Echo {
                            count: echoes,
                            round_trip_ms: started.elapsed().as_millis(),
                        },
                    )?;
                }
                ALIVE if value == 0 => (),
                input_link::READY..=input_link::PAUSE_BANNER | input::MOVE..=input::ABSOLUTE => {
                    input.incoming(kind, value, &mut wire)?
                }
                _ => return Err("Неверное сообщение протокола".into()),
            }
        }
        if gate.open() && !connected {
            connected = true;
            last_received = Instant::now();
            last_heartbeat = Instant::now();
            emit(events, Event::Connected)?;
        }
        if connected {
            input.tick(&mut wire)?;
            wire.flush()?;
            if !wire.tls.wants_write() {
                if let Ok(block) = bulk.try_recv() {
                    wire.send_data(block)?;
                }
            }
            if last_received.elapsed() >= limits.idle
                || pending.is_some_and(|(_, t)| t.elapsed() >= limits.idle)
            {
                return Err("Соседний ПК не отвечает: соединение закрыто".into());
            }
            if last_heartbeat.elapsed() >= limits.heartbeat {
                wire.send(ALIVE, 0)?;
                last_heartbeat = Instant::now();
            }
        }
        wire.flush()?;
        crate::wake::SocketReady::wait(socket_ready.as_ref(), command_wake, 10);
    }
}

#[cfg(test)]
mod tests;
