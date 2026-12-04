//! Native Win32 LAN UI. Network state and trust gate live in lan.rs.
use crate::{
    lan::{Command, Event, Role, Session, DEFAULT_PORT},
    platform::{self, wide},
};
use serde::Serialize;
use std::{
    mem::{size_of, zeroed},
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::EM_SETLIMITTEXT, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 920;
const HEIGHT: i32 = 660;
const BG: u32 = 0x19110c;
const PANEL: u32 = 0x2c2018;
const TEXT: u32 = 0xf5ede5;
const MUTED: u32 = 0xb9a492;
const ACCENT: u32 = 0xe6bf48;
const GREEN: u32 = 0xa4cf4e;
const RED: u32 = 0x9696ff;
const LOCAL: usize = 2001;
const PORT: usize = 2002;
const REMOTE: usize = 2003;
const LISTEN: usize = 2004;
const CONNECT: usize = 2005;
const STOP: usize = 2006;
const APPROVE: usize = 2007;
const REJECT: usize = 2008;
const PING: usize = 2009;
const REFRESH: usize = 2010;
const CLOSE: usize = 2011;
const PEER1: usize = 2012;
const PEER2: usize = 2013;
const RECEIVE_INPUT: usize = 2014;
const CONTROL_INPUT: usize = 2015;
const END_INPUT: usize = 2016;

fn now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[derive(Serialize)]
struct RecordedEvent {
    unix_time_ms: u128,
    event: Event,
}

#[derive(Serialize)]
struct LanReport {
    schema: u32,
    application_version: &'static str,
    build_target: &'static str,
    executable_sha256: Option<String>,
    created_unix_ms: u128,
    scope: &'static str,
    automated_loopback_test: bool,
    platform: Option<platform::PlatformReport>,
    platform_error: Option<String>,
    available_lan_ipv4: Vec<String>,
    interface_error: Option<String>,
    gui_window_created: bool,
    gui_painted: bool,
    role: String,
    configured_address: String,
    local_approved: bool,
    peer_approved: bool,
    connected_once: bool,
    probes_sent: u64,
    echoes_received: u64,
    peer_probes_received: u64,
    last_round_trip_ms: Option<u128>,
    input_mode: String,
    input_local_ready: bool,
    input_peer_ready: bool,
    input_sent: u64,
    input_received: u64,
    input_injected: u64,
    input_released: u64,
    input_pending_release: u64,
    input_simulated: bool,
    outcome: String,
    events: Vec<RecordedEvent>,
}
impl LanReport {
    fn new(automated: bool) -> Self {
        let platform = platform::probe();
        Self {
            schema: 3,
            application_version: env!("CARGO_PKG_VERSION"),
            build_target: "x86_64-win7-windows-msvc",
            executable_sha256: std::env::current_exe()
                .ok()
                .and_then(|p| std::fs::read(p).ok())
                .map(|bytes| crate::security::fingerprint(&bytes)),
            created_unix_ms: now(),
            scope: "TLS 1.3; two simultaneous peers; explicitly permitted keyboard/mouse transfer; input contents are never logged",
            automated_loopback_test: automated,
            platform_error: platform.as_ref().err().cloned(),
            platform: platform.ok(),
            available_lan_ipv4: Vec::new(),
            interface_error: None,
            gui_window_created: false,
            gui_painted: false,
            role: String::new(),
            configured_address: String::new(),
            local_approved: false,
            peer_approved: false,
            connected_once: false,
            probes_sent: 0,
            echoes_received: 0,
            peer_probes_received: 0,
            last_round_trip_ms: None,
            input_mode: "local".into(), input_local_ready: false, input_peer_ready: false,
            input_sent: 0, input_received: 0, input_injected: 0, input_released: 0,
            input_pending_release: 0, input_simulated: automated,
            outcome: "idle".into(),
            events: Vec::new(),
        }
    }
}

struct Control {
    id: usize,
    window: HWND,
    x: i32,
    y: i32,
}
struct TestDriver {
    peer: Session,
    first_peer: Option<Session>,
    input_stage: u8,
    peer_injected: u64,
    peer_released: u64,
    code: Option<String>,
    port: Option<u16>,
    client_started: bool,
    approved: bool,
    pinged: bool,
    peer_echo: bool,
    finished: bool,
    started: Instant,
}
struct Ui {
    scale: f64,
    controls: Vec<Control>,
    font: HFONT,
    slot: PeerSlot,
    other: PeerSlot,
    selected: usize,
    base_path: PathBuf,
    snapshot: Option<PathBuf>,
    test: Option<TestDriver>,
}
struct PeerSlot {
    session: Option<Session>,
    status: String,
    detail: String,
    code: Option<String>,
    peer_address: String,
    connected: bool,
    failed: bool,
    report: LanReport,
    path: PathBuf,
    session_number: u32,
    save_error: Option<String>,
    remote_text: String,
    port_text: String,
}
impl PeerSlot {
    fn new(automated: bool, path: PathBuf) -> Self {
        Self { session: None, status: "Готов к подключению".into(),
            detail: "Соедините компьютеры и сравните код. Затем отдельно разрешите приём ввода на управляемом ПК.".into(),
            code: None, peer_address: String::new(), connected: false, failed: false,
            report: LanReport::new(automated), path, session_number: 0, save_error: None,
            remote_text: String::new(), port_text: DEFAULT_PORT.to_string() }
    }
}
impl std::ops::Deref for Ui {
    type Target = PeerSlot;
    fn deref(&self) -> &PeerSlot {
        &self.slot
    }
}
impl std::ops::DerefMut for Ui {
    fn deref_mut(&mut self) -> &mut PeerSlot {
        &mut self.slot
    }
}
impl Ui {
    fn swap_slots(&mut self) {
        std::mem::swap(&mut self.slot, &mut self.other);
        self.selected ^= 1;
    }
    unsafe fn select_peer(&mut self, selected: usize) {
        if self.selected == selected {
            return;
        }
        self.remote_text = self.value(REMOTE);
        self.port_text = self.value(PORT);
        self.swap_slots();
        SetWindowTextW(self.control(REMOTE), wide(&self.remote_text).as_ptr());
        SetWindowTextW(self.control(PORT), wide(&self.port_text).as_ptr());
    }
    fn px(&self, n: i32) -> i32 {
        (f64::from(n) * self.scale).round() as i32
    }
    fn control(&self, id: usize) -> HWND {
        self.controls
            .iter()
            .find(|c| c.id == id)
            .map_or(null_mut(), |c| c.window)
    }
    unsafe fn value(&self, id: usize) -> String {
        let mut value = [0u16; 256];
        if id == LOCAL {
            let index = SendMessageW(self.control(id), CB_GETCURSEL, 0, 0);
            if index < 0 {
                return String::new();
            }
            let len = SendMessageW(self.control(id), CB_GETLBTEXTLEN, index as usize, 0);
            if !(0..256).contains(&len) {
                return String::new();
            }
            SendMessageW(
                self.control(id),
                CB_GETLBTEXT,
                index as usize,
                value.as_mut_ptr() as isize,
            );
            return String::from_utf16_lossy(&value[..len as usize]);
        }
        let len = GetWindowTextW(self.control(id), value.as_mut_ptr(), value.len() as i32);
        String::from_utf16_lossy(&value[..len.max(0) as usize])
            .trim()
            .to_owned()
    }
    unsafe fn enabled(&self, id: usize, enabled: bool) {
        EnableWindow(self.control(id), i32::from(enabled));
    }
    unsafe fn controls_state(&self) {
        for (index, id) in [(0, PEER1), (1, PEER2)] {
            let slot = if self.selected == index {
                &self.slot
            } else {
                &self.other
            };
            let address = if slot.report.configured_address.is_empty() {
                "не подключён"
            } else {
                &slot.report.configured_address
            };
            let label = format!(
                "{} ПК {} · {}{}",
                if self.selected == index { "●" } else { "○" },
                index + 1,
                address,
                if slot.connected { " ✓" } else { "" }
            );
            SetWindowTextW(self.control(id), wide(&label).as_ptr());
        }
        let idle = self.session.is_none();
        for id in [LOCAL, PORT, REMOTE, LISTEN, CONNECT, REFRESH] {
            self.enabled(id, idle);
        }
        self.enabled(STOP, !idle);
        self.enabled(
            APPROVE,
            !idle && self.code.is_some() && !self.report.local_approved,
        );
        self.enabled(REJECT, !idle && self.code.is_some() && !self.connected);
        self.enabled(
            PING,
            self.connected && self.report.probes_sent == self.report.echoes_received,
        );
        for id in [APPROVE, REJECT] {
            ShowWindow(
                self.control(id),
                if self.connected { SW_HIDE } else { SW_SHOW },
            );
        }
        for id in [RECEIVE_INPUT, CONTROL_INPUT, END_INPUT] {
            ShowWindow(
                self.control(id),
                if self.connected { SW_SHOW } else { SW_HIDE },
            );
        }
        let idle_input = matches!(self.report.input_mode.as_str(), "local" | "ready");
        let other_idle = matches!(self.other.report.input_mode.as_str(), "local" | "ready");
        self.enabled(RECEIVE_INPUT, self.connected && idle_input && other_idle);
        self.enabled(
            CONTROL_INPUT,
            self.connected
                && self.report.input_mode == "local"
                && self.report.input_peer_ready
                && other_idle,
        );
        self.enabled(END_INPUT, self.connected && !idle_input);
        SetWindowTextW(
            self.control(RECEIVE_INPUT),
            wide(if self.report.input_local_ready {
                "Отменить приём"
            } else {
                "Разрешить приём"
            })
            .as_ptr(),
        );
    }
    fn save(&mut self) {
        let result = serde_json::to_vec_pretty(&self.report)
            .map_err(|e| e.to_string())
            .and_then(|bytes| std::fs::write(&self.path, bytes).map_err(|e| e.to_string()));
        self.save_error = result.err();
    }
    unsafe fn refresh(&mut self) {
        let combo = self.control(LOCAL);
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        match platform::lan_addresses() {
            Ok(addresses) => {
                self.report.available_lan_ipv4 =
                    addresses.iter().map(ToString::to_string).collect();
                self.report.interface_error = None;
                self.other.report.available_lan_ipv4 = self.report.available_lan_ipv4.clone();
                self.other.report.interface_error = None;
                if addresses.is_empty() {
                    self.detail = "Нет активного частного IPv4. Подключитесь к локальной сети и обновите список.".into();
                }
                for address in addresses {
                    SendMessageW(
                        combo,
                        CB_ADDSTRING,
                        0,
                        wide(&address.to_string()).as_ptr() as isize,
                    );
                }
                SendMessageW(combo, CB_SETCURSEL, 0, 0);
            }
            Err(error) => {
                self.report.interface_error = Some(error.clone());
                self.detail = error;
                self.failed = true;
            }
        }
    }
    fn begin(&mut self, session: Session, role: Role, address: SocketAddrV4) {
        self.session_number += 1;
        if self.session_number > 1 || self.selected == 1 {
            let stem = self
                .base_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            self.path = self.base_path.with_file_name(format!(
                "{stem}{}-{}.json",
                if self.selected == 1 { "-peer2" } else { "" },
                self.session_number
            ));
        }
        let mut report = LanReport::new(self.test.is_some());
        report.available_lan_ipv4 = self.report.available_lan_ipv4.clone();
        report.interface_error = self.report.interface_error.clone();
        report.gui_window_created = self.report.gui_window_created;
        report.gui_painted = self.report.gui_painted;
        report.role = match role {
            Role::Listen => "listener",
            Role::Connect => "connector",
        }
        .into();
        report.configured_address = address.to_string();
        report.outcome = "starting".into();
        self.report = report;
        self.session = Some(session);
        self.code = None;
        self.connected = false;
        self.failed = false;
        self.peer_address.clear();
        self.status = "Устанавливаем соединение…".into();
        self.detail = "Для доверия потребуется сравнить код на обоих компьютерах.".into();
        self.save();
    }
    unsafe fn start(&mut self, role: Role) -> Result<(), String> {
        if self.session.is_some() {
            return Ok(());
        }
        let ip: Ipv4Addr = self
            .value(match role {
                Role::Listen => LOCAL,
                Role::Connect => REMOTE,
            })
            .parse()
            .map_err(|_| "Введите IPv4, например 192.168.50.17")?;
        let port: u16 = self
            .value(PORT)
            .parse()
            .map_err(|_| "Введите порт от 1 до 65535")?;
        let address = SocketAddrV4::new(ip, port);
        let session = Session::start(role, address)?;
        self.begin(session, role, address);
        Ok(())
    }
    fn apply(&mut self, event: Event) {
        match &event {
            Event::InputArrival { .. } | Event::PauseBanner { .. } | Event::PeerStopped => (),
            Event::Listening { address } => {
                self.status = "Ожидаем соседний компьютер".into();
                self.detail = format!("На втором ПК введите {address} (IP и порт — отдельно) и нажмите «Подключиться».");
                self.report.outcome = "listening".into();
            }
            Event::Handshake { peer, .. } => {
                self.peer_address = peer.clone();
                self.status = "Проверяем TLS…".into();
                self.report.outcome = "handshake".into();
            }
            Event::Pairing { code, .. } => {
                self.code = Some(code.clone());
                self.status = "Сверьте код на обоих ПК".into();
                self.detail = "Все 6 групп должны совпадать. Подтвердите на обоих ПК. При несовпадении нажмите «Отклонить». Время — 90 секунд.".into();
                self.report.outcome = "awaiting_approval".into();
            }
            Event::LocalApproved => self.report.local_approved = true,
            Event::PeerApproved => self.report.peer_approved = true,
            Event::Connected => {
                self.connected = true;
                self.report.connected_once = true;
                self.report.outcome = "connected".into();
                self.status = "Защищённое соединение".into();
                self.detail =
                    "TLS 1.3 · доверие подтверждено на обоих ПК и действует до отключения.".into();
            }
            Event::ProbeSent { count } => self.report.probes_sent = *count,
            Event::ProbeReceived { count } => self.report.peer_probes_received = *count,
            Event::Echo {
                count,
                round_trip_ms,
            } => {
                self.report.echoes_received = *count;
                self.report.last_round_trip_ms = Some(*round_trip_ms);
            }
            Event::InputState {
                mode,
                local_ready,
                peer_ready,
                reason,
            } => {
                self.report.input_mode = mode.clone();
                self.report.input_local_ready = *local_ready;
                self.report.input_peer_ready = *peer_ready;
                self.status = match mode.as_str() {
                    "ready" => "Разрешён приём ввода",
                    "sending" => "Управляем соседним компьютером",
                    "receiving" => "Этот компьютер управляется удалённо",
                    "requesting" => "Запрашиваем управление…",
                    "stopping" => "Освобождаем клавиши…",
                    _ => "Локальное управление · связь сохранена",
                }
                .into();
                if !reason.is_empty() {
                    self.detail = reason.clone();
                }
            }
            Event::InputStats {
                sent,
                received,
                injected,
                released,
                pending_release,
                simulated,
            } => {
                self.report.input_sent = *sent;
                self.report.input_received = *received;
                self.report.input_injected = *injected;
                self.report.input_released = *released;
                self.report.input_pending_release = *pending_release;
                self.report.input_simulated = *simulated;
                if *pending_release > 0 {
                    self.failed = true;
                    self.detail = "Windows заблокировала отпускание клавиш. Вернитесь на обычный рабочий стол и отпустите клавиши физически.".into();
                }
            }
            Event::Finished { reason, error } => {
                self.connected = false;
                self.code = None;
                self.failed = *error;
                self.status = if *error {
                    "Ошибка соединения"
                } else {
                    "Соединение завершено"
                }
                .into();
                self.detail = reason.clone();
                self.report.outcome = if *error { "failed" } else { "closed" }.into();
                self.session = None;
                self.report.input_mode = "local".into();
                self.report.input_local_ready = false;
                self.report.input_peer_ready = false;
            }
        }
        // Frequent aggregate updates must not evict pairing/ownership events.
        if !matches!(event, Event::InputStats { .. }) {
            if self.report.events.len() == 200 {
                self.report.events.remove(0);
            }
            self.report.events.push(RecordedEvent {
                unix_time_ms: now(),
                event,
            });
        }
        self.save();
    }
    unsafe fn command(&mut self, id: usize) -> Result<(), String> {
        match id {
            PEER1 | PEER2 => self.select_peer(usize::from(id == PEER2)),
            RECEIVE_INPUT | CONTROL_INPUT | END_INPUT if self.connected => {
                let other_idle = matches!(self.other.report.input_mode.as_str(), "local" | "ready");
                let command = match id {
                    RECEIVE_INPUT if other_idle => {
                        Command::AllowInput(!self.report.input_local_ready)
                    }
                    CONTROL_INPUT if other_idle => Command::Control,
                    END_INPUT => Command::EndInput,
                    _ => return Err("Сначала верните управление с другого компьютера".into()),
                };
                if !self.session.as_ref().is_some_and(|s| s.send(command)) {
                    return Err("Очередь управления занята".into());
                }
                if id == CONTROL_INPUT {
                    self.report.input_mode = "requesting".into();
                }
            }
            LISTEN => self.start(Role::Listen)?,
            CONNECT => self.start(Role::Connect)?,
            REFRESH if self.session.is_none() => self.refresh(),
            STOP => {
                if let Some(session) = &self.session {
                    session.stop();
                    self.status = "Отключаемся…".into();
                }
            }
            APPROVE | REJECT | PING => {
                let allowed = match id {
                    APPROVE => self.code.is_some() && !self.report.local_approved,
                    REJECT => self.code.is_some() && !self.connected,
                    _ => self.connected && self.report.probes_sent == self.report.echoes_received,
                };
                if allowed {
                    if let Some(session) = &self.session {
                        let command = match id {
                            APPROVE => Command::Approve,
                            REJECT => Command::Reject,
                            _ => Command::Ping,
                        };
                        if !session.send(command) {
                            return Err("Не удалось отправить команду соединению".into());
                        }
                        // Prevent repeated clicks until the worker acknowledges the command.
                        self.enabled(id, false);
                    }
                }
            }
            _ => (),
        }
        self.controls_state();
        Ok(())
    }
    fn close(&mut self) {
        self.close_slot();
        self.swap_slots();
        self.close_slot();
        self.swap_slots();
    }
    fn close_slot(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.shutdown();
            for event in session.events.try_iter() {
                self.apply(event);
            }
            self.report.outcome = "window_closed_by_user".into();
            self.save();
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn text(
    dc: HDC,
    ui: &Ui,
    value: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    size: i32,
    color: u32,
    bold: bool,
) {
    let font = CreateFontW(
        -ui.px(size),
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        wide("Segoe UI").as_ptr(),
    );
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    let mut rect = RECT {
        left: ui.px(x),
        top: ui.px(y),
        right: ui.px(x + w),
        bottom: ui.px(y + h),
    };
    DrawTextW(
        dc,
        wide(value).as_ptr(),
        -1,
        &mut rect,
        DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}
unsafe fn fill(dc: HDC, rect: RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, &rect, brush);
    DeleteObject(brush);
}
unsafe fn paint(hwnd: HWND, dc: HDC, ui: &mut Ui) {
    let mut rect = zeroed();
    GetClientRect(hwnd, &mut rect);
    fill(dc, rect, BG);
    text(dc, ui, "ScreenLink", 28, 20, 220, 40, 28, TEXT, true);
    text(dc, ui, "INPUT · 0.3.0", 752, 28, 140, 24, 14, ACCENT, false);
    text(
        dc,
        ui,
        "Одна мышь и клавиатура · три ПК",
        28,
        65,
        840,
        36,
        24,
        TEXT,
        true,
    );
    text(dc, ui, "", 28, 104, 864, 24, 14, MUTED, false);
    text(
        dc,
        ui,
        "Мой IP для приёма",
        28,
        140,
        250,
        22,
        13,
        MUTED,
        false,
    );
    text(dc, ui, "Порт", 300, 140, 86, 22, 13, MUTED, false);
    text(
        dc,
        ui,
        "IP соседнего компьютера",
        28,
        212,
        400,
        22,
        13,
        MUTED,
        false,
    );
    fill(
        dc,
        RECT {
            left: ui.px(28),
            top: ui.px(294),
            right: ui.px(892),
            bottom: ui.px(518),
        },
        PANEL,
    );
    let color = if ui.failed {
        RED
    } else if ui.connected {
        GREEN
    } else {
        ACCENT
    };
    text(dc, ui, &ui.status, 48, 312, 824, 30, 19, color, true);
    if !ui.connected {
        if let Some(code) = &ui.code {
            text(dc, ui, code, 48, 349, 824, 38, 26, TEXT, true);
        } else {
            text(dc, ui, &ui.detail, 48, 354, 824, 68, 15, MUTED, false);
        }
    } else {
        text(
            dc,
            ui,
            &format!("Компьютер: {}", ui.peer_address),
            48,
            354,
            824,
            32,
            22,
            TEXT,
            true,
        );
    }
    if ui.code.is_some() {
        text(dc, ui, &ui.detail, 48, 393, 824, 44, 13, MUTED, false);
        let approvals = format!(
            "Этот ПК: {}  ·  Соседний ПК: {}",
            if ui.report.local_approved {
                "подтверждено"
            } else {
                "ожидание"
            },
            if ui.report.peer_approved {
                "подтверждено"
            } else {
                "ожидание"
            }
        );
        if !ui.connected {
            text(dc, ui, &approvals, 435, 456, 430, 38, 13, MUTED, false);
        }
    }
    let rtt = ui
        .report
        .last_round_trip_ms
        .map_or_else(|| "—".into(), |n| format!("{n} мс"));
    let stats = format!(
        "Отправлено: {}  ·  Ответов: {}  ·  Входящих: {}  ·  RTT: {rtt}",
        ui.report.probes_sent, ui.report.echoes_received, ui.report.peer_probes_received
    );
    text(dc, ui, &stats, 262, 541, 630, 40, 14, TEXT, false);
    text(
        dc,
        ui,
        &format!(
            "Ввод: отправлено {} · принято {} · применено {} · отпущено {}",
            ui.report.input_sent,
            ui.report.input_received,
            ui.report.input_injected,
            ui.report.input_released
        ),
        28,
        576,
        864,
        20,
        12,
        MUTED,
        false,
    );
    let footer = match &ui.save_error {
        Some(e) => format!("Не удалось сохранить отчёт: {e}"),
        None => format!("Отчёт: {}", ui.path.display()),
    };
    text(
        dc,
        ui,
        &footer,
        28,
        597,
        738,
        46,
        12,
        if ui.save_error.is_some() { RED } else { MUTED },
        false,
    );
    ui.report.gui_painted = true;
}

unsafe fn snapshot(hwnd: HWND, ui: &mut Ui, path: &Path) -> Result<(), String> {
    let window_dc = GetDC(hwnd);
    let dc = CreateCompatibleDC(window_dc);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = ui.px(WIDTH);
    info.bmiHeader.biHeight = -ui.px(HEIGHT);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    let mut bits = null_mut();
    let bitmap = CreateDIBSection(window_dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    ReleaseDC(hwnd, window_dc);
    if dc.is_null() || bitmap.is_null() || bits.is_null() {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        return Err("Не удалось создать поверхность GDI".into());
    }
    let old = SelectObject(dc, bitmap);
    paint(hwnd, dc, ui);
    for control in &ui.controls {
        if IsWindowVisible(control.window) == 0 {
            continue;
        }
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, ui.px(control.x), ui.px(control.y), null_mut());
        SendMessageW(
            control.window,
            WM_PRINT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND | PRF_NONCLIENT | PRF_CHILDREN) as isize,
        );
        if matches!(control.id, PORT | REMOTE | LOCAL) {
            PrintWindow(control.window, dc, 0);
        }
        RestoreDC(dc, saved);
    }
    GdiFlush();
    let pixels = std::slice::from_raw_parts(
        bits.cast::<u8>(),
        (ui.px(WIDTH) * ui.px(HEIGHT) * 4) as usize,
    );
    let mut bytes = Vec::with_capacity(54 + pixels.len());
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&54u32.to_le_bytes());
    bytes.extend_from_slice(std::slice::from_raw_parts(
        (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
        40,
    ));
    bytes.extend_from_slice(pixels);
    let result = std::fs::write(path, bytes).map_err(|e| e.to_string());
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    result
}

// Self-test exercises the real session and GUI actions with a loopback-only peer.
unsafe fn drive_test(hwnd: HWND, ui: &mut Ui) -> Result<bool, String> {
    let Some(mut test) = ui.test.take() else {
        return Ok(false);
    };
    if test.started.elapsed() > Duration::from_secs(15) {
        return Err("LAN GUI self-test timed out".into());
    }
    while let Ok(event) = test.peer.events.try_recv() {
        match event {
            Event::Listening { address } => {
                test.port = Some(
                    address
                        .parse::<SocketAddrV4>()
                        .map_err(|e| e.to_string())?
                        .port(),
                )
            }
            Event::Pairing { code, .. } => test.code = Some(code),
            Event::Echo { .. } => test.peer_echo = true,
            Event::InputStats {
                injected, released, ..
            } => {
                test.peer_injected = injected;
                test.peer_released = released;
            }
            Event::Finished { .. } => test.finished = true,
            _ => (),
        }
    }
    if !test.client_started {
        if let Some(port) = test.port {
            SetWindowTextW(ui.control(REMOTE), wide("127.0.0.1").as_ptr());
            SetWindowTextW(ui.control(PORT), wide(&port.to_string()).as_ptr());
            if ui.value(REMOTE) != "127.0.0.1" || ui.value(PORT) != port.to_string() {
                return Err("Native input controls did not retain their text".into());
            }
            if !ui.report.available_lan_ipv4.is_empty()
                && !ui.report.available_lan_ipv4.contains(&ui.value(LOCAL))
            {
                return Err("Native adapter selector did not retain its selection".into());
            }
            let session = Session::loopback(Role::Connect, port);
            ui.begin(
                session,
                Role::Connect,
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            );
            ui.report.automated_loopback_test = true;
            test.client_started = true;
        }
    }
    if !test.approved {
        if let (Some(local), Some(peer)) = (&ui.code, &test.code) {
            if local != peer {
                return Err("Comparison codes differ".into());
            }
            // Capture the actual pending UI before exercising its approval handler.
            ui.controls_state();
            if let Some(path) = ui.snapshot.clone() {
                snapshot(hwnd, ui, &path.with_file_name("lan-pairing.bmp"))?;
            }
            ui.command(APPROVE)?;
            test.peer.send(Command::Approve);
            test.approved = true;
        }
    }
    if ui.connected && !test.pinged {
        ui.command(PING)?;
        test.peer.send(Command::Ping);
        test.pinged = true;
    }
    match test.input_stage {
        0 if ui.connected => {
            test.peer.send(Command::AllowInput(true));
            test.input_stage = 1;
        }
        1 if ui.report.input_peer_ready => {
            ui.command(CONTROL_INPUT)?;
            test.input_stage = 2;
        }
        2 if ui.report.input_mode == "sending" => {
            if test.first_peer.is_some() {
                ui.command(PEER1)?;
                if ui.command(CONTROL_INPUT).is_ok() {
                    return Err("UI allowed two active input targets".into());
                }
                ui.command(PEER2)?;
            }
            use crate::input::Packet;
            for packet in [
                Packet::Key {
                    vk: 0x10,
                    scan: 42,
                    extended: false,
                    down: true,
                },
                Packet::Key {
                    vk: 0x41,
                    scan: 30,
                    extended: false,
                    down: true,
                },
                Packet::Key {
                    vk: 0x41,
                    scan: 30,
                    extended: false,
                    down: false,
                },
                Packet::Button { id: 0, down: true },
                Packet::Move { dx: 10, dy: -5 },
                Packet::Wheel {
                    delta: 120,
                    horizontal: true,
                },
            ] {
                if !ui
                    .session
                    .as_ref()
                    .unwrap()
                    .send(Command::DiagnosticInput(packet))
                {
                    return Err("Input diagnostic queue full".into());
                }
            }
            if let Some(path) = ui.snapshot.clone() {
                snapshot(hwnd, ui, &path.with_file_name("input-sending.bmp"))?;
            }
            test.input_stage = 3;
        }
        3 if test.peer_injected >= 6 => {
            ui.command(END_INPUT)?;
            test.input_stage = 4;
        }
        4 if ui.report.input_mode == "local" && test.peer_released >= 2 => {
            test.input_stage = 5;
        }
        _ => (),
    }
    if test.input_stage == 5
        && ui.report.echoes_received > 0
        && ui.report.peer_probes_received > 0
        && test.peer_echo
    {
        if test.first_peer.is_none() {
            let first = std::mem::replace(&mut test.peer, Session::loopback(Role::Listen, 0));
            test.first_peer = Some(first);
            test.code = None;
            test.port = None;
            test.client_started = false;
            test.approved = false;
            test.pinged = false;
            test.peer_echo = false;
            test.input_stage = 0;
            test.peer_injected = 0;
            test.peer_released = 0;
            ui.command(PEER2)?;
            if !ui.other.connected || ui.other.report.input_mode != "local" {
                return Err("First peer was lost while selecting second peer".into());
            }
            ui.test = Some(test);
            return Ok(false);
        }
        if !ui.other.connected || ui.other.report.input_sent != 6 {
            return Err("Simultaneous first connection not preserved".into());
        }
        ui.controls_state();
        if let Some(path) = ui.snapshot.clone() {
            snapshot(hwnd, ui, &path)?;
        }
        ui.save();
        if ui.save_error.is_some() {
            return Err("Could not save LAN report".into());
        }
        test.peer.stop();
        if let Some(session) = &ui.session {
            session.stop();
        }
        return Ok(true);
    }
    if test.finished || (test.client_started && ui.session.is_none()) {
        return Err("LAN test session ended early".into());
    }
    ui.test = Some(test);
    Ok(false)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(lparam as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    match message {
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
            let dc = wparam as HDC;
            SetTextColor(dc, TEXT);
            SetBkColor(dc, PANEL);
            SetBkMode(dc, OPAQUE as i32);
            SetDCBrushColor(dc, PANEL);
            GetStockObject(DC_BRUSH) as isize
        }
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, dc, &mut *ptr);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_COMMAND if wparam & 0xffff == CLOSE => {
            (&mut *ptr).close();
            DestroyWindow(hwnd);
            0
        }
        WM_COMMAND if (wparam >> 16) == BN_CLICKED as usize => {
            let ui = &mut *ptr;
            if let Err(error) = ui.command(wparam & 0xffff) {
                ui.failed = true;
                ui.status = "Проверьте параметры".into();
                ui.detail = error;
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER => {
            let ui = &mut *ptr;
            let mut changed = false;
            for _ in 0..2 {
                let events: Vec<_> = ui
                    .session
                    .as_ref()
                    .map(|s| s.events.try_iter().take(64).collect())
                    .unwrap_or_default();
                changed |= !events.is_empty();
                for event in events {
                    ui.apply(event);
                }
                ui.swap_slots();
            }
            if changed {
                ui.controls_state();
                InvalidateRect(hwnd, null(), 0);
            }
            if ui.test.is_some() {
                match drive_test(hwnd, ui) {
                    Ok(true) => PostQuitMessage(0),
                    Err(error) => {
                        ui.report.outcome = format!("self_test_failed: {error}");
                        ui.save();
                        PostQuitMessage(1);
                    }
                    _ => (),
                }
            }
            0
        }
        WM_CLOSE => {
            (&mut *ptr).close();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

pub fn run(automated: bool, path: PathBuf, screenshot: Option<PathBuf>) -> i32 {
    let screenshot = if automated {
        Some(screenshot.unwrap_or_else(|| path.with_extension("bmp")))
    } else {
        screenshot
    };
    unsafe {
        SetProcessDPIAware();
        let dc = GetDC(null_mut());
        let dpi = if dc.is_null() {
            96
        } else {
            GetDeviceCaps(dc, LOGPIXELSX as i32)
        };
        if !dc.is_null() {
            ReleaseDC(null_mut(), dc);
        }
        let scale = (f64::from(dpi) / 96.0)
            .min(f64::from(GetSystemMetrics(SM_CXSCREEN) - 40) / f64::from(WIDTH))
            .min(f64::from(GetSystemMetrics(SM_CYSCREEN) - 80) / f64::from(HEIGHT))
            .max(0.6);
        let mut ui = Box::new(Ui {
            scale,
            controls: Vec::new(),
            font: null_mut(),
            slot: PeerSlot::new(automated, path.clone()),
            other: PeerSlot::new(
                automated,
                path.with_file_name(format!(
                    "{}-peer2.json",
                    path.file_stem().unwrap_or_default().to_string_lossy()
                )),
            ),
            selected: 0,
            base_path: path,
            snapshot: screenshot,
            test: None,
        });
        let instance = GetModuleHandleW(null());
        let class = wide("KvmLanWindow");
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        if RegisterClassW(&wc) == 0 {
            return 3;
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: ui.px(WIDTH),
            bottom: ui.px(HEIGHT),
        };
        AdjustWindowRectEx(&mut bounds, style, 0, 0);
        let hwnd = CreateWindowExW(
            if automated {
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
            } else {
                0
            },
            class.as_ptr(),
            wide("ScreenLink — LAN соединение").as_ptr(),
            style,
            if automated { -32000 } else { CW_USEDEFAULT },
            if automated { -32000 } else { CW_USEDEFAULT },
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            null_mut(),
            null_mut(),
            instance,
            (&mut *ui as *mut Ui).cast(),
        );
        if hwnd.is_null() {
            return 3;
        }
        ui.report.gui_window_created = true;
        ui.other.report.gui_window_created = true;
        ui.other.report.gui_painted = true;
        ui.font = CreateFontW(
            -ui.px(14),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Segoe UI").as_ptr(),
        );
        let definitions = [
            (
                PEER1,
                "BUTTON",
                "Компьютер 1",
                28,
                105,
                422,
                28,
                BS_PUSHBUTTON as u32,
            ),
            (
                PEER2,
                "BUTTON",
                "Компьютер 2",
                470,
                105,
                422,
                28,
                BS_PUSHBUTTON as u32,
            ),
            (
                RECEIVE_INPUT,
                "BUTTON",
                "Разрешить приём",
                48,
                452,
                220,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                CONTROL_INPUT,
                "BUTTON",
                "Управлять",
                282,
                452,
                180,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                END_INPUT,
                "BUTTON",
                "Вернуть · Ctrl+Alt+F12",
                476,
                452,
                396,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                LOCAL,
                "COMBOBOX",
                "",
                28,
                164,
                250,
                200,
                CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            ),
            (
                PORT,
                "EDIT",
                "48800",
                300,
                164,
                86,
                30,
                WS_BORDER | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
            ),
            (
                LISTEN,
                "BUTTON",
                "Ожидать подключение",
                410,
                161,
                220,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                REFRESH,
                "BUTTON",
                "Обновить IP",
                714,
                161,
                178,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                REMOTE,
                "EDIT",
                "",
                28,
                238,
                250,
                30,
                WS_BORDER | ES_AUTOHSCROLL as u32,
            ),
            (
                CONNECT,
                "BUTTON",
                "Подключиться",
                300,
                235,
                180,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                STOP,
                "BUTTON",
                "Отключить",
                714,
                235,
                178,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                APPROVE,
                "BUTTON",
                "Код совпадает",
                48,
                452,
                210,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                REJECT,
                "BUTTON",
                "Отклонить",
                270,
                452,
                142,
                36,
                BS_PUSHBUTTON as u32,
            ),
            (
                PING,
                "BUTTON",
                "Отправить тест",
                28,
                535,
                208,
                38,
                BS_PUSHBUTTON as u32,
            ),
            (
                CLOSE,
                "BUTTON",
                "Закрыть",
                790,
                597,
                102,
                36,
                BS_PUSHBUTTON as u32,
            ),
        ];
        for (id, kind, label, x, y, w, h, extra) in definitions {
            let control = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | extra,
                ui.px(x),
                ui.px(y),
                ui.px(w),
                ui.px(h),
                hwnd,
                id as HMENU,
                instance,
                null_mut(),
            );
            if control.is_null() {
                DestroyWindow(hwnd);
                DeleteObject(ui.font);
                return 3;
            }
            SendMessageW(control, WM_SETFONT, ui.font as usize, 1);
            if kind == "EDIT" {
                SendMessageW(control, EM_SETLIMITTEXT, if id == PORT { 5 } else { 15 }, 0);
            }
            ui.controls.push(Control {
                id,
                window: control,
                x,
                y,
            });
        }
        // Keep the shared port explicit for both roles.
        SetWindowTextW(ui.control(PORT), wide(&DEFAULT_PORT.to_string()).as_ptr());
        ui.refresh();
        ui.controls_state();
        if automated {
            // Native edit/combobox painting requires WS_VISIBLE. Keep the diagnostic
            // tool window off-screen, without activation or a taskbar entry.
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
            ui.test = Some(TestDriver {
                peer: Session::loopback(Role::Listen, 0),
                first_peer: None,
                input_stage: 0,
                peer_injected: 0,
                peer_released: 0,
                code: None,
                port: None,
                client_started: false,
                approved: false,
                pinged: false,
                peer_echo: false,
                finished: false,
                started: Instant::now(),
            });
        } else {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
        }
        ui.save();
        if SetTimer(hwnd, 1, 50, None) == 0 {
            DestroyWindow(hwnd);
            return 3;
        }
        let mut message: MSG = zeroed();
        let code = loop {
            let result = GetMessageW(&mut message, null_mut(), 0, 0);
            if result <= 0 {
                break if result < 0 { 3 } else { message.wParam as i32 };
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        };
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        DeleteObject(ui.font);
        UnregisterClassW(class.as_ptr(), instance);
        code
    }
}
