//! LAN hints only. Discovery never establishes trust or starts an input session.
use crate::platform::{self, LanInterface};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU16, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub const PORT: u16 = 48801;
const QUERY: &[u8] = b"KVM-FIND1";
const ANSWER: &[u8] = b"KVM-HERE1";
const MAX_PACKET: usize = 768;
const TTL: Duration = Duration::from_secs(16);
const PERIOD: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    pub name: String,
    pub system: String,
    pub address: SocketAddrV4,
    #[serde(skip)]
    pub observed: Option<Instant>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub devices: Vec<Found>,
    pub status: String,
    pub local_addresses: Vec<Ipv4Addr>,
    pub queries_sent: u64,
    pub queries_received: u64,
    pub replies_sent: u64,
    pub replies_received: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Advertisement {
    id: String,
    name: String,
    system: String,
    port: u16,
}

fn valid_label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
}
fn random_nonce() -> Result<[u8; 16], String> {
    let mut value = [0; 16];
    SystemRandom::new()
        .fill(&mut value)
        .map_err(|_| "Не удалось создать запрос автопоиска")?;
    Ok(value)
}
fn query(nonce: &[u8; 16]) -> Vec<u8> {
    [QUERY, nonce].concat()
}
fn reply(packet: &[u8], ad: &Advertisement) -> Option<Vec<u8>> {
    if packet.len() != QUERY.len() + 16 || !packet.starts_with(QUERY) {
        return None;
    }
    let mut bytes = [ANSWER, &packet[QUERY.len()..]].concat();
    bytes.extend(serde_json::to_vec(ad).ok()?);
    (bytes.len() <= MAX_PACKET).then_some(bytes)
}
fn decode(packet: &[u8], nonce: &[u8; 16], own_id: &str, source: SocketAddrV4) -> Option<Found> {
    let offset = ANSWER.len() + 16;
    if packet.len() > MAX_PACKET
        || packet.len() <= offset
        || !packet.starts_with(ANSWER)
        || packet[ANSWER.len()..offset] != *nonce
    {
        return None;
    }
    let ad: Advertisement = serde_json::from_slice(&packet[offset..]).ok()?;
    if ad.id == own_id
        || ad.id.len() != 32
        || !ad.id.bytes().all(|c| c.is_ascii_hexdigit())
        || ad.port == 0
        || !valid_label(&ad.name, 64)
        || !valid_label(&ad.system, 48)
    {
        return None;
    }
    Some(Found {
        observed: None,
        name: ad.name,
        system: ad.system,
        address: SocketAddrV4::new(*source.ip(), ad.port),
    })
}
fn allowed_source(ip: Ipv4Addr, interfaces: &[LanInterface]) -> bool {
    crate::lan::is_lan_ip(ip) && interfaces.iter().any(|i| i.contains(ip))
}
#[derive(Default)]
struct Catalog {
    entries: BTreeMap<SocketAddrV4, (Found, Instant)>,
}
impl Catalog {
    fn observe(&mut self, device: Found, at: Instant) {
        if self.entries.len() < 256 || self.entries.contains_key(&device.address) {
            self.entries.insert(device.address, (device, at));
        }
    }
    fn snapshot(&mut self, at: Instant) -> Vec<Found> {
        self.entries
            .retain(|_, (_, seen)| at.duration_since(*seen) < TTL);
        self.entries.values().map(|(d, _)| d.clone()).collect()
    }
}
pub struct Service {
    state: Arc<Mutex<Snapshot>>,
    targets: Arc<Mutex<Vec<Ipv4Addr>>>,
    port: Arc<AtomicU16>,
    search: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}
impl Service {
    pub fn start(port: u16, system: String) -> Self {
        let state = Arc::new(Mutex::new(Snapshot {
            devices: Vec::new(),
            status: "Поиск компьютеров в локальной сети…".into(),
            ..Snapshot::default()
        }));
        let tcp_port = Arc::new(AtomicU16::new(port));
        let search = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let (out, p, q, end) = (
            state.clone(),
            tcp_port.clone(),
            search.clone(),
            stop.clone(),
        );
        let targets = Arc::new(Mutex::new(Vec::new()));
        let worker_targets = targets.clone();
        let failure = state.clone();
        if let Err(e) = thread::Builder::new()
            .name("kvm-discovery".into())
            .spawn(move || {
                if let Err(e) = worker(p, q, end, system, &out, &worker_targets) {
                    if let Ok(mut s) = out.lock() {
                        s.status = e;
                    }
                }
            })
        {
            if let Ok(mut s) = failure.lock() {
                s.status = format!("Автопоиск недоступен: {e}");
            }
        }
        Self {
            state,
            targets,
            port: tcp_port,
            search,
            stop,
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn set_targets(&self, addresses: impl Iterator<Item = Ipv4Addr>) {
        if let Ok(mut targets) = self.targets.lock() {
            *targets = addresses
                .filter(|ip| crate::lan::is_lan_ip(*ip))
                .take(256)
                .collect();
        }
    }
    pub fn refresh(&self) {
        self.search.store(true, Ordering::Release);
    }
    pub fn advertise(&self, port: u16) {
        self.port.store(port, Ordering::Release);
        self.refresh();
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn query_targets(interface: LanInterface, known: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let mut targets: Vec<_> = interface
        .broadcast()
        .into_iter()
        .chain(known.iter().copied().filter(|ip| {
            *ip != interface.address && interface.contains(*ip) && crate::lan::is_lan_ip(*ip)
        }))
        .collect();
    targets.sort_unstable();
    targets.dedup();
    targets
}

fn worker(
    port: Arc<AtomicU16>,
    search: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    system: String,
    state: &Mutex<Snapshot>,
    targets: &Mutex<Vec<Ipv4Addr>>,
) -> Result<(), String> {
    let id = random_nonce()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let hostname = std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| valid_label(s, 64))
        .unwrap_or_else(|| system.clone());
    let mut ad = Advertisement {
        id,
        name: hostname,
        system,
        port: port.load(Ordering::Acquire),
    };
    let mut listener = None;
    let mut interfaces = Vec::new();
    let mut senders: Vec<(UdpSocket, LanInterface)> = Vec::new();
    let mut catalog = Catalog::default();
    let mut nonce = random_nonce()?;
    let mut next = Instant::now();
    let mut budget_at = Instant::now();
    let mut replies = 0u32;
    let mut status = String::new();
    let mut snapshot = Snapshot::default();
    while !stop.load(Ordering::Acquire) {
        let tcp_port = port.load(Ordering::Acquire);
        ad.port = tcp_port;
        let now = Instant::now();
        // Consume Refresh even on a scheduled search. Otherwise the next iteration
        // replaces the nonce immediately and discards replies to the first request.
        let requested = search.swap(false, Ordering::AcqRel);
        if now >= next || requested {
            next = now + PERIOD;
            status.clear();
            let fresh = match platform::lan_interfaces() {
                Ok(interfaces) => interfaces,
                Err(e) => {
                    status = e;
                    Vec::new()
                }
            };
            snapshot.local_addresses = fresh.iter().map(|i| i.address).collect();
            if tcp_port == 0 {
                interfaces = fresh;
                senders.clear();
                listener = None;
            } else {
                nonce = random_nonce()?;
                if listener.is_none() {
                    match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).and_then(|s| {
                        s.set_nonblocking(true)?;
                        s.set_ttl(1)?;
                        Ok(s)
                    }) {
                        Ok(socket) => listener = Some(socket),
                        Err(e) => status = format!("Приём автопоиска недоступен: {e}"),
                    }
                }
                if interfaces != fresh || senders.is_empty() {
                    interfaces = fresh;
                    senders.clear();
                    for interface in &interfaces {
                        match UdpSocket::bind((interface.address, 0)).and_then(|s| {
                            s.set_broadcast(true)?;
                            s.set_nonblocking(true)?;
                            s.set_ttl(1)?;
                            Ok(s)
                        }) {
                            Ok(socket) => senders.push((socket, *interface)),
                            Err(e) => status = format!("Автопоиск на {}: {e}", interface.address),
                        }
                    }
                }
                let known = targets.lock().map(|t| t.clone()).unwrap_or_default();
                let packet = query(&nonce);
                for (socket, interface) in &senders {
                    // Query only the broadcast and addresses already entered/saved by the user.
                    // An address remains an untrusted discovery hint, never an identity.
                    for address in query_targets(*interface, &known) {
                        match socket.send_to(&packet, (address, PORT)) {
                            Ok(_) => snapshot.queries_sent += 1,
                            Err(e) => status = format!("Не удалось отправить поиск: {e}"),
                        }
                    }
                }
                if senders.is_empty() {
                    status = "Нет доступной локальной сети. Подключите Ethernet или Wi-Fi.".into();
                }
            }
        }
        if tcp_port != 0 {
            if now.duration_since(budget_at) >= Duration::from_secs(1) {
                budget_at = now;
                replies = 0;
            }
            if let Some(socket) = &listener {
                for _ in 0..32 {
                    let mut bytes = [0; MAX_PACKET + 1];
                    let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut bytes) else {
                        break;
                    };
                    if replies >= 32 || !allowed_source(*from.ip(), &interfaces) {
                        continue;
                    }
                    if let Some(answer) = reply(&bytes[..n], &ad) {
                        snapshot.queries_received += 1;
                        if socket.send_to(&answer, from).is_ok() {
                            snapshot.replies_sent += 1;
                        }
                        replies += 1;
                    }
                }
            }
            for (socket, _) in &senders {
                for _ in 0..32 {
                    let mut bytes = [0; MAX_PACKET + 1];
                    let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut bytes) else {
                        break;
                    };
                    if from.port() != PORT || !allowed_source(*from.ip(), &interfaces) {
                        continue;
                    }
                    if let Some(mut device) = decode(&bytes[..n], &nonce, &ad.id, from) {
                        snapshot.replies_received += 1;
                        device.observed = Some(now);
                        catalog.observe(device, now);
                    }
                }
            }
        }
        snapshot.devices = if tcp_port == 0 {
            Vec::new()
        } else {
            catalog.snapshot(now)
        };
        snapshot.status = if tcp_port == 0 {
            "Автопоиск остановлен".into()
        } else if !status.is_empty() {
            status.clone()
        } else if snapshot.devices.is_empty() {
            "Ищем ScreenLink… Запустите новую версию на другом ПК.".into()
        } else {
            format!("Найдено компьютеров: {}", snapshot.devices.len())
        };
        if let Ok(mut old) = state.lock() {
            if *old != snapshot {
                *old = snapshot.clone();
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ad() -> Advertisement {
        Advertisement {
            id: "a".repeat(32),
            name: "DESKTOP-WIN10".into(),
            system: "Windows 10".into(),
            port: 48800,
        }
    }
    fn address() -> SocketAddrV4 {
        "192.168.50.20:48801".parse().unwrap()
    }
    #[test]
    fn nonce_and_source_determine_discovered_endpoint() {
        let nonce = [5; 16];
        let response = reply(&query(&nonce), &ad()).unwrap();
        let peer = decode(&response, &nonce, "other", address()).unwrap();
        assert_eq!(peer.address.to_string(), "192.168.50.20:48800");
        assert!(decode(&response, &[6; 16], "other", address()).is_none());
        assert!(decode(&response, &nonce, &ad().id, address()).is_none());
    }
    #[test]
    fn rejects_malformed_and_oversized_advertisements() {
        let nonce = [5; 16];
        let mut data = ad();
        data.name = "bad\nname".into();
        assert!(decode(
            &reply(&query(&nonce), &data).unwrap(),
            &nonce,
            "other",
            address()
        )
        .is_none());
        data = ad();
        data.port = 0;
        assert!(decode(
            &reply(&query(&nonce), &data).unwrap(),
            &nonce,
            "other",
            address()
        )
        .is_none());
        assert!(reply(&[0; 1024], &ad()).is_none());
        assert!(decode(&[0; 1024], &nonce, "other", address()).is_none());
    }
    #[test]
    fn interface_broadcast_and_scope_use_actual_prefix() {
        let interface = LanInterface {
            address: "192.168.2.44".parse().unwrap(),
            prefix: 23,
        };
        assert_eq!(interface.broadcast().unwrap().to_string(), "192.168.3.255");
        assert!(allowed_source("192.168.3.9".parse().unwrap(), &[interface]));
        assert!(!allowed_source(
            "192.168.4.9".parse().unwrap(),
            &[interface]
        ));
        assert!(!allowed_source(Ipv4Addr::LOCALHOST, &[interface]));
        assert!(LanInterface {
            prefix: 32,
            ..interface
        }
        .broadcast()
        .is_none());
    }
    #[test]
    fn duplicates_refresh_and_expire_without_hiding_others() {
        let now = Instant::now();
        let mut catalog = Catalog::default();
        let peer = decode(
            &reply(&query(&[1; 16]), &ad()).unwrap(),
            &[1; 16],
            "other",
            address(),
        )
        .unwrap();
        catalog.observe(peer.clone(), now);
        catalog.observe(peer, now + Duration::from_secs(5));
        assert_eq!(catalog.snapshot(now + Duration::from_secs(17)).len(), 1);
        assert!(catalog.snapshot(now + Duration::from_secs(22)).is_empty());
    }
    #[test]
    fn unicast_fallback_uses_only_known_addresses_on_this_interface() {
        let interface = LanInterface {
            address: "192.168.50.21".parse().unwrap(),
            prefix: 24,
        };
        let known = [
            "192.168.50.17",
            "192.168.50.17",
            "192.168.2.44",
            "8.8.8.8",
            "192.168.50.21",
        ]
        .map(|s| s.parse().unwrap());
        assert_eq!(
            query_targets(interface, &known),
            ["192.168.50.17", "192.168.50.255"].map(|s| s.parse::<Ipv4Addr>().unwrap())
        );
    }
    #[test]
    fn real_udp_query_and_reply_on_loopback_only() {
        let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        b.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let nonce = [7; 16];
        a.send_to(&query(&nonce), b.local_addr().unwrap()).unwrap();
        let mut buffer = [0; MAX_PACKET];
        let (n, source) = b.recv_from(&mut buffer).unwrap();
        b.send_to(&reply(&buffer[..n], &ad()).unwrap(), source)
            .unwrap();
        let (n, source) = a.recv_from(&mut buffer).unwrap();
        let SocketAddr::V4(source) = source else {
            panic!()
        };
        assert_eq!(
            decode(&buffer[..n], &nonce, "other", source)
                .unwrap()
                .system,
            "Windows 10"
        );
    }
}
