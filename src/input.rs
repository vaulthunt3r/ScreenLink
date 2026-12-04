//! Bounded, explicit input transfer. Payloads are never serialized into reports.
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, StationsAndDesktops::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const MOVE: u8 = 20;
pub const KEY: u8 = 21;
pub const BUTTON: u8 = 22;
pub const WHEEL: u8 = 23;
pub const ABSOLUTE: u8 = 24;
pub(crate) const MARKER: usize = 0x4b564d33;
const LEASE: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packet {
    Absolute {
        x: i32,
        y: i32,
    },
    Move {
        dx: i16,
        dy: i16,
    },
    Key {
        vk: u8,
        scan: u8,
        extended: bool,
        down: bool,
    },
    Button {
        id: u8,
        down: bool,
    },
    Wheel {
        delta: i16,
        horizontal: bool,
    },
}
impl Packet {
    pub fn encode(self) -> (u8, u64) {
        match self {
            Self::Absolute { x, y } => (ABSOLUTE, ((x as u32 as u64) << 32) | y as u32 as u64),
            Self::Move { dx, dy } => (MOVE, ((dx as u16 as u64) << 16) | dy as u16 as u64),
            Self::Key {
                vk,
                scan,
                extended,
                down,
            } => (
                KEY,
                u64::from(vk)
                    | (u64::from(scan) << 8)
                    | (u64::from(extended) << 16)
                    | (u64::from(down) << 17),
            ),
            Self::Button { id, down } => (BUTTON, u64::from(id) | (u64::from(down) << 8)),
            Self::Wheel { delta, horizontal } => {
                (WHEEL, delta as u16 as u64 | (u64::from(horizontal) << 16))
            }
        }
    }
    pub fn decode(kind: u8, value: u64) -> Result<Self, String> {
        let packet = match kind {
            ABSOLUTE => Self::Absolute {
                x: (value >> 32) as u32 as i32,
                y: value as u32 as i32,
            },
            MOVE if value <= u32::MAX as u64 => Self::Move {
                dx: (value >> 16) as u16 as i16,
                dy: value as u16 as i16,
            },
            KEY if value <= 0x3ffff && (8..=254).contains(&(value as u8)) => Self::Key {
                vk: value as u8,
                scan: (value >> 8) as u8,
                extended: value & (1 << 16) != 0,
                down: value & (1 << 17) != 0,
            },
            BUTTON if value <= 0x1ff && (value as u8) < 5 => Self::Button {
                id: value as u8,
                down: value & 0x100 != 0,
            },
            WHEEL if value <= 0x1ffff && value as u16 != 0 => Self::Wheel {
                delta: value as u16 as i16,
                horizontal: value & 0x10000 != 0,
            },
            _ => return Err("Некорректный кадр ввода".into()),
        };
        Ok(packet)
    }
    pub(crate) fn up(self) -> Self {
        match self {
            Self::Key {
                vk, scan, extended, ..
            } => Self::Key {
                vk,
                scan,
                extended,
                down: false,
            },
            Self::Button { id, .. } => Self::Button { id, down: false },
            other => other,
        }
    }
}

pub struct Held {
    keys: [Option<Packet>; 256],
    buttons: [bool; 5],
}
impl Default for Held {
    fn default() -> Self {
        Self {
            keys: [None; 256],
            buttons: [false; 5],
        }
    }
}
impl Held {
    fn apply(
        &mut self,
        packet: Packet,
        inject: &mut impl FnMut(Packet) -> bool,
    ) -> Result<bool, String> {
        match packet {
            Packet::Key { vk, down, .. } => {
                let old = self.keys[vk as usize];
                if old.is_some_and(|old| old.up() != packet.up()) {
                    return Err("Изменилась идентичность удерживаемой клавиши".into());
                }
                if !down && old.is_none() {
                    return Ok(false);
                }
                if !inject(packet) {
                    return Err("Windows отклонила SendInput (в том числе при UAC)".into());
                }
                self.keys[vk as usize] = if down { Some(packet) } else { None };
            }
            Packet::Button { id, down } => {
                if self.buttons[id as usize] == down {
                    return Ok(false);
                }
                if !inject(packet) {
                    return Err("Windows отклонила ввод мыши".into());
                }
                self.buttons[id as usize] = down;
            }
            _ => {
                if !inject(packet) {
                    return Err("Windows отклонила ввод мыши".into());
                }
            }
        }
        Ok(true)
    }
    fn release(&mut self, inject: &mut impl FnMut(Packet) -> bool) -> u64 {
        let mut released = 0;
        for key in &mut self.keys {
            if let Some(packet) = key {
                if inject(packet.up()) {
                    *key = None;
                    released += 1;
                }
            }
        }
        for (id, held) in self.buttons.iter_mut().enumerate() {
            if *held
                && inject(Packet::Button {
                    id: id as u8,
                    down: false,
                })
            {
                *held = false;
                released += 1;
            }
        }
        released
    }
    fn count(&self) -> u64 {
        self.keys.iter().filter(|k| k.is_some()).count() as u64
            + self.buttons.iter().filter(|b| **b).count() as u64
    }
}

pub(crate) fn win_input(packet: Packet) -> INPUT {
    let mut value: INPUT = unsafe { zeroed() };
    match packet {
        Packet::Key {
            vk,
            scan,
            extended,
            down,
        } => {
            value.r#type = INPUT_KEYBOARD;
            // Pause uses its virtual key (E1 sequence); media keys may have no scan code.
            let physical_scan = scan != 0 && u16::from(vk) != VK_PAUSE;
            value.Anonymous.ki = KEYBDINPUT {
                wVk: if physical_scan { 0 } else { u16::from(vk) },
                wScan: if physical_scan { u16::from(scan) } else { 0 },
                dwFlags: if physical_scan { KEYEVENTF_SCANCODE } else { 0 }
                    | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }
                    | if down { 0 } else { KEYEVENTF_KEYUP },
                time: 0,
                dwExtraInfo: MARKER,
            };
        }
        _ => {
            value.r#type = INPUT_MOUSE;
            let mut mouse: MOUSEINPUT = unsafe { zeroed() };
            mouse.dwExtraInfo = MARKER;
            match packet {
                Packet::Absolute { x, y } => unsafe {
                    let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
                    let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
                    let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
                    mouse.dx = (((i64::from(x) - i64::from(left)) * 65536 + 32768)
                        / i64::from(width))
                    .clamp(0, 65535) as i32;
                    mouse.dy = (((i64::from(y) - i64::from(top)) * 65536 + 32768)
                        / i64::from(height))
                    .clamp(0, 65535) as i32;
                    mouse.dwFlags =
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
                },
                Packet::Move { dx, dy } => {
                    mouse.dx = i32::from(dx);
                    mouse.dy = i32::from(dy);
                    mouse.dwFlags = MOUSEEVENTF_MOVE;
                }
                Packet::Wheel { delta, horizontal } => {
                    mouse.mouseData = i32::from(delta) as u32;
                    mouse.dwFlags = if horizontal {
                        MOUSEEVENTF_HWHEEL
                    } else {
                        MOUSEEVENTF_WHEEL
                    };
                }
                Packet::Button { id, down } => {
                    mouse.dwFlags = match (id, down) {
                        (0, true) => MOUSEEVENTF_LEFTDOWN,
                        (0, false) => MOUSEEVENTF_LEFTUP,
                        (1, true) => MOUSEEVENTF_RIGHTDOWN,
                        (1, false) => MOUSEEVENTF_RIGHTUP,
                        (2, true) => MOUSEEVENTF_MIDDLEDOWN,
                        (2, false) => MOUSEEVENTF_MIDDLEUP,
                        (_, true) => MOUSEEVENTF_XDOWN,
                        (_, false) => MOUSEEVENTF_XUP,
                    };
                    if id >= 3 {
                        mouse.mouseData = if id == 3 { 1 } else { 2 };
                    }
                }
                _ => unreachable!(),
            }
            value.Anonymous.mi = mouse;
        }
    }
    value
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Capture,
    Receive,
}
struct Shared {
    receive_options: std::sync::atomic::AtomicU32,
    stop: AtomicBool,
    reason: AtomicU8,
    born: Instant,
    pulse_ms: AtomicU64,
    injected: AtomicU64,
    released: AtomicU64,
    pending_release: AtomicU64,
}
impl Shared {
    fn fail(&self, reason: u8) {
        let _ = self
            .reason
            .compare_exchange(0, reason, Ordering::SeqCst, Ordering::Relaxed);
    }
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.reason.load(Ordering::Acquire) == 0
    }
}
enum Incoming {
    Packet(Packet),
    Arrival(u64),
}
pub struct Runtime {
    wake: Option<Arc<crate::wake::Signal>>,
    pub outgoing: Receiver<Packet>,
    incoming: SyncSender<Incoming>,
    arrival: Arc<AtomicU64>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub injected: u64,
    pub released: u64,
    pub pending_release: u64,
}
impl Runtime {
    pub fn start(mode: Mode, simulated: bool) -> Result<Self, String> {
        Self::start_with_options(mode, simulated, false, crate::config::Hotkeys::default())
    }
    pub fn receive(
        simulated: bool,
        blocked: bool,
        hotkeys: crate::config::Hotkeys,
    ) -> Result<Self, String> {
        Self::start_with_options(Mode::Receive, simulated, blocked, hotkeys)
    }
    fn start_with_options(
        mode: Mode,
        simulated: bool,
        blocked: bool,
        hotkeys: crate::config::Hotkeys,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            receive_options: std::sync::atomic::AtomicU32::new(receive_options(blocked, hotkeys)),
            stop: AtomicBool::new(false),
            reason: AtomicU8::new(0),
            born: Instant::now(),
            pulse_ms: AtomicU64::new(0),
            injected: AtomicU64::new(0),
            released: AtomicU64::new(0),
            pending_release: AtomicU64::new(0),
        });
        let wake = crate::wake::Signal::new();
        let worker_wake = wake.clone();
        let (out_tx, outgoing) = mpsc::sync_channel(256);
        let (incoming, in_rx) = mpsc::sync_channel(256);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_shared = shared.clone();
        let arrival = Arc::new(AtomicU64::new(0));
        let worker_arrival = arrival.clone();
        let thread = thread::spawn(move || unsafe {
            worker(
                mode,
                simulated,
                worker_shared,
                in_rx,
                out_tx,
                ready_tx,
                worker_wake,
                worker_arrival,
            )
        });
        let mut runtime = Self {
            wake,
            outgoing,
            incoming,
            arrival,
            shared,
            thread: Some(thread),
        };
        match ready_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(runtime),
            Ok(Err(error)) => {
                runtime.finish();
                Err(error)
            }
            Err(_) => {
                runtime.finish();
                Err("Не запустился поток ввода".into())
            }
        }
    }
    pub fn push(&self, packet: Packet) -> Result<(), String> {
        self.queue(Incoming::Packet(packet))
    }
    pub fn set_receive_options(&self, blocked: bool, hotkeys: crate::config::Hotkeys) {
        self.shared
            .receive_options
            .store(receive_options(blocked, hotkeys), Ordering::Release);
    }
    pub fn mark_arrival(&self, token: u64) -> Result<(), String> {
        self.queue(Incoming::Arrival(token))
    }
    pub fn take_arrival(&self) -> u64 {
        self.arrival.swap(0, Ordering::AcqRel)
    }
    fn queue(&self, work: Incoming) -> Result<(), String> {
        let result = self.incoming.try_send(work);
        if let Some(wake) = &self.wake {
            wake.notify();
        }
        if result.is_err() {
            self.shared.fail(3);
            return Err("Переполнена очередь ввода; управление остановлено".into());
        }
        Ok(())
    }
    pub fn pulse(&self) {
        self.shared.pulse_ms.store(
            self.shared.born.elapsed().as_millis() as u64,
            Ordering::Release,
        );
    }
    pub fn stopped(&self) -> Option<&'static str> {
        match self.shared.reason.load(Ordering::Acquire) {
            0 => None,
            1 => Some("Возврат управления горячей клавишей"),
            2 => Some("Локальный ввод на принимающем ПК: управление отозвано"),
            3 => Some("Переполнение очереди ввода"),
            4 => Some(
                "Windows отклонила ввод. Проверьте, запущено ли активное окно от администратора",
            ),
            5 => Some("Рабочий стол изменился или заблокирован"),
            _ => Some("Нет подтверждения связи более 1,5 секунды"),
        }
    }
    pub fn stats(&self) -> Stats {
        Stats {
            injected: self.shared.injected.load(Ordering::Acquire),
            released: self.shared.released.load(Ordering::Acquire),
            pending_release: self.shared.pending_release.load(Ordering::Acquire),
        }
    }
    pub fn finish(&mut self) -> Stats {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(wake) = &self.wake {
            wake.notify();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.stats()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.finish();
    }
}

struct HookState {
    mode: Mode,
    shared: Arc<Shared>,
    outgoing: SyncSender<Packet>,
    anchor: POINT,
    pending_x: i32,
    pending_y: i32,
    keys: [bool; 256],
    passed_keys: [bool; 256],
}
fn receive_options(blocked: bool, hotkeys: crate::config::Hotkeys) -> u32 {
    u32::from(blocked)
        | (u32::from(hotkeys.return_key) << 8)
        | (u32::from(hotkeys.return_modifiers) << 16)
}
impl HookState {
    /// Only physical receiver input reaches this policy; injected events bypass the hooks.
    fn local_keyboard(&mut self, vk: u32, down: bool) -> bool {
        let options = self.shared.receive_options.load(Ordering::Acquire);
        if let Some(key) = self.keys.get_mut(vk as usize) {
            *key = down;
        }
        let shift = self.keys[16] || self.keys[160] || self.keys[161];
        let ctrl = self.keys[17] || self.keys[162] || self.keys[163];
        let alt = self.keys[18] || self.keys[164] || self.keys[165];
        let held = u32::from(shift) | (u32::from(ctrl) << 1) | (u32::from(alt) << 2);
        let modifiers = options >> 16;
        if down && vk == ((options >> 8) & 255) && held & modifiers == modifiers {
            self.shared.fail(1);
            return true;
        }
        self.local_button(vk as usize, down, options & 1 != 0)
    }
    fn local_button(&mut self, vk: usize, down: bool, blocked: bool) -> bool {
        if let Some(passed) = self.passed_keys.get_mut(vk) {
            // Never swallow a release for a press delivered before blocking was enabled.
            if !down && *passed {
                *passed = false;
                return false;
            }
            if down && !blocked {
                *passed = true;
            }
        }
        blocked
    }
    fn local_mouse(&mut self, message: u32, data: u32) -> bool {
        let blocked = self.shared.receive_options.load(Ordering::Acquire) & 1 != 0;
        let button = match message {
            WM_LBUTTONDOWN => Some((1, true)),
            WM_LBUTTONUP => Some((1, false)),
            WM_RBUTTONDOWN => Some((2, true)),
            WM_RBUTTONUP => Some((2, false)),
            WM_MBUTTONDOWN => Some((4, true)),
            WM_MBUTTONUP => Some((4, false)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => Some((
                if data >> 16 == 1 { 5 } else { 6 },
                message == WM_XBUTTONDOWN,
            )),
            _ => None,
        };
        button.map_or(blocked, |(key, down)| self.local_button(key, down, blocked))
    }
    fn send(&self, packet: Packet) {
        if self.outgoing.try_send(packet).is_err() {
            self.shared.fail(3);
        }
    }
    fn flush_move(&mut self) {
        if self.pending_x != 0 || self.pending_y != 0 {
            self.send(Packet::Move {
                dx: self.pending_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                dy: self.pending_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            });
            self.pending_x = 0;
            self.pending_y = 0;
        }
    }
}
thread_local! { static HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) }; }

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let data = &*(l as *const KBDLLHOOKSTRUCT);
    if data.flags & LLKHF_INJECTED != 0 || data.dwExtraInfo == MARKER {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let suppress = HOOK.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(state) = cell.as_mut() else {
            return false;
        };
        if !state.shared.running() {
            return false;
        }
        if state.mode == Mode::Receive {
            return state.local_keyboard(data.vkCode, data.flags & LLKHF_UP == 0);
        }
        if !(8..=254).contains(&data.vkCode) || data.scanCode > 255 {
            state.shared.fail(3);
            return false;
        }
        let down = data.flags & LLKHF_UP == 0;
        state.keys[data.vkCode as usize] = down;
        let ctrl = state.keys[VK_LCONTROL as usize]
            || state.keys[VK_RCONTROL as usize]
            || state.keys[VK_CONTROL as usize];
        let alt = state.keys[VK_LMENU as usize]
            || state.keys[VK_RMENU as usize]
            || state.keys[VK_MENU as usize];
        if down && data.vkCode == u32::from(VK_F12) && ctrl && alt {
            state.shared.fail(1);
            return true;
        }
        state.flush_move();
        state.send(Packet::Key {
            vk: data.vkCode as u8,
            scan: data.scanCode as u8,
            extended: data.flags & LLKHF_EXTENDED != 0,
            down,
        });
        state.shared.running()
    });
    if suppress {
        1
    } else {
        CallNextHookEx(null_mut(), code, w, l)
    }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let data = &*(l as *const MSLLHOOKSTRUCT);
    if data.flags & LLMHF_INJECTED != 0 || data.dwExtraInfo == MARKER {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let suppress = HOOK.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(state) = cell.as_mut() else {
            return false;
        };
        if !state.shared.running() {
            return false;
        }
        if state.mode == Mode::Receive {
            return state.local_mouse(w as u32, data.mouseData);
        }
        if w as u32 == WM_MOUSEMOVE {
            state.pending_x = state.pending_x.saturating_add(data.pt.x - state.anchor.x);
            state.pending_y = state.pending_y.saturating_add(data.pt.y - state.anchor.y);
        } else {
            let button = match w as u32 {
                WM_LBUTTONDOWN => Some((0, true)),
                WM_LBUTTONUP => Some((0, false)),
                WM_RBUTTONDOWN => Some((1, true)),
                WM_RBUTTONUP => Some((1, false)),
                WM_MBUTTONDOWN => Some((2, true)),
                WM_MBUTTONUP => Some((2, false)),
                WM_XBUTTONDOWN | WM_XBUTTONUP => Some((
                    if data.mouseData >> 16 == 1 { 3 } else { 4 },
                    w as u32 == WM_XBUTTONDOWN,
                )),
                _ => None,
            };
            state.flush_move();
            if let Some((id, down)) = button {
                state.send(Packet::Button { id, down });
            } else if matches!(w as u32, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                state.send(Packet::Wheel {
                    delta: (data.mouseData >> 16) as u16 as i16,
                    horizontal: w as u32 == WM_MOUSEHWHEEL,
                });
            }
        }
        state.shared.running()
    });
    if suppress {
        1
    } else {
        CallNextHookEx(null_mut(), code, w, l)
    }
}

pub(crate) unsafe fn normal_desktop() -> bool {
    let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
    if desktop.is_null() {
        return false;
    }
    let mut name = [0u16; 64];
    let mut needed = 0;
    let ok = GetUserObjectInformationW(
        desktop,
        UOI_NAME,
        name.as_mut_ptr().cast(),
        size_of::<[u16; 64]>() as u32,
        &mut needed,
    ) != 0;
    CloseDesktop(desktop);
    ok && String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(64)])
        .eq_ignore_ascii_case("default")
}

pub(crate) static NATIVE_ACTIVE: AtomicBool = AtomicBool::new(false);
pub(crate) struct NativeLease(pub bool);
impl Drop for NativeLease {
    fn drop(&mut self) {
        if self.0 {
            NATIVE_ACTIVE.store(false, Ordering::Release);
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn worker(
    mode: Mode,
    simulated: bool,
    shared: Arc<Shared>,
    incoming: Receiver<Incoming>,
    outgoing: SyncSender<Packet>,
    ready: SyncSender<Result<(), String>>,
    wake: Option<Arc<crate::wake::Signal>>,
    arrival: Arc<AtomicU64>,
) {
    if !simulated
        && NATIVE_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
    {
        let _ = ready.send(Err(
            "Уже активен ввод другого компьютера. Сначала верните управление.".into(),
        ));
        return;
    }
    let _lease = NativeLease(!simulated);
    let (mut key_hook, mut mouse_hook) = (null_mut(), null_mut());
    let mut origin: POINT = zeroed();
    if !simulated {
        let blocked = shared.receive_options.load(Ordering::Acquire) & 1 != 0;
        if !normal_desktop()
            || (mode == Mode::Capture || blocked) && (1..=254).any(|key| GetAsyncKeyState(key) < 0)
        {
            let _ = ready.send(Err(
                "Отпустите все клавиши и кнопки. Ввод доступен только на обычном рабочем столе."
                    .into(),
            ));
            return;
        }
        GetCursorPos(&mut origin);
        let mut anchor = origin;
        if mode == Mode::Capture {
            // A stationary cursor at the centre avoids losing deltas at a local screen edge.
            let monitor = MonitorFromPoint(origin, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                anchor.x = (info.rcMonitor.left + info.rcMonitor.right) / 2;
                anchor.y = (info.rcMonitor.top + info.rcMonitor.bottom) / 2;
            }
            if SetCursorPos(anchor.x, anchor.y) == 0 {
                let _ = ready.send(Err("Не удалось подготовить локальный курсор".into()));
                return;
            }
        }
        HOOK.with(|cell| {
            let keys = std::array::from_fn(|key| {
                mode == Mode::Receive && !matches!(key, 16..=18) && GetAsyncKeyState(key as i32) < 0
            });
            *cell.borrow_mut() = Some(HookState {
                mode,
                shared: shared.clone(),
                outgoing,
                anchor,
                pending_x: 0,
                pending_y: 0,
                keys,
                passed_keys: keys,
            })
        });
        let instance = GetModuleHandleW(null());
        key_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
        mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0);
        if key_hook.is_null() || mouse_hook.is_null() {
            if !key_hook.is_null() {
                UnhookWindowsHookEx(key_hook);
            }
            if !mouse_hook.is_null() {
                UnhookWindowsHookEx(mouse_hook);
            }
            HOOK.with(|cell| *cell.borrow_mut() = None);
            if mode == Mode::Capture {
                SetCursorPos(origin.x, origin.y);
            }
            let _ = ready.send(Err("Windows не разрешила установить перехват ввода".into()));
            return;
        }
    }
    let mut held = Held::default();
    let mut inject =
        |packet| simulated || SendInput(1, &win_input(packet), size_of::<INPUT>() as i32) == 1;
    let _ = ready.send(Ok(()));
    let mut last_desktop = Instant::now();
    let mut positioned = false;
    while shared.running() {
        if shared.born.elapsed().as_millis() as u64
            > shared.pulse_ms.load(Ordering::Acquire) + LEASE.as_millis() as u64
        {
            shared.fail(6);
            break;
        }
        let mut message: MSG = zeroed();
        for _ in 0..256 {
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if !simulated && last_desktop.elapsed() > Duration::from_millis(100) {
            if !normal_desktop() {
                shared.fail(5);
                break;
            }
            last_desktop = Instant::now();
        }
        if mode == Mode::Receive {
            for work in incoming.try_iter().take(128) {
                if !shared.running() {
                    break;
                }
                let packet = match work {
                    Incoming::Packet(packet) => packet,
                    Incoming::Arrival(token) => {
                        if positioned {
                            arrival.store(token, Ordering::Release);
                            positioned = false;
                        }
                        continue;
                    }
                };
                match held.apply(packet, &mut inject) {
                    Ok(true) => {
                        positioned |= matches!(packet, Packet::Absolute { .. });
                        shared.injected.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(false) => (),
                    Err(_) => {
                        shared.fail(4);
                        break;
                    }
                }
            }
        }
        HOOK.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.flush_move();
            }
        });
        crate::wake::Signal::wait_messages(wake.as_deref(), 10);
    }
    shared.stop.store(true, Ordering::Release);
    // No queued press is injected after cancellation. Only keys/buttons owned by us are released.
    let release_deadline = Instant::now() + Duration::from_millis(500);
    loop {
        shared
            .released
            .fetch_add(held.release(&mut inject), Ordering::Relaxed);
        if held.count() == 0 || Instant::now() >= release_deadline {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    shared
        .pending_release
        .store(held.count(), Ordering::Release);
    if !key_hook.is_null() {
        UnhookWindowsHookEx(key_hook);
    }
    if !mouse_hook.is_null() {
        UnhookWindowsHookEx(mouse_hook);
    }
    HOOK.with(|cell| *cell.borrow_mut() = None);
    if !simulated && mode == Mode::Capture {
        SetCursorPos(origin.x, origin.y);
    }
}

#[cfg(test)]
mod tests;
