//! Native setup and screen arrangement. Switching itself lives in seamless, never in buttons.
mod appearance;
mod buttons;
mod drawing;
mod sections;
mod terminal;
use crate::navigation::CardDoubleClick;
use sections::*;
use terminal::Icon;
mod hotkey;
mod pairing;
mod preferences;
mod preview;
use crate::{
    clipboard,
    config::{Config, Hotkeys, Theme},
    discovery,
    display::{Layout, Rect, Screen},
    i18n::Language,
    input::Packet,
    lan::{Command, Data, Event, Role, Session},
    platform::{self, wide},
    seamless::{self, Source},
    trust,
};
use serde::Serialize;
use std::{
    collections::{HashSet, VecDeque},
    mem::{size_of, zeroed},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::PathBuf,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const ADD: usize = 3002;
const DISC_REFRESH: usize = 3050;
const DISC_MANUAL: usize = 3051;
const DISC_PREVIOUS: usize = 3052;
const DISC_NEXT: usize = 3053;
const EXPORT_REPORT: usize = 3054;
const DISC_CONNECT: usize = 7000;
const ADDRESS: usize = 3003;
const PORT: usize = 3005;
const CONNECT: usize = 3006;
const LISTEN: usize = 3007;
const APPROVE: usize = 3009;
const REJECT: usize = 3010;
const RECEIVE: usize = 3011;
const APPEARANCE: usize = 3060;
const LOCAL_INPUT: usize = 3064;
const BLOCK_LOCAL_INPUT: usize = 3065;
const LANGUAGE_EN: usize = 3066;
const LANGUAGE_RU: usize = 3067;
const NAVIGATION: usize = 3070;
const NAV_ENABLED: usize = 3071;
const NAV_PREVIOUS: usize = 3072;
const NAV_NEXT: usize = 3073;
const NAV_SAVE: usize = 3074;
const SCREEN_SHORTCUT: usize = 3075;
const SHORTCUT_CLEAR: usize = 3076;
const TRANSFER: usize = 3077;
const SETTINGS_EXPORT: usize = 3078;
const SETTINGS_IMPORT: usize = 3079;
const FILE_DIALOG_MESSAGE: u32 = WM_APP + 81;
const STARTUP_CHANGED: u32 = WM_APP + 84;
const SOURCE: usize = 3012;
const CLIPBOARD: usize = 3013;
const CROSS_SHIFT: usize = 3014;
const CROSS_CTRL: usize = 3040;
const CROSS_ALT: usize = 3041;
const CANCEL: usize = 3042;
const EDIT_NAME: usize = 3043;
const SCROLL_LEFT: usize = 3044;
const SCROLL_RIGHT: usize = 3045;
const LISTEN_PORT: usize = 3046;
const RETURN: usize = 3015;
const PAUSE_SWITCH: usize = 3017;
const APPLY: usize = 3016;
const SCREEN_NAME: usize = 3030;
const SCREEN_POSITION: usize = 3047;
const RENAME: usize = 3031;
const TAB_STATUS: usize = 3020;
const TAB_SETTINGS: usize = 3021;
const RESTART: usize = 3022;
const STOP: usize = 3023;
const ROW_ACTION: usize = 5000;
const ROW_FORGET: usize = 6000;
const PREVIOUS: usize = 3120;
const NEXT: usize = 3121;
const WIDTH: i32 = 940;
const HEIGHT: i32 = 700;
const MIN_WIDTH: i32 = 760;
const MIN_HEIGHT: i32 = 620;
const CARD_W: i32 = 216;
const CARD_STEP: i32 = 236;
const CARD_H: i32 = 140;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Editor {
    Transfer,
    LocalInput,
    Discover,
    Add,
    Rename,
}
#[derive(Debug)]
struct ScreenDrag {
    key: String,
    from: usize,
    target: usize,
    start_x: i32,
    last_x: i32,
    moved: bool,
}

#[derive(Serialize)]
struct Recorded {
    at_ms: u128,
    #[serde(flatten)]
    event: Event,
}
// Older receivers read this as a plain Screen and ignore the capability.
#[derive(Serialize, serde::Deserialize)]
struct AdvertisedScreen {
    #[serde(flatten)]
    screen: Screen,
    #[serde(default)]
    pause_banner: bool,
}

fn pause_message(paused: bool) -> &'static str {
    if paused {
        "Переходы приостановлены"
    } else {
        "Переходы возобновлены"
    }
}

struct Peer {
    address: String,
    owner: String,
    session: Option<Session>,
    connected: bool,
    code: Option<String>,
    approved: bool,
    mode: String,
    ready: bool,
    local_ready: bool,
    clipboard: bool,
    supports_pause_banner: bool,
    status: String,
    monitors: Vec<Screen>,
    outgoing: VecDeque<Data>,
    events: VecDeque<Recorded>,
    sent: u64,
    received: u64,
    injected: u64,
    pending_release: u64,
    pin: Option<String>,
    name: String,
    dial: bool,
    manual: bool,
    paused: bool,
    retry: Instant,
    remote_stopped: Option<Instant>,
    port: u16,
    remember: bool,
    pair_request: bool,
    pair_error: Option<String>,
}
impl Peer {
    fn new(address: String) -> Self {
        Self {
            owner: address.clone(),
            address,
            session: None,
            connected: false,
            code: None,
            approved: false,
            mode: "local".into(),
            ready: false,
            local_ready: false,
            clipboard: false,
            supports_pause_banner: false,
            status: "Не подключён".into(),
            monitors: Vec::new(),
            outgoing: VecDeque::new(),
            events: VecDeque::new(),
            sent: 0,
            received: 0,
            injected: 0,
            pending_release: 0,
            pin: None,
            name: "Windows".into(),
            dial: false,
            manual: false,
            paused: false,
            retry: Instant::now(),
            remote_stopped: None,
            port: crate::lan::DEFAULT_PORT,
            remember: false,
            pair_request: false,
            pair_error: None,
        }
    }
    fn send(&self, c: Command) -> bool {
        self.session.as_ref().is_some_and(|s| s.send(c))
    }
}
struct Switch {
    old: Option<usize>,
    target: Option<usize>,
    x: i32,
    y: i32,
    held: Vec<Packet>,
    packets: Vec<Packet>,
    requested: bool,
    started: Instant,
}
struct Ui {
    hwnd: HWND,
    scale: f64,
    width: i32,
    height: i32,
    editor: Option<Editor>,
    editor_error: String,
    local_addresses: String,
    startup: Option<crate::startup::Status>,
    admin_startup: Option<crate::machine_startup::AdminLogin>,
    changing_startup: bool,
    tray: crate::tray::Tray,
    discovery: Option<discovery::Service>,
    discovery_snapshot: discovery::Snapshot,
    discovery_rows: Vec<discovery::Found>,
    discovery_page: usize,
    discovery_verified: bool,
    crossing_draft: u8,
    transitions_paused: bool,
    file_dialog_open: bool,
    shortcuts_transfer_verified: bool,
    font: HFONT,
    controls: Vec<(usize, HWND)>,
    button_captions: std::cell::RefCell<std::collections::HashMap<usize, String>>,
    colors: crate::theme::Palette,
    tooltip: HWND,
    tooltip_buffer: Vec<u16>,
    pressed_peer: Option<(usize, usize)>,
    config: Config,
    config_path: PathBuf,
    report: PathBuf,
    peers: Vec<Peer>,
    selected: usize,
    source: Option<Source>,
    active: Option<usize>,
    switch: Option<Switch>,
    indication_gate: crate::indication::Gate,
    indicator: Option<crate::indication::Service>,
    local_notice_pending: Option<String>,
    pending_pause_banner: Option<bool>,
    arrival_confirmations: u64,
    toast_requests: u64,
    pause_banner_requests: u64,
    indication_verified: bool,
    preferences_verified: bool,
    localization_verified: bool,
    clipboard: clipboard::Service,
    clip_enabled: bool,
    clip_pending: Option<(usize, Data)>,
    clip_status: String,
    status: String,
    layout_scroll: f64,
    drag: Option<ScreenDrag>,
    selected_screen: Option<String>,
    initial_screen_name: String,
    export_pending: bool,
    snapshot: Option<PathBuf>,
    automated: bool,
    painted: bool,
    handoffs_verified: bool,
    exe_hash: String,
    last_pulse: Instant,
    last_paint: Instant,
    last_view: String,
    layout_revision: u64,
    paint_requests: u64,
    control_moves: u64,
    button_paints: std::cell::Cell<u64>,
    button_layout_verified: bool,
    surface: Option<Surface>,
    trust: Option<trust::Store>,
    listener: Option<TcpListener>,
    listener_error: String,
    listener_retry: Instant,
    port_owners: Vec<crate::instance::PortOwner>,
    running: bool,
    settings_page: bool,
    section: usize,
    picker_rows: Vec<(String, String)>,
    picker_key: Option<String>,
    theme_list_language: Option<Language>,
    section_geometry: Option<(i32, usize, bool, bool)>,
    picker_revision: Option<u64>,
    peer_scroll: usize,
    modal: Option<usize>,
    return_focus: HWND,
    local_name: String,
    font_title: HFONT,
    font_small: HFONT,
    font_code: HFONT,
    font_settings: HFONT,
    manual_report_verified: bool,
    idle_verified: bool,
    responsive_verified: bool,
    pairing_ui_verified: bool,
    render_only: bool,
    reporter: Option<crate::reporting::Writer>,
    source_retry: Instant,
    source_error: String,
    source_stops: u64,
    platform_info: Option<platform::PlatformReport>,
}
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
}
impl Surface {
    unsafe fn new(dc: HDC, width: i32, height: i32) -> Option<Self> {
        let memory = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, width, height);
        if memory.is_null() || bitmap.is_null() {
            if !memory.is_null() {
                DeleteDC(memory);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            return None;
        }
        let old = SelectObject(memory, bitmap);
        Some(Self {
            dc: memory,
            bitmap,
            old,
            width,
            height,
        })
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
fn input_available() -> bool {
    (unsafe { crate::input::normal_desktop() })
        && !crate::input::NATIVE_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
}
fn now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
fn local_screens() -> Result<Vec<Screen>, String> {
    Ok(platform::probe()?
        .monitors
        .into_iter()
        .map(|m| {
            let r = Rect {
                x: m.left as f64,
                y: m.top as f64,
                width: m.width as f64,
                height: m.height as f64,
            };
            Screen {
                owner: seamless::LOCAL.into(),
                id: m.id,
                physical: r,
                area: r,
                primary: m.primary,
            }
        })
        .collect())
}
impl Ui {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }
    fn control(&self, id: usize) -> HWND {
        self.controls
            .iter()
            .find(|(i, _)| *i == id)
            .map_or(null_mut(), |(_, h)| *h)
    }
    unsafe fn editing_shortcut(&self) -> bool {
        if GetForegroundWindow() != self.hwnd {
            return false;
        }
        let focus = GetFocus();
        !focus.is_null()
            && [
                RETURN,
                PAUSE_SWITCH,
                NAV_PREVIOUS,
                NAV_NEXT,
                SCREEN_SHORTCUT,
                DIRECT_KEY,
            ]
            .iter()
            .any(|id| self.control(*id) == focus)
            && IsWindowVisible(focus) != 0
    }
    unsafe fn value(&self, id: usize) -> String {
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(self.control(id), buf.as_mut_ptr(), 256).max(0) as usize;
        String::from_utf16_lossy(&buf[..n]).trim().to_owned()
    }
    unsafe fn text(&self, id: usize, value: &str) {
        let is_button = self.button_captions.borrow().contains_key(&id);
        let text = if is_button {
            if let Some(caption) = self.button_captions.borrow_mut().get_mut(&id) {
                if caption != value {
                    caption.clear();
                    caption.push_str(value);
                }
            }
            self.config.language.text(value)
        } else {
            std::borrow::Cow::Borrowed(value)
        };
        if self.value(id) != text {
            SetWindowTextW(self.control(id), wide(&text).as_ptr());
        }
    }
    unsafe fn refresh_language(&mut self) {
        for (id, caption) in self.button_captions.borrow().iter() {
            SetWindowTextW(
                self.control(*id),
                wide(&self.config.language.text(caption)).as_ptr(),
            );
        }
        SetWindowTextW(
            self.hwnd,
            wide(
                &self
                    .config
                    .language
                    .text("ScreenLink — экраны, ввод и буфер"),
            )
            .as_ptr(),
        );
        self.last_view.clear();
        self.sync_view();
    }
    unsafe fn enable(&self, id: usize, enabled: bool) {
        if (IsWindowEnabled(self.control(id)) != 0) != enabled {
            EnableWindow(self.control(id), i32::from(enabled));
        }
    }
    unsafe fn refresh_theme(&mut self) {
        self.colors = crate::theme::Palette::resolve(self.config.theme);
        self.indicator.take();
        self.last_view.clear();
        for (_, control) in &self.controls {
            InvalidateRect(*control, null(), 0);
        }
        self.sync_view();
    }
    fn clipboard_summary(&self) -> String {
        if !self.clip_enabled {
            return "Буфер выключен на этом ПК · включите в настройках".into();
        }
        let connected = self.peers.iter().filter(|p| p.connected).count();
        let enabled = self
            .peers
            .iter()
            .filter(|p| p.connected && p.clipboard)
            .count();
        if connected == 0 {
            "Буфер включён · ожидаем подключение".into()
        } else if enabled == 0 {
            "Буфер выключен на соседних ПК · включите на обоих".into()
        } else if enabled < connected {
            format!(
                "Буфер доступен: {enabled} из {connected} ПК · {}",
                self.clip_status
            )
        } else {
            self.clip_status.clone()
        }
    }
    fn view_key(&self) -> String {
        format!(
            "{:?}|{:?}|{}|{:?}|{}|{}|{}|{}|{:?}|{}|{:?}",
            self.active,
            (
                &self.status,
                self.section,
                self.transitions_paused,
                self.config.transition_sound,
                self.config.system_notice,
                self.config.navigation.enabled,
                self.config.navigation.per_screen,
                self.config.navigation.edit_on_card,
                self.config.navigation.card_double_click
            ),
            self.clip_status,
            (
                self.layout_scroll,
                self.width,
                self.height,
                self.editor,
                &self.editor_error,
                &self.drag,
                &self.local_addresses,
                &self.listener_error,
                self.config.transition_indicators,
                self.config.block_local_input,
                (self.config.theme, self.config.language, self.colors.light)
            ),
            self.layout_revision,
            self.selected,
            self.settings_page,
            self.peer_scroll,
            self.modal,
            self.running,
            self.peers
                .iter()
                .map(|p| (
                    &p.owner,
                    &p.name,
                    p.connected,
                    &p.code,
                    p.approved,
                    &p.status,
                    p.paused,
                    &p.pair_error,
                    p.pair_request
                ))
                .collect::<Vec<_>>()
        )
    }
    unsafe fn sync_tray(&mut self) {
        use crate::tray::Switching;
        let state = if !self.running {
            Switching::Stopped
        } else if !self.config.source_enabled {
            Switching::Receiver
        } else if self.source.is_none() && !self.automated {
            Switching::Unavailable
        } else if self.transitions_paused {
            Switching::Paused
        } else {
            Switching::Enabled
        };
        let language = self.config.language;
        self.tray
            .update(state, language, self.config.navigation.pause, |key| {
                hotkey::caption(key.word() as u16, language)
            });
    }
    unsafe fn sync_view(&mut self) {
        self.sync_tray();
        self.controls_state();
        self.appearance_state();
        let key = self.view_key();
        if key != self.last_view {
            self.last_view = key;
            self.paint_requests += 1;
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn paint_buffered(&mut self, dc: HDC, dirty: RECT) {
        let mut rect: RECT = zeroed();
        GetClientRect(self.hwnd, &mut rect);
        let width = rect.right.max(1);
        let height = rect.bottom.max(1);
        let mut surface = self.surface.take();
        if surface
            .as_ref()
            .is_none_or(|s| s.width != width || s.height != height)
        {
            surface = Surface::new(dc, width, height);
        }
        if let Some(s) = surface {
            self.paint(s.dc);
            BitBlt(
                dc,
                dirty.left,
                dirty.top,
                dirty.right - dirty.left,
                dirty.bottom - dirty.top,
                s.dc,
                dirty.left,
                dirty.top,
                SRCCOPY,
            );
            self.surface = Some(s);
        } else {
            self.paint(dc);
        }
    }
    unsafe fn controls_state(&self) {
        self.enable(
            SOURCE,
            self.running && self.trust.is_some() && self.active.is_none() && self.switch.is_none(),
        );
        self.enable(APPLY, self.active.is_none() && self.switch.is_none());
    }
    fn ready(&self) -> HashSet<String> {
        self.peers
            .iter()
            .filter(|p| p.connected && p.ready)
            .map(|p| p.owner.clone())
            .collect()
    }
    fn update_source(&self) {
        if let Some(s) = &self.source {
            s.update(
                self.config.layout.clone(),
                self.ready(),
                self.config.hotkeys,
                self.config.navigation.clone(),
            );
        }
    }
    fn update_clipboard(&self) {
        let peers = if self.clip_enabled {
            self.peers
                .iter()
                .enumerate()
                .filter(|(_, p)| p.connected && p.clipboard)
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        self.clipboard.command(clipboard::Command::Peers(peers));
    }
    fn settings(&mut self) {
        for p in &self.peers {
            if p.connected {
                p.send(Command::ReceiveOptions {
                    block_local: self.config.block_local_input,
                    hotkeys: self.config.hotkeys,
                });
            }
        }
        self.config.ensure_screen_numbers();
        self.update_discovery_targets();
        self.config.addresses = self
            .peers
            .iter()
            .map(|p| p.address.clone())
            .filter(|s| !s.is_empty())
            .collect();
        if !self.automated {
            if let Err(e) = self.config.save(&self.config_path) {
                self.status = e;
            }
        }
    }
    fn save_report(&mut self) {
        let peers:Vec<_>=self.peers.iter().map(|p|serde_json::json!({"address":p.address,"status":p.status,"pair_request":p.pair_request,"pair_error":p.pair_error,"approved":p.approved,"paused":p.paused,"connected":p.connected,"mode":p.mode,"peer_ready":p.ready,"local_ready":p.local_ready,"clipboard":p.clipboard,"sent":p.sent,"received":p.received,"injected":p.injected,"pending_release":p.pending_release,"events":p.events})).collect();
        let mut report = serde_json::json!({"schema":6,"transition_indicators":self.config.transition_indicators,"arrival_confirmations":self.arrival_confirmations,"toast_requests":self.toast_requests,"indication_verified":self.indication_verified,"preferences_verified":self.preferences_verified,"listener_port_owners":self.port_owners,"manual_report_verified":self.manual_report_verified,"local_addresses":self.local_addresses,"discovery":self.discovery_snapshot,"listener_error":self.listener_error,"version":env!("CARGO_PKG_VERSION"),"executable_sha256":self.exe_hash,"timestamp_ms":now(),"platform":self.platform_info,"source_enabled":self.config.source_enabled,"source_running":self.source.is_some(),"source_error":self.source_error,"source_stops":self.source_stops,"active_peer":self.active,"clipboard_enabled":self.clip_enabled,"clipboard_status":self.clip_status,"layout":self.config.layout,"screen_names":self.config.screen_names,"screen_numbers":self.config.screen_numbers,"theme":self.config.theme,"hotkeys":self.config.hotkeys,"peers":peers,"automated":self.automated,"painted":self.painted,"status":self.status,"handoffs_verified":self.handoffs_verified,"idle_render_verified":self.idle_verified,"responsive_ui_verified":self.responsive_verified,"pairing_ui_verified":self.pairing_ui_verified,"discovery_ui_verified":self.discovery_verified,"render_fixture":self.render_only,"paint_requests":self.paint_requests,"control_moves":self.control_moves,"button_layout_verified":self.button_layout_verified,"real_input_exercised":!self.automated&&self.peers.iter().any(|p|p.sent>0||p.injected>0)});
        report["localization_verified"] = self.localization_verified.into();
        report["shortcuts_transfer_verified"] = self.shortcuts_transfer_verified.into();
        report["language"] = serde_json::to_value(self.config.language).unwrap_or_default();
        report["block_local_input"] = self.config.block_local_input.into();
        report["pause_banner_requests"] = self.pause_banner_requests.into();
        if self.automated {
            if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
                if let Err(e) = std::fs::write(&self.report, bytes) {
                    self.status = format!("Отчёт не сохранён: {e}");
                }
            }
        } else {
            self.reporter
                .get_or_insert_with(|| crate::reporting::Writer::start(self.report.clone()))
                .submit(report);
            self.export_pending = true;
            self.status = "Сохраняем отчёт…".into();
        }
    }

    unsafe fn begin(&mut self, role: Role) -> Result<(), String> {
        let port = self
            .value(if matches!(role, Role::Listen) {
                LISTEN_PORT
            } else {
                PORT
            })
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or("Порт: число 1–65535")?;
        if matches!(role, Role::Listen) {
            if self.config.port != port {
                self.listener.take();
                if let Some(d) = &self.discovery {
                    d.advertise(0);
                }
                self.config.port = port;
            }
            self.running = true;
            self.start_listener()?;
            self.settings();
            self.status = "Приём подключений включён".into();
        } else {
            let address = self.value(ADDRESS);
            let ip = address
                .parse::<Ipv4Addr>()
                .map_err(|_| "Введите IPv4 компьютера, например 192.168.50.20")?;
            if !crate::lan::is_lan_ip(ip) {
                return Err("Нужен локальный IPv4 компьютера".into());
            }
            if let Some(i) = self.peers.iter().position(|p| p.address == address) {
                if self.peers[i].session.is_some() {
                    return Err("Этот компьютер уже подключается или подключён".into());
                }
                self.selected = i;
            } else {
                self.selected = self
                    .peers
                    .iter()
                    .position(|p| p.address.is_empty() && p.session.is_none())
                    .unwrap_or_else(|| {
                        self.peers.push(Peer::new(String::new()));
                        self.peers.len() - 1
                    });
            }
            self.peers[self.selected].address = address.clone();
            self.peers[self.selected].owner = address;
            self.peers[self.selected].port = port;
            self.connect_peer(self.selected, true)?;
            self.start_listener()?;
            self.settings();
            self.settings_page = false;
            self.editor = None;
            self.editor_error.clear();
        }
        Ok(())
    }
    fn clear_indication(&mut self) {
        self.indication_gate.cancel();
        self.local_notice_pending = None;
        self.pending_pause_banner = None;
        if let Some(service) = &self.indicator {
            service.clear();
        }
    }
    fn show_indication(&mut self, name: String) {
        if !self.config.transition_indicators && !self.config.transition_sound {
            return;
        }
        let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
        let body = self
            .config
            .language
            .text(&format!("Управление: {name}"))
            .into_owned();
        self.toast_requests += 1;
        if self.config.system_notice && self.config.transition_indicators {
            if !self.automated {
                unsafe {
                    self.tray.notice(&body, self.config.transition_sound);
                }
            }
        } else {
            self.show_overlay(
                body,
                self.config.transition_indicators,
                self.config.transition_sound,
            );
        }
    }
    fn show_overlay(&mut self, text: String, visual: bool, sound: bool) {
        if self.automated {
            return;
        }
        if self.indicator.is_none() {
            self.indicator = crate::indication::Service::start(self.scale);
        }
        if let Some(service) = &self.indicator {
            service.show(crate::indication::Effect {
                text,
                palette: self.colors,
                visual,
                sound,
            });
        }
    }
    fn show_pause_banner(&mut self, paused: bool) {
        self.pause_banner_requests += 1;
        let text = self
            .config
            .language
            .text(pause_message(paused))
            .into_owned();
        self.show_overlay(text, true, false);
    }
    fn flush_pause_banner(&mut self) {
        let Some(paused) = self.pending_pause_banner else {
            return;
        };
        if self.switch.is_some() || self.local_notice_pending.is_some() {
            return;
        }
        if let Some(i) = self.active {
            if self.indication_gate.awaiting(i) {
                return;
            }
            if self.peers[i].supports_pause_banner && self.peers[i].mode == "sending" {
                self.peers[i].send(Command::PauseBanner(paused));
            }
        } else {
            self.show_pause_banner(paused);
        }
        self.pending_pause_banner = None;
    }
    fn destination_name(&self, owner: &str, x: i32, y: i32) -> String {
        self.config
            .layout
            .physical_screen(owner, x as f64, y as f64)
            .map(|i| self.screen_name(&self.config.layout.screens[i]).to_owned())
            .unwrap_or_else(|| {
                self.peers
                    .iter()
                    .find(|p| p.owner == owner)
                    .map_or(self.local_name.clone(), |p| p.name.clone())
            })
    }
    fn request_indication(&mut self, index: usize, x: i32, y: i32) {
        let name = self.destination_name(&self.peers[index].owner, x, y);
        let token = self.indication_gate.begin(index, name);
        if !self.peers[index].send(Command::IndicateArrival(token)) {
            self.indication_gate.cancel();
        }
    }
    fn end_all(&mut self) {
        self.clear_indication();
        for p in &mut self.peers {
            if matches!(p.mode.as_str(), "sending" | "requesting" | "receiving") {
                p.send(Command::EndInput);
                p.mode = "stopping".into();
            }
        }
        self.active = None;
        self.switch = None;
        if let Some(s) = &self.source {
            s.local(None);
        }
    }
    fn stop_peer(&mut self, index: usize) {
        if self.active == Some(index) || self.switch.is_some() {
            self.end_all();
        }
        if let Some(s) = &self.peers[index].session {
            s.stop();
        }
        let p = &mut self.peers[index];
        p.connected = false;
        p.ready = false;
        p.local_ready = false;
        p.clipboard = false;
        p.outgoing.clear();
        self.update_source();
        self.update_clipboard();
    }
    fn queue_geometry(&mut self, index: usize) {
        let p = &mut self.peers[index];
        p.outgoing.push_back(Data {
            kind: 4,
            bytes: serde_json::to_vec(&(self.local_name.clone(), self.config.port))
                .unwrap_or_default(),
        });
        p.outgoing.push_back(Data {
            kind: 2,
            bytes: Vec::new(),
        });
        for screen in self
            .config
            .layout
            .screens
            .iter()
            .filter(|s| s.owner == seamless::LOCAL)
        {
            if let Ok(bytes) = serde_json::to_vec(&AdvertisedScreen {
                screen: screen.clone(),
                pause_banner: true,
            }) {
                p.outgoing.push_back(Data { kind: 1, bytes });
            }
        }
        p.outgoing.push_back(Data {
            kind: 3,
            bytes: Vec::new(),
        });
        p.outgoing.push_back(Data {
            kind: clipboard::CONSENT,
            bytes: vec![u8::from(self.clip_enabled)],
        });
    }
    fn apply_event(&mut self, index: usize, event: Event) {
        if self.peers[index].paused
            && !matches!(event, Event::Finished { .. } | Event::InputStats { .. })
        {
            return;
        }
        let was_receiving = self.peers[index].mode == "receiving";
        let p = &mut self.peers[index];
        match &event {
            Event::Handshake { peer, .. } => {
                if let Ok(address) = peer.parse::<SocketAddrV4>() {
                    p.address = address.ip().to_string();
                    p.owner = p.address.clone();
                }
                p.status = "Сравните полный код на обоих компьютерах".into();
            }
            Event::Pairing { code, .. } => {
                p.code = Some(code.clone());
                p.pair_request = true;
                p.pair_error = None;
            }
            Event::LocalApproved => p.approved = true,
            Event::PeerStopped => {
                p.remote_stopped = Some(Instant::now());
                p.status = "Остановлен на другом ПК · ожидаем запуска".into();
            }
            Event::Connected => {
                p.connected = true;
                p.supports_pause_banner = false;
                p.code = None;
                p.pair_request = false;
                p.pair_error = None;
                p.status = "Соединение защищено".into();
            }
            Event::InputState {
                mode,
                local_ready,
                peer_ready,
                reason,
            } => {
                p.mode = mode.clone();
                p.ready = *peer_ready;
                p.local_ready = *local_ready;
                if !reason.is_empty() {
                    p.status = reason.clone();
                }
            }
            Event::InputStats {
                sent,
                received,
                injected,
                pending_release,
                ..
            } => {
                p.sent = *sent;
                p.received = *received;
                p.injected = *injected;
                p.pending_release = *pending_release;
            }
            Event::Finished { reason, .. } => {
                let connecting = !p.connected;
                p.connected = false;
                p.ready = false;
                p.local_ready = false;
                p.clipboard = false;
                p.mode = "local".into();
                p.status = if p.remote_stopped.is_some() {
                    "Остановлен на другом ПК · ожидаем запуска".into()
                } else {
                    reason.clone()
                };
                if p.pair_request || (p.manual && connecting && !p.paused) {
                    p.pair_request = true;
                    p.pair_error = Some(reason.clone());
                }
                p.code = None;
                p.session.take();
                p.outgoing.clear();
            }
            _ => (),
        }
        if !matches!(event, Event::InputStats { .. }) {
            p.events.push_back(Recorded {
                at_ms: now(),
                event: event.clone(),
            });
            while p.events.len() > 200 {
                p.events.pop_front();
            }
        }
        if let Event::PauseBanner { paused } = event {
            if self.peers[index].connected && self.peers[index].mode == "receiving" {
                self.show_pause_banner(paused);
            }
        }
        if let Event::InputArrival { token, receiving } = event {
            if self.peers[index].connected {
                if receiving && self.peers[index].mode == "receiving" {
                    let mut point = POINT { x: 0, y: 0 };
                    if !self.automated {
                        unsafe {
                            GetCursorPos(&mut point);
                        }
                    }
                    let name = self.destination_name(seamless::LOCAL, point.x, point.y);
                    self.show_indication(name);
                } else if !receiving
                    && self.active == Some(index)
                    && self.peers[index].mode == "sending"
                    && self.indication_gate.acknowledge(index, token).is_some()
                {
                    self.arrival_confirmations += 1;
                }
            }
        }
        if (matches!(event, Event::Finished { .. })
            || matches!(&event,Event::InputState{mode,..} if mode!="receiving" && mode!="sending" && mode!="requesting"))
            && (self.active == Some(index) || was_receiving)
        {
            self.clear_indication();
        }
        if matches!(event, Event::Connected) {
            self.peers[index].send(Command::ReceiveOptions {
                block_local: self.config.block_local_input,
                hotkeys: self.config.hotkeys,
            });
        }
        self.pairing_event(index, &event);
        if matches!(event, Event::Connected) {
            self.queue_geometry(index);
        }
        if self.active == Some(index)
            && !matches!(self.peers[index].mode.as_str(), "sending" | "requesting")
        {
            self.active = None;
            if let Some(s) = &self.source {
                s.local(None);
            }
        }
        if matches!(
            event,
            Event::Connected | Event::Finished { .. } | Event::InputState { .. }
        ) {
            self.update_source();
            self.update_clipboard();
        }
    }
    fn data(&mut self, index: usize, data: Data) {
        if !self.peers[index].connected || self.peers[index].paused {
            return;
        }
        match data.kind {
            4 => {
                if let Ok((name, port)) = serde_json::from_slice::<(String, u16)>(&data.bytes) {
                    if port > 0
                        && matches!(
                            name.as_str(),
                            "Windows 7"
                                | "Windows 8"
                                | "Windows 8.1"
                                | "Windows 10"
                                | "Windows 11"
                                | "Windows"
                        )
                    {
                        let p = &mut self.peers[index];
                        p.name = name;
                        p.port = port;
                        if let (Some(store), Some(pin)) = (&mut self.trust, &p.pin) {
                            if store.known(pin) {
                                let device = trust::Device {
                                    fingerprint: pin.clone(),
                                    address: p.address.clone(),
                                    port: p.port,
                                    dial: p.dial,
                                    name: p.name.clone(),
                                };
                                if let Err(e) = store.remember(device) {
                                    self.status = e;
                                }
                            }
                        }
                    }
                }
            }
            2 => self.peers[index].monitors.clear(),
            1 => {
                if let Ok(advert) = serde_json::from_slice::<AdvertisedScreen>(&data.bytes) {
                    let mut screen = advert.screen;
                    screen.owner = self.peers[index].owner.clone();
                    if (Layout {
                        screens: vec![screen.clone()],
                    })
                    .validate()
                    .is_ok()
                    {
                        self.peers[index].supports_pause_banner = advert.pause_banner;
                        self.peers[index].monitors.push(screen);
                    }
                }
            }
            3 => {
                if self.drag.take().is_some() {
                    unsafe {
                        ReleaseCapture();
                    }
                }
                if self.active == Some(index) || self.switch.is_some() {
                    self.end_all();
                }
                let p = &mut self.peers[index];
                if !p.monitors.is_empty() {
                    if let Err(e) = self
                        .config
                        .layout
                        .update_owner(&p.owner, p.monitors.clone())
                    {
                        self.status = e;
                    } else {
                        self.settings();
                        self.fit();
                        self.update_source();
                    }
                }
            }
            clipboard::CONSENT if data.bytes.len() == 1 && data.bytes[0] <= 1 => {
                self.peers[index].clipboard = data.bytes[0] == 1;
                self.update_clipboard();
            }
            91..=94 if self.clip_enabled && self.peers[index].clipboard => {
                if !self
                    .clipboard
                    .command(clipboard::Command::Incoming(index, data))
                {
                    self.clip_status = "Буфер занят; повторите копирование".into();
                }
            }
            91..=94 => (),
            _ => self.status = "Получено неизвестное описание экрана или буфера".into(),
        }
    }
    fn source_event(&mut self, event: seamless::Event) {
        match event {
            seamless::Event::Switch { owner, x, y, held } => {
                self.clear_indication();
                let target = if owner == seamless::LOCAL {
                    None
                } else {
                    self.peers
                        .iter()
                        .position(|p| p.owner == owner && p.ready && p.connected)
                };
                if owner != seamless::LOCAL && target.is_none() {
                    self.end_all();
                    return;
                }
                if self.active == target && target.is_some() {
                    if let Some(i) = target {
                        if !self.peers[i].send(Command::Input(Packet::Absolute { x, y })) {
                            self.end_all();
                            return;
                        }
                        self.request_indication(i, x, y);
                    }
                    if let Some(s) = &self.source {
                        s.activated();
                    }
                    return;
                }
                let old = self.active.take();
                if let Some(i) = old {
                    self.peers[i].send(Command::EndInput);
                    self.peers[i].mode = "stopping".into();
                }
                self.switch = Some(Switch {
                    old,
                    target,
                    x,
                    y,
                    held,
                    packets: Vec::new(),
                    requested: false,
                    started: Instant::now(),
                });
            }
            seamless::Event::Input(packet) => {
                if let Some(s) = &mut self.switch {
                    if s.packets.len() < 512 {
                        s.packets.push(packet);
                    } else {
                        self.end_all();
                    }
                } else if let Some(i) = self.active {
                    if !self.peers[i].send(Command::Input(packet)) {
                        self.status = "Очередь ввода заполнена; управление возвращено".into();
                        self.end_all();
                    }
                }
            }
            seamless::Event::TransitionsPaused(paused) => {
                if self.transitions_paused == paused {
                    return;
                }
                self.transitions_paused = paused;
                self.status = pause_message(paused).into();
                unsafe {
                    self.sync_tray();
                }
                self.pending_pause_banner = self.config.pause_banner.then_some(paused);
                self.flush_pause_banner();
            }
            seamless::Event::Returned => {
                self.end_all();
                self.local_notice_pending = Some(self.local_name.clone());
                self.status = "Управление возвращено сочетанием клавиш".into();
            }
            seamless::Event::LocalReady => {
                if let Some(name) = self.local_notice_pending.take() {
                    self.show_indication(name);
                }
            }
            seamless::Event::Stopped => {
                self.end_all();
                self.source.take();
                self.status = "Бесшовный ввод остановлен; управление локальное".into();
                self.source_stops += 1;
                self.source_retry = Instant::now() + Duration::from_millis(500);
            }
        }
    }
    fn advance_switch(&mut self) {
        let Some(mut s) = self.switch.take() else {
            return;
        };
        if s.started.elapsed() > Duration::from_secs(2) {
            self.end_all();
            self.status = "Переход не подтверждён; управление возвращено".into();
            return;
        }
        if s.old
            .is_some_and(|i| !matches!(self.peers[i].mode.as_str(), "local" | "ready"))
        {
            self.switch = Some(s);
            return;
        }
        if let Some(i) = s.target {
            if !self.peers[i].connected || !self.peers[i].ready {
                self.end_all();
                return;
            }
            if !s.requested {
                if !self.peers[i].send(Command::ControlExternal) {
                    self.end_all();
                    return;
                }
                self.peers[i].mode = "requesting".into();
                s.requested = true;
            }
            if self.peers[i].mode != "sending" {
                self.switch = Some(s);
                return;
            }
            let packets = std::iter::once(Packet::Absolute { x: s.x, y: s.y })
                .chain(s.held)
                .chain(s.packets);
            for packet in packets {
                if !self.peers[i].send(Command::Input(packet)) {
                    self.peers[i].send(Command::EndInput);
                    self.end_all();
                    return;
                }
            }
            self.active = Some(i);
            self.request_indication(i, s.x, s.y);
            if let Some(source) = &self.source {
                source.activated();
            }
        } else if let Some(source) = &self.source {
            self.local_notice_pending = Some(self.destination_name(seamless::LOCAL, s.x, s.y));
            source.local(Some((s.x, s.y)));
        }
    }
    fn drain_source(&mut self) {
        let events: Vec<_> = self.source.as_ref().map_or(Vec::new(), |source| {
            source.acknowledge_events();
            source.pulse();
            source.events.try_iter().take(512).collect()
        });
        for event in events {
            self.source_event(event);
        }
        self.advance_switch();
    }
    unsafe fn tick(&mut self) {
        // Refresh the safety lease before any network/status work.
        if let Some(s) = &self.source {
            s.pulse();
            s.capture_shortcuts(self.editing_shortcut());
        }
        if let Some(error) = self.source.as_ref().and_then(Source::failure) {
            self.source_error = error;
            self.source_event(seamless::Event::Stopped);
            self.status = format!(
                "Ввод приостановлен: {}. Повторный запуск…",
                self.source_error
            );
        }
        if self.config.source_enabled
            && self.running
            && !self.file_dialog_open
            && self.source.is_none()
            && !self.automated
            && Instant::now() >= self.source_retry
        {
            if input_available() {
                match Source::start(
                    self.config.layout.clone(),
                    self.ready(),
                    self.config.hotkeys,
                    self.config.navigation.clone(),
                    self.transitions_paused,
                    self.hwnd as usize,
                ) {
                    Ok(source) => {
                        self.source = Some(source);
                        self.status = "Ввод включён; порядок экранов задаёт переходы".into();
                    }
                    Err(e) => self.status = e,
                }
            }
            self.source_retry = Instant::now() + Duration::from_secs(1);
        }
        self.network_tick();
        if self.export_pending
            && self
                .reporter
                .as_ref()
                .is_some_and(|w| w.flush(Duration::ZERO))
        {
            self.export_pending = false;
            self.status = if let Some(error) = self
                .reporter
                .as_ref()
                .and_then(crate::reporting::Writer::error)
            {
                format!("Отчёт не сохранён: {error}")
            } else {
                format!("Отчёт сохранён: {}", self.report.display())
            };
        }
        if let Some(source) = &self.source {
            source.pulse();
            if self.last_pulse.elapsed() > Duration::from_millis(100) {
                for p in &self.peers {
                    if matches!(p.mode.as_str(), "sending" | "requesting") {
                        p.send(Command::ControllerPulse);
                    }
                }
                self.last_pulse = Instant::now();
            }
        }
        self.drain_source();
        for i in 0..self.peers.len() {
            let events: Vec<_> = self.peers[i]
                .session
                .as_ref()
                .map_or(Vec::new(), |s| s.events.try_iter().take(64).collect());
            for event in events {
                self.apply_event(i, event);
            }
            let data: Vec<_> = self.peers[i]
                .session
                .as_ref()
                .map_or(Vec::new(), |s| s.data.try_iter().take(32).collect());
            for d in data {
                self.data(i, d);
            }
            let p = &mut self.peers[i];
            if let Some(s) = &p.session {
                for _ in 0..8 {
                    let Some(data) = p.outgoing.pop_front() else {
                        break;
                    };
                    if let Err(data) = s.send_data(data) {
                        p.outgoing.push_front(data);
                        break;
                    }
                }
            }
        }
        self.advance_switch();
        self.flush_pause_banner();
        for _ in 0..16 {
            let event = self
                .clip_pending
                .take()
                .or_else(|| self.clipboard.events.try_recv().ok());
            let Some((i, data)) = event else {
                break;
            };
            if let Some(p) = self.peers.get_mut(i) {
                if p.connected && p.clipboard && self.clip_enabled {
                    if p.outgoing.len() >= 8 {
                        self.clip_pending = Some((i, data));
                        break;
                    }
                    p.outgoing.push_back(data);
                }
            }
        }
        if let Some(status) = self.clipboard.take_status() {
            if self.clip_enabled {
                self.clip_status = status;
            }
        }
        if self.last_paint.elapsed() > Duration::from_millis(100) {
            self.poll_discovery();
            if let Some(drag) = &self.drag {
                let x = drag.last_x;
                let map = self.map_rect();
                if drag.moved && (x < self.px(map.0 + 24) || x > self.px(map.0 + map.2 - 24)) {
                    self.mouse_move(x, 0);
                }
            }
            self.sync_view();
            self.last_paint = Instant::now();
        }
    }
    unsafe fn command(&mut self, id: usize, notification: u16) -> Result<(), String> {
        if self.file_dialog_open {
            return Ok(());
        }
        if self.modal.is_none()
            && self.editor.is_none()
            && self.settings_page
            && notification == CBN_SELCHANGE as u16
            && matches!(id, THEME_LIST | SCREEN_LIST)
        {
            return self.select_option(id);
        }
        if notification != BN_CLICKED as u16 {
            return Ok(());
        }
        if self.modal.is_some() && !matches!(id, APPROVE | REJECT) {
            return Ok(());
        }
        if self.editor.is_some()
            && !matches!(
                id,
                CONNECT
                    | RENAME
                    | CANCEL
                    | DISC_REFRESH
                    | DISC_MANUAL
                    | DISC_PREVIOUS
                    | DISC_NEXT
                    | LANGUAGE_EN
                    | LANGUAGE_RU
                    | BLOCK_LOCAL_INPUT
                    | NAV_ENABLED
                    | NAV_SAVE
                    | SHORTCUT_CLEAR
                    | SETTINGS_EXPORT
                    | SETTINGS_IMPORT
            )
            && !(DISC_CONNECT..DISC_CONNECT + 3).contains(&id)
        {
            return Ok(());
        }
        match id {
            TAB_STATUS | TAB_SETTINGS => {
                self.settings_page = id == TAB_SETTINGS;
                self.reload_settings_controls();
                InvalidateRect(self.control(TAB_STATUS), null(), 0);
                InvalidateRect(self.control(TAB_SETTINGS), null(), 0);
                self.last_view.clear();
            }
            RESTART | STOP => {
                let resume = id == RESTART || !self.running;
                self.end_all();
                self.source.take();
                self.listener.take();
                if let Some(d) = &self.discovery {
                    d.advertise(0);
                }
                for p in &mut self.peers {
                    if let Some(mut s) = p.session.take() {
                        s.shutdown();
                    }
                    p.connected = false;
                    p.ready = false;
                    p.local_ready = false;
                    p.clipboard = false;
                    p.mode = "local".into();
                    p.code = None;
                    p.pair_request = false;
                    p.pair_error = None;
                    p.outgoing.clear();
                    p.paused = !resume;
                    p.retry = Instant::now();
                }
                self.running = resume;
                self.update_clipboard();
                if resume {
                    self.start_listener()?;
                    if self.config.source_enabled {
                        self.set_source(true)?;
                    }
                }
                self.status = if resume {
                    "Восстанавливаем связь с доверенными ПК"
                } else {
                    "ScreenLink остановлен"
                }
                .into();
            }
            PREVIOUS => self.peer_scroll = self.peer_scroll.saturating_sub(self.peer_rows()),
            NEXT => {
                if self.peer_scroll + self.peer_rows() < self.visible_count() {
                    self.peer_scroll += self.peer_rows();
                }
            }
            id if (ROW_ACTION..ROW_ACTION + 1000).contains(&id) => {
                let Some(i) = self
                    .pressed_peer
                    .take()
                    .filter(|(button, _)| *button == id)
                    .map(|(_, i)| i)
                    .or_else(|| self.visible_peer(id - ROW_ACTION))
                else {
                    return Ok(());
                };
                if i < self.peers.len() {
                    if self.peers[i].session.is_some() {
                        self.peers[i].paused = true;
                        self.stop_peer(i);
                    } else {
                        self.connect_peer(i, true)?;
                        self.start_listener()?;
                    }
                }
            }
            id if (ROW_FORGET..ROW_FORGET + 1000).contains(&id) => {
                let Some(i) = self
                    .pressed_peer
                    .take()
                    .filter(|(button, _)| *button == id)
                    .map(|(_, i)| i)
                    .or_else(|| self.visible_peer(id - ROW_FORGET))
                else {
                    return Ok(());
                };
                if i < self.peers.len() {
                    self.forget(i)?;
                }
            }
            ADD => {
                self.editor = Some(Editor::Discover);
                self.discovery_page = 0;
                self.discovery_rows = self.discovery_snapshot.devices.clone();
                if let Some(d) = &self.discovery {
                    d.refresh();
                }
                self.editor_error.clear();
                self.sync_view();
                SetFocus(self.control(DISC_REFRESH));
            }
            DISC_MANUAL => {
                self.editor = Some(Editor::Add);
                self.editor_error.clear();
                self.text(ADDRESS, "");
                self.text(PORT, &crate::lan::DEFAULT_PORT.to_string());
                self.sync_view();
                SetFocus(self.control(ADDRESS));
            }
            DISC_REFRESH => {
                self.discovery_page = 0;
                self.discovery_rows = self.discovery_snapshot.devices.clone();
                self.editor_error.clear();
                if let Some(d) = &self.discovery {
                    d.refresh();
                }
                self.last_view.clear();
            }
            DISC_PREVIOUS => {
                self.discovery_page = self.discovery_page.saturating_sub(3);
                self.last_view.clear();
            }
            DISC_NEXT => {
                if self.discovery_page + 3 < self.discovery_rows.len() {
                    self.discovery_page += 3;
                    self.last_view.clear();
                }
            }
            id if (DISC_CONNECT..DISC_CONNECT + 3).contains(&id) => {
                self.select_discovered(id - DISC_CONNECT)?;
                self.begin(Role::Connect)?;
            }
            EDIT_NAME => {
                if let Some(key) = &self.selected_screen {
                    let Some(screen) = self.config.layout.screens.iter().find(|s| s.key() == *key)
                    else {
                        return Ok(());
                    };
                    self.set_shortcut(
                        SCREEN_SHORTCUT,
                        self.config.navigation.screens.get(key).copied(),
                    );
                    self.text(SCREEN_NAME, self.screen_name(screen));
                    self.initial_screen_name = self.value(SCREEN_NAME);
                    self.text(SCREEN_POSITION, &self.config.screen_number(key).to_string());
                    self.editor = Some(Editor::Rename);
                    self.editor_error.clear();
                    self.sync_view();
                    SetFocus(self.control(SCREEN_NAME));
                    SendMessageW(self.control(SCREEN_NAME), EM_SETSEL, 0, -1);
                }
            }
            CANCEL => {
                self.editor = None;
                self.editor_error.clear();
            }
            NETWORK_TAB | INPUT_TAB | NOTIFY_TAB | NAVIGATION | APPEARANCE => {
                self.section = id;
                self.settings_page = true;
                self.last_view.clear();
                self.reload_settings_controls();
            }
            NAV_ENABLED | MODE_OFF | MODE_DIRECT => {
                let mut nav = self.config.navigation.clone();
                nav.enabled = id != MODE_OFF;
                if nav.enabled {
                    nav.per_screen = id == MODE_DIRECT;
                }
                nav.validate(self.config.hotkeys)?;
                self.config.navigation = nav;
                self.update_source();
                self.settings();
                self.reload_settings_controls();
            }
            CLICK_ALWAYS | CLICK_PER_SCREEN | CLICK_NEVER => {
                self.config.navigation.card_double_click = match id {
                    CLICK_ALWAYS => CardDoubleClick::Always,
                    CLICK_PER_SCREEN => CardDoubleClick::PerScreenOnly,
                    _ => CardDoubleClick::Never,
                };
                self.settings();
                for button in [CLICK_ALWAYS, CLICK_PER_SCREEN, CLICK_NEVER] {
                    InvalidateRect(self.control(button), null(), 0);
                }
            }
            CARD_EDIT => {
                self.config.navigation.edit_on_card = !self.config.navigation.edit_on_card;
                self.settings();
                self.reload_settings_controls();
            }
            DIRECT_CLEAR => self.set_shortcut(DIRECT_KEY, None),
            NAV_SAVE => {
                let mut nav = self.config.navigation.clone();
                if nav.per_screen {
                    let key = self.picker_key.clone().ok_or("Выберите экран на схеме")?;
                    let binding = self.shortcut(DIRECT_KEY);
                    if binding.key == 0 {
                        nav.screens.remove(&key);
                    } else {
                        nav.screens.insert(key, binding);
                    }
                } else {
                    nav.previous = self.shortcut(NAV_PREVIOUS);
                    nav.next = self.shortcut(NAV_NEXT);
                }
                nav.validate(self.config.hotkeys)?;
                self.config.navigation = nav;
                self.settings();
                self.update_source();
                self.layout_revision += 1;
                self.status = "Сочетания переходов сохранены".into();
            }
            NOTICE_OFF | NOTICE_KVM | NOTICE_SYSTEM | NOTICE_SOUND | PAUSE_BANNER => {
                if id == PAUSE_BANNER {
                    self.config.pause_banner = !self.config.pause_banner;
                    self.pending_pause_banner = None;
                } else if id == NOTICE_SOUND {
                    self.config.transition_sound = !self.config.transition_sound;
                } else {
                    self.config.transition_indicators = id != NOTICE_OFF;
                    self.config.system_notice = id == NOTICE_SYSTEM;
                }
                self.indicator.take();
                self.settings();
                self.reload_settings_controls();
            }
            id if (THEME_FIRST..THEME_FIRST + crate::theme::THEMES.len()).contains(&id) => {
                self.apply_palette(id - THEME_FIRST);
            }
            SHORTCUT_CLEAR => self.set_shortcut(SCREEN_SHORTCUT, None),
            CLOSE_TRAY if self.settings_page && self.section == NETWORK_TAB => {
                self.config.close_to_tray = !self.config.close_to_tray;
                self.settings();
                self.refresh_startup();
                InvalidateRect(self.control(CLOSE_TRAY), null(), 0);
            }
            STARTUP_ADMIN
                if self.settings_page && self.section == NETWORK_TAB && !self.automated =>
            {
                if let Some(active) = self.admin_startup.filter(|_| !self.changing_startup) {
                    self.changing_startup = true;
                    self.refresh_startup();
                    let window = self.hwnd as usize;
                    std::thread::spawn(move || {
                        let result =
                            crate::machine_startup::change(!active.selected(), window as HWND);
                        PostMessageW(window as HWND, STARTUP_CHANGED, result as usize, 0);
                    });
                }
            }
            STARTUP_ADD | STARTUP_REMOVE | STARTUP_TRAY | STARTUP_WINDOW
                if self.settings_page && self.section == NETWORK_TAB && !self.automated =>
            {
                let Some(state) = self.startup else {
                    return Ok(());
                };
                if self
                    .admin_startup
                    .is_some_and(crate::machine_startup::AdminLogin::selected)
                    || self.changing_startup
                {
                    return Ok(());
                }
                match id {
                    STARTUP_ADD if state.manage_in_windows() => {
                        let (major, build) = self
                            .platform_info
                            .as_ref()
                            .map_or((10, 0), |p| (p.major, p.build));
                        crate::startup::open_windows_settings(self.hwnd, major, build)?;
                    }
                    STARTUP_ADD => crate::startup::set(true, self.config.startup_in_tray)?,
                    STARTUP_REMOVE => {
                        crate::startup::set(false, false)?;
                        if let Some(tray) = state.tray() {
                            self.config.startup_in_tray = tray;
                            self.settings();
                        }
                    }
                    _ => {
                        let tray = id == STARTUP_TRAY;
                        if state.tray().is_some() {
                            crate::startup::set(true, tray)?;
                        }
                        self.config.startup_in_tray = tray;
                        self.settings();
                    }
                }
                self.refresh_startup();
            }
            TRANSFER => {
                self.editor = Some(Editor::Transfer);
                self.editor_error.clear();
            }
            SETTINGS_EXPORT | SETTINGS_IMPORT => {
                if !self.automated {
                    PostMessageW(self.hwnd, FILE_DIALOG_MESSAGE, id, 0);
                }
            }
            CROSS_SHIFT | CROSS_CTRL | CROSS_ALT => {
                self.crossing_draft ^= match id {
                    CROSS_SHIFT => 1,
                    CROSS_CTRL => 2,
                    _ => 4,
                };
                for id in [CROSS_SHIFT, CROSS_CTRL, CROSS_ALT] {
                    InvalidateRect(self.control(id), null(), 0);
                }
                self.last_view.clear();
            }
            SCROLL_LEFT => self.scroll_layout(-CARD_STEP as f64),
            SCROLL_RIGHT => self.scroll_layout(CARD_STEP as f64),
            EXPORT_REPORT => self.save_report(),
            CONNECT => self.begin(Role::Connect)?,
            LISTEN => self.begin(Role::Listen)?,
            APPROVE => {
                if let Some(i) = self.modal {
                    let p = &mut self.peers[i];
                    if p.pair_error.is_none() && p.code.is_some() && !p.approved {
                        p.approved = p.send(Command::Approve);
                        p.remember = p.approved;
                        if !p.approved {
                            p.pair_error = Some("Связь прервалась. Подключитесь заново.".into());
                            p.code = None;
                        }
                    }
                }
            }
            REJECT => {
                if let Some(i) = self.modal {
                    let declined = self.peers[i].pair_error.is_none();
                    self.peers[i].paused = declined;
                    self.peers[i].pair_request = false;
                    self.peers[i].pair_error = None;
                    self.peers[i].code = None;
                    if declined {
                        self.peers[i].send(Command::Reject);
                    }
                    self.stop_peer(i);
                }
            }
            RECEIVE => {
                if !self.config.source_enabled {
                    for p in &self.peers {
                        if p.connected {
                            p.send(Command::AllowInput(true));
                        }
                    }
                    self.status = "Приём управления разрешён для подключённых ПК".into();
                }
            }
            LOCAL_INPUT => {
                self.editor = Some(Editor::LocalInput);
                self.editor_error.clear();
                self.sync_view();
                SetFocus(self.control(BLOCK_LOCAL_INPUT));
            }
            BLOCK_LOCAL_INPUT => {
                self.config.block_local_input = !self.config.block_local_input;
                self.settings();
            }
            LANGUAGE_EN | LANGUAGE_RU => {
                self.config.language = if id == LANGUAGE_EN {
                    Language::English
                } else {
                    Language::Russian
                };
                self.refresh_language();
                for id in [LANGUAGE_EN, LANGUAGE_RU] {
                    InvalidateRect(self.control(id), null(), 0);
                }
                self.settings();
            }
            SOURCE => self.set_source(!self.config.source_enabled)?,
            CLIPBOARD => {
                self.clip_enabled = !self.clip_enabled;
                self.config.clipboard_enabled = self.clip_enabled;
                self.settings();
                self.clipboard
                    .command(clipboard::Command::Enable(self.clip_enabled));
                self.clip_pending = None;
                for p in &mut self.peers {
                    p.outgoing.retain(|d| !(91..=94).contains(&d.kind));
                    if p.connected {
                        p.outgoing.push_back(Data {
                            kind: clipboard::CONSENT,
                            bytes: vec![u8::from(self.clip_enabled)],
                        });
                    }
                }
                self.update_clipboard();
                self.clip_status = if self.clip_enabled {
                    "Включён: скопируйте текст, изображение или файлы"
                } else {
                    "Выключен"
                }
                .into();
            }
            APPLY => {
                let hotkey = SendMessageW(self.control(RETURN), HKM_GETHOTKEY, 0, 0) as u16;
                let keys = Hotkeys {
                    crossing: self.crossing_draft,
                    return_key: hotkey as u8,
                    return_modifiers: ((hotkey >> 8) as u8) & 7,
                };
                keys.validate()?;
                let mut nav = self.config.navigation.clone();
                let pause = self.shortcut(PAUSE_SWITCH);
                nav.pause = (pause.key != 0).then_some(pause);
                nav = nav.with_default_pause(keys);
                nav.validate(keys)?;
                self.set_shortcut(PAUSE_SWITCH, nav.pause);
                self.config.navigation = nav;
                self.config.hotkeys = keys;
                self.settings();
                self.update_source();
                self.status = "Сочетания клавиш сохранены".into();
            }
            RENAME => {
                let key = self
                    .selected_screen
                    .clone()
                    .ok_or("Выберите экран на схеме")?;
                let number = self
                    .value(SCREEN_POSITION)
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Номер: целое число больше нуля")?;
                let name = self.value(SCREEN_NAME);
                let name_changed = name != self.initial_screen_name;
                if name_changed && (name.chars().count() > 48 || name.chars().any(char::is_control))
                {
                    return Err("Имя: до 48 символов без переводов строки".into());
                }
                if self.config.navigation.card_editor_enabled() {
                    let mut navigation = self.config.navigation.clone();
                    let shortcut = self.shortcut(SCREEN_SHORTCUT);
                    if shortcut.key == 0 {
                        navigation.screens.remove(&key);
                    } else {
                        navigation.screens.insert(key.clone(), shortcut);
                    }
                    navigation.validate(self.config.hotkeys)?;
                    self.config.navigation = navigation;
                }
                if name_changed {
                    if name.is_empty() {
                        self.config.screen_names.remove(&key);
                    } else {
                        self.config.screen_names.insert(key.clone(), name);
                    }
                }
                self.layout_revision += 1;
                self.config.set_screen_number(&key, number)?;
                self.settings();
                self.update_source();
                self.fit();
                self.status = "Имя и номер экрана сохранены".into();
                self.editor = None;
                self.editor_error.clear();
            }
            _ => (),
        }
        self.controls_state();
        Ok(())
    }
    fn fit(&mut self) {
        self.config.ensure_screen_numbers();
        self.layout_revision += 1;
        self.layout_scroll = self.layout_scroll.clamp(0., self.max_layout_scroll());
    }
    fn scroll_layout(&mut self, delta: f64) {
        self.layout_scroll = (self.layout_scroll + delta).clamp(0., self.max_layout_scroll());
    }
    unsafe fn mouse_down(&mut self, x: i32, y: i32) {
        if self.settings_page
            || self.modal.is_some()
            || self.editor.is_some()
            || self.active.is_some()
            || self.switch.is_some()
        {
            return;
        }
        let (lx, ly) = (x as f64 / self.scale, y as f64 / self.scale);
        let map = self.map_rect();
        if lx < map.0 as f64
            || lx >= (map.0 + map.2) as f64
            || ly < map.1 as f64
            || ly >= (map.1 + map.3) as f64
        {
            return;
        }
        for i in 0..self.config.layout.screens.len() {
            let (cx, cy, cw, ch) = self.card_rect(i);
            if lx >= cx as f64 && lx < (cx + cw) as f64 && ly >= cy as f64 && ly < (cy + ch) as f64
            {
                let key = self.config.layout.screens[i].key();
                self.selected_screen = Some(key.clone());
                self.drag = Some(ScreenDrag {
                    key,
                    from: i,
                    target: i,
                    start_x: x,
                    last_x: x,
                    moved: false,
                });
                SetCapture(self.hwnd);
                self.layout_revision += 1;
                self.sync_view();
                break;
            }
        }
    }
    unsafe fn mouse_move(&mut self, x: i32, _y: i32) {
        if self.drag.is_none() {
            return;
        }
        let map = self.map_rect();
        let lx = x as f64 / self.scale;
        if lx < (map.0 + 24) as f64 {
            self.scroll_layout(-16.);
        }
        if lx > (map.0 + map.2 - 24) as f64 {
            self.scroll_layout(16.);
        }
        let target = (((lx - self.row_origin()) / CARD_STEP as f64)
            .floor()
            .max(0.) as usize)
            .min(self.config.layout.screens.len().saturating_sub(1));
        let threshold = self.px(5);
        if let Some(drag) = &mut self.drag {
            drag.last_x = x;
            drag.moved |= (x - drag.start_x).abs() >= threshold;
            if drag.moved {
                drag.target = target;
            }
        }
        self.layout_revision += 1;
        self.sync_view();
    }
    unsafe fn mouse_up(&mut self) {
        if let Some(drag) = self.drag.take() {
            if drag.moved && drag.from != drag.target {
                self.config.layout.reorder(&drag.key, drag.target);
                self.settings();
                self.update_source();
            }
            ReleaseCapture();
            self.layout_revision += 1;
            self.sync_view();
        }
    }
    unsafe fn cancel_drag(&mut self) {
        if self.drag.take().is_some() {
            ReleaseCapture();
            self.layout_revision += 1;
            self.sync_view();
        }
    }
    unsafe fn paint(&mut self, dc: HDC) {
        self.paint_appearance(dc);
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(l as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    // A common file dialog runs a nested Windows message loop. Do not keep a
    // mutable Ui reference across it; timers may continue servicing connections.
    if msg == FILE_DIALOG_MESSAGE {
        preferences::file_command(ptr, w);
        return 0;
    }
    if msg == crate::tray::CALLBACK && ((l as u32) >> 16) == 1 {
        use windows_sys::Win32::UI::Shell::{NIN_BALLOONUSERCLICK, NIN_SELECT};
        match (l as u32) & 0xffff {
            WM_LBUTTONUP | NIN_SELECT | crate::tray::KEY_SELECT | NIN_BALLOONUSERCLICK => {
                crate::tray::restore(hwnd)
            }
            WM_CONTEXTMENU => {
                let mut point = POINT {
                    x: w as i16 as i32,
                    y: (w >> 16) as i16 as i32,
                };
                if point.x == -1 && point.y == -1 {
                    GetCursorPos(&mut point);
                }
                crate::tray::menu(
                    hwnd,
                    point,
                    (*ptr).config.language,
                    (*ptr).running,
                    (*ptr).modal.is_none() && (*ptr).editor.is_none() && !(*ptr).file_dialog_open,
                    STOP,
                );
            }
            _ => {}
        }
        return 0;
    }
    let ui = &mut *ptr;
    match msg {
        m if m != 0 && m == ui.tray.taskbar_created => {
            if !ui.tray.register() {
                if crate::machine_startup::profile().is_some() {
                    SetTimer(hwnd, crate::tray::RETRY_TIMER, 1500, None);
                } else if IsWindowVisible(hwnd) == 0 {
                    ShowWindow(hwnd, SW_SHOWNA);
                }
            }
            0
        }
        WM_TIMER if w == crate::tray::RETRY_TIMER => {
            if ui.tray.registered || ui.tray.register() {
                KillTimer(hwnd, crate::tray::RETRY_TIMER);
            }
            0
        }
        WM_SYSCOMMAND
            if w & 0xfff0 == SC_MINIMIZE as usize && (ui.tray.registered || ui.tray.register()) =>
        {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        STARTUP_CHANGED if ui.changing_startup => {
            ui.changing_startup = false;
            // Clearing the privilege checkbox keeps startup in the tray. The
            // separate Remove button can then turn ordinary startup off.
            let regular = if matches!(w, 0 | 3010)
                && crate::machine_startup::state() == Some(crate::machine_startup::AdminLogin::Off)
            {
                crate::startup::set(true, true)
            } else {
                Ok(())
            };
            ui.refresh_startup();
            ui.status = match (w, regular) {
                (_, Err(error)) => error,
                (0 | 3010, Ok(())) => "Настройка автозапуска сохранена.".into(),
                (1223 | 1602, _) => "Изменение автозапуска отменено.".into(),
                (code, _) => format!(
                    "Автозапуск: {}",
                    std::io::Error::from_raw_os_error(code as i32)
                ),
            };
            ui.last_view.clear();
            0
        }
        WM_ACTIVATEAPP if w != 0 && ui.settings_page && ui.section == NETWORK_TAB => {
            ui.refresh_startup();
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
            let dc = w as HDC;
            SetTextColor(dc, ui.colors.text);
            SetBkColor(dc, ui.colors.field);
            SetBkMode(dc, OPAQUE as i32);
            SetDCBrushColor(dc, ui.colors.field);
            GetStockObject(DC_BRUSH) as isize
        }
        WM_DRAWITEM => {
            ui.owner_button(&*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_COMMAND => {
            if let Err(e) = ui.command(w & 0xffff, (w >> 16) as u16) {
                if ui.editor.is_some() {
                    ui.editor_error = e.clone();
                }
                ui.status = e;
            }
            ui.sync_view();
            0
        }
        crate::wake::INPUT_MESSAGE => {
            ui.drain_source();
            0
        }
        WM_TIMER => {
            ui.tick();
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            ui.paint_buffered(dc, ps.rcPaint);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            ui.mouse_down(l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32);
            0
        }
        WM_MOUSEMOVE => {
            ui.mouse_move(l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32);
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            ui.cancel_drag();
            0
        }
        WM_LBUTTONUP => {
            ui.mouse_up();
            0
        }
        WM_LBUTTONDBLCLK => {
            ui.mouse_down(l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32);
            if ui.drag.is_some() && ui.config.navigation.opens_card_on_double_click() {
                ui.cancel_drag();
                let _ = ui.command(EDIT_NAME, 0);
            }
            ui.sync_view();
            0
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let mut pt = POINT {
                x: l as u16 as i16 as i32,
                y: (l >> 16) as u16 as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let map = ui.map_rect();
            if !ui.settings_page
                && ui.modal.is_none()
                && ui.editor.is_none()
                && (ui.px(map.0)..ui.px(map.0 + map.2)).contains(&pt.x)
                && (ui.px(map.1)..ui.px(map.1 + map.3)).contains(&pt.y)
            {
                let delta = (w >> 16) as u16 as i16 as f64 / 120.;
                ui.scroll_layout(
                    delta * CARD_STEP as f64 * if msg == WM_MOUSEWHEEL { -1. } else { 1. },
                );
                ui.sync_view();
            }
            0
        }
        WM_GETMINMAXINFO => {
            let limits = &mut *(l as *mut MINMAXINFO);
            let mut r = RECT {
                left: 0,
                top: 0,
                right: ui.px(MIN_WIDTH),
                bottom: ui.px(MIN_HEIGHT),
            };
            AdjustWindowRectEx(&mut r, WS_OVERLAPPEDWINDOW, 0, 0);
            limits.ptMinTrackSize.x = r.right - r.left;
            limits.ptMinTrackSize.y = r.bottom - r.top;
            0
        }
        WM_SIZE => {
            if w == SIZE_MINIMIZED as usize && ui.tray.registered {
                ShowWindow(hwnd, SW_HIDE);
            } else if w != SIZE_MINIMIZED as usize {
                ui.width = ((l as u16 as f64) / ui.scale).round() as i32;
                ui.height = (((l >> 16) as u16 as f64) / ui.scale).round() as i32;
                ui.layout_scroll = ui.layout_scroll.min(ui.max_layout_scroll());
                if !ui.font.is_null() {
                    ui.arrange_controls();
                    ui.sync_view();
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN if w == VK_ESCAPE as usize => {
            if ui.drag.is_some() {
                ui.cancel_drag();
            } else if ui.modal.is_some() {
                let _ = ui.command(REJECT, 0);
            } else if ui.editor.is_some() {
                let _ = ui.command(CANCEL, 0);
            }
            ui.sync_view();
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            if ui.colors != crate::theme::Palette::resolve(ui.config.theme) {
                ui.refresh_theme();
            }
            0
        }
        WM_NOTIFY => {
            let header = &*(l as *const NMHDR);
            if header.hwndFrom == ui.tooltip && header.code == TTN_GETDISPINFOW {
                let info = &mut *(l as *mut NMTTDISPINFOW);
                ui.tooltip_text(header.idFrom as HWND);
                info.lpszText = ui.tooltip_buffer.as_mut_ptr();
            }
            0
        }
        WM_DISPLAYCHANGE => {
            ui.cancel_drag();
            ui.end_all();
            if let Ok(screens) = local_screens() {
                let _ = ui.config.layout.update_owner(seamless::LOCAL, screens);
                for i in 0..ui.peers.len() {
                    if ui.peers[i].connected {
                        ui.queue_geometry(i);
                    }
                }
                ui.platform_info = platform::probe().ok();
                ui.fit();
                ui.update_source();
            }
            0
        }
        WM_CLOSE if ui.config.close_to_tray && (ui.tray.registered || ui.tray.register()) => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_CLOSE | crate::tray::EXIT => {
            ui.discovery.take();
            ui.listener.take();
            ui.end_all();
            ui.source.take();
            for i in 0..ui.peers.len() {
                if let Some(mut s) = ui.peers[i].session.take() {
                    s.shutdown();
                    for event in s.events.try_iter() {
                        ui.apply_event(i, event);
                    }
                }
            }
            if ui.automated {
                ui.save_report();
            }
            if let Some(writer) = &ui.reporter {
                writer.flush(Duration::from_secs(1));
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            ui.tray.remove();
            KillTimer(hwnd, 1);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Uses the production GUI coordinator and encrypted sessions, with simulated receivers only.
unsafe fn exercise_handoffs(ui: &mut Ui) -> Result<(), String> {
    ui.crossing_draft = 2;
    SendMessageW(ui.control(RETURN), HKM_SETHOTKEY, 122 | (3 << 8), 0);
    let pause = crate::navigation::Shortcut {
        modifiers: 3,
        key: 118,
    };
    ui.set_shortcut(PAUSE_SWITCH, Some(pause));
    ui.command(APPLY, 0)?;
    if ui.config.hotkeys.crossing != 2
        || ui.config.hotkeys.return_key != 122
        || ui.config.hotkeys.return_modifiers != 3
        || ui.config.navigation.pause != Some(pause)
    {
        return Err("Поле hotkeys не сохранило сочетание".into());
    }
    ui.crossing_draft = 1;
    ui.set_shortcut(PAUSE_SWITCH, Some(ui.config.navigation.previous));
    if ui.command(APPLY, 0).is_ok() || ui.config.navigation.pause != Some(pause) {
        return Err("Conflicting pause shortcut accepted".into());
    }
    ui.set_shortcut(PAUSE_SWITCH, None);
    SendMessageW(ui.control(RETURN), HKM_SETHOTKEY, 123 | (6 << 8), 0);
    ui.command(APPLY, 0)?;
    ui.command(NOTIFY_TAB, 0)?;
    if ui.config.pause_banner {
        return Err("Pause banner must default to off".into());
    }
    ui.source_event(seamless::Event::TransitionsPaused(true));
    ui.source_event(seamless::Event::TransitionsPaused(false));
    if ui.pause_banner_requests != 0 {
        return Err("Pause banner displayed before opt-in".into());
    }
    ui.command(PAUSE_BANNER, 0)?;
    for paused in [true, true, false] {
        ui.source_event(seamless::Event::TransitionsPaused(paused));
    }
    if ui.pause_banner_requests != 2 {
        return Err("Local pause/resume banner mismatch".into());
    }
    ui.command(TAB_STATUS, 0)?;
    let mut receivers = Vec::new();
    ui.peers.clear();
    for _ in 0..2 {
        let receiver = Session::loopback(Role::Listen, 0);
        let event = receiver
            .events
            .recv_timeout(Duration::from_secs(3))
            .map_err(|e| e.to_string())?;
        let Event::Listening { address } = event else {
            return Err("Нет тестового listener".into());
        };
        let port = address
            .parse::<SocketAddrV4>()
            .map_err(|e| e.to_string())?
            .port();
        let mut p = Peer::new(String::new());
        p.session = Some(Session::loopback(Role::Connect, port));
        ui.peers.push(p);
        receivers.push(receiver);
    }
    ui.selected = 0;
    let started = Instant::now();
    let mut codes = [None, None];
    let mut confirmed = [false; 2];
    let mut injected = [0; 2];
    let mut released = [0; 2];
    let mut arrivals = [0; 2];
    let mut pause_banners = Vec::new();
    let mut stage = 0;
    let shift = Packet::Key {
        vk: 0xa0,
        scan: 42,
        extended: false,
        down: true,
    };
    while started.elapsed() < Duration::from_secs(15) {
        for i in 0..2 {
            for event in receivers[i].events.try_iter() {
                match event {
                    Event::Pairing { code, .. } => codes[i] = Some(code),
                    Event::InputArrival {
                        receiving: true, ..
                    } => arrivals[i] += 1,
                    Event::PauseBanner { paused } => pause_banners.push((i, paused)),
                    Event::Connected => {
                        receivers[i].send(Command::AllowInput(true));
                        // One legacy peer and one peer advertising support for pause banners.
                        let screen = ui
                            .config
                            .layout
                            .screens
                            .first()
                            .ok_or("Missing test screen")?
                            .clone();
                        let bytes = if i == 0 {
                            serde_json::to_vec(&screen)
                        } else {
                            serde_json::to_vec(&AdvertisedScreen {
                                screen,
                                pause_banner: true,
                            })
                        }
                        .map_err(|e| e.to_string())?;
                        receivers[i]
                            .send_data(Data { kind: 1, bytes })
                            .map_err(|_| "Test screen queue full")?;
                    }
                    Event::InputStats {
                        injected: n,
                        released: r,
                        pending_release,
                        ..
                    } => {
                        if pending_release != 0 {
                            return Err("Залипшие клавиши в проверке".into());
                        }
                        injected[i] = n;
                        released[i] = r;
                    }
                    Event::Finished { reason, .. } => return Err(reason),
                    _ => (),
                }
            }
            for _ in receivers[i].data.try_iter() {}
            if !confirmed[i] {
                if let (Some(a), Some(b)) = (&ui.peers[i].code, &codes[i]) {
                    if a != b {
                        return Err("Разные TLS-коды".into());
                    }
                    ui.peers[i].send(Command::Approve);
                    receivers[i].send(Command::Approve);
                    confirmed[i] = true;
                }
            }
            ui.peers[i].send(Command::ControllerPulse);
            receivers[i].send(Command::ControllerPulse);
        }
        ui.tick();
        match stage {
            0 if ui
                .peers
                .iter()
                .all(|p| p.ready && p.connected && !p.monitors.is_empty()) =>
            {
                if ui.peers[0].supports_pause_banner || !ui.peers[1].supports_pause_banner {
                    return Err("Invalid defaults or pause banner capability".into());
                }
                for i in 0..2 {
                    let owner = format!("test-pc-{}", i + 1);
                    ui.peers[i].owner = owner.clone();
                    ui.peers[i].address = owner.clone();
                    let physical = Rect {
                        x: 0.0,
                        y: 0.0,
                        width: if i == 0 { 1366.0 } else { 1920.0 },
                        height: if i == 0 { 768.0 } else { 1080.0 },
                    };
                    ui.config.layout.update_owner(
                        &owner,
                        vec![Screen {
                            owner: owner.clone(),
                            id: "DISPLAY1".into(),
                            physical,
                            area: physical,
                            primary: true,
                        }],
                    )?;
                }
                ui.fit();
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[0].owner.clone(),
                    x: 1,
                    y: 200,
                    held: vec![shift],
                });
                stage = 1;
            }
            1 if ui.active == Some(0) && ui.arrival_confirmations == 1 && arrivals[0] == 1 => {
                ui.source_event(seamless::Event::TransitionsPaused(true));
                ui.source_event(seamless::Event::TransitionsPaused(false));
                for p in [
                    shift.up(),
                    Packet::Key {
                        vk: 65,
                        scan: 30,
                        extended: false,
                        down: true,
                    },
                    Packet::Key {
                        vk: 65,
                        scan: 30,
                        extended: false,
                        down: false,
                    },
                    Packet::Wheel {
                        delta: 120,
                        horizontal: false,
                    },
                    Packet::Absolute { x: 1000, y: 300 },
                ] {
                    ui.source_event(seamless::Event::Input(p));
                }
                stage = 2;
            }
            2 if injected[0] >= 7 => {
                ui.source_event(seamless::Event::Input(shift));
                stage = 20;
            }
            20 if injected[0] >= 8 => {
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[1].owner.clone(),
                    x: 1,
                    y: 300,
                    held: vec![shift],
                });
                ui.source_event(seamless::Event::Input(shift.up()));
                ui.source_event(seamless::Event::TransitionsPaused(true));
                stage = 3;
            }
            3 if ui.active == Some(1)
                && released[0] >= 1
                && ui.arrival_confirmations == 2
                && arrivals[1] == 1
                && pause_banners == [(1, true)] =>
            {
                ui.source_event(seamless::Event::TransitionsPaused(false));
                for p in [
                    Packet::Key {
                        vk: 66,
                        scan: 48,
                        extended: false,
                        down: true,
                    },
                    Packet::Key {
                        vk: 66,
                        scan: 48,
                        extended: false,
                        down: false,
                    },
                    Packet::Wheel {
                        delta: -120,
                        horizontal: false,
                    },
                ] {
                    ui.source_event(seamless::Event::Input(p));
                }
                stage = 4;
            }
            4 if injected[1] >= 6 && pause_banners == [(1, true), (1, false)] => {
                if ui.pause_banner_requests != 2 {
                    return Err("Remote banner also appeared locally".into());
                }
                ui.command(PAUSE_BANNER, 0)?;
                ui.source_event(seamless::Event::Switch {
                    owner: seamless::LOCAL.into(),
                    x: 100,
                    y: 100,
                    held: Vec::new(),
                });
                stage = 5;
            }
            5 if ui.active.is_none() && ui.switch.is_none() => {
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[0].owner.clone(),
                    x: 20,
                    y: 20,
                    held: Vec::new(),
                });
                stage = 6;
            }
            6 if ui.active == Some(0) && ui.arrival_confirmations == 3 && arrivals[0] == 2 => {
                ui.source_event(seamless::Event::Input(Packet::Key {
                    vk: 67,
                    scan: 46,
                    extended: false,
                    down: true,
                }));
                stage = 7;
            }
            7 if injected[0] >= 10 => {
                ui.source_event(seamless::Event::Stopped);
                stage = 8;
            }
            8 if released[0] >= 2 && ui.peers.iter().all(|p| p.connected && p.mode == "local") => {
                // Same-peer monitor transitions still require a fresh injection acknowledgement.
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[1].owner.clone(),
                    x: 30,
                    y: 40,
                    held: Vec::new(),
                });
                stage = 9;
            }
            9 if ui.active == Some(1) && ui.arrival_confirmations == 4 && arrivals[1] == 2 => {
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[1].owner.clone(),
                    x: 200,
                    y: 50,
                    held: Vec::new(),
                });
                if ui.arrival_confirmations != 4 {
                    return Err("Плашка до подтверждения перехода".into());
                }
                stage = 10;
            }
            10 if ui.arrival_confirmations == 5 && arrivals[1] == 3 => {
                ui.command(NOTICE_OFF, 0)?;
                ui.source_event(seamless::Event::Switch {
                    owner: ui.peers[0].owner.clone(),
                    x: 20,
                    y: 40,
                    held: Vec::new(),
                });
                stage = 11;
            }
            11 if ui.active == Some(0)
                && injected[0] >= 11
                && ui.arrival_confirmations == 6
                && arrivals[0] == 3 =>
            {
                ui.end_all();
                stage = 12;
            }
            12 if ui.peers.iter().all(|p| p.mode == "local") => {
                if ui.toast_requests != 0 || ui.arrival_confirmations != 6 || arrivals != [3, 3] {
                    return Err("Выключенная индикация вызвала эффект".into());
                }
                ui.command(NOTICE_KVM, 0)?;
                // Reverse the actual encrypted session: this GUI must now receive
                // the injection acknowledgement and request the destination toast.
                ui.config.source_enabled = false;
                receivers[1].send(Command::AllowInput(false));
                ui.peers[1].send(Command::AllowInput(true));
                stage = 13;
            }
            13 if ui.peers[1].mode == "ready" && !ui.peers[1].ready => {
                receivers[1].send(Command::ControlExternal);
                stage = 14;
            }
            14 if ui.peers[1].mode == "receiving" => {
                receivers[1].send(Command::Input(Packet::Absolute { x: 40, y: 60 }));
                receivers[1].send(Command::IndicateArrival(100));
                stage = 15;
            }
            15 if ui.toast_requests == 1 => {
                ui.command(BLOCK_LOCAL_INPUT, 0)?;
                receivers[1].send(Command::Input(Packet::Absolute { x: 50, y: 70 }));
                receivers[1].send(Command::IndicateArrival(101));
                stage = 17;
            }
            17 if ui.toast_requests == 2 && ui.peers[1].mode == "receiving" => {
                if !ui.config.block_local_input {
                    return Err("Блокировка местного ввода не включилась".into());
                }
                ui.command(BLOCK_LOCAL_INPUT, 0)?;
                receivers[1].send(Command::Input(Packet::Absolute { x: 60, y: 80 }));
                receivers[1].send(Command::IndicateArrival(102));
                stage = 18;
            }
            18 if ui.toast_requests == 3 && ui.peers[1].mode == "receiving" => {
                if ui.config.block_local_input {
                    return Err("Блокировка местного ввода не отключилась".into());
                }
                receivers[1].send(Command::PauseBanner(true));
                stage = 19;
            }
            19 if ui.pause_banner_requests == 3 => {
                receivers[1].send(Command::EndInput);
                stage = 16;
            }
            16 if ui.peers[1].mode == "ready" => {
                ui.indication_verified = true;
                ui.handoffs_verified = true;
                ui.status="Проверены переходы между двумя получателями, плашка при обратном подключении, Shift и аварийный возврат (имитация ввода)".into();
                ui.controls_state();
                return Ok(());
            }
            _ => (),
        }
        let sending = ui.peers.iter().filter(|p| p.mode == "sending").count();
        if sending > 1 {
            return Err("Два одновременных получателя ввода".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(format!(
        "Проверка переходов: timeout, этап {stage}, ввод {injected:?}, отпущено {released:?}"
    ))
}
unsafe fn save_bitmap(
    dc: HDC,
    bitmap: HBITMAP,
    width: i32,
    height: i32,
    path: &std::path::Path,
) -> Result<(), String> {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = 40;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    if GetDIBits(
        dc,
        bitmap,
        0,
        height as u32,
        pixels.as_mut_ptr().cast(),
        &mut info,
        DIB_RGB_COLORS,
    ) == 0
    {
        return Err("Снимок окна не создан".into());
    }
    let mut bytes = Vec::with_capacity(pixels.len() + 54);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&54u32.to_le_bytes());
    bytes.extend_from_slice(std::slice::from_raw_parts(
        (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
        40,
    ));
    bytes.extend_from_slice(&pixels);
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
pub fn run(
    automated: bool,
    render_only: bool,
    start_in_tray: bool,
    report: PathBuf,
    snapshot: Option<PathBuf>,
) -> i32 {
    unsafe {
        SetProcessDPIAware();
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        InitCommonControlsEx(&init);
        let config_path = Config::path();
        let (mut config, status) = if automated {
            (Config::default(), String::new())
        } else {
            match Config::load(&config_path) {
                Ok(c) => (c, String::new()),
                Err(e) => (Config::default(), e),
            }
        };
        if let Ok(screens) = local_screens() {
            if let Err(e) = config.layout.update_owner(seamless::LOCAL, screens) {
                let _ = e;
                return 3;
            }
        }
        let mut peers: Vec<_> = config.addresses.iter().cloned().map(Peer::new).collect();
        if peers.is_empty() {
            peers.push(Peer::new(String::new()));
        }
        let dc = GetDC(null_mut());
        let scale = (GetDeviceCaps(dc, LOGPIXELSX as i32) as f64 / 96.).max(1.);
        ReleaseDC(null_mut(), dc);
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
        let snapshot = if automated {
            Some(snapshot.unwrap_or_else(|| report.with_extension("bmp")))
        } else {
            snapshot
        };
        let clip_enabled = config.clipboard_enabled;
        let exe_hash = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| crate::security::fingerprint(&b))
            .unwrap_or_default();
        let mut ui = Box::new(Ui {
            hwnd: null_mut(),
            scale,
            width: WIDTH,
            height: HEIGHT,
            editor: None,
            editor_error: String::new(),
            discovery: None,
            discovery_snapshot: discovery::Snapshot::default(),
            discovery_rows: Vec::new(),
            discovery_page: 0,
            discovery_verified: false,
            local_addresses: platform::lan_addresses()
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("   ·   "),
            crossing_draft: config.hotkeys.crossing,
            transitions_paused: false,
            file_dialog_open: false,
            shortcuts_transfer_verified: false,
            font: null_mut(),
            controls: Vec::new(),
            button_captions: Default::default(),
            colors: crate::theme::Palette::resolve(config.theme),
            tooltip: null_mut(),
            tooltip_buffer: Vec::new(),
            pressed_peer: None,
            config,
            config_path,
            report,
            peers,
            selected: 0,
            source: None,
            active: None,
            switch: None,
            indication_gate: Default::default(),
            indicator: None,
            local_notice_pending: None,
            pending_pause_banner: None,
            arrival_confirmations: 0,
            toast_requests: 0,
            pause_banner_requests: 0,
            indication_verified: false,
            preferences_verified: false,
            localization_verified: false,
            clipboard: clipboard::Service::start(),
            clip_enabled,
            clip_pending: None,
            clip_status: "Буфер выключен. Включите его на обоих компьютерах для обмена.".into(),
            status,
            layout_scroll: 0.,
            drag: None,
            selected_screen: None,
            initial_screen_name: String::new(),
            export_pending: false,
            snapshot,
            automated,
            painted: false,
            handoffs_verified: false,
            exe_hash,
            last_pulse: Instant::now(),
            last_paint: Instant::now(),
            last_view: String::new(),
            layout_revision: 0,
            paint_requests: 0,
            control_moves: 0,
            button_paints: std::cell::Cell::new(0),
            button_layout_verified: false,
            surface: None,
            trust: None,
            listener: None,
            listener_error: String::new(),
            listener_retry: Instant::now(),
            port_owners: Vec::new(),
            running: true,
            settings_page: false,
            section: NETWORK_TAB,
            startup: None,
            admin_startup: None,
            changing_startup: false,
            tray: Default::default(),
            picker_rows: Vec::new(),
            picker_key: None,
            theme_list_language: None,
            section_geometry: None,
            picker_revision: None,
            peer_scroll: 0,
            modal: None,
            return_focus: null_mut(),
            local_name: platform::probe().map_or("Windows".into(), |p| p.name.into()),
            font_title: null_mut(),
            font_small: null_mut(),
            font_code: null_mut(),
            font_settings: null_mut(),
            manual_report_verified: false,
            idle_verified: false,
            responsive_verified: false,
            pairing_ui_verified: false,
            render_only,
            reporter: None,
            source_retry: Instant::now(),
            source_error: String::new(),
            source_stops: 0,
            platform_info: platform::probe().ok(),
        });
        let store = if automated {
            trust::Store::temporary()
        } else {
            trust::Store::load(&Config::directory().join("identity.dpapi"))
        };
        match store {
            Ok(store) => {
                for d in &store.devices {
                    let i = ui
                        .peers
                        .iter()
                        .position(|p| p.address == d.address)
                        .unwrap_or_else(|| {
                            ui.peers.push(Peer::new(d.address.clone()));
                            ui.peers.len() - 1
                        });
                    let p = &mut ui.peers[i];
                    p.pin = Some(d.fingerprint.clone());
                    p.dial = d.dial;
                    p.port = d.port;
                    p.name = d.name.clone();
                }
                ui.trust = Some(store);
            }
            Err(e) => {
                ui.status = e;
                ui.running = false;
            }
        }
        let instance = GetModuleHandleW(null());
        let class = wide("KvmDesktopWindow");
        let mut wc: WNDCLASSW = zeroed();
        wc.style = CS_DBLCLKS;
        wc.hIcon = platform::app_icon();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        if RegisterClassW(&wc) == 0 {
            return 3;
        }
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: ui.px(WIDTH),
            bottom: ui.px(HEIGHT),
        };
        AdjustWindowRectEx(&mut rect, style, 0, 0);
        let window_width = (rect.right - rect.left).min(work.right - work.left);
        let window_height = (rect.bottom - rect.top).min(work.bottom - work.top);
        let hwnd = CreateWindowExW(
            if automated {
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
            } else {
                0
            },
            class.as_ptr(),
            wide(&ui.config.language.text("ScreenLink — экраны, ввод и буфер")).as_ptr(),
            style,
            if automated {
                -32000
            } else {
                work.left + (work.right - work.left - window_width) / 2
            },
            if automated {
                -32000
            } else {
                work.top + (work.bottom - work.top - window_height) / 2
            },
            window_width,
            window_height,
            null_mut(),
            null_mut(),
            instance,
            (&mut *ui as *mut Ui).cast(),
        );
        if hwnd.is_null() {
            return 3;
        }
        ui.hwnd = hwnd;
        let mono_font = |pixel_height: i32, weight| {
            CreateFontW(
                -pixel_height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                FIXED_PITCH as u32,
                wide("Consolas").as_ptr(),
            )
        };
        ui.font = mono_font(ui.px(14), 400);
        ui.font_title = mono_font(ui.px(18), 700);
        ui.font_small = mono_font(ui.px(12), 400);
        ui.font_code = mono_font(ui.px(22), 700);
        ui.font_settings = mono_font(ui.px(13), 400);
        if ui.create_controls(instance).is_err() {
            DestroyWindow(hwnd);
            return 3;
        }
        ui.set_shortcut(PAUSE_SWITCH, ui.config.navigation.pause);
        SendMessageW(
            ui.control(RETURN),
            HKM_SETHOTKEY,
            ui.config.hotkeys.return_key as usize
                | ((ui.config.hotkeys.return_modifiers as usize) << 8),
            0,
        );
        ui.clipboard
            .command(clipboard::Command::Enable(clip_enabled));
        if clip_enabled {
            ui.clip_status = "Буфер включён: новое копирование передаётся подключённым ПК".into();
        }
        ui.text(ADDRESS, &ui.peers[0].address);
        ui.text(LISTEN_PORT, &ui.config.port.to_string());
        ui.arrange_controls();
        ui.controls_state();
        ui.fit();
        ui.sync_view();
        if automated {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
            if let Err(error) = if render_only {
                ui.exercise_appearance()
            } else {
                exercise_handoffs(&mut ui)
            } {
                ui.status = error;
                ui.save_report();
                DestroyWindow(hwnd);
                DeleteObject(ui.font);
                DeleteObject(ui.font_title);
                DeleteObject(ui.font_small);
                DeleteObject(ui.font_settings);
                DeleteObject(ui.font_code);
                return 4;
            }
            ui.sync_view();
            if let Some(path) = ui.snapshot.clone() {
                if let Err(e) = ui.snapshot_to(&path) {
                    ui.status = e;
                    ui.save_report();
                    DestroyWindow(hwnd);
                    return 4;
                }
            }
            ui.save_report();
            DestroyWindow(hwnd);
            DeleteObject(ui.font);
            DeleteObject(ui.font_title);
            DeleteObject(ui.font_small);
            DeleteObject(ui.font_settings);
            DeleteObject(ui.font_code);
            return 0;
        }
        if let Err(e) = ui.start_listener() {
            ui.status = e;
        }
        if ui.running && ui.config.source_enabled {
            if let Err(e) = ui.set_source(true) {
                ui.status = e;
            }
        }
        ui.sync_view();
        if !automated {
            ui.tray.attach(hwnd);
        }
        let waiting_for_explorer =
            !ui.tray.registered && crate::machine_startup::profile().is_some();
        if waiting_for_explorer {
            SetTimer(hwnd, crate::tray::RETRY_TIMER, 1500, None);
        }
        if !start_in_tray || (!ui.tray.registered && !waiting_for_explorer) {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
        }
        SetTimer(hwnd, 1, 10, None);
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            // Escape must reach the app even when a native Edit has keyboard focus.
            if message.message == WM_KEYDOWN
                && message.wParam == VK_ESCAPE as usize
                && (ui.drag.is_some() || ui.editor.is_some() || ui.modal.is_some())
            {
                SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                continue;
            }
            if message.message == WM_KEYDOWN
                && message.wParam == VK_RETURN as usize
                && ui.modal.is_none()
                && !ui.editing_shortcut()
            {
                let id = match ui.editor {
                    Some(Editor::LocalInput | Editor::Transfer) => Some(CANCEL),
                    Some(Editor::Add) => Some(CONNECT),
                    Some(Editor::Discover) => None,
                    Some(Editor::Rename) => Some(RENAME),
                    None => None,
                };
                if let Some(id) = id {
                    SendMessageW(hwnd, WM_COMMAND, id, 0);
                    continue;
                }
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        DeleteObject(ui.font);
        DeleteObject(ui.font_title);
        DeleteObject(ui.font_small);
        DeleteObject(ui.font_settings);
        DeleteObject(ui.font_code);
        0
    }
}
