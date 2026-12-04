use super::*;

#[test]
fn persistent_certificates_reconnect_with_new_codes_and_forgetting_blocks_trust() {
    use crate::trust::{Decision, Device, Store};
    let mut left = Store::temporary().unwrap();
    let mut right = Store::temporary().unwrap();
    let mut previous_code = String::new();
    for round in 0..4 {
        let server = Session::spawn_with(
            Role::Listen,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            true,
            Limits::default(),
            Some(left.identity.clone()),
            None,
        );
        let Event::Listening { address } = until(&server, |e| matches!(e, Event::Listening { .. }))
        else {
            unreachable!()
        };
        let address = address.parse::<SocketAddrV4>().unwrap();
        let client = Session::spawn_with(
            Role::Connect,
            address,
            true,
            Limits::default(),
            Some(right.identity.clone()),
            None,
        );
        let Event::Pairing {
            code: a,
            peer_fingerprint: ap,
            ..
        } = until(&server, |e| matches!(e, Event::Pairing { .. }))
        else {
            unreachable!()
        };
        let Event::Pairing {
            code: b,
            peer_fingerprint: bp,
            ..
        } = until(&client, |e| matches!(e, Event::Pairing { .. }))
        else {
            unreachable!()
        };
        assert_eq!(a, b);
        assert_ne!(a, previous_code);
        previous_code = a;
        assert_eq!(ap, right.identity.fingerprint());
        assert_eq!(bp, left.identity.fingerprint());
        if round == 2 {
            left.forget(&ap).unwrap();
            assert_eq!(left.decision(&ap, None, false), Decision::Compare);
            server.send(Command::Reject);
            client.send(Command::Approve);
            let event = until(&client, |e| {
                matches!(e, Event::Connected | Event::Finished { .. })
            });
            assert!(matches!(event, Event::Finished { .. }));
        } else if round == 3 {
            // Re-pairing a forgotten device waits for the receiving user's explicit approval.
            assert!(left.revoked(&ap));
            assert_eq!(left.decision(&ap, None, false), Decision::Compare);
            client.send(Command::Approve);
            until(&server, |e| matches!(e, Event::PeerApproved));
            assert!(server
                .events
                .try_iter()
                .all(|e| !matches!(e, Event::Connected)));
            assert!(!left.known(&ap));
            server.send(Command::Approve);
            until(&server, |e| matches!(e, Event::Connected));
            until(&client, |e| matches!(e, Event::Connected));
        } else {
            let expected = if round == 0 {
                Decision::Compare
            } else {
                Decision::Trusted
            };
            assert_eq!(left.decision(&ap, None, false), expected);
            assert_eq!(right.decision(&bp, None, false), expected);
            server.send(Command::Approve);
            client.send(Command::Approve);
            until(&server, |e| matches!(e, Event::Connected));
            until(&client, |e| matches!(e, Event::Connected));
            left.remember(Device {
                fingerprint: ap,
                address: "192.168.50.20".into(),
                port: 48800,
                dial: false,
                name: "Windows 10".into(),
            })
            .unwrap();
            right
                .remember(Device {
                    fingerprint: bp,
                    address: "192.168.50.21".into(),
                    port: 48800,
                    dial: true,
                    name: "Windows 11".into(),
                })
                .unwrap();
        }
    }
}

#[test]
fn variable_blocks_survive_every_fragment_boundary_and_reject_oversize() {
    let payload = vec![0xa5; MAX_DATA];
    let mut bytes = vec![DATA];
    bytes.extend_from_slice(&((7u64 << 32) | payload.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&payload);
    bytes.push(ALIVE);
    bytes.extend_from_slice(&0u64.to_be_bytes());
    for cut in [
        0,
        1,
        8,
        9,
        10,
        100,
        MAX_DATA,
        MAX_DATA + 8,
        MAX_DATA + 9,
        bytes.len(),
    ] {
        let mut buffer = bytes[..cut].to_vec();
        let mut frames = decode_frames(&mut buffer).unwrap();
        buffer.extend_from_slice(&bytes[cut..]);
        frames.extend(decode_frames(&mut buffer).unwrap());
        assert!(buffer.is_empty());
        assert_eq!(frames.len(), 2);
        assert!(matches!(&frames[0],Frame::Data(d) if d.kind==7 && d.bytes==payload));
        assert!(matches!(&frames[1], Frame::Control(ALIVE, 0)));
    }
    let mut malicious = vec![DATA];
    malicious.extend_from_slice(&(MAX_DATA as u64 + 1).to_be_bytes());
    assert!(decode_frames(&mut malicious).is_err());
}

#[test]
fn encrypted_bulk_preserves_bytes_and_input_controller_lease_releases_keys() {
    let (receiver, sender, _) = paired();
    receiver.send(Command::Approve);
    sender.send(Command::Approve);
    until(&receiver, |e| matches!(e, Event::Connected));
    until(&sender, |e| matches!(e, Event::Connected));
    let payload = vec![0x5a; MAX_DATA];
    sender
        .send_data(Data {
            kind: 91,
            bytes: payload.clone(),
        })
        .unwrap();
    let received = receiver.data.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(received.bytes, payload);
    receiver.send(Command::AllowInput(true));
    until(&sender, |e| {
        matches!(
            e,
            Event::InputState {
                peer_ready: true,
                ..
            }
        )
    });
    sender.send(Command::ControlExternal);
    until(
        &sender,
        |e| matches!(e,Event::InputState{mode,..} if mode=="sending"),
    );
    sender.send(Command::Input(input::Packet::Key {
        vk: 0xa0,
        scan: 42,
        extended: false,
        down: true,
    }));
    sender.send(Command::Input(input::Packet::Absolute { x: -100, y: 500 }));
    until(&receiver, |e| {
        matches!(e, Event::InputStats { injected: 2, .. })
    });
    until(&receiver, |e| {
        matches!(
            e,
            Event::InputStats {
                released: 1,
                pending_release: 0,
                ..
            }
        )
    });
    until(
        &sender,
        |e| matches!(e,Event::InputState{mode,..} if mode=="local"),
    );
}

fn until(session: &Session, predicate: impl Fn(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let event = session
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("event before deadline");
        if predicate(&event) {
            return event;
        }
        assert!(
            !matches!(event, Event::Finished { .. }),
            "Unexpected finish: {event:?}"
        );
    }
}

fn paired() -> (Session, Session, String) {
    let server = Session::loopback(Role::Listen, 0);
    let Event::Listening { address } = until(&server, |e| matches!(e, Event::Listening { .. }))
    else {
        unreachable!()
    };
    let address: SocketAddrV4 = address.parse().unwrap();
    let client = Session::loopback(Role::Connect, address.port());
    let Event::Pairing { code: s, .. } = until(&server, |e| matches!(e, Event::Pairing { .. }))
    else {
        unreachable!()
    };
    let Event::Pairing { code: c, .. } = until(&client, |e| matches!(e, Event::Pairing { .. }))
    else {
        unreachable!()
    };
    assert_eq!(
        s, c,
        "TLS exporter must identify the same channel on both ends"
    );
    (server, client, s)
}

#[test]
fn both_approvals_are_required_and_probes_work_both_directions() {
    let (server, client, _) = paired();
    server.send(Command::Ping);
    client.send(Command::Ping);
    server.send(Command::Approve);
    until(&server, |e| matches!(e, Event::LocalApproved));
    until(&client, |e| matches!(e, Event::PeerApproved));
    assert!(server
        .events
        .recv_timeout(Duration::from_millis(100))
        .is_err());
    assert!(client
        .events
        .recv_timeout(Duration::from_millis(100))
        .is_err());
    client.send(Command::Approve);
    until(&server, |e| matches!(e, Event::Connected));
    until(&client, |e| matches!(e, Event::Connected));
    server.send(Command::Ping);
    client.send(Command::Ping);
    until(&server, |e| matches!(e, Event::Echo { count: 1, .. }));
    until(&client, |e| matches!(e, Event::Echo { count: 1, .. }));
    server.stop();
    until(&client, |e| matches!(e, Event::Finished { .. }));
}

#[test]
fn refusal_closes_both_peers_without_connection() {
    let (server, client, _) = paired();
    client.send(Command::Approve);
    until(&server, |e| matches!(e, Event::PeerApproved));
    server.send(Command::Reject);
    let ended = until(&client, |e| matches!(e, Event::Finished { .. }));
    assert!(
        matches!(ended, Event::Finished { error: false, .. }),
        "{ended:?}"
    );
    until(&server, |e| matches!(e, Event::Finished { .. }));
}

#[test]
fn new_connections_have_different_comparison_codes() {
    let (s1, c1, first) = paired();
    let (s2, c2, second) = paired();
    assert_ne!(first, second);
    for s in [s1, c1, s2, c2] {
        s.stop();
    }
}

#[test]
fn listener_cancels_and_releases_port() {
    let server = Session::loopback(Role::Listen, 0);
    let Event::Listening { address } = until(&server, |e| matches!(e, Event::Listening { .. }))
    else {
        unreachable!()
    };
    server.stop();
    until(&server, |e| matches!(e, Event::Finished { .. }));
    let rebound = TcpListener::bind(address).expect("listener must be gone before Finished");
    drop(rebound);
}

#[test]
fn public_unspecified_and_multicast_addresses_are_rejected() {
    for ip in [
        "8.8.8.8",
        "0.0.0.0",
        "127.0.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "172.32.0.1",
    ] {
        assert!(Session::start(
            Role::Connect,
            SocketAddrV4::new(ip.parse().unwrap(), DEFAULT_PORT)
        )
        .is_err());
    }
    for ip in [
        "10.0.0.1",
        "192.168.50.17",
        "172.16.0.1",
        "172.31.255.1",
        "169.254.1.2",
    ] {
        assert!(is_lan_ip(ip.parse().unwrap()));
    }
}

#[test]
fn malicious_frames_cannot_open_the_approval_gate() {
    for local in [false, true] {
        let mut gate = Gate { local, peer: false };
        for kind in [
            PING,
            PONG,
            ALIVE,
            input_link::READY,
            input_link::START,
            input::KEY,
            input::MOVE,
            0,
            255,
        ] {
            assert!(gate.incoming(kind, 1).is_err());
        }
        assert!(gate.incoming(APPROVE, 1).is_err());
        gate.incoming(APPROVE, 0).unwrap();
        assert!(gate.incoming(APPROVE, 0).is_err());
        assert_eq!(gate.open(), local);
        assert_eq!(gate.incoming(PING, 1).is_ok(), local);
    }
}

#[test]
fn oversized_bootstrap_and_stalled_clients_are_closed() {
    for oversized in [true, false] {
        let limits = Limits {
            handshake: Duration::from_millis(250),
            ..Limits::default()
        };
        let server = Session::spawn(
            Role::Listen,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            true,
            limits,
        );
        let Event::Listening { address } = until(&server, |e| matches!(e, Event::Listening { .. }))
        else {
            unreachable!()
        };
        let mut client = TcpStream::connect(address).unwrap();
        if oversized {
            let mut data = MAGIC.to_vec();
            data.extend_from_slice(&u16::MAX.to_be_bytes());
            client.write_all(&data).unwrap();
        }
        let ended = until(&server, |e| matches!(e, Event::Finished { .. }));
        assert!(matches!(ended, Event::Finished { error: true, .. }));
    }
}

fn raw_tls_peer(limits: Limits) -> (Session, Wire) {
    let server = Session::spawn(
        Role::Listen,
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        true,
        limits,
    );
    let Event::Listening { address } = until(&server, |e| matches!(e, Event::Listening { .. }))
    else {
        unreachable!()
    };
    let identity = Identity::generate("kvm-peer.local").unwrap();
    let mut socket = TcpStream::connect(address).unwrap();
    socket.set_nonblocking(true).unwrap();
    socket.set_nodelay(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let cert = bootstrap(&mut socket, &identity, &AtomicBool::new(false), deadline).unwrap();
    let (_, config) = security::lan_configs(&identity, cert).unwrap();
    let tls = Connection::Client(
        ClientConnection::new(config, "kvm-peer.local".try_into().unwrap()).unwrap(),
    );
    let mut wire = Wire {
        socket,
        tls,
        plaintext: Vec::new(),
        closed: false,
    };
    while wire.tls.is_handshaking() {
        assert!(Instant::now() < deadline);
        wire.pump().unwrap();
        thread::sleep(TICK);
    }
    wire.flush().unwrap();
    until(&server, |e| matches!(e, Event::Pairing { .. }));
    (server, wire)
}

#[test]
fn queued_clipboard_file_crosses_tls_records_on_two_connections() {
    let file: Vec<_> = (0..109 * 1024).map(|i| (i * 31 % 251) as u8).collect();
    let mut peers = Vec::new();
    for _ in 0..2 {
        let (sender, mut receiver) = raw_tls_peer(Limits::default());
        sender.send(Command::Approve);
        receiver.send(APPROVE, 0).unwrap();
        receiver.flush().unwrap();
        until(&sender, |e| matches!(e, Event::Connected));
        for (i, chunk) in file.chunks(MAX_DATA - 8).enumerate() {
            let mut bytes = ((i * (MAX_DATA - 8)) as u64).to_be_bytes().to_vec();
            bytes.extend_from_slice(chunk);
            sender.send_data(Data { kind: 92, bytes }).unwrap();
        }
        peers.push((sender, receiver));
    }
    for (_sender, mut receiver) in peers {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut backlog = vec![0; 3 * MAX_DATA];
        while receiver.socket.peek(&mut backlog).unwrap_or(0) < 2 * MAX_DATA {
            assert!(Instant::now() < deadline, "file did not reach socket");
            thread::sleep(TICK);
        }
        let mut bytes = Vec::new();
        while bytes.len() < file.len() {
            assert!(Instant::now() < deadline);
            for frame in receiver.pump().unwrap() {
                if let Frame::Data(block) = frame {
                    assert_eq!(block.kind, 92);
                    assert_eq!(block.bytes[..8], (bytes.len() as u64).to_be_bytes());
                    bytes.extend_from_slice(&block.bytes[8..]);
                }
            }
        }
        assert_eq!(bytes, file);
    }
}

#[test]
fn encrypted_probe_before_approval_is_rejected_by_real_session() {
    let (server, mut peer) = raw_tls_peer(Limits::default());
    peer.send(PING, 1).unwrap();
    peer.flush().unwrap();
    let ended = until(&server, |e| matches!(e, Event::Finished { .. }));
    assert!(matches!(ended, Event::Finished { error: true, .. }));
}

#[test]
fn bulk_data_is_rejected_before_mutual_approval() {
    let (server, mut peer) = raw_tls_peer(Limits::default());
    peer.send_data(Data {
        kind: 91,
        bytes: vec![0; 64],
    })
    .unwrap();
    peer.flush().unwrap();
    assert!(matches!(
        until(&server, |e| matches!(e, Event::Finished { .. })),
        Event::Finished { error: true, .. }
    ));
    assert!(server.data.try_recv().is_err());
}

#[test]
fn fragmented_frames_survive_reads_and_silent_peer_times_out() {
    let limits = Limits {
        heartbeat: Duration::from_millis(30),
        idle: Duration::from_millis(300),
        ..Limits::default()
    };
    let (server, mut peer) = raw_tls_peer(limits);
    server.send(Command::Approve);
    until(&server, |e| matches!(e, Event::LocalApproved));
    // Deliver one application frame across multiple TLS records / network reads.
    peer.tls.writer().write_all(&[APPROVE, 0, 0]).unwrap();
    peer.flush().unwrap();
    assert!(server
        .events
        .recv_timeout(Duration::from_millis(50))
        .is_err());
    peer.tls.writer().write_all(&[0; 6]).unwrap();
    peer.flush().unwrap();
    until(&server, |e| matches!(e, Event::Connected));
    let frame = [PING, 0, 0, 0, 0, 0, 0, 0, 1];
    peer.tls.writer().write_all(&frame[..5]).unwrap();
    peer.flush().unwrap();
    assert!(server
        .events
        .recv_timeout(Duration::from_millis(30))
        .is_err());
    peer.tls.writer().write_all(&frame[5..]).unwrap();
    peer.flush().unwrap();
    until(&server, |e| matches!(e, Event::ProbeReceived { count: 1 }));
    let ended = until(&server, |e| matches!(e, Event::Finished { .. }));
    assert!(matches!(ended, Event::Finished { error: true, .. }));
}

#[test]
fn pairing_times_out_without_user_confirmation() {
    let limits = Limits {
        pairing: Duration::from_millis(150),
        ..Limits::default()
    };
    let (server, _peer) = raw_tls_peer(limits);
    let ended = until(&server, |e| matches!(e, Event::Finished { .. }));
    assert!(matches!(ended, Event::Finished { error: true, .. }));
}

fn approved_pair() -> (Session, Session) {
    let (server, client, _) = paired();
    server.send(Command::Approve);
    client.send(Command::Approve);
    until(&server, |e| matches!(e, Event::Connected));
    until(&client, |e| matches!(e, Event::Connected));
    (server, client)
}
fn start_input(receiver: &Session, sender: &Session) {
    receiver.send(Command::AllowInput(true));
    until(sender, |e| {
        matches!(
            e,
            Event::InputState {
                peer_ready: true,
                ..
            }
        )
    });
    sender.send(Command::Control);
    until(
        sender,
        |e| matches!(e,Event::InputState {mode,..} if mode=="sending"),
    );
    until(
        receiver,
        |e| matches!(e,Event::InputState {mode,..} if mode=="receiving"),
    );
}

#[test]
fn tls_pairing_does_not_authorize_input_or_unsolicited_control() {
    for kind in [input::KEY, input_link::START] {
        let (server, mut peer) = raw_tls_peer(Limits::default());
        server.send(Command::Approve);
        until(&server, |e| matches!(e, Event::LocalApproved));
        peer.send(APPROVE, 0).unwrap();
        peer.flush().unwrap();
        until(&server, |e| matches!(e, Event::Connected));
        let value = if kind == input::KEY {
            input::Packet::Key {
                vk: 0x41,
                scan: 30,
                extended: false,
                down: true,
            }
            .encode()
            .1
        } else {
            0
        };
        peer.send(kind, value).unwrap();
        peer.flush().unwrap();
        assert!(matches!(
            until(&server, |e| matches!(e, Event::Finished { .. })),
            Event::Finished { error: true, .. }
        ));
    }
}

#[test]
fn three_computers_keep_both_connections_and_release_before_switching() {
    let (receiver_a, sender_a) = approved_pair();
    let (receiver_b, sender_b) = approved_pair();
    for (receiver, sender) in [(&receiver_a, &sender_a), (&receiver_b, &sender_b)] {
        start_input(receiver, sender);
        sender.send(Command::DiagnosticInput(input::Packet::Key {
            vk: 0xa0,
            scan: 42,
            extended: false,
            down: true,
        }));
        sender.send(Command::DiagnosticInput(input::Packet::Button {
            id: 0,
            down: true,
        }));
        sender.send(Command::DiagnosticInput(input::Packet::Move {
            dx: 24,
            dy: -12,
        }));
        sender.send(Command::DiagnosticInput(input::Packet::Wheel {
            delta: -120,
            horizontal: false,
        }));
        until(receiver, |e| {
            matches!(
                e,
                Event::InputStats {
                    injected: 4,
                    simulated: true,
                    ..
                }
            )
        });
        sender.send(Command::EndInput);
        until(
            sender,
            |e| matches!(e,Event::InputState {mode,..} if mode=="local"),
        );
        until(receiver, |e| {
            matches!(
                e,
                Event::InputStats {
                    released: 2,
                    pending_release: 0,
                    ..
                }
            )
        });
        sender.send(Command::Ping);
        until(sender, |e| matches!(e, Event::Echo { count: 1, .. }));
    }
    // Switching back requires no new TLS channel or pairing approval.
    sender_a.send(Command::Control);
    until(
        &sender_a,
        |e| matches!(e,Event::InputState {mode,..} if mode=="sending"),
    );
    sender_a.send(Command::EndInput);
    until(
        &sender_a,
        |e| matches!(e,Event::InputState {mode,..} if mode=="local"),
    );
    sender_b.send(Command::Ping);
    until(&sender_b, |e| matches!(e, Event::Echo { count: 2, .. }));
}

#[test]
fn disconnect_releases_remote_modifiers_and_mouse_buttons() {
    let (receiver, sender) = approved_pair();
    start_input(&receiver, &sender);
    sender.send(Command::DiagnosticInput(input::Packet::Key {
        vk: 0xa2,
        scan: 29,
        extended: false,
        down: true,
    }));
    sender.send(Command::DiagnosticInput(input::Packet::Button {
        id: 2,
        down: true,
    }));
    until(&receiver, |e| {
        matches!(e, Event::InputStats { injected: 2, .. })
    });
    sender.stop();
    until(&receiver, |e| {
        matches!(
            e,
            Event::InputStats {
                released: 2,
                pending_release: 0,
                ..
            }
        )
    });
    until(&receiver, |e| matches!(e, Event::Finished { .. }));
}

#[test]
fn intentional_peer_stop_is_reported_before_session_finishes() {
    let (mut server, client, _) = paired();
    server.send(Command::Approve);
    client.send(Command::Approve);
    until(&server, |e| matches!(e, Event::Connected));
    until(&client, |e| matches!(e, Event::Connected));
    server.shutdown();
    assert!(matches!(
        until(&client, |e| matches!(
            e,
            Event::PeerStopped | Event::Finished { .. }
        )),
        Event::PeerStopped
    ));
    assert!(matches!(
        until(&client, |e| matches!(e, Event::Finished { .. })),
        Event::Finished { error: false, .. }
    ));
}
