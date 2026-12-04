use super::*;

#[test]
fn receiver_mouse_motion_is_suppressed_without_revoking_remote_input() {
    let mut runtime = Runtime::start(Mode::Receive, true).unwrap();
    runtime.set_receive_options(true, crate::config::Hotkeys::default());
    let (outgoing, _) = mpsc::sync_channel(8);
    HOOK.with(|cell| {
        *cell.borrow_mut() = Some(HookState {
            mode: Mode::Receive,
            shared: runtime.shared.clone(),
            outgoing,
            anchor: POINT { x: 0, y: 0 },
            pending_x: 0,
            pending_y: 0,
            keys: [false; 256],
            passed_keys: [false; 256],
        })
    });
    let data: MSLLHOOKSTRUCT = unsafe { zeroed() };
    // Call the production callback directly: it returns before any Windows API,
    // and no native hook or actual input is installed by this simulated runtime.
    for _ in 0..10 {
        assert_eq!(
            unsafe { mouse(0, WM_MOUSEMOVE as usize, &data as *const _ as isize) },
            1
        );
    }
    assert!(runtime.stopped().is_none());
    HOOK.with(|cell| *cell.borrow_mut() = None);
    runtime.finish();
}

fn receiver_hook(runtime: &Runtime) -> HookState {
    let (outgoing, _) = mpsc::sync_channel(8);
    HookState {
        mode: Mode::Receive,
        shared: runtime.shared.clone(),
        outgoing,
        anchor: POINT { x: 0, y: 0 },
        pending_x: 0,
        pending_y: 0,
        keys: [false; 256],
        passed_keys: [false; 256],
    }
}

#[test]
fn physical_receiver_devices_remain_available_without_stopping_remote_input() {
    let mut runtime = Runtime::start(Mode::Receive, true).unwrap();
    let mut hook = receiver_hook(&runtime);
    for message in [
        WM_MOUSEMOVE,
        WM_LBUTTONDOWN,
        WM_LBUTTONUP,
        WM_RBUTTONDOWN,
        WM_RBUTTONUP,
        WM_MBUTTONDOWN,
        WM_MBUTTONUP,
        WM_XBUTTONDOWN,
        WM_XBUTTONUP,
        WM_MOUSEWHEEL,
        WM_MOUSEHWHEEL,
    ] {
        assert!(!hook.local_mouse(message, 1 << 16));
    }
    for key in [65, 160, 162, 164] {
        assert!(!hook.local_keyboard(key, true));
        assert!(!hook.local_keyboard(key, false));
    }
    assert!(runtime.stopped().is_none());
    let key = Packet::Key {
        vk: 66,
        scan: 48,
        extended: false,
        down: true,
    };
    runtime.push(key).unwrap();
    runtime.push(key.up()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while runtime.stats().injected < 2 && Instant::now() < deadline {
        runtime.pulse();
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(runtime.stats().injected, 2);
    assert!(runtime.stopped().is_none());
    runtime.finish();
}

#[test]
fn enabling_receiver_blocking_preserves_releases_and_can_be_disabled_live() {
    let mut runtime = Runtime::start(Mode::Receive, true).unwrap();
    let mut hook = receiver_hook(&runtime);
    assert!(!hook.local_keyboard(65, true));
    assert!(!hook.local_mouse(WM_LBUTTONDOWN, 0));
    runtime.set_receive_options(true, crate::config::Hotkeys::default());
    assert!(hook.local_mouse(WM_MOUSEMOVE, 0));
    assert!(hook.local_mouse(WM_MOUSEWHEEL, 0));
    assert!(!hook.local_keyboard(65, false));
    assert!(!hook.local_mouse(WM_LBUTTONUP, 0));
    assert!(hook.local_keyboard(65, true));
    assert!(hook.local_keyboard(65, false));
    assert!(hook.local_mouse(WM_LBUTTONDOWN, 0));
    assert!(hook.local_mouse(WM_LBUTTONUP, 0));
    assert!(runtime.stopped().is_none());
    runtime.set_receive_options(false, crate::config::Hotkeys::default());
    assert!(!hook.local_keyboard(65, true));
    assert!(!hook.local_keyboard(65, false));
    assert!(!hook.local_mouse(WM_MOUSEMOVE, 0));
    assert!(runtime.stopped().is_none());
    runtime.finish();
}

#[test]
fn receiver_emergency_return_works_with_custom_hotkey_in_both_modes() {
    for blocked in [false, true] {
        let hotkeys = crate::config::Hotkeys {
            return_key: 122,
            return_modifiers: 3,
            ..crate::config::Hotkeys::default()
        };
        let mut runtime = Runtime::receive(true, blocked, hotkeys).unwrap();
        let mut hook = receiver_hook(&runtime);
        assert_eq!(hook.local_keyboard(122, true), blocked);
        assert_eq!(hook.local_keyboard(122, false), blocked);
        assert!(runtime.stopped().is_none());
        assert_eq!(hook.local_keyboard(160, true), blocked);
        assert_eq!(hook.local_keyboard(162, true), blocked);
        assert!(hook.local_keyboard(122, true));
        assert_eq!(runtime.shared.reason.load(Ordering::Acquire), 1);
        runtime.finish();
    }
}

#[test]
fn codec_roundtrip_and_rejects_noncanonical_frames() {
    for packet in [
        Packet::Absolute { x: -3840, y: 2160 },
        Packet::Move {
            dx: i16::MIN,
            dy: i16::MAX,
        },
        Packet::Key {
            vk: 0xa3,
            scan: 0x1d,
            extended: true,
            down: true,
        },
        Packet::Key {
            vk: 0x41,
            scan: 30,
            extended: false,
            down: false,
        },
        Packet::Button { id: 4, down: true },
        Packet::Wheel {
            delta: -120,
            horizontal: true,
        },
    ] {
        let (k, v) = packet.encode();
        assert_eq!(Packet::decode(k, v).unwrap(), packet);
    }
    for (k, v) in [
        (MOVE, 1 << 32),
        (KEY, 1 << 18),
        (KEY, 0),
        (BUTTON, 5),
        (BUTTON, 1 << 9),
        (WHEEL, 0),
        (WHEEL, 1 << 17),
        (255, 0),
    ] {
        assert!(Packet::decode(k, v).is_err());
    }
}

#[test]
fn release_only_owned_keys_and_buttons_and_preserve_failed_releases() {
    let mut held = Held::default();
    let key = Packet::Key {
        vk: 0x41,
        scan: 30,
        extended: false,
        down: true,
    };
    let button = Packet::Button { id: 0, down: true };
    let mut applied = Vec::new();
    let mut sink = |p| {
        applied.push(p);
        true
    };
    assert!(!held.apply(key.up(), &mut sink).unwrap());
    held.apply(key, &mut sink).unwrap();
    held.apply(key, &mut sink).unwrap(); // auto-repeat retains a single owned key
    held.apply(button, &mut sink).unwrap();
    assert_eq!(held.count(), 2);
    assert_eq!(held.release(&mut |_| false), 0);
    assert_eq!(held.count(), 2);
    assert_eq!(held.release(&mut sink), 2);
    assert_eq!(held.count(), 0);
    assert_eq!(&applied[3..], &[key.up(), button.up()]);
}

#[test]
fn failed_down_never_becomes_owned_and_key_identity_cannot_change() {
    let mut held = Held::default();
    let key = Packet::Key {
        vk: 0x41,
        scan: 30,
        extended: false,
        down: true,
    };
    assert!(held.apply(key, &mut |_| false).is_err());
    assert_eq!(held.count(), 0);
    held.apply(key, &mut |_| true).unwrap();
    assert!(held
        .apply(
            Packet::Key {
                vk: 0x41,
                scan: 31,
                extended: false,
                down: false
            },
            &mut |_| true
        )
        .is_err());
    assert_eq!(held.count(), 1);
}

#[test]
fn win32_flags_preserve_physical_keys_and_horizontal_wheel() {
    let key = win_input(Packet::Key {
        vk: 0xa3,
        scan: 0x1d,
        extended: true,
        down: false,
    });
    unsafe {
        assert_eq!(key.r#type, INPUT_KEYBOARD);
        assert_eq!(key.Anonymous.ki.wVk, 0);
        assert_eq!(key.Anonymous.ki.wScan, 0x1d);
        assert_eq!(
            key.Anonymous.ki.dwFlags,
            KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
        );
        let wheel = win_input(Packet::Wheel {
            delta: -120,
            horizontal: true,
        });
        assert_eq!(wheel.Anonymous.mi.dwFlags, MOUSEEVENTF_HWHEEL);
        assert_eq!(wheel.Anonymous.mi.mouseData as i32, -120);
        assert_eq!(wheel.Anonymous.mi.dwExtraInfo, MARKER);
    }
}

#[test]
fn silent_network_lease_releases_injected_keys_without_ui_or_network_thread() {
    let mut runtime = Runtime::start(Mode::Receive, true).unwrap();
    runtime
        .push(Packet::Key {
            vk: 0x10,
            scan: 42,
            extended: false,
            down: true,
        })
        .unwrap();
    runtime.push(Packet::Button { id: 0, down: true }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while runtime.stopped().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(runtime.stopped().is_some());
    let stats = runtime.finish();
    assert_eq!(stats.injected, 2);
    assert_eq!(stats.released, 2);
    assert_eq!(stats.pending_release, 0);
}

#[test]
fn arrival_requires_a_preceding_applied_position_and_is_not_repeated() {
    let mut runtime = Runtime::start(Mode::Receive, true).unwrap();
    runtime.mark_arrival(11).unwrap();
    thread::sleep(Duration::from_millis(40));
    assert_eq!(runtime.take_arrival(), 0);
    runtime.push(Packet::Absolute { x: 1, y: 200 }).unwrap();
    runtime.mark_arrival(12).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut ack = 0;
    while ack == 0 && Instant::now() < deadline {
        ack = runtime.take_arrival();
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ack, 12);
    assert_eq!(runtime.stats().injected, 1);
    runtime.mark_arrival(13).unwrap();
    thread::sleep(Duration::from_millis(40));
    assert_eq!(runtime.take_arrival(), 0);
    runtime.finish();
    let _ = runtime.mark_arrival(14);
    assert_eq!(runtime.take_arrival(), 0);
}
