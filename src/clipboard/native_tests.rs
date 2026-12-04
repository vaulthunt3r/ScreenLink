use super::*;
use std::process::Command as Process;
use windows_sys::Win32::System::StationsAndDesktops::*;

// A private desktop alone still shares the interactive clipboard. Create a
// fresh window station in a child so that other Rust tests keep their desktop.
unsafe fn isolated_owner() -> HWND {
    let name = wide(&format!("ScreenLink-test-{}", random_id().unwrap()));
    let station = CreateWindowStationW(name.as_ptr(), CWF_CREATE_ONLY, GENERIC_ALL, null());
    assert!(
        !station.is_null(),
        "CreateWindowStation: {}",
        std::io::Error::last_os_error()
    );
    assert_ne!(SetProcessWindowStation(station), 0);
    let desktop = CreateDesktopW(
        wide("Default").as_ptr(),
        null(),
        null(),
        0,
        GENERIC_ALL,
        null(),
    );
    assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
    let mut actual = [0u16; 128];
    assert_ne!(
        GetUserObjectInformationW(
            GetProcessWindowStation(),
            UOI_NAME,
            actual.as_mut_ptr().cast(),
            (actual.len() * 2) as u32,
            null_mut()
        ),
        0
    );
    let name = String::from_utf16_lossy(&actual[..actual.iter().position(|&c| c == 0).unwrap()]);
    assert!(!name.is_empty() && !name.eq_ignore_ascii_case("WinSta0"));
    let owner = CreateWindowExW(
        0,
        wide("STATIC").as_ptr(),
        null(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        null_mut(),
        null_mut(),
        null(),
    );
    assert!(!owner.is_null());
    owner
}

fn endpoint() -> Service {
    let service = Service::start();
    service.command(Command::Enable(true));
    service.command(Command::Peers(vec![0]));
    service
}
fn next_frame(service: &Service, deadline: Instant) -> Data {
    service
        .events
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|e| panic!("{e}: {:?}", service.take_status()))
        .1
}
unsafe fn round_trip(owner: HWND, formats: &[(Kind, Vec<u8>)]) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(8);
    let sender = endpoint();
    let first = 'retry: loop {
        assert!(Instant::now() < deadline, "listener missed all new copies");
        write_native(owner, formats).unwrap();
        let end = Instant::now() + Duration::from_millis(250);
        if let Ok((_, data)) = sender
            .events
            .recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            break 'retry data;
        }
    };
    assert_eq!(first.kind, BEGIN);
    let mut frames = vec![first];
    while frames.last().unwrap().kind != END {
        frames.push(next_frame(&sender, deadline));
    }
    drop(sender);
    write_native(owner, &[(Kind::Text, vec![0, 0])]).unwrap();
    let receiver = endpoint();
    for frame in frames {
        assert!(receiver.command(Command::Incoming(0, frame)));
    }
    assert_eq!(next_frame(&receiver, deadline).kind, APPLIED);
    read_native(owner).unwrap()
}

const TEST_NAME: &str = "clipboard::native_tests::windows_clipboards_round_trip";

fn wait_for_lan(
    session: &crate::lan::Session,
    predicate: impl Fn(&crate::lan::Event) -> bool,
) -> crate::lan::Event {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let event = session
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if predicate(&event) {
            return event;
        }
        assert!(
            !matches!(event, crate::lan::Event::Finished { .. }),
            "{event:?}"
        );
    }
}

fn approve(session: &crate::lan::Session) {
    wait_for_lan(session, |e| matches!(e, crate::lan::Event::Pairing { .. }));
    assert!(session.send(crate::lan::Command::Approve));
    wait_for_lan(session, |e| matches!(e, crate::lan::Event::Connected));
}

fn file_fixture() -> Vec<u8> {
    (0..109 * 1024).map(|i| (i * 31 % 251) as u8).collect()
}

unsafe fn receive_file(owner: HWND, port: u16, dir: &Path) {
    use crate::lan::{Role, Session};
    assert_eq!(cache(), dir.join("NativeKVM/clipboard"));
    fs::create_dir_all(cache().parent().unwrap()).unwrap();
    fs::write(cache(), b"preserve existing object").unwrap();
    let service = endpoint();
    let session = Session::loopback(Role::Connect, port);
    approve(&session);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut applied = false;
    loop {
        assert!(
            Instant::now() < deadline,
            "receiver timed out: {:?}",
            service.take_status()
        );
        for data in session.data.try_iter() {
            assert!(service.command(Command::Incoming(0, data)));
        }
        for (_, data) in service.events.try_iter() {
            assert_eq!(data.kind, APPLIED);
            let snapshot = read_native(owner).unwrap();
            let Payload::File(path) = &snapshot.items[0].payload else {
                panic!("expected file drop")
            };
            assert!(path.starts_with(dir.join("NativeKVM/clipboard-transfers")));
            assert_eq!(path.file_name().unwrap(), "sample.bin");
            assert_eq!(fs::read(path).unwrap(), file_fixture());
            assert_eq!(fs::read(cache()).unwrap(), b"preserve existing object");
            session.send_data(data).unwrap();
            applied = true;
        }
        for event in session.events.try_iter() {
            if let crate::lan::Event::Finished { .. } = event {
                assert!(applied, "session closed before Windows received the file");
                return;
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}

unsafe fn send_file_to_two_pcs(owner: HWND, dir: &Path) {
    use crate::lan::{Event, Role, Session};
    let mut sessions = Vec::new();
    let mut children = Vec::new();
    for i in 0..2 {
        let session = Session::loopback(Role::Listen, 0);
        let Event::Listening { address } =
            wait_for_lan(&session, |e| matches!(e, Event::Listening { .. }))
        else {
            unreachable!()
        };
        let address: std::net::SocketAddrV4 = address.parse().unwrap();
        let profile = dir.join(format!("receiver-{i}"));
        fs::create_dir(&profile).unwrap();
        children.push(
            Process::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST_NAME, "--include-ignored", "--nocapture"])
                .env("SCREENLINK_RECEIVER_PORT", address.port().to_string())
                .env("LOCALAPPDATA", profile)
                .spawn()
                .unwrap(),
        );
        approve(&session);
        sessions.push(session);
    }
    let service = endpoint();
    service.command(Command::Peers(vec![0, 1]));
    let original = dir.join("sample.bin");
    fs::write(&original, file_fixture()).unwrap();
    let formats = [(Kind::File, drop_files(&[original]).unwrap())];
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut pending = VecDeque::new();
    while pending.is_empty() {
        assert!(
            Instant::now() < deadline,
            "sender missed copy: {:?}",
            service.take_status()
        );
        write_native(owner, &formats).unwrap();
        if let Ok(frame) = service.events.recv_timeout(Duration::from_millis(300)) {
            assert_eq!(frame.1.kind, BEGIN);
            pending.push_back(frame);
        }
    }
    // Let the 16-frame GUI channel fill with both copies before resuming the consumer.
    thread::sleep(Duration::from_millis(400));
    let mut blocks = [0; 2];
    loop {
        assert!(
            Instant::now() < deadline,
            "missing confirmation: {blocks:?}"
        );
        pending.extend(service.events.try_iter());
        while let Some((peer, data)) = pending.pop_front() {
            let chunk = data.kind == CHUNK;
            if let Err(data) = sessions[peer].send_data(data) {
                pending.push_front((peer, data));
                break;
            }
            if chunk {
                blocks[peer] += 1;
            }
        }
        for (i, session) in sessions.iter().enumerate() {
            for data in session.data.try_iter() {
                assert_eq!(data.kind, APPLIED);
                assert!(service.command(Command::Incoming(i, data)));
            }
        }
        if let Some(status) = service.take_status() {
            assert!(!status.starts_with("Буфер обмена:"), "{status}");
            if status == "Буфер принят: 2 из 2 ПК" {
                break;
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(blocks, [7, 7]);
    for s in &sessions {
        s.stop();
    }
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
}

#[test]
#[ignore = "creating a uniquely named private window station requires an elevated test runner"]
fn windows_clipboards_round_trip() {
    if let Ok(port) = std::env::var("SCREENLINK_RECEIVER_PORT") {
        assert!(std::env::var_os("SCREENLINK_TEST_CLIPBOARD_DIR").is_some());
        let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        unsafe { receive_file(isolated_owner(), port.parse().unwrap(), &profile) };
        return;
    }
    let Ok(dir) = std::env::var("SCREENLINK_TEST_CLIPBOARD_DIR") else {
        let dir =
            std::env::temp_dir().join(format!("screenlink-clipboard-{}", random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let result = Process::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST_NAME, "--include-ignored", "--nocapture"])
            .env("SCREENLINK_TEST_CLIPBOARD_DIR", &dir)
            .env("LOCALAPPDATA", &dir)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
        return;
    };
    let dir = PathBuf::from(dir);
    assert_eq!(cache(), dir.join("NativeKVM/clipboard"));
    fs::create_dir_all(cache().parent().unwrap()).unwrap();
    fs::write(cache(), b"preserve existing object").unwrap();
    let owner = unsafe { isolated_owner() };
    let text: Vec<u8> = "ScreenLink — тест 📋\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let formats = unsafe { round_trip(owner, &[(Kind::Text, text.clone())]) };
    assert!(
        formats
            .items
            .iter()
            .any(|i| i.entry.kind == Kind::Text
                && matches!(&i.payload,Payload::Memory(b) if *b==text))
    );
    let mut dib = vec![0; 44];
    dib[..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&1u32.to_le_bytes());
    dib[8..12].copy_from_slice(&1u32.to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32u16.to_le_bytes());
    dib[40..].copy_from_slice(&[31, 82, 173, 0]);
    let formats = unsafe { round_trip(owner, &[(Kind::Dib, dib.clone())]) };
    assert!(formats
        .items
        .iter()
        .any(|i| i.entry.kind == Kind::Dib && matches!(&i.payload,Payload::Memory(b) if *b==dib)));
    assert_eq!(fs::read_dir(cache().parent().unwrap()).unwrap().count(), 1);
    unsafe { send_file_to_two_pcs(owner, &dir) };
    assert_eq!(fs::read(cache()).unwrap(), b"preserve existing object");
}
