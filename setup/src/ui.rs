use super::{
    install::{self, Event, Job},
    msi, payload, wide, Lang, Mode,
};
use std::{
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{Controls::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const EN_LANG: usize = 51;
const FULL: usize = 52;
const PORTABLE: usize = 53;
const PATH: usize = 54;
const BROWSE: usize = 55;
const LOG: usize = 56;
const CLOSE: usize = 57;
const GO: usize = 58;
const START_LINK: usize = 59;
const DESKTOP_LINK: usize = 60;

const fn color(rgb: u32) -> u32 {
    ((rgb & 255) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 255)
}
const BG: u32 = color(0x101412);
const PANEL: u32 = color(0x181e1b);
const SELECT: u32 = color(0x163529);
const EDGE: u32 = color(0x354139);
const MUTED: u32 = color(0xa1afa6);
const TEXT: u32 = color(0xe6efe9);
const ACCENT: u32 = color(0x8bf5aa);
const RED: u32 = color(0xffaa98);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Page {
    Config,
    Working,
    Done,
    Failed,
}
struct Ui {
    window: HWND,
    scale: f64,
    lang: Lang,
    mode: Mode,
    page: Page,
    percent: u32,
    font: HFONT,
    small: HFONT,
    title: HFONT,
    bold: HFONT,
    fields: Vec<(usize, HWND)>,
    full: PathBuf,
    portable: PathBuf,
    installed: Option<msi::Existing>,
    rx: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    reboot: bool,
}

unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    SetDCBrushColor(dc, c);
    FillRect(dc, &r, GetStockObject(DC_BRUSH));
}
unsafe fn frame(dc: HDC, r: RECT, c: u32) {
    SetDCBrushColor(dc, c);
    FrameRect(dc, &r, GetStockObject(DC_BRUSH));
}
unsafe fn text(dc: HDC, r: RECT, s: &str, f: HFONT, c: u32, flags: u32) {
    let old = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, c);
    let mut rect = r;
    let t = wide(s);
    DrawTextW(
        dc,
        t.as_ptr(),
        (t.len() - 1) as i32,
        &mut rect,
        flags | DT_NOPREFIX,
    );
    SelectObject(dc, old);
}
fn inset(mut r: RECT, x: i32, y: i32) -> RECT {
    r.left += x;
    r.right -= x;
    r.top += y;
    r.bottom -= y;
    r
}
unsafe fn window_text(hwnd: HWND) -> String {
    let mut buf = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n as usize])
}
unsafe fn child(hwnd: HWND, id: usize) -> HWND {
    GetDlgItem(hwnd, id as i32)
}
impl Ui {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    unsafe fn size(&self) -> (i32, i32) {
        let mut r = zeroed();
        GetClientRect(self.window, &mut r);
        (
            (r.right as f64 / self.scale).round() as i32,
            (r.bottom as f64 / self.scale).round() as i32,
        )
    }
    unsafe fn place(&self, id: usize, x: i32, y: i32, w: i32, h: i32) {
        let r = self.rect(x, y, w, h);
        SetWindowPos(
            child(self.window, id),
            null_mut(),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    fn dest(&self) -> &Path {
        if self.mode == Mode::Full {
            &self.full
        } else {
            &self.portable
        }
    }
    unsafe fn remember_path(&mut self) {
        let s = PathBuf::from(window_text(child(self.window, PATH)).trim());
        if self.mode == Mode::Full {
            self.full = s
        } else {
            self.portable = s
        }
    }
    fn label(&self, id: usize) -> &'static str {
        let l = self.lang;
        match id {
            FULL => l.s("Full installation", "Обычная установка"),
            PORTABLE => "Portable",
            START_LINK => l.s("Start menu", "Меню «Пуск»"),
            DESKTOP_LINK => l.s("Desktop", "Рабочий стол"),
            BROWSE => l.s("Browse…", "Обзор…"),
            CLOSE if self.page == Page::Working && self.cancel.load(Ordering::Relaxed) => {
                l.s("Canceling…", "Отмена…")
            }
            CLOSE if matches!(self.page, Page::Done | Page::Failed) => l.s("Close", "Закрыть"),
            CLOSE => l.s("Cancel", "Отмена"),
            GO if self.page == Page::Done => l.s("Open ScreenLink", "Открыть ScreenLink"),
            GO if self.page == Page::Failed => l.s("Back to setup", "К настройкам"),
            GO if self.mode == Mode::Portable => l.s("Extract files", "Распаковать"),
            GO if self.installed.as_ref().is_some_and(|v| v.same) => l.s("Repair", "Восстановить"),
            GO if self.installed.is_some() => l.s("Update", "Обновить"),
            GO => l.s("Install", "Установить"),
            _ => "",
        }
    }
    unsafe fn create(&mut self) -> bool {
        let scale = self.scale;
        let make_font = |size: i32, weight: i32| {
            CreateFontW(
                -(f64::from(size) * scale).round() as i32,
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
        self.font = make_font(15, 400);
        self.small = make_font(13, 400);
        self.bold = make_font(16, 700);
        self.title = make_font(25, 700);
        for (id, class, style) in [
            (EN_LANG, "COMBOBOX", CBS_DROPDOWNLIST as u32 | WS_VSCROLL),
            (FULL, "BUTTON", BS_OWNERDRAW as u32),
            (PORTABLE, "BUTTON", BS_OWNERDRAW as u32),
            (PATH, "EDIT", WS_BORDER | ES_AUTOHSCROLL as u32),
            (BROWSE, "BUTTON", BS_OWNERDRAW as u32),
            (START_LINK, "BUTTON", BS_AUTOCHECKBOX as u32),
            (DESKTOP_LINK, "BUTTON", BS_AUTOCHECKBOX as u32),
            (
                LOG,
                "EDIT",
                WS_BORDER
                    | WS_VSCROLL
                    | ES_READONLY as u32
                    | ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32,
            ),
            (CLOSE, "BUTTON", BS_OWNERDRAW as u32),
            (GO, "BUTTON", BS_OWNERDRAW as u32),
        ] {
            let h = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | style,
                0,
                0,
                1,
                1,
                self.window,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if h.is_null() {
                return false;
            }
            self.fields.push((id, h));
            SendMessageW(h, WM_SETFONT, self.font as usize, 0);
        }
        SendMessageW(child(self.window, PATH), EM_LIMITTEXT, 259, 0);
        SendMessageW(child(self.window, LOG), EM_LIMITTEXT, 2_000_000, 0);
        for name in ["English", "Русский"] {
            SendMessageW(
                child(self.window, EN_LANG),
                CB_ADDSTRING,
                0,
                wide(name).as_ptr() as isize,
            );
        }
        SendMessageW(child(self.window, EN_LANG), CB_SETCURSEL, 0, 0);
        let shortcuts = self
            .installed
            .as_ref()
            .map(|v| v.shortcuts)
            .unwrap_or_default();
        SendMessageW(
            child(self.window, START_LINK),
            BM_SETCHECK,
            shortcuts.start as usize,
            0,
        );
        SendMessageW(
            child(self.window, DESKTOP_LINK),
            BM_SETCHECK,
            shortcuts.desktop as usize,
            0,
        );
        self.update_path();
        self.layout();
        true
    }
    unsafe fn update_path(&self) {
        SetWindowTextW(
            child(self.window, PATH),
            wide(self.dest().as_os_str()).as_ptr(),
        );
        let enabled = self.mode == Mode::Portable || self.installed.is_none();
        EnableWindow(child(self.window, PATH), enabled as i32);
        EnableWindow(child(self.window, BROWSE), enabled as i32);
    }
    unsafe fn layout(&self) {
        if self.fields.len() != 10 {
            return;
        }
        let (w, h) = self.size();
        let inner = w - 56;
        let half = (inner - 12) / 2;
        self.place(EN_LANG, w - 161, 23, 133, 120);
        self.place(FULL, 28, 130, half, 78);
        self.place(PORTABLE, 40 + half, 130, inner - half - 12, 78);
        self.place(PATH, 28, 250, inner - 116, 33);
        self.place(BROWSE, w - 134, 249, 106, 35);
        self.place(START_LINK, 28, 333, half, 29);
        self.place(DESKTOP_LINK, 40 + half, 333, inner - half - 12, 29);
        self.place(LOG, 28, 208, inner, (h - 294).max(65));
        self.place(CLOSE, 28, h - 58, 135, 34);
        self.place(GO, w - 222, h - 58, 194, 34);
        for &(id, ctrl) in &self.fields {
            let show = match id {
                CLOSE => true,
                GO => self.page != Page::Working,
                LOG => self.page != Page::Config,
                START_LINK | DESKTOP_LINK => self.page == Page::Config && self.mode == Mode::Full,
                _ => self.page == Page::Config,
            };
            if matches!(
                id,
                FULL | PORTABLE | CLOSE | GO | BROWSE | START_LINK | DESKTOP_LINK
            ) {
                SetWindowTextW(ctrl, wide(self.label(id)).as_ptr());
                InvalidateRect(ctrl, null(), 0);
            }
            ShowWindow(ctrl, if show { SW_SHOWNA } else { SW_HIDE });
        }
        EnableWindow(
            child(self.window, CLOSE),
            (!self.cancel.load(Ordering::Relaxed) || self.page != Page::Working) as i32,
        );
        SetWindowTextW(
            self.window,
            wide(self.lang.s("ScreenLink Setup", "Установка ScreenLink")).as_ptr(),
        );
        InvalidateRect(self.window, null(), 0);
    }
    unsafe fn paint(&self, dc: HDC) {
        let (w, h) = self.size();
        let l = self.lang;
        fill(dc, self.rect(0, 0, w, h), BG);
        let line = |y| fill(dc, self.rect(0, y, w, 1), EDGE);
        line(72);
        line(h - 77);
        DrawIconEx(
            dc,
            self.px(27),
            self.px(22),
            LoadIconW(GetModuleHandleW(null()), 101 as *const u16),
            self.px(30),
            self.px(30),
            0,
            null_mut(),
            DI_NORMAL,
        );
        let print = |s: &str, x, y, ww, hh, font, c| {
            text(
                dc,
                self.rect(x, y, ww, hh),
                s,
                font,
                c,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            )
        };
        for (letter, ch) in "SCREENLINK".chars().enumerate() {
            let glyph = match ch {
                'S' => [15, 16, 16, 14, 1, 1, 30],
                'C' => [15, 16, 16, 16, 16, 16, 15],
                'R' => [30, 17, 17, 30, 20, 18, 17],
                'E' => [31, 16, 16, 30, 16, 16, 31],
                'N' => [17, 25, 25, 21, 19, 19, 17],
                'L' => [16, 16, 16, 16, 16, 16, 31],
                'I' => [31, 4, 4, 4, 4, 4, 31],
                'K' => [17, 18, 20, 24, 20, 18, 17],
                _ => unreachable!(),
            };
            for (row, mask) in glyph.into_iter().enumerate() {
                for col in 0..5 {
                    if mask & (16 >> col) != 0 {
                        fill(
                            dc,
                            self.rect(71 + letter as i32 * 18 + col * 3, 19 + row as i32 * 3, 3, 3),
                            ACCENT,
                        );
                    }
                }
            }
        }
        print(
            &format!("{} / {}", l.s("SETUP", "УСТАНОВКА"), payload::VERSION),
            71,
            43,
            210,
            20,
            self.small,
            MUTED,
        );
        if self.page == Page::Config {
            print(
                l.s("Language", "Язык"),
                w - 265,
                20,
                98,
                30,
                self.small,
                MUTED,
            );
            print(
                l.s("Installation mode", "Режим установки"),
                28,
                83,
                w - 56,
                38,
                self.title,
                TEXT,
            );
            print(
                l.s("Destination folder", "Папка назначения"),
                28,
                214,
                w - 56,
                29,
                self.bold,
                TEXT,
            );
            if self.mode == Mode::Full {
                print(
                    l.s(
                        "Shortcuts for this account",
                        "Ярлыки для этой учётной записи",
                    ),
                    28,
                    297,
                    w - 56,
                    28,
                    self.bold,
                    TEXT,
                );
            } else {
                let help = l.s(
                    "Files with matching names are replaced. Other files are kept.",
                    "Одноимённые файлы будут заменены. Остальные файлы сохранятся.",
                );
                text(
                    dc,
                    self.rect(28, 300, w - 56, 48),
                    help,
                    self.small,
                    MUTED,
                    DT_WORDBREAK,
                );
            }
        } else {
            let heading = match self.page {
                Page::Done if self.mode == Mode::Portable => {
                    l.s("Portable copy ready", "Portable-копия готова")
                }
                Page::Done => l.s("ScreenLink is installed", "ScreenLink установлен"),
                Page::Failed => l.s("Setup stopped", "Установка остановлена"),
                _ if self.mode == Mode::Portable => {
                    l.s("Extracting portable files", "Распаковка portable-версии")
                }
                _ => l.s("Installing ScreenLink", "Установка ScreenLink"),
            };
            print(
                heading,
                28,
                87,
                w - 56,
                38,
                self.title,
                if self.page == Page::Failed { RED } else { TEXT },
            );
            let slots = 34;
            let bar = w - 143;
            for i in 0..slots {
                let x = i * bar / slots;
                fill(
                    dc,
                    self.rect(28 + x, 138, (i + 1) * bar / slots - x - 3, 13),
                    if i * 100 < self.percent as i32 * slots {
                        ACCENT
                    } else {
                        EDGE
                    },
                );
            }
            print(
                &format!("{:>3}%", self.percent),
                w - 89,
                127,
                64,
                34,
                self.bold,
                ACCENT,
            );
            print(
                l.s("Installation log", "Журнал установки"),
                28,
                170,
                w - 56,
                28,
                self.bold,
                TEXT,
            );
        }
    }
    unsafe fn button(&self, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as usize;
        let dc = item.hDC;
        let r = item.rcItem;
        let card = matches!(id, FULL | PORTABLE);
        let selected = (id == FULL && self.mode == Mode::Full)
            || (id == PORTABLE && self.mode == Mode::Portable);
        let disabled = item.itemState & ODS_DISABLED != 0;
        let fill_color = if disabled {
            BG
        } else if item.itemState & ODS_SELECTED != 0 {
            SELECT
        } else if id == GO {
            ACCENT
        } else if selected {
            SELECT
        } else {
            PANEL
        };
        let fg = if disabled {
            MUTED
        } else if fill_color == ACCENT {
            BG
        } else {
            TEXT
        };
        fill(dc, r, fill_color);
        frame(dc, r, if selected || id == GO { ACCENT } else { EDGE });
        if card {
            let mut boxr = inset(r, self.px(14), self.px(9));
            boxr.bottom = boxr.top + self.px(26);
            text(
                dc,
                boxr,
                &format!(
                    "{}  {}",
                    if selected { "[x]" } else { "[ ]" },
                    self.label(id)
                ),
                self.bold,
                if selected { ACCENT } else { TEXT },
                DT_SINGLELINE | DT_VCENTER,
            );
            boxr.top = boxr.bottom + self.px(2);
            boxr.bottom = r.bottom - self.px(5);
            let desc = if id == FULL {
                self.lang.s(
                    "Install, repair and uninstall in Windows.",
                    "Установка и удаление через Windows.",
                )
            } else {
                self.lang.s(
                    "Run from a folder or a USB drive.",
                    "Запуск из папки или с флешки.",
                )
            };
            text(dc, boxr, desc, self.small, MUTED, DT_WORDBREAK);
        } else {
            text(
                dc,
                r,
                &format!("[ {} ]", self.label(id)),
                self.font,
                fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        if item.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(dc, &inset(r, self.px(4), self.px(4)));
        }
    }
    unsafe fn append(&self, s: &str) {
        let edit = child(self.window, LOG);
        let end = GetWindowTextLengthW(edit);
        SendMessageW(edit, EM_SETSEL, end as usize, end as isize);
        SendMessageW(
            edit,
            EM_REPLACESEL,
            0,
            wide(format!("{s}\r\n")).as_ptr() as isize,
        );
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    }
    unsafe fn begin(&mut self) {
        self.remember_path();
        let folder = self.dest().to_owned();
        let mode = self.mode;
        self.cancel = Default::default();
        self.percent = 0;
        self.page = Page::Working;
        SetWindowTextW(child(self.window, LOG), wide("").as_ptr());
        self.layout();
        SetFocus(child(self.window, CLOSE));
        let (sender, rx) = mpsc::channel();
        self.rx = Some(rx);
        let job = Job {
            lang: self.lang,
            shortcuts: msi::Shortcuts {
                start: SendMessageW(child(self.window, START_LINK), BM_GETCHECK, 0, 0)
                    == BST_CHECKED as isize,
                desktop: SendMessageW(child(self.window, DESKTOP_LINK), BM_GETCHECK, 0, 0)
                    == BST_CHECKED as isize,
            },
            cancel: self.cancel.clone(),
            sender,
            window: self.window as usize,
        };
        if let Err(e) = std::thread::Builder::new()
            .name("setup".into())
            .spawn(move || {
                job.line(match mode {
                    Mode::Full => job.lang.s("Full installation", "Обычная установка"),
                    Mode::Portable => "Portable",
                });
                let result = install::run(&job, mode, &folder);
                job.send(Event::Finished(result));
            })
        {
            self.page = Page::Failed;
            self.append(&e.to_string());
            self.layout();
        }
    }
    unsafe fn events(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        let items: Vec<_> = rx.try_iter().collect();
        if items.is_empty() {
            return;
        }
        let mut lines = String::new();
        let mut update = false;
        for e in items {
            match e {
                Event::Line(line) => {
                    lines.push_str(&line);
                    lines.push_str("\r\n");
                }
                Event::Progress(n) => self.percent = n,
                Event::Finished(result) => {
                    update = true;
                    self.rx = None;
                    match result {
                        Ok(reboot) => {
                            self.reboot = reboot;
                            self.page = Page::Done;
                            self.percent = 100;
                            lines.push_str(if reboot {
                                self.lang.s(
                                    "Restart Windows to finish.",
                                    "Для завершения перезапустите Windows.",
                                )
                            } else {
                                self.lang.s("Completed successfully.", "Успешно завершено.")
                            });
                        }
                        Err(error) => {
                            self.page = Page::Failed;
                            lines.push_str(&error);
                        }
                    }
                }
            }
        }
        if !lines.is_empty() {
            self.append(lines.trim_end());
        }
        if update {
            self.layout();
            SetFocus(child(self.window, CLOSE));
        } else {
            let (w, _) = self.size();
            InvalidateRect(self.window, &self.rect(27, 126, w - 54, 36), 0);
        }
    }
}

unsafe extern "system" fn browse_init(hwnd: HWND, msg: u32, _: LPARAM, param: LPARAM) -> i32 {
    if msg == BFFM_INITIALIZED {
        SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, param);
    }
    0
}
unsafe fn browse(hwnd: HWND, lang: Lang, current: &Path) -> Option<PathBuf> {
    let start = wide(current.as_os_str());
    let title = wide(lang.s("Select the destination folder", "Выберите папку назначения"));
    let mut b: BROWSEINFOW = zeroed();
    b.hwndOwner = hwnd;
    b.lpszTitle = title.as_ptr();
    b.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    b.lpfn = Some(browse_init);
    b.lParam = start.as_ptr() as isize;
    let pidl = SHBrowseForFolderW(&b);
    if pidl.is_null() {
        return None;
    }
    let mut buf = [0u16; 260];
    let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr()) != 0;
    CoTaskMemFree(pidl.cast());
    ok.then(|| {
        PathBuf::from(String::from_utf16_lossy(
            &buf[..buf.iter().position(|c| *c == 0).unwrap_or(260)],
        ))
    })
}
unsafe fn close(hwnd: HWND, ptr: *mut Ui) {
    if (*ptr).page != Page::Working {
        DestroyWindow(hwnd);
        return;
    }
    if (*ptr).cancel.load(Ordering::Relaxed) {
        return;
    }
    let lang = (*ptr).lang;
    let answer = MessageBoxW(
        hwnd,
        wide(lang.s(
            "Cancel the installation and roll back this operation?",
            "Отменить установку и откатить эту операцию?",
        ))
        .as_ptr(),
        wide("ScreenLink").as_ptr(),
        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
    );
    if (*ptr).page == Page::Working && answer == IDYES {
        (*ptr).cancel.store(true, Ordering::Relaxed);
        (*ptr).layout();
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let p = (*(l as *const CREATESTRUCTW)).lpCreateParams as *mut Ui;
        (*p).window = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_CREATE => {
            if (*p).create() {
                0
            } else {
                -1
            }
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            (*p).paint(dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DRAWITEM => {
            (*p).button(&*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_CTLCOLORBTN | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = w as HDC;
            let background =
                if matches!(GetDlgCtrlID(l as HWND) as usize, START_LINK | DESKTOP_LINK) {
                    BG
                } else {
                    PANEL
                };
            SetTextColor(dc, TEXT);
            SetBkColor(dc, background);
            SetDCBrushColor(dc, background);
            GetStockObject(DC_BRUSH) as isize
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(l as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: (*p).px(590),
                y: (*p).px(486),
            };
            0
        }
        WM_SIZE => {
            if w != SIZE_MINIMIZED as usize {
                (*p).layout();
            }
            0
        }
        install::EVENT => {
            (*p).events();
            0
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            let notification = (w >> 16) as u16;
            match id {
                EN_LANG if (*p).page == Page::Config && notification == CBN_SELCHANGE as u16 => {
                    (*p).lang = if SendMessageW(child(hwnd, EN_LANG), CB_GETCURSEL, 0, 0) == 1 {
                        Lang::Ru
                    } else {
                        Lang::En
                    };
                    (*p).layout();
                }
                FULL | PORTABLE if (*p).page == Page::Config => {
                    (*p).remember_path();
                    (*p).mode = if id == FULL {
                        Mode::Full
                    } else {
                        Mode::Portable
                    };
                    (*p).update_path();
                    (*p).layout();
                }
                BROWSE if (*p).page == Page::Config => {
                    let current = PathBuf::from(window_text(child(hwnd, PATH)));
                    if let Some(dir) = browse(hwnd, (*p).lang, &current) {
                        SetWindowTextW(child(hwnd, PATH), wide(dir).as_ptr());
                    }
                }
                CLOSE | 2 => close(hwnd, p),
                GO => match (*p).page {
                    Page::Config => (*p).begin(),
                    Page::Done => {
                        let path = (*p).dest().join("ScreenLink.exe");
                        match std::process::Command::new(path).spawn() {
                            Ok(_) => {
                                DestroyWindow(hwnd);
                            }
                            Err(e) => {
                                MessageBoxW(
                                    hwnd,
                                    wide(e.to_string()).as_ptr(),
                                    wide("ScreenLink").as_ptr(),
                                    MB_OK | MB_ICONERROR,
                                );
                            }
                        }
                    }
                    Page::Failed => {
                        (*p).page = Page::Config;
                        (*p).update_path();
                        (*p).layout();
                    }
                    _ => {}
                },
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            close(hwnd, p);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub unsafe fn run() -> i32 {
    SetProcessDPIAware();
    let apartment = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
    let instance = GetModuleHandleW(null());
    let class = wide("ScreenLinkSetupWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(instance, 101 as *const u16),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 {
        return 1;
    }
    let default = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Programs")
        .join("ScreenLink");
    let installed = msi::existing();
    let full = installed.as_ref().map_or(default, |v| v.path.clone());
    let portable = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("ScreenLink Portable");
    let mut work: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    let dc = GetDC(null_mut());
    let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
    ReleaseDC(null_mut(), dc);
    let scale = (dpi as f64 / 96.)
        .min((work.right - work.left) as f64 / 650.)
        .min((work.bottom - work.top) as f64 / 500.)
        .clamp(0.7, 4.);
    let mut ui = Box::new(Ui {
        window: null_mut(),
        scale,
        lang: Lang::En,
        mode: Mode::Full,
        page: Page::Config,
        percent: 0,
        font: null_mut(),
        small: null_mut(),
        bold: null_mut(),
        title: null_mut(),
        fields: vec![],
        full,
        portable,
        installed,
        rx: None,
        cancel: Default::default(),
        reboot: false,
    });
    let mut bounds = ui.rect(0, 0, 690, 450);
    AdjustWindowRectEx(&mut bounds, WS_OVERLAPPEDWINDOW, 0, 0);
    let width = (bounds.right - bounds.left).min(work.right - work.left);
    let height = (bounds.bottom - bounds.top).min(work.bottom - work.top);
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("ScreenLink Setup").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        work.left + (work.right - work.left - width) / 2,
        work.top + (work.bottom - work.top - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        instance,
        (&mut *ui as *mut Ui).cast(),
    );
    if hwnd.is_null() {
        return 1;
    }
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);
    SetFocus(child(hwnd, EN_LANG));
    let mut msg = zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    for font in [ui.font, ui.small, ui.bold, ui.title] {
        DeleteObject(font);
    }
    if apartment >= 0 {
        CoUninitialize();
    }
    0
}
