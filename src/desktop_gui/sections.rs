use super::*;
use crate::machine_startup::AdminLogin;
use crate::startup::{Approval, Registration, Status};
use crate::theme::{Palette, THEMES};

pub(super) const NETWORK_TAB: usize = 3200;
pub(super) const INPUT_TAB: usize = 3201;
pub(super) const NOTIFY_TAB: usize = 3202;
pub(super) const MODE_OFF: usize = 3203;
pub(super) const MODE_DIRECT: usize = 3204;
pub(super) const CARD_EDIT: usize = 3205;
pub(super) const DIRECT_CLEAR: usize = 3206;
pub(super) const DIRECT_KEY: usize = 3207;
pub(super) const NOTICE_OFF: usize = 3208;
pub(super) const NOTICE_KVM: usize = 3209;
pub(super) const NOTICE_SYSTEM: usize = 3210;
pub(super) const NOTICE_SOUND: usize = 3211;
pub(super) const THEME_LIST: usize = 3212;
pub(super) const SCREEN_LIST: usize = 3213;
pub(super) const CLICK_ALWAYS: usize = 3214;
pub(super) const CLICK_PER_SCREEN: usize = 3215;
pub(super) const CLICK_NEVER: usize = 3216;
pub(super) const STARTUP_ADD: usize = 3217;
pub(super) const STARTUP_REMOVE: usize = 3218;
pub(super) const STARTUP_TRAY: usize = 3219;
pub(super) const CLOSE_TRAY: usize = 3220;
pub(super) const STARTUP_WINDOW: usize = 3221;
pub(super) const STARTUP_ADMIN: usize = 3222;
pub(super) const PAUSE_BANNER: usize = 3223;
pub(super) const THEME_FIRST: usize = 4000;
pub(super) const TABS: [usize; 5] = [NETWORK_TAB, INPUT_TAB, NAVIGATION, NOTIFY_TAB, APPEARANCE];

impl Ui {
    pub(super) fn rail(&self) -> i32 {
        if self.width < 900 {
            116
        } else if self.width < 1200 {
            144
        } else {
            200
        }
    }
    pub(super) fn settings_rect(&self) -> (i32, i32) {
        let x = self.rail() + 18;
        (x, self.width - x - 18)
    }
    pub(super) unsafe fn create_settings_controls(
        &mut self,
        instance: HINSTANCE,
    ) -> Result<(), String> {
        for (id, caption) in [
            (NETWORK_TAB, "Общие"),
            (STARTUP_TRAY, "В трей"),
            (STARTUP_WINDOW, "В окно"),
            (STARTUP_ADMIN, "[ ] Запускать от администратора"),
            (CLOSE_TRAY, "Выключено"),
            (STARTUP_ADD, "Добавить эту копию"),
            (STARTUP_REMOVE, "Убрать из автозапуска"),
            (INPUT_TAB, "Ввод и буфер"),
            (NOTIFY_TAB, "Оповещения"),
            (MODE_OFF, "Выключено"),
            (MODE_DIRECT, "По экранам"),
            (CLICK_ALWAYS, "Всегда"),
            (CLICK_PER_SCREEN, "Только «По экранам»"),
            (CLICK_NEVER, "Никогда"),
            (CARD_EDIT, "Выключено"),
            (DIRECT_CLEAR, "Очистить"),
            (NOTICE_OFF, "Выключено"),
            (NOTICE_KVM, "Плашка ScreenLink"),
            (NOTICE_SYSTEM, "Уведомление Windows"),
            (NOTICE_SOUND, "Выключено"),
            (PAUSE_BANNER, "[ ] Плашка паузы на текущем экране"),
        ] {
            self.make_control(instance, id, "BUTTON", caption, BS_OWNERDRAW as u32)?;
        }
        for (index, (_, caption, ..)) in THEMES.iter().enumerate() {
            self.make_control(
                instance,
                THEME_FIRST + index,
                "BUTTON",
                caption,
                BS_OWNERDRAW as u32,
            )?;
        }
        for id in [THEME_LIST, SCREEN_LIST] {
            self.make_control(
                instance,
                id,
                "COMBOBOX",
                "",
                CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
            )?;
        }
        Ok(())
    }
    fn theme_index(&self) -> usize {
        THEMES
            .iter()
            .position(|(t, ..)| *t == self.config.theme)
            .unwrap_or(0)
    }
    pub(super) unsafe fn apply_palette(&mut self, index: usize) {
        if let Some(&(mode, ..)) = THEMES.get(index) {
            if mode != self.config.theme {
                self.config.theme = mode;
                self.settings();
                self.refresh_theme();
            }
        }
    }
    pub(super) unsafe fn select_option(&mut self, id: usize) -> Result<(), String> {
        let index = SendMessageW(self.control(id), CB_GETCURSEL, 0, 0) as usize;
        if id == THEME_LIST {
            self.apply_palette(index);
        } else if let Some((key, _)) = self.picker_rows.get(index) {
            self.picker_key = Some(key.clone());
            self.set_shortcut(DIRECT_KEY, self.config.navigation.screens.get(key).copied());
        }
        Ok(())
    }
    unsafe fn sync_pickers(&mut self) {
        if self.section == APPEARANCE {
            let list = self.control(THEME_LIST);
            if self.theme_list_language != Some(self.config.language) {
                SendMessageW(list, CB_RESETCONTENT, 0, 0);
                for (_, caption, ..) in THEMES {
                    SendMessageW(
                        list,
                        CB_ADDSTRING,
                        0,
                        wide(&self.config.language.text(caption)).as_ptr() as isize,
                    );
                }
                self.theme_list_language = Some(self.config.language);
            }
            let index = self.theme_index();
            if SendMessageW(list, CB_GETCURSEL, 0, 0) != index as isize {
                SendMessageW(list, CB_SETCURSEL, index, 0);
            }
        } else if self.section == NAVIGATION
            && self.config.navigation.per_screen
            && self.picker_revision != Some(self.layout_revision)
        {
            self.picker_revision = Some(self.layout_revision);
            let rows: Vec<_> = self
                .config
                .layout
                .screens
                .iter()
                .map(|s| {
                    let key = s.key();
                    let caption = format!(
                        "{}  ·  {}  ·  {}",
                        self.config.screen_number(&key),
                        self.screen_name(s),
                        s.id
                    );
                    (key, caption)
                })
                .collect();
            if rows != self.picker_rows {
                let list = self.control(SCREEN_LIST);
                SendMessageW(list, CB_RESETCONTENT, 0, 0);
                for (_, caption) in &rows {
                    SendMessageW(list, CB_ADDSTRING, 0, wide(caption).as_ptr() as isize);
                }
                let index = rows
                    .iter()
                    .position(|(k, _)| Some(k) == self.picker_key.as_ref())
                    .unwrap_or(0);
                self.picker_key = rows.get(index).map(|(k, _)| k.clone());
                self.picker_rows = rows;
                SendMessageW(list, CB_SETCURSEL, index, 0);
                self.set_shortcut(
                    DIRECT_KEY,
                    self.picker_key
                        .as_ref()
                        .and_then(|k| self.config.navigation.screens.get(k).copied()),
                );
            }
        }
    }
    pub(super) unsafe fn refresh_startup(&mut self) {
        let admin = crate::machine_startup::state();
        let regular = !admin.is_some_and(AdminLogin::selected) && !self.changing_startup;
        if self.admin_startup != admin {
            self.admin_startup = admin;
            self.section_geometry = None;
            self.last_view.clear();
            InvalidateRect(self.hwnd, null(), 0);
        }
        if let Some(on) = admin {
            self.text(
                STARTUP_ADMIN,
                if on.selected() {
                    "[x] Запускать от администратора"
                } else {
                    "[ ] Запускать от администратора"
                },
            );
            self.enable(STARTUP_ADMIN, !self.changing_startup);
        }
        let legacy = self
            .platform_info
            .as_ref()
            .is_some_and(|p| p.major == 6 && p.minor == 1);
        let state = match crate::startup::registration(legacy) {
            Ok(state) => Some(state),
            Err(error) => {
                self.status = error;
                None
            }
        };
        let entry = state.map(|s| s.entry);
        let manage = state.is_some_and(Status::manage_in_windows);
        self.text(
            STARTUP_ADD,
            if manage {
                "Настройки Windows"
            } else {
                "Добавить эту копию"
            },
        );
        self.enable(
            STARTUP_ADD,
            regular
                && (manage
                    || matches!(entry, Some(Registration::Missing | Registration::OtherCopy))),
        );
        self.enable(
            STARTUP_REMOVE,
            regular
                && matches!(
                    entry,
                    Some(
                        Registration::ThisCopy
                            | Registration::ThisCopyInTray
                            | Registration::OtherCopy
                    )
                ),
        );
        for id in [STARTUP_TRAY, STARTUP_WINDOW] {
            self.enable(id, regular && state.is_some());
            InvalidateRect(self.control(id), null(), 0);
        }
        self.text(
            CLOSE_TRAY,
            if self.config.close_to_tray {
                "Включено"
            } else {
                "Выключено"
            },
        );
        if self.startup != state {
            self.startup = state;
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    pub(super) unsafe fn reload_settings_controls(&mut self) {
        if self.settings_page && self.section == NETWORK_TAB {
            self.refresh_startup();
        }
        self.set_shortcut(NAV_PREVIOUS, Some(self.config.navigation.previous));
        self.set_shortcut(PAUSE_SWITCH, self.config.navigation.pause);
        self.set_shortcut(NAV_NEXT, Some(self.config.navigation.next));
        self.set_shortcut(
            DIRECT_KEY,
            self.picker_key
                .as_ref()
                .and_then(|k| self.config.navigation.screens.get(k).copied()),
        );
        self.text(
            CARD_EDIT,
            if self.config.navigation.edit_on_card {
                "Включено"
            } else {
                "Выключено"
            },
        );
        self.text(
            NOTICE_SOUND,
            if self.config.transition_sound {
                "Включено"
            } else {
                "Выключено"
            },
        );
        self.text(
            PAUSE_BANNER,
            if self.config.pause_banner {
                "[x] Плашка паузы на текущем экране"
            } else {
                "[ ] Плашка паузы на текущем экране"
            },
        );
        for (id, hwnd) in &self.controls {
            if TABS.contains(id)
                || matches!(
                    *id,
                    MODE_OFF
                        | NAV_ENABLED
                        | MODE_DIRECT
                        | CARD_EDIT
                        | NOTICE_OFF
                        | NOTICE_KVM
                        | NOTICE_SYSTEM
                        | NOTICE_SOUND
                        | PAUSE_BANNER
                )
            {
                InvalidateRect(*hwnd, null(), 0);
            }
        }
    }
    pub(super) fn section_visible(&self, id: usize) -> bool {
        if TABS.contains(&id) {
            return true;
        }
        let nav = &self.config.navigation;
        match self.section {
            NETWORK_TAB if id == STARTUP_ADMIN => self.admin_startup.is_some(),
            NETWORK_TAB => matches!(
                id,
                LISTEN_PORT
                    | LISTEN
                    | TRANSFER
                    | EXPORT_REPORT
                    | STARTUP_ADD
                    | STARTUP_REMOVE
                    | STARTUP_TRAY
                    | STARTUP_WINDOW
                    | CLOSE_TRAY
            ),
            INPUT_TAB => matches!(id, SOURCE | CLIPBOARD | LOCAL_INPUT),
            NAVIGATION => match id {
                MODE_OFF | NAV_ENABLED | MODE_DIRECT | CROSS_SHIFT | CROSS_CTRL | CROSS_ALT
                | RETURN | PAUSE_SWITCH | APPLY | CLICK_ALWAYS | CLICK_PER_SCREEN | CLICK_NEVER => {
                    true
                }
                NAV_PREVIOUS | NAV_NEXT => nav.enabled && !nav.per_screen,
                DIRECT_KEY | DIRECT_CLEAR | SCREEN_LIST | CARD_EDIT => {
                    nav.enabled && nav.per_screen
                }
                NAV_SAVE => nav.enabled,
                _ => false,
            },
            NOTIFY_TAB => matches!(
                id,
                NOTICE_OFF | NOTICE_KVM | NOTICE_SYSTEM | NOTICE_SOUND | PAUSE_BANNER
            ),
            APPEARANCE => {
                matches!(id, THEME_LIST | LANGUAGE_EN | LANGUAGE_RU)
                    || (THEME_FIRST..THEME_FIRST + THEMES.len()).contains(&id)
            }
            _ => false,
        }
    }
    pub(super) fn settings_selected(&self, id: usize) -> bool {
        let nav = &self.config.navigation;
        match id {
            MODE_OFF => !nav.enabled,
            NAV_ENABLED => nav.enabled && !nav.per_screen,
            MODE_DIRECT => nav.enabled && nav.per_screen,
            CLICK_ALWAYS => nav.card_double_click == CardDoubleClick::Always,
            CLICK_PER_SCREEN => nav.card_double_click == CardDoubleClick::PerScreenOnly,
            CLICK_NEVER => nav.card_double_click == CardDoubleClick::Never,
            CARD_EDIT => nav.edit_on_card,
            NOTICE_OFF => !self.config.transition_indicators,
            NOTICE_KVM => self.config.transition_indicators && !self.config.system_notice,
            NOTICE_SYSTEM => self.config.transition_indicators && self.config.system_notice,
            NOTICE_SOUND => self.config.transition_sound,
            PAUSE_BANNER => self.config.pause_banner,
            CLOSE_TRAY => self.config.close_to_tray,
            STARTUP_ADMIN => self.admin_startup.is_some_and(AdminLogin::selected),
            STARTUP_TRAY | STARTUP_WINDOW
                if self.admin_startup.is_some_and(AdminLogin::selected) =>
            {
                id == STARTUP_TRAY
            }
            STARTUP_TRAY | STARTUP_WINDOW => {
                self.startup
                    .and_then(Status::tray)
                    .unwrap_or(self.config.startup_in_tray)
                    == (id == STARTUP_TRAY)
            }
            _ => TABS.contains(&id) && self.section == id,
        }
    }
    fn card_and_edge_y(&self) -> (i32, i32) {
        let nav = &self.config.navigation;
        let card = if nav.enabled { 323 } else { 228 };
        let edge = card
            + if nav.enabled && nav.per_screen {
                113
            } else {
                77
            };
        (card, edge)
    }
    pub(super) unsafe fn arrange_sections(&mut self) {
        if !self.settings_page {
            return;
        }
        self.sync_pickers();
        let geometry = (
            self.width,
            self.section,
            self.config.navigation.enabled,
            self.config.navigation.per_screen,
        );
        if self.section_geometry == Some(geometry) {
            return;
        }
        self.section_geometry = Some(geometry);
        let (left, width) = self.settings_rect();
        let x = left + 16;
        let w = width - 32;
        let tab_width = (width - 4 * 6) / 5;
        for (i, id) in TABS.iter().enumerate() {
            self.place(*id, left + i as i32 * (tab_width + 6), 80, tab_width, 34);
        }
        match self.section {
            NETWORK_TAB => {
                self.place(LISTEN_PORT, x, 240, 100, 28);
                self.place(LISTEN, x + 112, 236, 138, 36);
                self.place(TRANSFER, x, 332, 190, 36);
                self.place(EXPORT_REPORT, x + 204, 332, 168, 36);
                let button = ((w - 10) / 2).min(224);
                self.place(STARTUP_TRAY, x + w - 220, 492, 106, 30);
                self.place(STARTUP_WINDOW, x + w - 106, 492, 106, 30);
                self.place(CLOSE_TRAY, x + w - 126, 529, 126, 30);
                self.place(STARTUP_ADD, x, 448, button, 36);
                self.place(STARTUP_REMOVE, x + button + 10, 448, button, 36);
                if self.admin_startup.is_some() {
                    // Give the admin checkbox its own row, including at minimum width.
                    self.place(TRANSFER, x, 297, 190, 32);
                    self.place(EXPORT_REPORT, x + 204, 297, 168, 32);
                    self.place(STARTUP_ADD, x, 398, button, 32);
                    self.place(STARTUP_REMOVE, x + button + 10, 398, button, 32);
                    self.place(STARTUP_ADMIN, x, 445, w.min(350), 32);
                }
            }
            INPUT_TAB => {
                for (i, id) in [SOURCE, CLIPBOARD, LOCAL_INPUT].into_iter().enumerate() {
                    self.place(id, x + w - 144, 199 + i as i32 * 82, 144, 36);
                }
            }
            NAVIGATION => {
                let (card, edge) = self.card_and_edge_y();
                let per_screen = self.config.navigation.per_screen;
                let segment = (w / 3).min(170);
                for (i, id) in [MODE_OFF, NAV_ENABLED, MODE_DIRECT].into_iter().enumerate() {
                    self.place(id, x + i as i32 * segment, 176, segment - 6, 32);
                }
                if per_screen {
                    self.place(SCREEN_LIST, x, 252, w / 2 - 10, 230);
                    self.place(DIRECT_KEY, x + w / 2, 250, w / 2 - 100, 28);
                    self.place(DIRECT_CLEAR, x + w - 94, 246, 94, 34);
                    self.place(CARD_EDIT, x + w - 118, 392, 118, 32);
                } else {
                    self.place(NAV_PREVIOUS, x, 250, w / 2 - 12, 28);
                    self.place(NAV_NEXT, x + w / 2, 250, w / 2, 28);
                }
                self.place(NAV_SAVE, x + w - 118, 287, 118, 32);
                for (i, id) in [CLICK_ALWAYS, CLICK_PER_SCREEN, CLICK_NEVER]
                    .into_iter()
                    .enumerate()
                {
                    self.place(id, x + i as i32 * segment, card + 29, segment - 6, 32);
                }
                for (i, id) in [CROSS_SHIFT, CROSS_CTRL, CROSS_ALT].into_iter().enumerate() {
                    self.place(id, x + i as i32 * 70, edge + 49, 64, 30);
                }
                let key_width = (w - 216) / 2;
                self.place(RETURN, x + 216, edge + 50, key_width - 10, 28);
                self.place(PAUSE_SWITCH, x + 216 + key_width, edge + 50, key_width, 28);
                self.place(APPLY, x + w - 118, edge + 92, 118, 32);
            }
            NOTIFY_TAB => {
                let step = (w / 3).min(230);
                for (i, id) in [NOTICE_OFF, NOTICE_KVM, NOTICE_SYSTEM]
                    .into_iter()
                    .enumerate()
                {
                    self.place(id, x + i as i32 * step, 233, step - 6, 36);
                }
                self.place(NOTICE_SOUND, x + w - 118, 305, 118, 34);
                self.place(PAUSE_BANNER, x, 381, w.min(410), 36);
            }
            APPEARANCE => {
                self.place(LANGUAGE_EN, x, 187, 92, 32);
                self.place(LANGUAGE_RU, x + 98, 187, 100, 32);
                self.place(THEME_LIST, x + w - 172, 187, 172, 300);
                let cols = (w / 95).clamp(5, 10);
                for i in 0..THEMES.len() as i32 {
                    let col = i % cols;
                    let start = w * col / cols;
                    let end = w * (col + 1) / cols;
                    self.place(
                        THEME_FIRST + i as usize,
                        x + start,
                        252 + i / cols * 46,
                        end - start - 5,
                        41,
                    );
                }
            }
            _ => {}
        }
    }
    pub(super) unsafe fn paint_sections(&self, dc: HDC) {
        let c = self.colors;
        let (left, width) = self.settings_rect();
        let x = left + 16;
        let w = width - 32;
        self.box_at(dc, left, 137, width, self.height - 184, c.panel, c.border);
        let label = |s: &str, dx: i32, y: i32, ww: i32| {
            self.label(dc, s, x + dx, y, ww, 40, c.text, self.font_settings, false)
        };
        let hint =
            |s: &str, y: i32| self.label(dc, s, x, y, w, 38, c.muted, self.font_small, false);
        match self.section {
            NETWORK_TAB => {
                label("Подключение", 0, 155, w);
                let ips = &self.local_addresses;
                self.literal_label(dc, ips, x, 183, w, 28, c.accent, self.font_code, false);
                label("Порт", 0, 211, w);
                let machine = self.admin_startup.is_some();
                label(
                    "Настройки и диагностика",
                    0,
                    if machine { 267 } else { 300 },
                    w,
                );
                label(
                    "Запуск при входе в Windows",
                    0,
                    if machine { 337 } else { 390 },
                    w,
                );
                hint(
                    match self.startup.map(|s| s.entry) {
                        _ if self.admin_startup == Some(AdminLogin::Inactive) => "Задание недоступно. Снимите и снова установите галочку для восстановления.",
                        _ if self.admin_startup == Some(AdminLogin::Active) => "При входе ScreenLink запускается от администратора в трее.",
                        _ if self.startup.is_some_and(|s| s.approval == Approval::Disabled) => {
                            "Windows отключила автозапуск. Включите ScreenLink в настройках Windows."
                        }
                        _ if self.startup.is_some_and(|s| s.approval == Approval::Unknown) => {
                            "Проверьте состояние ScreenLink в настройках автозагрузки Windows."
                        }
                        Some(Registration::Missing) => {
                            "ScreenLink пока не добавлен в автозагрузку."
                        }
                        Some(Registration::ThisCopy | Registration::ThisCopyInTray) => {
                            "Эта копия добавлена в автозагрузку вашей учётной записи."
                        }
                        Some(Registration::OtherCopy) => {
                            "В автозагрузке указана другая копия ScreenLink."
                        }
                        None => "Не удалось прочитать настройки автозагрузки Windows.",
                    },
                    if machine { 366 } else { 417 },
                );
                label("При входе открывать", 0, 490, w - 226);
                label("При закрытии окна сворачивать в трей", 0, 527, w - 136);
            }
            INPUT_TAB => {
                for (i, (name, help)) in [
                    (
                        "Мышь и клавиатура этого ПК",
                        "Включите на основном компьютере. Остальные принимают управление.",
                    ),
                    (
                        "Общий буфер обмена",
                        "Текст, изображения и файлы · передаются новые копирования",
                    ),
                    ("Местный ввод", "Мышь и клавиатура принимающего ПК"),
                ]
                .iter()
                .enumerate()
                {
                    let y = 196 + i as i32 * 82;
                    label(name, 0, y, w - 158);
                    self.label(
                        dc,
                        help,
                        x,
                        y + 28,
                        w - 158,
                        42,
                        c.muted,
                        self.font_small,
                        false,
                    );
                }
            }
            NAVIGATION => {
                label("Переходы по горячим клавишам", 0, 146, w);
                let nav = &self.config.navigation;
                if nav.enabled {
                    label(
                        if nav.per_screen {
                            "Экран"
                        } else {
                            "Предыдущий экран"
                        },
                        0,
                        220,
                        w / 2 - 8,
                    );
                    label(
                        if nav.per_screen {
                            "Сочетание экрана"
                        } else {
                            "Следующий экран"
                        },
                        w / 2,
                        220,
                        w / 2,
                    );
                    if nav.per_screen {
                        label("Показывать поле хоткея в редакторе экрана", 0, 394, w - 128);
                    }
                }
                let (card, edge) = self.card_and_edge_y();
                label("Открывать карточку двойным щелчком", 0, card, w);
                self.box_at(dc, x, edge, w, 1, c.border, c.border);
                let key_width = (w - 216) / 2;
                label("Переход через край", 0, edge + 13, 210);
                label("Аварийный возврат", 216, edge + 13, key_width - 10);
                label("Пауза переходов", 216 + key_width, edge + 13, key_width);
            }
            NOTIFY_TAB => {
                label("Уведомление о переходе", 0, 158, w);
                hint(
                    "Появляется на этом ПК после успешного перехода на его экран.",
                    196,
                );
                label("Звук перехода", 0, 307, w - 128);
                hint(
                    "При паузе и возобновлении на экране с курсором появится тихая плашка.",
                    427,
                );
            }
            APPEARANCE => {
                label("Язык", 0, 151, w / 2);
                label("Тема", w - 172, 151, 172);
            }
            _ => {}
        }
    }
    pub(super) unsafe fn draw_theme_tile(&self, item: &DRAWITEMSTRUCT, index: usize) {
        let (theme, name, ..) = THEMES[index];
        let c = Palette::resolve(theme);
        let width = ((item.rcItem.right - item.rcItem.left) as f64 / self.scale).round() as i32;
        let h = ((item.rcItem.bottom - item.rcItem.top) as f64 / self.scale).round() as i32;
        let dc = item.hDC;
        let active = theme == self.config.theme;
        self.box_at(
            dc,
            0,
            0,
            width,
            h,
            c.bg,
            if active { c.accent } else { c.border },
        );
        SetBkMode(dc, TRANSPARENT as i32);
        self.label(
            dc,
            name,
            7,
            4,
            width - if active { 21 } else { 12 },
            21,
            c.text,
            self.font_settings,
            false,
        );
        for (i, color) in [c.muted, c.accent, c.green].iter().enumerate() {
            self.box_at(dc, 8 + i as i32 * 10, h - 11, 7, 6, *color, *color);
        }
        // Small static samples make accent and text contrast visible in every tile.
        for (i, height) in [4, 8, 6, 11].into_iter().enumerate() {
            let col = if i % 2 == 0 { c.text } else { c.accent };
            self.box_at(
                dc,
                width - 37 + i as i32 * 7,
                h - 4 - height,
                5,
                height,
                col,
                col,
            );
        }
        if active {
            self.icon(dc, Icon::Check, width - 15, 6, 10, c.accent);
        }
        if item.itemState & ODS_FOCUS != 0 {
            let mut r = item.rcItem;
            InflateRect(&mut r, -3, -3);
            DrawFocusRect(dc, &r);
        }
    }
}
