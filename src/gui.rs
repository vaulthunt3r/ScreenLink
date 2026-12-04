use crate::{diagnostics::Report, platform::wide};
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const BG: u32 = 0x19110c;
const PANEL: u32 = 0x2c2018;
const TEXT: u32 = 0xf5ede5;
const MUTED: u32 = 0xb9a492;
const ACCENT: u32 = 0xe6bf48;
const GREEN: u32 = 0xa4cf4e;
const RED: u32 = 0x9696ff;
const WIDTH: i32 = 820;
const HEIGHT: i32 = 570;

struct Ui {
    receiver: Option<Receiver<Report>>,
    report: Option<Report>,
    path: PathBuf,
    screenshot: Option<PathBuf>,
    automated: bool,
    scale: f64,
    painted: bool,
    saving_error: Option<String>,
    button: HWND,
    close_button: HWND,
    font: HFONT,
}

impl Ui {
    fn px(&self, n: i32) -> i32 {
        (f64::from(n) * self.scale).round() as i32
    }
    fn start(&mut self) {
        if self.receiver.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.report = None;
        self.saving_error = None;
        unsafe {
            EnableWindow(self.button, 0);
        }
        std::thread::spawn(move || {
            let _ = sender.send(Report::collect());
        });
    }
}

// GDI drawing helper: coordinates and font parameters are explicit at each call site.
#[allow(clippy::too_many_arguments)]
unsafe fn text(
    dc: HDC,
    ui: &Ui,
    value: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    font_size: i32,
    color: u32,
    bold: bool,
) {
    let font = CreateFontW(
        -ui.px(font_size),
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
        right: ui.px(x + width),
        bottom: ui.px(y + height),
    };
    let value = wide(value);
    DrawTextW(
        dc,
        value.as_ptr(),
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
    let mut client = zeroed();
    GetClientRect(hwnd, &mut client);
    fill(dc, client, BG);
    text(dc, ui, "ScreenLink", 28, 24, 220, 42, 28, TEXT, true);
    text(
        dc,
        ui,
        "Проверка совместимости",
        28,
        72,
        700,
        30,
        22,
        TEXT,
        true,
    );
    text(
        dc,
        ui,
        "Нативное окно · мониторы · защищённое соединение",
        28,
        109,
        750,
        24,
        14,
        MUTED,
        false,
    );
    let status = match &ui.report {
        Some(r) if r.passed && ui.saving_error.is_none() => ("ПРОВЕРКИ ПРОЙДЕНЫ", GREEN),
        Some(_) => ("ЕСТЬ ОШИБКИ", RED),
        None => ("ИДЁТ ПРОВЕРКА", ACCENT),
    };
    text(dc, ui, status.0, 510, 35, 280, 30, 13, status.1, true);
    fill(
        dc,
        RECT {
            left: ui.px(28),
            top: ui.px(152),
            right: ui.px(792),
            bottom: ui.px(398),
        },
        PANEL,
    );
    let rows = if let Some(r) = &ui.report {
        let platform = r.platform.as_ref();
        vec![
            (
                "Окно Win32",
                if r.gui_window_created && r.gui_painted {
                    "Создание и отрисовка выполнены".into()
                } else {
                    "Проверка отрисовки".into()
                },
            ),
            (
                "Система и экраны",
                platform
                    .map(|p| {
                        format!(
                            "{} ({}) · {} экран(а) · {} DPI",
                            p.name,
                            p.build,
                            p.monitors.len(),
                            p.system_dpi
                        )
                    })
                    .unwrap_or_else(|| "Ошибка Win32 API".into()),
            ),
            (
                "Сертификаты",
                if r.tls.is_some() {
                    "Сертификаты клиента и сервера проверены".into()
                } else {
                    "Проверка не завершена".into()
                },
            ),
            (
                "TLS 1.3",
                if r.tls.is_some() {
                    "Взаимная аутентификация и обмен данными".into()
                } else {
                    "Соединение не прошло проверку".into()
                },
            ),
            (
                "Недоверенные устройства",
                if r.tls.is_some() {
                    "Неизвестные клиент и сервер отклонены".into()
                } else {
                    "Проверка не завершена".into()
                },
            ),
        ]
    } else {
        vec![
            ("Окно Win32", "Окно создано".into()),
            ("Система и экраны", "Получение геометрии мониторов…".into()),
            ("Сертификаты", "Генерация ключей в памяти…".into()),
            ("TLS 1.3", "Проверка соединения на этом компьютере…".into()),
            (
                "Недоверенные устройства",
                "Проверка отказа в доступе…".into(),
            ),
        ]
    };
    for (index, (label, value)) in rows.iter().enumerate() {
        let y = 172 + index as i32 * 44;
        text(dc, ui, label, 48, y, 235, 28, 14, MUTED, false);
        text(dc, ui, value, 287, y, 480, 34, 14, TEXT, false);
    }
    let note = ui.saving_error.as_deref().map(str::to_owned).or_else(|| ui.report.as_ref().and_then(|r| r.errors.first().cloned()))
        .unwrap_or_else(|| "Этот стенд проверяет основу приложения на данном ПК. Проверка связи между компьютерами — отдельный этап.".into());
    text(
        dc,
        ui,
        &note,
        28,
        417,
        760,
        45,
        13,
        if status.1 == RED { RED } else { MUTED },
        false,
    );
    let path_text = if ui.report.is_some() {
        format!("Отчёт: {}", ui.path.display())
    } else {
        "Результат сохранится автоматически.".into()
    };
    text(dc, ui, &path_text, 28, 484, 520, 62, 12, MUTED, false);
    ui.painted = true;
}

// Render into a native DIB using the same renderer as WM_PAINT.
unsafe fn snapshot(hwnd: HWND, ui: &mut Ui) -> Result<(), String> {
    let width = ui.px(WIDTH);
    let height = ui.px(HEIGHT);
    let window_dc = GetDC(hwnd);
    if window_dc.is_null() {
        return Err("Snapshot GetDC failed".into());
    }
    let dc = CreateCompatibleDC(window_dc);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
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
        return Err("Snapshot GDI surface creation failed".into());
    }
    let old = SelectObject(dc, bitmap);
    paint(hwnd, dc, ui);
    // Render the real child controls into the same surface, without desktop capture.
    for (button, x) in [(ui.button, 570), (ui.close_button, 708)] {
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, ui.px(x), ui.px(490), null_mut());
        SendMessageW(
            button,
            WM_PRINT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        RestoreDC(dc, saved);
    }
    GdiFlush();
    let result = if let Some(path) = &ui.screenshot {
        let pixels = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
        let mut bytes = Vec::with_capacity(54 + pixels.len());
        bytes.extend_from_slice(b"BM");
        bytes.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&54u32.to_le_bytes());
        bytes.extend_from_slice(std::slice::from_raw_parts(
            &info.bmiHeader as *const _ as *const u8,
            40,
        ));
        bytes.extend_from_slice(pixels);
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    } else {
        Ok(())
    };
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    result
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    match message {
        WM_PAINT => {
            let ui = &mut *ptr;
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, dc, ui);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            let ui = &mut *ptr;
            if let Some(report) = ui.receiver.as_ref().and_then(|rx| rx.try_recv().ok()) {
                ui.receiver = None;
                ui.report = Some(report);
                if let Err(error) = snapshot(hwnd, ui) {
                    ui.report.as_mut().unwrap().errors.push(error);
                }
                let report = ui.report.as_mut().unwrap();
                report.gui_window_created = true;
                report.gui_painted = ui.painted;
                if let Err(error) = report.save(&ui.path) {
                    ui.saving_error = Some(error);
                }
                EnableWindow(ui.button, 1);
                // Capture the final state including the final verdict.
                if let Err(error) = snapshot(hwnd, ui) {
                    ui.saving_error = Some(error);
                }
                InvalidateRect(hwnd, null(), 0);
                if ui.automated {
                    let code = if ui.report.as_ref().unwrap().passed && ui.saving_error.is_none() {
                        0
                    } else {
                        1
                    };
                    PostQuitMessage(code);
                }
            }
            0
        }
        WM_COMMAND if wparam & 0xffff == 1001 => {
            (&mut *ptr).start();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_COMMAND if wparam & 0xffff == 1002 => {
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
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
    unsafe {
        // System-DPI awareness is available on Win7; newer per-monitor APIs are not imported.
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
            receiver: None,
            report: None,
            path,
            screenshot,
            automated,
            scale,
            painted: false,
            saving_error: None,
            button: null_mut(),
            close_button: null_mut(),
            font: null_mut(),
        });
        let instance = GetModuleHandleW(null());
        let class = wide("KvmCompatibilityWindow");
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
            0,
            class.as_ptr(),
            wide("ScreenLink — Проверка совместимости").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            null_mut(),
            null_mut(),
            instance,
            &mut *ui as *mut Ui as *mut _,
        );
        if hwnd.is_null() {
            return 3;
        }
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
        for (id, label, x, width) in [(1001, "Повторить", 570, 126), (1002, "Закрыть", 708, 84)]
        {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                ui.px(x),
                ui.px(490),
                ui.px(width),
                ui.px(36),
                hwnd,
                id as HMENU,
                instance,
                null_mut(),
            );
            if button.is_null() {
                DestroyWindow(hwnd);
                DeleteObject(ui.font);
                return 3;
            }
            SendMessageW(button, WM_SETFONT, ui.font as usize, 1);
            if id == 1001 {
                ui.button = button;
            } else {
                ui.close_button = button;
            }
        }
        if !automated {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
        }
        ui.start();
        if SetTimer(hwnd, 1, 100, None) == 0 {
            DestroyWindow(hwnd);
            return 3;
        }
        let mut message: MSG = zeroed();
        let exit_code = loop {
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
        exit_code
    }
}
