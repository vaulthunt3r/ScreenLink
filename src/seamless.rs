//! One physical input owner, shared by all connected peers. No per-peer capture hooks.
use crate::{
    config::Hotkeys,
    display::Layout,
    input::{self, Packet},
    navigation::{Navigation, Shortcut},
};
use std::{
    cell::RefCell,
    collections::HashSet,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::{KeyboardAndMouse::*, *},
        WindowsAndMessaging::*,
    },
};

pub const LOCAL: &str = "local";
pub enum Event {
    Switch {
        owner: String,
        x: i32,
        y: i32,
        held: Vec<Packet>,
    },
    Input(Packet),
    Returned,
    TransitionsPaused(bool),
    LocalReady,
    Stopped,
}
enum Command {
    Activated,
    Local(Option<(i32, i32)>),
}
type PendingUpdate = Arc<Mutex<Option<(Layout, HashSet<String>, Hotkeys, Navigation)>>>;
pub struct Source {
    pub events: Receiver<Event>,
    commands: SyncSender<Command>,
    capture: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    pulse: Arc<AtomicU64>,
    born: Instant,
    worker: Option<thread::JoinHandle<()>>,
    startup: Receiver<Result<(), String>>,
    failure: Arc<AtomicU8>,
    update: PendingUpdate,
    wake: Option<Arc<crate::wake::Signal>>,
    window: crate::wake::Window,
}
impl Source {
    pub fn start(
        layout: Layout,
        ready: HashSet<String>,
        hotkeys: Hotkeys,
        navigation: Navigation,
        transitions_paused: bool,
        hwnd: usize,
    ) -> Result<Self, String> {
        layout.validate()?;
        let wake = crate::wake::Signal::new();
        let worker_wake = wake.clone();
        let window = crate::wake::Window::new(hwnd);
        let worker_window = window.clone();
        let (tx, events) = mpsc::sync_channel(512);
        let (commands, rx) = mpsc::sync_channel(16);
        let capture = Arc::new(AtomicBool::new(false));
        let worker_capture = capture.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let pulse = Arc::new(AtomicU64::new(0));
        let born = Instant::now();
        let failure = Arc::new(AtomicU8::new(0));
        let worker_failure = failure.clone();
        let update = Arc::new(Mutex::new(None));
        let worker_update = update.clone();
        let (ack, wait) = mpsc::sync_channel(1);
        let s = stop.clone();
        let p = pulse.clone();
        let worker = thread::spawn(move || unsafe {
            worker(
                layout,
                ready,
                hotkeys,
                navigation,
                transitions_paused,
                rx,
                tx,
                s,
                p,
                born,
                ack,
                worker_failure,
                worker_update,
                worker_wake,
                worker_window,
                worker_capture,
            )
        });
        // Never block the window thread while installing hooks on another message pump.
        Ok(Self {
            events,
            commands,
            capture,
            stop,
            pulse,
            born,
            worker: Some(worker),
            startup: wait,
            failure,
            update,
            wake,
            window,
        })
    }
    pub fn update(
        &self,
        layout: Layout,
        ready: HashSet<String>,
        hotkeys: Hotkeys,
        navigation: Navigation,
    ) {
        if let Ok(mut pending) = self.update.lock() {
            *pending = Some((layout, ready, hotkeys, navigation));
        }
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }
    pub fn capture_shortcuts(&self, active: bool) {
        self.capture.store(active, Ordering::Release);
    }
    pub fn acknowledge_events(&self) {
        self.window.acknowledge();
    }
    pub fn activated(&self) {
        self.command(Command::Activated);
    }
    pub fn local(&self, point: Option<(i32, i32)>) {
        self.command(Command::Local(point));
    }
    fn command(&self, c: Command) {
        if self.commands.try_send(c).is_err() {
            self.failure.store(1, Ordering::Release);
            self.stop.store(true, Ordering::Release);
        }
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }
    pub fn pulse(&self) {
        self.pulse
            .store(self.born.elapsed().as_millis() as u64, Ordering::Release);
    }
    pub fn failure(&self) -> Option<String> {
        if let Ok(Err(e)) = self.startup.try_recv() {
            self.stop.store(true, Ordering::Release);
            return Some(e);
        }
        if !self.stop.load(Ordering::Acquire) {
            return None;
        }
        Some(
            match self.failure.load(Ordering::Acquire) {
                1 => "Очередь команд ввода переполнена",
                2 => "Окно не успевает принимать ввод",
                3 => "Окно не отвечало более 1,5 с",
                4 => "Рабочий стол временно недоступен",
                5 => {
                    "Windows отклонила ввод. Проверьте, запущено ли активное окно от администратора"
                }
                6 => "Неподдерживаемая клавиша",
                7 => "Raw Input не передаёт движение; управление возвращено",
                _ => "Перехват ввода остановлен",
            }
            .into(),
        )
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(wake) = &self.wake {
            wake.notify();
        }
        if let Some(t) = self.worker.take() {
            // A hook thread may be dispatching a Windows message. Joining it from the
            // window thread can deadlock; the native lease prevents overlapping workers.
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Effect {
    LocalReady,
    HoldEdge(i32, i32),
    Hide,
    Inject(Packet),
}

struct Hook {
    layout: Layout,
    ready: HashSet<String>,
    hotkeys: Hotkeys,
    navigation: Navigation,
    transitions_paused: bool,
    shortcut_keys: [bool; 256],
    capture: Arc<AtomicBool>,
    screen: Option<usize>,
    x: f64,
    y: f64,
    remote: bool,
    parking: bool,
    pending: bool,
    raw_motion: crate::raw_mouse::Motion,
    capture_after: u32,
    waiting_raw: Option<Instant>,
    origin: POINT,
    previous: POINT,
    keys: [Option<Packet>; 256],
    buttons: [bool; 5],
    events: SyncSender<Event>,
    window: crate::wake::Window,
    stop: Arc<AtomicBool>,
    crossed: Instant,
    move_pending: bool,
    handoff: Vec<Packet>,
    effects: Vec<Effect>,
    failure: Arc<AtomicU8>,
    deferred_layout: Option<Layout>,
}
impl Hook {
    fn unsupported_key(&mut self) -> bool {
        // Unusual local keys (e.g. vendor keys) are not a transport failure.
        // While controlling a peer, return locally and release the remote lease.
        if !self.remote {
            return false;
        }
        self.local(None);
        self.emit(Event::Returned);
        true
    }

    fn emit(&self, e: Event) {
        if self.events.try_send(e).is_err() {
            self.failure.store(2, Ordering::Release);
            self.stop.store(true, Ordering::Release);
        }
        self.window.notify();
    }
    fn input(&mut self, packet: Packet) {
        if self.pending {
            if self.handoff.len() >= 512 {
                self.stop.store(true, Ordering::Release);
                return;
            }
            self.handoff.push(packet);
        }
        self.emit(Event::Input(packet));
    }
    fn held(&self) -> Vec<Packet> {
        self.keys
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.shortcut_keys[*i])
            .filter_map(|(_, p)| *p)
            .chain(
                self.buttons
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| **b)
                    .map(|(i, _)| Packet::Button {
                        id: i as u8,
                        down: true,
                    }),
            )
            .collect()
    }
    fn modifiers(&self) -> u8 {
        let held = |keys: &[u16]| keys.iter().any(|k| self.keys[*k as usize].is_some());
        u8::from(held(&[VK_SHIFT, VK_LSHIFT, VK_RSHIFT]))
            | (u8::from(held(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL])) << 1)
            | (u8::from(held(&[VK_MENU, VK_LMENU, VK_RMENU])) << 2)
    }
    fn flush(&mut self) {
        if self.move_pending {
            self.move_pending = false;
            if let Some(i) = self.screen {
                let (x, y) = self.layout.screens[i].to_physical(self.x, self.y);
                self.input(Packet::Absolute { x, y });
            }
        }
    }
    fn local(&mut self, point: Option<(i32, i32)>) {
        self.move_pending = false;
        self.waiting_raw = None;
        if self.remote {
            // Keep the transition buffer on the hook thread: a key arriving after the GUI's
            // last drain but before this command must still reach the local application.
            let replay = if point.is_some() && self.pending {
                std::mem::take(&mut self.handoff)
            } else {
                self.held()
            };
            self.remote = false;
            self.parking = false;
            self.pending = false;
            self.effects.push(Effect::Hide);
            let (x, y) = point.unwrap_or((self.origin.x, self.origin.y));
            self.effects.push(Effect::Inject(Packet::Absolute { x, y }));
            self.previous = POINT { x, y };
            for packet in replay {
                self.effects.push(Effect::Inject(packet));
            }
            self.effects.push(Effect::LocalReady);
        }
        self.screen = None;
        if let Some(layout) = self.deferred_layout.take() {
            self.layout = layout;
        }
        self.crossed = Instant::now();
    }
    fn movement(&mut self, point: POINT) {
        if self.remote && self.parking {
            return;
        }
        if self.remote {
            return;
        }
        let (dx, dy, index, wx, wy) = {
            let Some(i) = self
                .layout
                .physical_screen(LOCAL, self.previous.x as f64, self.previous.y as f64)
                .or_else(|| {
                    self.layout
                        .physical_screen(LOCAL, point.x as f64, point.y as f64)
                })
            else {
                self.previous = point;
                return;
            };
            let s = &self.layout.screens[i];
            let (wx, wy) = s.to_world(point.x as f64, point.y as f64);
            let delta = (
                (point.x - self.previous.x) as f64,
                (point.y - self.previous.y) as f64,
            );
            self.previous = point;
            (delta.0, delta.1, i, wx, wy)
        };
        self.route_motion(index, dx, dy, wx, wy);
    }
    fn relative_motion(&mut self, dx: f64, dy: f64) {
        if !self.remote || self.parking {
            return;
        }
        if let Some(index) = self.screen {
            self.route_motion(index, dx, dy, self.x + dx, self.y + dy);
        }
    }
    fn can_cross(&self) -> bool {
        !self.pending
            && !self.transitions_paused
            && !self.capture.load(Ordering::Acquire)
            && self.modifiers() & self.hotkeys.crossing == self.hotkeys.crossing
            && self.crossed.elapsed() > Duration::from_millis(180)
    }
    // At a physical boundary Windows may keep reporting the same cursor pixel.
    // Only use raw horizontal motion to detect a push out of that boundary.
    fn push_local_edge(&mut self, point: POINT, dx: f64, time: u32) {
        let Some(index) = self
            .layout
            .physical_screen(LOCAL, point.x as f64, point.y as f64)
        else {
            return;
        };
        let screen = &self.layout.screens[index];
        let (x, y) = screen.to_world(point.x as f64, point.y as f64);
        if !(dx < 0. && point.x as f64 == screen.physical.x
            || dx > 0. && point.x as f64 == screen.physical.right() - 1.)
        {
            return;
        }
        self.previous = point;
        self.route_motion(index, dx, 0., x, y);
        if self.remote {
            self.capture_after = time;
        }
    }
    fn route_motion(&mut self, index: usize, dx: f64, dy: f64, wx: f64, wy: f64) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let area = self.layout.screens[index].area;
        let (cx, cy) = area.clamp(wx, wy);
        if self.can_cross() {
            if let Some(edge) = self.layout.edge(index, cx, cy, dx, dy) {
                if let Some(next) = self.layout.across(index, edge, cy, |i| {
                    let owner = &self.layout.screens[i].owner;
                    owner == LOCAL || self.ready.contains(owner)
                }) {
                    if self.transition(next.screen, next.x, next.y) {
                        return;
                    }
                }
            }
        }
        if self.remote {
            self.screen = Some(index);
            self.x = cx;
            self.y = cy;
            self.move_pending = true;
        }
    }
    fn transition(&mut self, index: usize, wx: f64, wy: f64) -> bool {
        let target = &self.layout.screens[index];
        if target.owner != LOCAL && !self.ready.contains(&target.owner) {
            return false;
        }
        let owner = target.owner.clone();
        let (x, y) = target.to_physical(wx, wy);
        if !self.remote {
            self.origin = self.previous;
            for packet in self.held() {
                self.effects.push(Effect::Inject(packet.up()));
            }
            self.parking = true;
            self.effects
                .push(Effect::HoldEdge(self.origin.x, self.origin.y));
        }
        self.flush();
        self.remote = true;
        self.pending = true;
        self.screen = Some(index);
        self.x = wx;
        self.y = wy;
        self.crossed = Instant::now();
        self.handoff = self.held();
        self.emit(Event::Switch {
            owner,
            x,
            y,
            held: self.held(),
        });
        true
    }
    fn key(&mut self, packet: Packet, time: u32) -> bool {
        let Packet::Key { vk, down, .. } = packet else {
            return false;
        };
        let index = vk as usize;
        let first_down = down && self.keys[index].is_none();
        self.keys[index] = if down { Some(packet) } else { None };
        // Swallow autorepeat and the matching key-up even if control has returned.
        if self.shortcut_keys[index] {
            if !down {
                self.shortcut_keys[index] = false;
            }
            return true;
        }
        if down
            && !self.capture.load(Ordering::Acquire)
            && vk == self.hotkeys.return_key
            && self.modifiers() & self.hotkeys.return_modifiers == self.hotkeys.return_modifiers
        {
            self.shortcut_keys[index] = true;
            self.local(None);
            self.emit(Event::Returned);
            return true;
        }
        let current = if self.remote {
            self.screen
        } else {
            self.layout
                .physical_screen(LOCAL, self.previous.x as f64, self.previous.y as f64)
        };
        if down && !self.capture.load(Ordering::Acquire) {
            let chord = Shortcut {
                key: vk,
                modifiers: self.modifiers(),
            };
            if first_down && self.navigation.pause == Some(chord) {
                self.shortcut_keys[index] = true;
                self.transitions_paused = !self.transitions_paused;
                self.emit(Event::TransitionsPaused(self.transitions_paused));
                return true;
            }
            if let Some(target) = self
                .navigation
                .target(chord, &self.layout, current, &self.ready)
            {
                self.shortcut_keys[index] = true;
                if !self.pending && !self.transitions_paused {
                    if let Some(target) = target.filter(|target| Some(*target) != current) {
                        // Modifiers may already have reached the old application. Release
                        // them there and do not carry the navigation chord to the new screen.
                        for key in [16usize, 17, 18, 160, 161, 162, 163, 164, 165] {
                            if !self.shortcut_keys[key] {
                                if let Some(packet) = self.keys[key] {
                                    self.shortcut_keys[key] = true;
                                    if self.remote {
                                        self.input(packet.up());
                                    } else {
                                        self.effects.push(Effect::Inject(packet.up()));
                                    }
                                }
                            }
                        }
                        let area = self.layout.screens[target].area;
                        let was_remote = self.remote;
                        if self.transition(
                            target,
                            area.x + area.width / 2.,
                            area.y + area.height / 2.,
                        ) && !was_remote
                        {
                            self.capture_after = time;
                        }
                    }
                }
                return true;
            }
        }
        if self.remote {
            self.flush();
            self.input(packet);
        }
        self.remote
    }
}
// Every Win32 effect runs after releasing the hook state. Windows may reenter a
// low-level callback during SendInput/window calls; callbacks themselves do no native work.
fn drain_effects(mut apply: impl FnMut(Effect)) {
    let effects = HOOK
        .with(|c| {
            c.borrow_mut()
                .as_mut()
                .map(|s| std::mem::take(&mut s.effects))
        })
        .unwrap_or_default();
    for effect in effects {
        apply(effect);
    }
}
unsafe fn apply_effects(hwnd: HWND, stop: &AtomicBool, failure: &AtomicU8) {
    drain_effects(|effect| match effect {
        Effect::LocalReady => {
            if !stop.load(Ordering::Acquire) {
                HOOK.with(|c| {
                    if let Some(s) = c.borrow().as_ref() {
                        s.emit(Event::LocalReady);
                    }
                });
            }
        }
        Effect::HoldEdge(x, y) => {
            // Keep the source cursor at the crossing edge. Raw Input supplies
            // unclipped movement while the low-level hook suppresses local motion.
            if !inject(Packet::Absolute { x, y }) {
                failure.store(5, Ordering::Release);
                stop.store(true, Ordering::Release);
            }
            HOOK.with(|c| {
                if let Some(s) = c.borrow_mut().as_mut() {
                    s.parking = false;
                }
            });
        }
        Effect::Hide => {
            ShowWindow(hwnd, SW_HIDE);
        }
        Effect::Inject(packet) => {
            if !inject(packet) {
                failure.store(5, Ordering::Release);
                stop.store(true, Ordering::Release);
            }
        }
    });
}
unsafe fn inject(packet: Packet) -> bool {
    SendInput(1, &input::win_input(packet), size_of::<INPUT>() as i32) == 1
}
unsafe extern "system" fn parked_cursor(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_INPUT => {
            let mut raw: RAWINPUT = zeroed();
            let mut size = size_of::<RAWINPUT>() as u32;
            if GetRawInputData(
                l as HRAWINPUT,
                RID_INPUT,
                (&mut raw as *mut RAWINPUT).cast(),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            ) == size_of::<RAWINPUT>() as u32
                && raw.header.dwType == RIM_TYPEMOUSE
            {
                let mouse = raw.data.mouse;
                if mouse.ulExtraInformation != input::MARKER as u32 {
                    let virtual_desktop = mouse.usFlags & MOUSE_VIRTUAL_DESKTOP != 0;
                    let width = GetSystemMetrics(if virtual_desktop {
                        SM_CXVIRTUALSCREEN
                    } else {
                        SM_CXSCREEN
                    });
                    let height = GetSystemMetrics(if virtual_desktop {
                        SM_CYVIRTUALSCREEN
                    } else {
                        SM_CYSCREEN
                    });
                    let time = GetMessageTime() as u32;
                    HOOK.with(|cell| {
                        if let Some(s) = cell.borrow_mut().as_mut() {
                            let delta = s.raw_motion.delta(
                                raw.header.hDevice as usize,
                                &mouse,
                                width,
                                height,
                            );
                            if !s.remote && !s.stop.load(Ordering::Acquire) && s.can_cross() {
                                if let Some((dx, _)) = delta.filter(|(dx, _)| *dx != 0.) {
                                    let mut point = POINT { x: 0, y: 0 };
                                    if GetCursorPos(&mut point) != 0 {
                                        s.push_local_edge(point, dx, time);
                                    }
                                }
                            } else if s.remote
                                && !s.stop.load(Ordering::Acquire)
                                && (time.wrapping_sub(s.capture_after) as i32) >= 0
                            {
                                s.waiting_raw = None;
                                if (time.wrapping_sub(s.capture_after) as i32) > 0 {
                                    if let Some((dx, dy)) = delta {
                                        s.relative_motion(dx, dy);
                                    }
                                }
                                let buttons = mouse.Anonymous.Anonymous;
                                for packet in crate::raw_mouse::buttons(
                                    buttons.usButtonFlags,
                                    buttons.usButtonData,
                                ) {
                                    s.flush();
                                    if let Packet::Button { id, down } = packet {
                                        s.buttons[id as usize] = down;
                                    }
                                    s.input(packet);
                                }
                            }
                        }
                    });
                }
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_SETCURSOR => {
            SetCursor(null_mut());
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
thread_local! {static HOOK:RefCell<Option<Hook>>=const{RefCell::new(None)};}
unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let data = &*(l as *const KBDLLHOOKSTRUCT);
    if data.flags & LLKHF_INJECTED != 0 || data.dwExtraInfo == input::MARKER {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let suppress = HOOK.with(|cell| {
        let Ok(mut cell) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(s) = cell.as_mut() else {
            return false;
        };
        if s.stop.load(Ordering::Acquire) {
            return false;
        }
        if !(8..=254).contains(&data.vkCode) || data.scanCode > 255 {
            return s.unsupported_key();
        }
        let down = data.flags & LLKHF_UP == 0;
        let packet = Packet::Key {
            vk: data.vkCode as u8,
            scan: data.scanCode as u8,
            extended: data.flags & LLKHF_EXTENDED != 0,
            down,
        };
        s.key(packet, data.time)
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
    if data.flags & LLMHF_INJECTED != 0 || data.dwExtraInfo == input::MARKER {
        return CallNextHookEx(null_mut(), code, w, l);
    }
    let suppress = HOOK.with(|cell| {
        let Ok(mut cell) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(s) = cell.as_mut() else {
            return false;
        };
        if s.stop.load(Ordering::Acquire) {
            return false;
        }
        if w as u32 == WM_MOUSEMOVE {
            let was_remote = s.remote;
            if was_remote && s.waiting_raw.is_none() {
                s.waiting_raw = Some(Instant::now());
            }
            s.movement(data.pt);
            if !was_remote && s.remote {
                s.capture_after = data.time;
            }
        } else if s.remote {
            // Remote mouse buttons/wheel are routed with their Raw Input motion
            // packet; processing them here too would duplicate clicks.
            return true;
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
            let packet = if let Some((id, down)) = button {
                s.buttons[id] = down;
                Some(Packet::Button { id: id as u8, down })
            } else if matches!(w as u32, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                Some(Packet::Wheel {
                    delta: (data.mouseData >> 16) as u16 as i16,
                    horizontal: w as u32 == WM_MOUSEHWHEEL,
                })
            } else {
                None
            };
            if s.remote {
                if let Some(packet) = packet {
                    s.flush();
                    s.input(packet);
                }
            }
        }
        s.remote
    });
    if suppress {
        1
    } else {
        CallNextHookEx(null_mut(), code, w, l)
    }
}
#[allow(clippy::too_many_arguments)]
unsafe fn worker(
    layout: Layout,
    ready: HashSet<String>,
    hotkeys: Hotkeys,
    navigation: Navigation,
    transitions_paused: bool,
    commands: Receiver<Command>,
    events: SyncSender<Event>,
    stop: Arc<AtomicBool>,
    pulse: Arc<AtomicU64>,
    born: Instant,
    ack: SyncSender<Result<(), String>>,
    failure: Arc<AtomicU8>,
    update: PendingUpdate,
    wake: Option<Arc<crate::wake::Signal>>,
    window: crate::wake::Window,
    capture: Arc<AtomicBool>,
) {
    if input::NATIVE_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        let _ = ack.send(Err("Ввод уже занят другим соединением".into()));
        return;
    }
    let _lease = input::NativeLease(true);
    if !input::normal_desktop() {
        let _ = ack.send(Err("Откройте обычный рабочий стол".into()));
        return;
    }
    let mut point: POINT = zeroed();
    GetCursorPos(&mut point);
    let instance = GetModuleHandleW(null());
    let class = crate::platform::wide("KvmParkedCursor");
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(parked_cursor);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    let parked_window = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        class.as_ptr(),
        class.as_ptr(),
        WS_POPUP,
        0,
        0,
        2,
        2,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if parked_window.is_null() {
        let _ = ack.send(Err("Не удалось подготовить курсор".into()));
        return;
    }
    let _raw_input = match crate::raw_mouse::Registration::start(parked_window) {
        Ok(registration) => registration,
        Err(error) => {
            DestroyWindow(parked_window);
            let _ = ack.send(Err(error));
            return;
        }
    };
    HOOK.with(|c| {
        *c.borrow_mut() = Some(Hook {
            layout,
            ready,
            hotkeys,
            navigation,
            transitions_paused,
            shortcut_keys: [false; 256],
            capture,
            screen: None,
            x: 0.0,
            y: 0.0,
            remote: false,
            parking: false,
            pending: false,
            raw_motion: crate::raw_mouse::Motion::default(),
            capture_after: 0,
            waiting_raw: None,
            origin: point,
            previous: point,
            keys: [None; 256],
            buttons: [false; 5],
            events: events.clone(),
            window: window.clone(),
            stop: stop.clone(),
            crossed: Instant::now(),
            move_pending: false,
            handoff: Vec::new(),
            effects: Vec::new(),
            failure: failure.clone(),
            deferred_layout: None,
        })
    });
    let instance = GetModuleHandleW(null());
    let kh = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0);
    let mh = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0);
    let success = !kh.is_null() && !mh.is_null();
    let _ = ack.send(if success {
        Ok(())
    } else {
        Err("Windows отклонила перехват ввода".into())
    });
    let mut desktop_check = Instant::now();
    while success && !stop.load(Ordering::Acquire) {
        if born.elapsed().as_millis() as u64 > pulse.load(Ordering::Acquire) + 1500 {
            failure.store(3, Ordering::Release);
            break;
        }
        if let Some((layout, ready, hotkeys, navigation)) =
            update.lock().ok().and_then(|mut u| u.take())
        {
            HOOK.with(|c| {
                if let Some(s) = c.borrow_mut().as_mut() {
                    if !s.remote {
                        s.layout = layout;
                    } else {
                        s.deferred_layout = Some(layout);
                    }
                    s.ready = ready;
                    s.hotkeys = hotkeys;
                    s.navigation = navigation;
                }
            });
        }
        for cmd in commands.try_iter().take(16) {
            HOOK.with(|c| {
                if let Some(s) = c.borrow_mut().as_mut() {
                    match cmd {
                        Command::Activated => {
                            s.pending = false;
                            s.handoff.clear();
                        }
                        Command::Local(p) => s.local(p),
                    }
                }
            });
        }
        apply_effects(parked_window, &stop, &failure);
        let mut message: MSG = zeroed();
        for _ in 0..64 {
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
            apply_effects(parked_window, &stop, &failure);
        }
        HOOK.with(|c| {
            if let Some(s) = c.borrow_mut().as_mut() {
                s.flush();
                if s.remote
                    && s.waiting_raw
                        .is_some_and(|since| since.elapsed() > Duration::from_millis(500))
                {
                    s.failure.store(7, Ordering::Release);
                    s.stop.store(true, Ordering::Release);
                }
            }
        });
        apply_effects(parked_window, &stop, &failure);
        if desktop_check.elapsed() > Duration::from_millis(100) {
            if !input::normal_desktop() {
                failure.store(4, Ordering::Release);
                break;
            }
            desktop_check = Instant::now();
        }
        crate::wake::Signal::wait_messages(wake.as_deref(), 10);
    }
    stop.store(true, Ordering::Release);
    if !kh.is_null() {
        UnhookWindowsHookEx(kh);
    }
    if !mh.is_null() {
        UnhookWindowsHookEx(mh);
    }
    HOOK.with(|c| {
        if let Some(s) = c.borrow_mut().as_mut() {
            s.local(None);
        }
    });
    apply_effects(parked_window, &stop, &failure);
    HOOK.with(|c| {
        c.borrow_mut().take();
    });
    DestroyWindow(parked_window);
    let _ = events.try_send(Event::Stopped);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{Rect, Screen};
    fn fixture() -> (Hook, Receiver<Event>) {
        let (tx, rx) = mpsc::sync_channel(32);
        let screens = (0..3)
            .map(|i| {
                let r = Rect {
                    x: (i * 100) as f64,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                };
                Screen {
                    owner: format!("pc{i}"),
                    id: "DISPLAY1".into(),
                    physical: Rect { x: 0.0, ..r },
                    area: r,
                    primary: true,
                }
            })
            .collect();
        let zero = POINT { x: 0, y: 0 };
        let hook = Hook {
            layout: Layout { screens },
            ready: ["pc1".into(), "pc2".into()].into_iter().collect(),
            hotkeys: Hotkeys::default(),
            navigation: Navigation::default().with_default_pause(Hotkeys::default()),
            transitions_paused: false,
            shortcut_keys: [false; 256],
            capture: Arc::new(AtomicBool::new(false)),
            screen: Some(0),
            x: 99.0,
            y: 50.0,
            remote: true,
            parking: false,
            pending: false,
            raw_motion: crate::raw_mouse::Motion::default(),
            capture_after: 0,
            waiting_raw: None,
            origin: zero,
            previous: zero,
            keys: [None; 256],
            buttons: [false; 5],
            events: tx,
            window: crate::wake::Window::new(0),
            stop: Arc::new(AtomicBool::new(false)),
            crossed: Instant::now() - Duration::from_secs(1),
            move_pending: false,
            handoff: Vec::new(),
            effects: Vec::new(),
            failure: Arc::new(AtomicU8::new(0)),
            deferred_layout: None,
        };
        (hook, rx)
    }
    #[test]
    fn pause_chord_holds_current_screen_and_resumes_after_key_up() {
        for remote in [false, true] {
            let (mut s, rx) = fixture();
            s.remote = remote;
            if !remote {
                s.layout.screens[0].owner = LOCAL.into();
                s.screen = None;
            }
            s.hotkeys.crossing = 0;
            let key = |vk| Packet::Key {
                vk,
                scan: 1,
                extended: false,
                down: true,
            };
            let pause = key(121);
            s.key(key(162), 1);
            s.key(key(164), 2);
            rx.try_iter().for_each(drop);
            s.capture.store(true, Ordering::Release);
            assert_eq!(s.key(pause, 3), remote);
            s.key(pause.up(), 4);
            assert!(!s.transitions_paused);
            s.capture.store(false, Ordering::Release);
            rx.try_iter().for_each(drop);
            // Edge-only mode must still have its pause shortcut.
            assert!(s.key(pause, 5));
            assert!(s.key(pause, 6));
            assert!(matches!(rx.try_recv(), Ok(Event::TransitionsPaused(true))));
            assert!(rx.try_recv().is_err());
            s.key(pause.up(), 7);
            s.route_motion(0, 4., 0., 102., 50.);
            s.navigation.enabled = true;
            assert!(s.key(key(39), 8));
            s.key(key(39).up(), 9);
            s.navigation.per_screen = true;
            s.navigation.screens.insert(
                s.layout.screens[1].key(),
                Shortcut {
                    modifiers: 6,
                    key: 112,
                },
            );
            assert!(s.key(key(112), 10));
            s.key(key(112).up(), 11);
            // Normal input is still delivered locally or to the active remote peer.
            assert_eq!(s.key(key(65), 12), remote);
            let events: Vec<_> = rx.try_iter().collect();
            assert!(!events.iter().any(|e| matches!(e, Event::Switch { .. })));
            assert_eq!(
                events.iter().any(|e| matches!(
                    e,
                    Event::Input(Packet::Key {
                        vk: 65,
                        down: true,
                        ..
                    })
                )),
                remote
            );
            if remote {
                assert!(events
                    .iter()
                    .any(|e| matches!(e, Event::Input(Packet::Absolute { .. }))));
            }
            s.key(key(65).up(), 13);
            rx.try_iter().for_each(drop);
            assert!(s.key(pause, 14));
            assert!(matches!(rx.try_recv(), Ok(Event::TransitionsPaused(false))));
            s.key(pause.up(), 15);
            s.route_motion(0, 4., 0., 102., 50.);
            assert!(rx
                .try_iter()
                .any(|e| matches!(e, Event::Switch { owner, .. } if owner == "pc1")));
        }
    }
    #[test]
    fn emergency_return_still_works_while_switching_is_paused() {
        let (mut s, rx) = fixture();
        s.transitions_paused = true;
        for vk in [162, 164, 123] {
            s.key(
                Packet::Key {
                    vk,
                    scan: 1,
                    extended: false,
                    down: true,
                },
                1,
            );
        }
        assert!(!s.remote && s.transitions_paused);
        assert!(rx.try_iter().any(|e| matches!(e, Event::Returned)));
    }
    #[test]
    fn navigation_chords_switch_without_leaking_keys_or_repeating() {
        let (mut s, rx) = fixture();
        s.navigation.enabled = true;
        s.layout.screens[0].owner = LOCAL.into();
        s.remote = false;
        s.screen = None;
        s.previous = POINT { x: 50, y: 40 };
        let key = |vk, down| Packet::Key {
            vk,
            scan: 1,
            extended: false,
            down,
        };
        assert!(!s.key(key(162, true), 1));
        assert!(!s.key(key(164, true), 2));
        assert!(s.key(key(39, true), 3));
        assert!(
            matches!(rx.try_recv().unwrap(), Event::Switch { owner, x: 50, y: 50, held } if owner == "pc1" && held.is_empty())
        );
        assert_eq!(s.capture_after, 3);
        assert!(s.effects.iter().any(|e| matches!(
            e,
            Effect::Inject(Packet::Key {
                vk: 162,
                down: false,
                ..
            })
        )));
        s.pending = false;
        s.parking = false;
        s.handoff.clear();
        assert!(s.key(key(39, true), 4));
        assert!(s.key(key(39, false), 5));
        assert!(s.key(key(162, false), 6));
        assert!(s.key(key(164, false), 7));
        assert!(rx.try_recv().is_err());
        assert!(s.held().is_empty());
        assert!(s.key(key(65, true), 8));
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::Input(Packet::Key {
                vk: 65,
                down: true,
                ..
            })
        ));
        s.key(key(65, false), 9);
        rx.try_iter().for_each(drop);
        s.key(key(162, true), 10);
        s.key(key(164, true), 11);
        rx.try_iter().for_each(drop);
        s.key(key(37, true), 12);
        let events: Vec<_> = rx.try_iter().collect();
        assert!(matches!(
            events[0],
            Event::Input(Packet::Key {
                vk: 162,
                down: false,
                ..
            })
        ));
        assert!(matches!(
            events[1],
            Event::Input(Packet::Key {
                vk: 164,
                down: false,
                ..
            })
        ));
        assert!(
            matches!(&events[2], Event::Switch { owner, held, .. } if owner == LOCAL && held.is_empty())
        );
        s.local(Some((50, 50)));
        assert!(s.key(key(37, false), 13));
        assert!(s.key(key(162, false), 14));
        assert!(s.key(key(164, false), 15));
        assert!(!s.key(key(65, true), 16));
    }
    #[test]
    fn direct_shortcut_follows_screen_key_and_unavailable_target_keeps_control() {
        let (mut s, rx) = fixture();
        s.navigation.enabled = true;
        s.navigation.per_screen = true;
        let target = s.layout.screens[2].key();
        s.navigation.screens.insert(
            target.clone(),
            Shortcut {
                modifiers: 2,
                key: 113,
            },
        );
        // Reorder and change the number independently: bindings follow the screen key.
        s.layout.reorder(&target, 1);
        s.keys[162] = Some(Packet::Key {
            vk: 162,
            scan: 29,
            extended: false,
            down: true,
        });
        let press = Packet::Key {
            vk: 113,
            scan: 60,
            extended: false,
            down: true,
        };
        s.key(press, 1);
        assert!(rx
            .try_iter()
            .any(|event| matches!(event, Event::Switch { owner, .. } if owner == "pc2")));
        s.pending = false;
        s.key(press.up(), 2);
        s.navigation.screens.insert(
            "absent|DISPLAY1".into(),
            Shortcut {
                modifiers: 2,
                key: 114,
            },
        );
        let previous = s.screen;
        s.key(
            Packet::Key {
                vk: 114,
                scan: 61,
                extended: false,
                down: true,
            },
            3,
        );
        assert_eq!(s.screen, previous);
        assert!(rx
            .try_iter()
            .all(|event| !matches!(event, Event::Switch { .. })));
    }
    #[test]
    fn shortcut_capture_and_disabled_navigation_leave_keys_available() {
        let (mut s, rx) = fixture();
        s.remote = false;
        s.layout.screens[0].owner = LOCAL.into();
        let control = Packet::Key {
            vk: 162,
            scan: 29,
            extended: false,
            down: true,
        };
        let alt = Packet::Key {
            vk: 164,
            scan: 56,
            extended: false,
            down: true,
        };
        let right = Packet::Key {
            vk: 39,
            scan: 77,
            extended: true,
            down: true,
        };
        s.key(control, 1);
        s.key(alt, 2);
        assert!(!s.key(right, 3));
        s.key(right.up(), 4);
        s.navigation.enabled = true;
        s.capture.store(true, Ordering::Release);
        assert!(!s.key(right, 5));
        s.key(right.up(), 6);
        assert!(rx.try_recv().is_err());
        s.capture.store(false, Ordering::Release);
        assert!(s.key(right, 7));
        assert!(matches!(rx.try_recv().unwrap(), Event::Switch { .. }));
    }
    #[test]
    fn neighbor_shortcuts_skip_offline_screens_without_wrapping() {
        let (mut s, _) = fixture();
        s.navigation.enabled = true;
        s.ready.remove("pc1");
        assert_eq!(
            s.navigation
                .target(s.navigation.next, &s.layout, Some(0), &s.ready),
            Some(Some(2))
        );
        assert_eq!(
            s.navigation
                .target(s.navigation.next, &s.layout, Some(2), &s.ready),
            Some(None)
        );
        assert_eq!(
            s.navigation
                .target(s.navigation.previous, &s.layout, Some(0), &s.ready),
            Some(None)
        );
    }
    #[test]
    fn unsupported_key_keeps_local_capture_alive_and_returns_remote_control() {
        let (mut hook, rx) = fixture();
        hook.remote = false;
        assert!(!hook.unsupported_key());
        assert!(!hook.stop.load(Ordering::Acquire));
        assert!(rx.try_recv().is_err());
        hook.remote = true;
        assert!(hook.unsupported_key());
        assert!(!hook.remote);
        assert!(!hook.stop.load(Ordering::Acquire));
        assert!(matches!(rx.try_recv().unwrap(), Event::Returned));
    }
    #[test]
    fn shift_crosses_to_next_peer_and_release_keeps_that_peer() {
        let (mut hook, rx) = fixture();
        let shift = Packet::Key {
            vk: VK_LSHIFT as u8,
            scan: 42,
            extended: false,
            down: true,
        };
        hook.keys[VK_LSHIFT as usize] = Some(shift);
        // Remote phase has no native injection; the same production router is exercised.
        hook.relative_motion(8., 0.);
        assert!(
            matches!(rx.try_recv().unwrap(),Event::Switch{owner,held,..} if owner=="pc1" && held==vec![shift])
        );
        hook.keys[VK_LSHIFT as usize] = None;
        hook.input(shift.up());
        assert_eq!(hook.handoff, vec![shift, shift.up()]);
        hook.pending = false;
        hook.handoff.clear();
        hook.crossed = Instant::now() - Duration::from_secs(1);
        hook.relative_motion(200., 0.);
        hook.flush();
        assert_eq!(hook.screen, Some(1));
        assert_eq!(hook.x, 199.0);
        assert!(rx.try_iter().all(|e| !matches!(e, Event::Switch { .. })));
        hook.keys[VK_LSHIFT as usize] = Some(shift);
        hook.relative_motion(2., 0.);
        assert!(matches!(rx.try_recv().unwrap(),Event::Switch{owner,..} if owner=="pc2"));
    }
    #[test]
    fn repeated_local_return_drains_native_effects_without_borrowed_hook_state() {
        let (hook, _rx) = fixture();
        HOOK.with(|c| *c.borrow_mut() = Some(hook));
        for _ in 0..200 {
            HOOK.with(|c| {
                let mut c = c.borrow_mut();
                let s = c.as_mut().unwrap();
                s.remote = true;
                s.pending = true;
                s.handoff = vec![
                    Packet::Key {
                        vk: 160,
                        scan: 42,
                        extended: false,
                        down: true,
                    },
                    Packet::Key {
                        vk: 160,
                        scan: 42,
                        extended: false,
                        down: false,
                    },
                ];
                s.local(Some((50, 50)));
                assert!(!s.remote);
                assert!(!s.pending);
            });
            let mut effects = Vec::new();
            drain_effects(|effect| {
                // A nested Windows input callback can borrow and update the state now.
                HOOK.with(|c| {
                    let mut c = c.try_borrow_mut().expect("reentrant input must not abort");
                    c.as_mut().unwrap().previous = POINT { x: 51, y: 50 };
                });
                effects.push(effect);
            });
            assert_eq!(effects.len(), 5);
            assert!(matches!(effects[0], Effect::Hide));
            assert!(matches!(
                effects[1],
                Effect::Inject(Packet::Absolute { x: 50, y: 50 })
            ));
            assert!(matches!(
                effects[3],
                Effect::Inject(Packet::Key { down: false, .. })
            ));
        }
        HOOK.with(|c| {
            c.borrow_mut().take();
        });
    }
    #[test]
    fn many_geometry_updates_do_not_stop_input_or_fill_control_queue() {
        let (tx, _) = mpsc::sync_channel(1);
        let (_, events) = mpsc::sync_channel(1);
        let (_, startup) = mpsc::sync_channel(1);
        let source = Source {
            events,
            commands: tx,
            capture: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            pulse: Arc::new(AtomicU64::new(0)),
            born: Instant::now(),
            worker: None,
            startup,
            failure: Arc::new(AtomicU8::new(0)),
            update: Arc::new(Mutex::new(None)),
            wake: None,
            window: crate::wake::Window::new(0),
        };
        for _ in 0..2000 {
            source.update(
                Layout::default(),
                HashSet::new(),
                Hotkeys::default(),
                Navigation::default(),
            );
        }
        assert!(!source.stop.load(Ordering::Acquire));
        assert!(source.update.lock().unwrap().is_some());
    }
    #[test]
    fn shift_edge_skips_an_offline_middle_screen_in_both_directions() {
        let (mut s, rx) = fixture();
        s.remote = false;
        s.screen = None;
        s.layout.screens[2].owner = LOCAL.into();
        s.ready = ["pc0".into()].into_iter().collect();
        s.previous = POINT { x: 1, y: 23 };
        s.key(
            Packet::Key {
                vk: VK_LSHIFT as u8,
                scan: 42,
                extended: false,
                down: true,
            },
            1,
        );
        s.movement(POINT { x: 0, y: 23 });
        assert!(
            matches!(rx.try_recv(), Ok(Event::Switch { owner, x: 98, y: 23, .. }) if owner == "pc0")
        );
        s.parking = false;
        s.pending = false;
        s.crossed = Instant::now() - Duration::from_secs(1);
        s.relative_motion(5., 0.);
        assert!(
            matches!(rx.try_recv(), Ok(Event::Switch { owner, x: 1, y: 23, .. }) if owner == LOCAL)
        );
        s.local(Some((1, 23)));
        s.ready.insert("pc1".into());
        s.crossed = Instant::now() - Duration::from_secs(1);
        s.movement(POINT { x: 0, y: 23 });
        assert!(matches!(rx.try_recv(), Ok(Event::Switch { owner, .. }) if owner == "pc1"));
    }
    #[test]
    fn shift_after_cursor_is_pinned_requires_an_outward_push_and_a_ready_peer() {
        let (mut s, rx) = fixture();
        s.layout.screens[0].owner = LOCAL.into();
        s.remote = false;
        s.screen = None;
        s.previous = POINT { x: 99, y: 50 };
        s.movement(s.previous);
        s.push_local_edge(s.previous, 4., 10);
        assert!(!s.remote);
        s.key(
            Packet::Key {
                vk: VK_RSHIFT as u8,
                scan: 54,
                extended: false,
                down: true,
            },
            11,
        );
        s.movement(POINT { x: 99, y: 55 }); // Moving along the edge stays on this screen.
        s.push_local_edge(s.previous, -2., 12);
        s.push_local_edge(POINT { x: 98, y: 55 }, 2., 13);
        s.ready.clear();
        s.push_local_edge(s.previous, 2., 14);
        assert!(rx.try_recv().is_err());
        s.ready.insert("pc2".into());
        s.push_local_edge(s.previous, 3., 15);
        assert!(
            matches!(rx.try_recv(), Ok(Event::Switch { owner, x: 1, y: 55, .. }) if owner == "pc2")
        );
        assert_eq!(s.capture_after, 15);
    }
    #[test]
    fn edge_stays_local_and_raw_motion_routes_right_then_left_through_three_screens() {
        let (mut s, rx) = fixture();
        s.remote = false;
        s.screen = None;
        s.layout.screens[0].owner = LOCAL.into();
        s.previous = POINT { x: 98, y: 50 };
        s.keys[160] = Some(Packet::Key {
            vk: 160,
            scan: 42,
            extended: false,
            down: true,
        });
        s.movement(POINT { x: 99, y: 50 });
        assert!(matches!(rx.try_recv().unwrap(),Event::Switch{owner,..} if owner=="pc1"));
        assert!(s
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::HoldEdge(99, 50))));
        s.effects.clear();
        s.parking = false;
        s.pending = false;
        s.crossed = Instant::now() - Duration::from_secs(1);
        s.relative_motion(200., 0.);
        assert!(matches!(rx.try_recv().unwrap(),Event::Switch{owner,..} if owner=="pc2"));
        s.pending = false;
        s.crossed = Instant::now() - Duration::from_secs(1);
        s.relative_motion(-200., 0.);
        assert!(matches!(rx.try_recv().unwrap(),Event::Switch{owner,..} if owner=="pc1"));
        s.pending = false;
        s.crossed = Instant::now() - Duration::from_secs(1);
        s.relative_motion(-200., 0.);
        let Event::Switch { owner, x, y, .. } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(owner, LOCAL);
        assert_eq!(x, 98);
        assert_eq!(y, 50);
        assert!(s.effects.is_empty()); // no source cursor warp during remote movement
        s.local(Some((x, y)));
        assert!(s
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Inject(Packet::Absolute { x: 98, y: 50 }))));
    }
    #[test]
    fn entry_does_not_turn_old_cursor_position_into_remote_delta() {
        let (mut s, rx) = fixture();
        s.remote = false;
        s.screen = None;
        s.layout.screens[0].owner = LOCAL.into();
        s.previous = POINT { x: 98, y: 50 };
        s.keys[160] = Some(Packet::Key {
            vk: 160,
            scan: 42,
            extended: false,
            down: true,
        });
        s.movement(POINT { x: 99, y: 50 });
        assert!(matches!(rx.try_recv().unwrap(), Event::Switch { .. }));
        assert!(s.parking);
        let x = s.x;
        s.movement(POINT { x: 100, y: 50 });
        assert_eq!(s.x, x);
        assert!(s.effects.iter().any(|e| matches!(e, Effect::HoldEdge(..))));
    }
}
