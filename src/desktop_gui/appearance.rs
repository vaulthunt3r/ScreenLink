use super::*;
use windows_sys::Win32::UI::Shell::SetWindowSubclass;

impl Ui {
    pub(super) fn visible_peer(&self, row: usize) -> Option<usize> {
        let mut order: Vec<_> = self
            .peers
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.address.is_empty())
            .map(|(i, _)| i)
            .collect();
        order.sort_by_key(|i| !self.peers[*i].connected);
        order.get(self.peer_scroll + row).copied()
    }
    pub(super) fn visible_count(&self) -> usize {
        self.peers.iter().filter(|p| !p.address.is_empty()).count()
    }
    pub(super) fn peer_rows(&self) -> usize {
        ((self.height - 568) / 58).clamp(1, 100) as usize
    }
    fn peer_panel_bottom(&self) -> i32 {
        let rows = self.visible_count().min(self.peer_rows()).max(1) as i32;
        (488 + rows * 58 + 49).min(self.height - 44)
    }
    fn receive_paused(&self) -> bool {
        !self.config.source_enabled
            && self
                .peers
                .iter()
                .any(|p| p.connected && !p.local_ready && p.mode == "local")
    }
    pub(super) fn map_rect(&self) -> (i32, i32, i32, i32) {
        let (left, width) = self.settings_rect();
        (left + 14, 224, width - 28, 184)
    }
    fn row_width(&self) -> i32 {
        (self.config.layout.screens.len() as i32 * CARD_STEP - (CARD_STEP - CARD_W)).max(0)
    }
    pub(super) fn max_layout_scroll(&self) -> f64 {
        (self.row_width() - (self.map_rect().2 - 32)).max(0) as f64
    }
    pub(super) fn row_origin(&self) -> f64 {
        let (x, _, w, _) = self.map_rect();
        (x + 16 + ((w - 32 - self.row_width()).max(0)) / 2) as f64 - self.layout_scroll
    }
    pub(super) fn card_rect(&self, position: usize) -> (i32, i32, i32, i32) {
        (
            (self.row_origin() + position as f64 * CARD_STEP as f64).round() as i32,
            242,
            CARD_W,
            CARD_H,
        )
    }
    fn preview_order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.config.layout.screens.len()).collect();
        if let Some(d) = &self.drag {
            if d.moved {
                let i = order.remove(d.from);
                order.insert(d.target, i);
            }
        }
        order
    }
    pub(super) fn screen_name(&self, screen: &Screen) -> &str {
        self.config
            .screen_names
            .get(&screen.key())
            .map(String::as_str)
            .unwrap_or_else(|| {
                if screen.owner == seamless::LOCAL {
                    &self.local_name
                } else {
                    self.peers
                        .iter()
                        .find(|p| p.owner == screen.owner)
                        .map_or("Windows", |p| p.name.as_str())
                }
            })
    }
    fn dialog_rect(&self) -> (i32, i32, i32, i32) {
        let h = if self.modal.is_some() {
            388
        } else if self.editor == Some(Editor::Rename)
            && self.config.navigation.card_editor_enabled()
        {
            528
        } else if self.editor == Some(Editor::Transfer) {
            360
        } else if self.editor == Some(Editor::Discover) {
            500
        } else if matches!(self.editor, Some(Editor::Add | Editor::LocalInput)) {
            332
        } else {
            424
        };
        ((self.width - 540) / 2, (self.height - h) / 2, 540, h)
    }
    pub(super) unsafe fn create_controls(&mut self, instance: HINSTANCE) -> Result<(), String> {
        self.tooltip = CreateWindowExW(
            WS_EX_TOPMOST,
            wide("tooltips_class32").as_ptr(),
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            self.hwnd,
            null_mut(),
            instance,
            null(),
        );
        for (id, text) in [
            (APPEARANCE, "Оформление"),
            (NAVIGATION, "Клавиши"),
            (NAV_ENABLED, "Общий"),
            (NAV_SAVE, "Сохранить"),
            (SHORTCUT_CLEAR, "Очистить"),
            (TRANSFER, "Экспорт / импорт"),
            (SETTINGS_EXPORT, "Экспорт настроек"),
            (SETTINGS_IMPORT, "Импорт настроек"),
            (LANGUAGE_EN, "English"),
            (LANGUAGE_RU, "Русский"),
            (LOCAL_INPUT, "Местный ввод"),
            (BLOCK_LOCAL_INPUT, "Выключено"),
            (EXPORT_REPORT, "Сохранить отчёт"),
            (TAB_STATUS, "Статус"),
            (TAB_SETTINGS, "Настройки"),
            (RESTART, "Перезапуск"),
            (RECEIVE, "Разрешить приём"),
            (STOP, "Стоп"),
            (ADD, "Добавить ПК"),
            (DISC_REFRESH, "Обновить"),
            (DISC_MANUAL, "Ввести IP вручную"),
            (DISC_PREVIOUS, "Назад"),
            (DISC_NEXT, "Далее"),
            (DISC_CONNECT, "Подключить"),
            (DISC_CONNECT + 1, "Подключить"),
            (DISC_CONNECT + 2, "Подключить"),
            (PREVIOUS, "Назад"),
            (NEXT, "Далее"),
            (SCROLL_LEFT, "Влево"),
            (SCROLL_RIGHT, "Вправо"),
            (EDIT_NAME, "Настроить экран"),
            (RENAME, "Сохранить"),
            (CONNECT, "Подключить"),
            (CANCEL, "Отмена"),
            (LISTEN, "Применить"),
            (SOURCE, ""),
            (CLIPBOARD, ""),
            (CROSS_SHIFT, "Shift"),
            (CROSS_CTRL, "Ctrl"),
            (CROSS_ALT, "Alt"),
            (APPLY, "Сохранить"),
            (APPROVE, "Разрешить"),
            (REJECT, "Отклонить"),
        ] {
            self.make_control(instance, id, "BUTTON", text, BS_OWNERDRAW as u32)?;
        }
        for id in [ADDRESS, PORT, LISTEN_PORT, SCREEN_NAME, SCREEN_POSITION] {
            self.make_control(
                instance,
                id,
                "EDIT",
                "",
                ES_AUTOHSCROLL as u32
                    | if matches!(id, PORT | LISTEN_PORT | SCREEN_POSITION) {
                        ES_NUMBER as u32
                    } else {
                        0
                    },
            )?;
            SendMessageW(
                self.control(id),
                EM_SETLIMITTEXT,
                if id == SCREEN_NAME { 48 } else { 64 },
                0,
            );
        }
        self.create_settings_controls(instance)?;
        for id in [
            RETURN,
            PAUSE_SWITCH,
            NAV_PREVIOUS,
            NAV_NEXT,
            SCREEN_SHORTCUT,
            DIRECT_KEY,
        ] {
            self.make_control(instance, id, "msctls_hotkey32", "", 0)?;
            SetWindowSubclass(
                self.control(id),
                Some(hotkey::hotkey_proc),
                1,
                self as *mut Ui as usize,
            );
        }
        self.arrange_controls();
        Ok(())
    }
    pub(super) unsafe fn make_control(
        &mut self,
        instance: HINSTANCE,
        id: usize,
        class: &str,
        text: &str,
        extra: u32,
    ) -> Result<(), String> {
        let caption = if class == "BUTTON" {
            self.config.language.text(text)
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let control = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(&caption).as_ptr(),
            WS_CHILD | WS_TABSTOP | extra,
            0,
            0,
            1,
            1,
            self.hwnd,
            id as _,
            instance,
            null(),
        );
        if control.is_null() {
            return Err("Не удалось создать элемент интерфейса".into());
        }
        SendMessageW(control, WM_SETFONT, self.font as usize, 0);
        if matches!(
            id,
            RETURN | PAUSE_SWITCH | NAV_PREVIOUS | NAV_NEXT | SCREEN_SHORTCUT | DIRECT_KEY
        ) {
            SetWindowLongPtrW(
                control,
                GWL_STYLE,
                GetWindowLongPtrW(control, GWL_STYLE) & !(WS_BORDER as isize),
            );
            SetWindowLongPtrW(
                control,
                GWL_EXSTYLE,
                GetWindowLongPtrW(control, GWL_EXSTYLE)
                    & !((WS_EX_CLIENTEDGE | WS_EX_STATICEDGE) as isize),
            );
            SetWindowPos(
                control,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.controls.push((id, control));
        if class == "COMBOBOX" {
            SetWindowSubclass(
                control,
                Some(buttons::combo_proc),
                1,
                self as *mut Ui as usize,
            );
        }
        if class == "BUTTON" {
            self.button_captions.borrow_mut().insert(id, text.into());
            self.add_tooltip(control);
        }
        Ok(())
    }
    pub(super) unsafe fn place(&mut self, id: usize, x: i32, y: i32, w: i32, h: i32) {
        let hwnd = self.control(id);
        if hwnd.is_null() {
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        let mut p = POINT {
            x: r.left,
            y: r.top,
        };
        ScreenToClient(self.hwnd, &mut p);
        let target = (self.px(x), self.px(y), self.px(w), self.px(h));
        let combo = matches!(id, SCREEN_LIST | THEME_LIST);
        if (p.x, p.y, r.right - r.left) != (target.0, target.1, target.2)
            || !combo && r.bottom - r.top != target.3
        {
            self.control_moves += 1;
            SetWindowPos(
                hwnd,
                null_mut(),
                target.0,
                target.1,
                target.2,
                target.3,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    pub(super) unsafe fn arrange_controls(&mut self) {
        if self.font.is_null() {
            return;
        }
        let w = self.width;
        for (id, x, y, cw, ch) in [
            (TAB_STATUS, 8, 75, self.rail() - 16, 40),
            (TAB_SETTINGS, 8, self.height - 90, self.rail() - 16, 40),
            (RESTART, w - 294, 90, 148, 32),
            (RECEIVE, w - 294, 90, 148, 32),
            (STOP, w - 136, 90, 92, 32),
            (
                EDIT_NAME,
                if self.max_layout_scroll() > 0. {
                    w - 365
                } else {
                    w - 204
                },
                164,
                168,
                32,
            ),
            (SCROLL_LEFT, w - 188, 164, 70, 32),
            (SCROLL_RIGHT, w - 112, 164, 76, 32),
            (ADD, w - 202, 443, 166, 32),
            (PREVIOUS, w - 212, self.peer_panel_bottom() - 37, 76, 28),
            (NEXT, w - 128, self.peer_panel_bottom() - 37, 84, 28),
        ] {
            self.place(id, x, y, cw, ch);
        }
        self.arrange_sections();
        // Allocate only the visible rows. Paging keeps any number of saved peers reachable.
        for row in 0..self.peer_rows() {
            if self.control(ROW_ACTION + row).is_null() {
                let instance = GetModuleHandleW(null());
                let _ = self.make_control(
                    instance,
                    ROW_ACTION + row,
                    "BUTTON",
                    "Подключить",
                    BS_OWNERDRAW as u32,
                );
                let _ = self.make_control(
                    instance,
                    ROW_FORGET + row,
                    "BUTTON",
                    "Забыть",
                    BS_OWNERDRAW as u32,
                );
            }
            let y = 496 + row as i32 * 58;
            self.place(ROW_ACTION + row, w - 284, y, 132, 32);
            self.place(ROW_FORGET + row, w - 140, y, 96, 32);
        }
        let (x, y, _, h) = self.dialog_rect();
        self.place(APPROVE, x + 370, y + h - 62, 144, 38);
        self.place(REJECT, x + 212, y + h - 62, 144, 38);
        self.place(
            CANCEL,
            x + if matches!(
                self.editor,
                Some(Editor::Discover | Editor::LocalInput | Editor::Transfer)
            ) {
                370
            } else {
                212
            },
            y + h - 62,
            144,
            38,
        );
        self.place(DISC_REFRESH, x + 402, y + 24, 112, 32);
        self.place(DISC_MANUAL, x + 26, y + h - 62, 240, 38);
        self.place(DISC_PREVIOUS, x + 354, y + 348, 72, 30);
        self.place(DISC_NEXT, x + 438, y + 348, 76, 30);
        for row in 0..3 {
            self.place(
                DISC_CONNECT + row,
                x + 370,
                y + 162 + row as i32 * 64,
                130,
                32,
            );
        }
        self.place(CONNECT, x + 370, y + h - 62, 144, 38);
        self.place(RENAME, x + 370, y + h - 62, 144, 38);
        self.place(ADDRESS, x + 40, y + 144, 344, 24);
        self.place(PORT, x + 416, y + 144, 84, 24);
        self.place(SCREEN_NAME, x + 40, y + 190, 460, 24);
        self.place(SCREEN_POSITION, x + 40, y + 270, 80, 24);
        self.place(BLOCK_LOCAL_INPUT, x + 370, y + 142, 144, 38);
        self.place(SCREEN_SHORTCUT, x + 40, y + 354, 300, 24);
        self.place(SHORTCUT_CLEAR, x + 370, y + 346, 144, 40);
        self.place(SETTINGS_EXPORT, x + 26, y + 190, 236, 38);
        self.place(SETTINGS_IMPORT, x + 278, y + 190, 236, 38);
    }
    pub(super) unsafe fn appearance_state(&mut self) {
        let previous = self.modal;
        self.modal = self
            .peers
            .iter()
            .position(|p| p.pair_request && !p.connected && !p.paused);
        self.arrange_controls();
        for (id, hwnd) in &self.controls {
            let show = if self.modal.is_some() {
                matches!(*id, APPROVE | REJECT)
            } else if let Some(editor) = self.editor {
                *id == CANCEL
                    || match editor {
                        Editor::Transfer => matches!(*id, SETTINGS_EXPORT | SETTINGS_IMPORT),
                        Editor::LocalInput => *id == BLOCK_LOCAL_INPUT,
                        Editor::Discover => {
                            matches!(*id, DISC_REFRESH | DISC_MANUAL)
                                || matches!(*id, DISC_PREVIOUS | DISC_NEXT)
                                    && self.discovery_rows.len() > 3
                                || (DISC_CONNECT..DISC_CONNECT + 3).contains(id)
                                    && self.discovery_page + (*id - DISC_CONNECT)
                                        < self.discovery_rows.len()
                        }
                        Editor::Add => matches!(*id, ADDRESS | PORT | CONNECT),
                        Editor::Rename => {
                            matches!(*id, SCREEN_NAME | SCREEN_POSITION | RENAME)
                                || self.config.navigation.card_editor_enabled()
                                    && matches!(*id, SCREEN_SHORTCUT | SHORTCUT_CLEAR)
                        }
                    }
            } else if matches!(*id, TAB_STATUS | TAB_SETTINGS) {
                true
            } else if self.settings_page {
                self.section_visible(*id)
            } else if (ROW_ACTION..ROW_ACTION + 1000).contains(id) {
                *id - ROW_ACTION < self.peer_rows() && self.visible_peer(*id - ROW_ACTION).is_some()
            } else if (ROW_FORGET..ROW_FORGET + 1000).contains(id) {
                *id - ROW_FORGET < self.peer_rows() && self.visible_peer(*id - ROW_FORGET).is_some()
            } else {
                match *id {
                    RESTART => !self.receive_paused(),
                    RECEIVE => self.receive_paused(),
                    STOP | ADD => true,
                    EDIT_NAME => self.selected_screen.is_some(),
                    SCROLL_LEFT | SCROLL_RIGHT => self.max_layout_scroll() > 0.,
                    PREVIOUS | NEXT => self.visible_count() > self.peer_rows(),
                    _ => false,
                }
            };
            if (GetWindowLongW(*hwnd, GWL_STYLE) as u32 & WS_VISIBLE != 0) != show {
                ShowWindow(*hwnd, if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
        for row in 0..self.peer_rows() {
            if let Some(p) = self.visible_peer(row).and_then(|i| self.peers.get(i)) {
                self.text(
                    ROW_ACTION + row,
                    if p.session.is_some() || p.connected {
                        "Отключить"
                    } else {
                        "Подключить"
                    },
                );
                // A failed, never-paired address can also be removed.
                self.enable(ROW_FORGET + row, true);
            }
        }
        for row in 0..3 {
            if let Some(found) = self.discovery_rows.get(self.discovery_page + row) {
                let connected = self
                    .peers
                    .iter()
                    .any(|p| p.address == found.address.ip().to_string() && p.session.is_some());
                self.enable(
                    DISC_CONNECT + row,
                    self.discovery_snapshot.devices.contains(found) && !connected && self.running,
                );
                self.text(
                    DISC_CONNECT + row,
                    if connected {
                        "Добавлен"
                    } else {
                        "Подключить"
                    },
                );
            }
        }
        self.enable(DISC_PREVIOUS, self.discovery_page > 0);
        self.enable(
            DISC_NEXT,
            self.discovery_page + 3 < self.discovery_rows.len(),
        );
        self.text(
            CANCEL,
            if matches!(self.editor, Some(Editor::LocalInput | Editor::Transfer)) {
                "Готово"
            } else {
                "Отмена"
            },
        );
        self.text(STOP, if self.running { "Стоп" } else { "Пуск" });
        self.text(
            BLOCK_LOCAL_INPUT,
            if self.config.block_local_input {
                "Включено"
            } else {
                "Выключено"
            },
        );
        self.text(
            SOURCE,
            if self.config.source_enabled {
                "Включено"
            } else {
                "Выключено"
            },
        );
        self.text(
            CLIPBOARD,
            if self.clip_enabled {
                "Включено"
            } else {
                "Выключено"
            },
        );
        self.enable(PREVIOUS, self.peer_scroll > 0);
        self.enable(
            NEXT,
            self.peer_scroll + self.peer_rows() < self.visible_count(),
        );
        self.enable(SCROLL_LEFT, self.layout_scroll > 0.);
        self.enable(SCROLL_RIGHT, self.layout_scroll < self.max_layout_scroll());
        self.enable(EDIT_NAME, self.active.is_none() && self.switch.is_none());
        if let Some(i) = self.modal {
            let p = &self.peers[i];
            self.enable(
                APPROVE,
                p.pair_error.is_none()
                    && p.code.is_some()
                    && !p.approved
                    && (p.session.is_some() || self.render_only),
            );
            self.text(
                APPROVE,
                if p.approved && p.pair_error.is_none() {
                    "Ожидание…"
                } else {
                    "Разрешить"
                },
            );
            self.text(
                REJECT,
                if p.pair_error.is_some() {
                    "Закрыть"
                } else {
                    "Отклонить"
                },
            );
        }
        if previous != self.modal {
            if self.modal.is_some() {
                self.cancel_drag();
                if previous.is_none() {
                    self.return_focus = GetFocus();
                }
                if !self.automated {
                    crate::tray::restore(self.hwnd);
                }
                SetFocus(self.control(REJECT));
            } else if !self.return_focus.is_null() && IsWindowVisible(self.return_focus) != 0 {
                SetFocus(self.return_focus);
            } else {
                SetFocus(self.control(TAB_STATUS));
            }
        }
    }
    pub(super) unsafe fn owner_button(&self, item: &DRAWITEMSTRUCT) {
        self.button_paints.set(self.button_paints.get() + 1);
        let id = item.CtlID as usize;
        if (THEME_FIRST..THEME_FIRST + crate::theme::THEMES.len()).contains(&id) {
            self.draw_theme_tile(item, id - THEME_FIRST);
            return;
        }
        let selected = self.settings_selected(id)
            || match id {
                TAB_STATUS => !self.settings_page,
                TAB_SETTINGS => self.settings_page,
                SOURCE => self.config.source_enabled,
                CLIPBOARD => self.clip_enabled,
                BLOCK_LOCAL_INPUT => self.config.block_local_input,
                LANGUAGE_EN => self.config.language == Language::English,
                LANGUAGE_RU => self.config.language == Language::Russian,
                CROSS_SHIFT => self.crossing_draft & 1 != 0,
                CROSS_CTRL => self.crossing_draft & 2 != 0,
                CROSS_ALT => self.crossing_draft & 4 != 0,
                _ => false,
            };
        self.paint_button_face(item, selected);
    }
    pub(super) unsafe fn paint_appearance(&mut self, dc: HDC) {
        let r = RECT {
            left: 0,
            top: 0,
            right: self.px(self.width),
            bottom: self.px(self.height),
        };
        let brush = CreateSolidBrush(self.colors.bg);
        FillRect(dc, &r, brush);
        DeleteObject(brush);
        SetBkMode(dc, TRANSPARENT as i32);
        self.paint_shell(dc);
        if self.settings_page {
            self.paint_sections(dc);
        } else {
            self.paint_status(dc);
        }
        if self.modal.is_some() || self.editor.is_some() {
            self.paint_dialog(dc);
        }
        self.painted = true;
    }
    unsafe fn paint_status(&self, dc: HDC) {
        let (left, w) = self.settings_rect();
        let inset = left + 14;
        self.box_at(dc, left, 72, w, 76, self.colors.panel, self.colors.border);
        let count = self.peers.iter().filter(|p| p.connected).count();
        self.dot(
            dc,
            inset,
            96,
            if !self.listener_error.is_empty() {
                self.colors.red
            } else if self.running {
                self.colors.green
            } else {
                self.colors.muted
            },
        );
        let title = if !self.running {
            "ScreenLink остановлен".into()
        } else if !self.listener_error.is_empty() {
            "Приём соединений недоступен".into()
        } else if count == 0 {
            "Готов к подключению".into()
        } else {
            format!("Подключено: {count}")
        };
        self.label(
            dc,
            &title,
            inset + 20,
            84,
            w - 306,
            26,
            self.colors.text,
            self.font_title,
            false,
        );
        self.label(
            dc,
            if !self.listener_error.is_empty() {
                &self.listener_error
            } else if self.running && self.config.source_enabled && self.transitions_paused {
                "Переходы приостановлены"
            } else if self.config.source_enabled {
                "Управление мышью и клавиатурой этого ПК"
            } else {
                "Приём управления от доверенных компьютеров"
            },
            inset + 20,
            110,
            w - 306,
            16,
            self.colors.muted,
            self.font_small,
            false,
        );
        self.label(
            dc,
            &format!(
                "IP этого ПК: {}",
                if self.local_addresses.is_empty() {
                    "нет локальной сети"
                } else {
                    &self.local_addresses
                }
            ),
            inset + 20,
            129,
            w - 50,
            16,
            self.colors.muted,
            self.font_small,
            false,
        );
        self.box_at(dc, left, 161, w, 267, self.colors.panel, self.colors.border);
        self.section_legend(dc, "Расположение экранов", inset, 161);
        let hint = if let Some(d) = &self.drag {
            if d.moved {
                format!(
                    "Перемещение: {}  ·  место {} → {}",
                    self.screen_name(&self.config.layout.screens[d.from]),
                    d.from + 1,
                    d.target + 1
                )
            } else {
                "Перетащите выбранный экран влево или вправо".into()
            }
        } else if self.config.navigation.opens_card_on_double_click() {
            "Перетащите для смены порядка · двойной щелчок — имя и номер".into()
        } else {
            "Выберите экран и нажмите «Настроить экран» · перетащите для смены порядка".into()
        };
        self.label(
            dc,
            &hint,
            inset,
            204,
            w - 28,
            20,
            if self.drag.is_some() {
                self.colors.accent
            } else {
                self.colors.muted
            },
            self.font_small,
            false,
        );
        let (mx, my, mw, mh) = self.map_rect();
        self.box_at(dc, mx, my, mw, mh, self.colors.field, self.colors.border);
        let saved = SaveDC(dc);
        IntersectClipRect(
            dc,
            self.px(mx + 1),
            self.px(my + 1),
            self.px(mx + mw - 1),
            self.px(my + mh - 1),
        );
        for x in (mx + 12..mx + mw).step_by(20) {
            for y in (my + 12..my + mh).step_by(20) {
                SetPixelV(dc, self.px(x), self.px(y), self.colors.border);
            }
        }
        for (pos, i) in self.preview_order().into_iter().enumerate() {
            let screen = &self.config.layout.screens[i];
            let key = screen.key();
            let (x, y, cw, ch) = self.card_rect(pos);
            if x + cw < mx || x > mx + mw {
                continue;
            }
            let local = screen.owner == seamless::LOCAL;
            let peer = self.peers.iter().find(|p| p.owner == screen.owner);
            let online = local || peer.is_some_and(|p| p.connected);
            let selected = self.selected_screen.as_ref() == Some(&key);
            let dragging = self.drag.as_ref().is_some_and(|d| d.key == key && d.moved);
            let border = if selected {
                self.colors.accent
            } else {
                self.colors.border
            };
            if selected || dragging {
                self.box_at(
                    dc,
                    x - 3,
                    y - 3,
                    cw + 6,
                    ch + 6,
                    self.colors.field,
                    self.colors.accent,
                );
            }
            self.box_at(
                dc,
                x,
                y,
                cw,
                ch,
                if selected {
                    self.colors.selected
                } else {
                    self.colors.panel
                },
                border,
            );
            self.dot(
                dc,
                x + 14,
                y + 15,
                if online {
                    self.colors.green
                } else {
                    self.colors.muted
                },
            );
            self.label(
                dc,
                if local {
                    "ЭТОТ ПК"
                } else if online {
                    "В СЕТИ"
                } else {
                    "НЕ В СЕТИ"
                },
                x + 28,
                y + 9,
                cw - 64,
                20,
                if local {
                    self.colors.accent
                } else {
                    self.colors.muted
                },
                self.font_small,
                false,
            );
            self.icon(
                dc,
                Icon::Grip,
                x + cw - 22,
                y + 10,
                12,
                if selected {
                    self.colors.accent
                } else {
                    self.colors.muted
                },
            );
            let shortcut =
                self.config.navigation.screens.get(&key).filter(|_| {
                    self.config.navigation.enabled && self.config.navigation.per_screen
                });
            if let Some(shortcut) = shortcut {
                self.literal_label(
                    dc,
                    &hotkey::caption(shortcut.word() as u16, self.config.language),
                    x + 5,
                    y + 67,
                    cw - 10,
                    20,
                    self.colors.accent,
                    self.font_small,
                    true,
                );
            }
            self.literal_label(
                dc,
                self.screen_name(screen),
                x + 14,
                if shortcut.is_some() { y + 35 } else { y + 43 },
                cw - 28,
                if shortcut.is_some() { 30 } else { 52 },
                self.colors.text,
                self.font_title,
                true,
            );
            self.label(
                dc,
                &format!(
                    "{} · {} × {}",
                    screen.id.trim_start_matches("\\\\.\\"),
                    screen.physical.width as i32,
                    screen.physical.height as i32
                ),
                x + 14,
                y + 92,
                cw - 28,
                16,
                self.colors.muted,
                self.font_small,
                true,
            );
            self.label(
                dc,
                if local {
                    if self.local_addresses.is_empty() {
                        "Нет локального IP"
                    } else {
                        &self.local_addresses
                    }
                } else {
                    &screen.owner
                },
                x + 14,
                y + 112,
                cw - 28,
                24,
                if local {
                    self.colors.accent
                } else {
                    self.colors.muted
                },
                self.font_small,
                true,
            );
            let center = x + cw / 2;
            self.box_at(dc, center - 4, y + ch, 8, 5, border, border);
            self.box_at(dc, center - 16, y + ch + 5, 32, 2, border, border);
            self.literal_label(
                dc,
                &format!("[{}]", self.config.screen_number(&key)),
                x + 6,
                y + ch + 3,
                54,
                18,
                self.colors.muted,
                self.font_small,
                false,
            );
        }
        if self.max_layout_scroll() > 0. {
            let track = (mw - 24) as f64;
            let thumb = (track * track / (track + self.max_layout_scroll())).max(32.);
            let sx = mx
                + 12
                + ((track - thumb) * self.layout_scroll / self.max_layout_scroll()).round() as i32;
            self.box_at(
                dc,
                sx,
                my + mh - 6,
                thumb as i32,
                3,
                self.colors.muted,
                self.colors.muted,
            );
        }
        RestoreDC(dc, saved);
        self.box_at(
            dc,
            left,
            441,
            w,
            self.peer_panel_bottom() - 441,
            self.colors.panel,
            self.colors.border,
        );
        self.section_legend(dc, "Компьютеры", inset, 441);
        if self.visible_count() == 0 {
            self.label(
                dc,
                "Добавьте компьютер по IP и подтвердите код на обоих устройствах.",
                inset,
                496,
                w - 28,
                44,
                self.colors.muted,
                self.font,
                false,
            );
        }
        for row in 0..self.peer_rows() {
            let Some(i) = self.visible_peer(row) else {
                break;
            };
            let p = &self.peers[i];
            let y = 488 + row as i32 * 58;
            if row > 0 {
                self.box_at(
                    dc,
                    inset,
                    y - 6,
                    w - 28,
                    1,
                    self.colors.border,
                    self.colors.border,
                );
            }
            self.icon(
                dc,
                Icon::Monitor,
                inset,
                y + 10,
                14,
                if p.connected {
                    self.colors.green
                } else if p.session.is_some() {
                    self.colors.accent
                } else {
                    self.colors.muted
                },
            );
            self.literal_label(
                dc,
                &p.name,
                inset + 20,
                y + 3,
                w - 310,
                24,
                self.colors.text,
                self.font,
                false,
            );
            let status = if p.connected {
                "В сети · защищено"
            } else if p.pair_request {
                "Ожидает подтверждения"
            } else if p.session.is_some() {
                "Подключение…"
            } else if p.paused {
                "Отключён"
            } else {
                &p.status
            };
            self.label(
                dc,
                &format!("{} · {}", p.address, self.config.language.text(status)),
                inset + 20,
                y + 28,
                w - 310,
                22,
                self.colors.muted,
                self.font_small,
                false,
            );
        }
        let footer_y = self.peer_panel_bottom() - 34;
        let paging = self.visible_count() > self.peer_rows();
        self.label(
            dc,
            &self.clipboard_summary(),
            inset,
            footer_y,
            w - if paging { 320 } else { 28 },
            32,
            self.colors.muted,
            self.font_small,
            false,
        );
        if paging {
            self.label(
                dc,
                &format!(
                    "{}–{} / {}",
                    self.peer_scroll + 1,
                    (self.peer_scroll + self.peer_rows()).min(self.visible_count()),
                    self.visible_count()
                ),
                self.width - 310,
                footer_y,
                104,
                20,
                self.colors.muted,
                self.font_small,
                true,
            );
        }
    }
    unsafe fn paint_dialog(&self, dc: HDC) {
        let overlay = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, 1, 1);
        let old = SelectObject(overlay, bitmap);
        SetPixelV(overlay, 0, 0, 0x080604);
        GdiAlphaBlend(
            dc,
            0,
            0,
            self.px(self.width),
            self.px(self.height),
            overlay,
            0,
            0,
            1,
            1,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 210,
                AlphaFormat: 0,
            },
        );
        SelectObject(overlay, old);
        DeleteObject(bitmap);
        DeleteDC(overlay);
        let (x, y, w, h) = self.dialog_rect();
        self.box_at(dc, x, y, w, h, self.colors.panel, self.colors.border);
        if let Some(i) = self.modal {
            let p = &self.peers[i];
            let failed = p.pair_error.is_some();
            self.label(
                dc,
                if failed {
                    "Не удалось подключиться"
                } else {
                    "Запрос на сопряжение"
                },
                x + 26,
                y + 24,
                w - 52,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.label(dc,if failed {"Закройте это окно и повторите подключение."} else if p.approved {"Ваше разрешение принято. Подтвердите этот же код на другом компьютере."} else {"Сравните весь код на обоих компьютерах. После разрешения устройство сохранится в доверенных."},x+26,y+70,w-52,62,self.colors.muted,self.font,false);
            self.box_at(
                dc,
                x + 26,
                y + 142,
                w - 52,
                48,
                self.colors.field,
                self.colors.border,
            );
            self.literal_label(
                dc,
                &p.name,
                x + 42,
                y + 154,
                230,
                26,
                self.colors.text,
                self.font,
                false,
            );
            self.label(
                dc,
                &p.address,
                x + 288,
                y + 156,
                210,
                24,
                self.colors.muted,
                self.font_small,
                false,
            );
            self.box_at(
                dc,
                x + 26,
                y + 204,
                w - 52,
                106,
                self.colors.field,
                self.colors.border,
            );
            if let Some(error) = &p.pair_error {
                self.label(
                    dc,
                    error,
                    x + 42,
                    y + 222,
                    w - 84,
                    78,
                    self.colors.red,
                    self.font,
                    false,
                );
            } else {
                self.label(
                    dc,
                    "Код должен полностью совпадать",
                    x + 42,
                    y + 218,
                    w - 84,
                    22,
                    self.colors.muted,
                    self.font_small,
                    true,
                );
                self.label(
                    dc,
                    p.code.as_deref().unwrap_or("Подключение…"),
                    x + 36,
                    y + 254,
                    w - 72,
                    40,
                    self.colors.text,
                    self.font_code,
                    true,
                );
            }
        } else if self.editor == Some(Editor::Discover) {
            self.label(
                dc,
                "Добавить компьютер",
                x + 26,
                y + 24,
                362,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.label(dc,"Выберите компьютер в вашей сети. На нём тоже должна быть запущена новая версия ScreenLink.",x+26,y+72,w-52,44,self.colors.muted,self.font,false);
            self.label(
                dc,
                if !self.running {
                    "ScreenLink остановлен — нажмите «Пуск» на главном экране."
                } else if self.discovery_snapshot.status.is_empty() {
                    "Поиск компьютеров в локальной сети…"
                } else {
                    &self.discovery_snapshot.status
                },
                x + 26,
                y + 118,
                w - 52,
                28,
                self.colors.muted,
                self.font_small,
                false,
            );
            if self.discovery_rows.is_empty() {
                self.label(dc,"Компьютеры появятся здесь автоматически.

Если поиск пуст, проверьте одну локальную сеть и разрешение ScreenLink в брандмауэре/VPN. Можно ввести IP вручную.",x+26,y+174,w-52,150,self.colors.muted,self.font,false);
            }
            for row in 0..3 {
                let Some(found) = self.discovery_rows.get(self.discovery_page + row) else {
                    break;
                };
                let ry = y + 150 + row as i32 * 64;
                self.box_at(
                    dc,
                    x + 26,
                    ry,
                    w - 52,
                    56,
                    self.colors.field,
                    self.colors.border,
                );
                self.literal_label(
                    dc,
                    &found.name,
                    x + 42,
                    ry + 6,
                    310,
                    23,
                    self.colors.text,
                    self.font,
                    false,
                );
                self.label(
                    dc,
                    &format!("{} · {}", found.system, found.address.ip()),
                    x + 42,
                    ry + 31,
                    310,
                    20,
                    self.colors.muted,
                    self.font_small,
                    false,
                );
            }
            if self.discovery_rows.len() > 3 {
                self.label(
                    dc,
                    &format!(
                        "{}–{} из {}",
                        self.discovery_page + 1,
                        (self.discovery_page + 3).min(self.discovery_rows.len()),
                        self.discovery_rows.len()
                    ),
                    x + 26,
                    y + 354,
                    340,
                    20,
                    self.colors.muted,
                    self.font_small,
                    false,
                );
            }
            self.label(
                dc,
                &self.editor_error,
                x + 26,
                y + 386,
                w - 52,
                42,
                self.colors.red,
                self.font_small,
                false,
            );
        } else if self.editor == Some(Editor::Transfer) {
            self.label(
                dc,
                "Экспорт / импорт",
                x + 26,
                y + 24,
                w - 52,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.label(dc,"Экспорт: настройки, экраны и сочетания клавиш.\nКлючи и доверенные сертификаты не копируются.\nИмпорт заменит настройки и переподключит сеансы.\nПредыдущие настройки сохраняются в резервную копию.",x+26,y+72,w-52,104,self.colors.muted,self.font,false);
            self.label(
                dc,
                &self.editor_error,
                x + 26,
                y + 242,
                w - 52,
                48,
                self.colors.red,
                self.font_small,
                false,
            );
        } else if self.editor == Some(Editor::LocalInput) {
            self.label(
                dc,
                "Местные устройства",
                x + 26,
                y + 24,
                w - 52,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.label(
                dc,
                "Мышь и клавиатура этого ПК во время управления с другого компьютера.",
                x + 26,
                y + 72,
                w - 52,
                48,
                self.colors.muted,
                self.font,
                false,
            );
            self.label(
                dc,
                "Блокировать местный ввод",
                x + 26,
                y + 150,
                330,
                26,
                self.colors.text,
                self.font,
                false,
            );
            self.label(dc,"Выключено — местный и удалённый ввод работают вместе.\nВключено — местные устройства временно блокируются.\nСочетание аварийного возврата работает в обоих режимах.",x+26,y+200,w-52,64,self.colors.muted,self.font_small,false);
        } else if self.editor == Some(Editor::Add) {
            self.label(
                dc,
                "Добавить компьютер",
                x + 26,
                y + 24,
                w - 52,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.label(dc,"Введите IP из настроек ScreenLink на другом компьютере. Затем сравните код на обоих устройствах.",x+26,y+66,w-52,46,self.colors.muted,self.font,false);
            self.label(
                dc,
                "IP компьютера",
                x + 26,
                y + 116,
                350,
                20,
                self.colors.muted,
                self.font_small,
                false,
            );
            self.label(
                dc,
                "Порт",
                x + 402,
                y + 116,
                112,
                20,
                self.colors.muted,
                self.font_small,
                false,
            );
            self.box_at(
                dc,
                x + 26,
                y + 136,
                372,
                40,
                self.colors.field,
                self.colors.border,
            );
            self.box_at(
                dc,
                x + 402,
                y + 136,
                112,
                40,
                self.colors.field,
                self.colors.border,
            );
            self.label(
                dc,
                &self.editor_error,
                x + 26,
                y + 190,
                w - 52,
                66,
                self.colors.red,
                self.font_small,
                false,
            );
        } else {
            self.label(
                dc,
                "Настройки экрана",
                x + 26,
                y + 24,
                w - 52,
                30,
                self.colors.text,
                self.font_title,
                false,
            );
            self.box_at(
                dc,
                x + 26,
                y + 70,
                w - 52,
                76,
                self.colors.field,
                self.colors.border,
            );
            if let Some((_index, screen)) = self
                .config
                .layout
                .screens
                .iter()
                .enumerate()
                .find(|(_, s)| self.selected_screen.as_ref() == Some(&s.key()))
            {
                self.label(
                    dc,
                    &format!(
                        "Экран {} · {}",
                        self.config.screen_number(&screen.key()),
                        self.screen_name(screen)
                    ),
                    x + 40,
                    y + 80,
                    w - 80,
                    32,
                    self.colors.text,
                    self.font,
                    false,
                );
                self.label(
                    dc,
                    &format!(
                        "{} · {}",
                        screen.id.trim_start_matches("\\\\.\\"),
                        if screen.owner == seamless::LOCAL {
                            &self.local_addresses
                        } else {
                            &screen.owner
                        }
                    ),
                    x + 40,
                    y + 118,
                    w - 80,
                    20,
                    self.colors.accent,
                    self.font_small,
                    false,
                );
            }
            self.label(
                dc,
                "Название",
                x + 26,
                y + 158,
                w - 52,
                20,
                self.colors.muted,
                self.font_small,
                false,
            );
            self.box_at(
                dc,
                x + 26,
                y + 182,
                w - 52,
                40,
                self.colors.field,
                self.colors.border,
            );
            self.label(
                dc,
                "Номер экрана",
                x + 26,
                y + 238,
                w - 52,
                20,
                self.colors.muted,
                self.font_small,
                false,
            );
            self.box_at(
                dc,
                x + 26,
                y + 262,
                110,
                40,
                self.colors.field,
                self.colors.border,
            );
            self.label(
                dc,
                "Метка экрана · расположение не изменится",
                x + 152,
                y + 273,
                w - 180,
                24,
                self.colors.muted,
                self.font_small,
                false,
            );
            if self.config.navigation.card_editor_enabled() {
                self.label(
                    dc,
                    "Сочетание для этого экрана",
                    x + 26,
                    y + 318,
                    w - 52,
                    24,
                    self.colors.muted,
                    self.font_small,
                    false,
                );
                self.box_at(
                    dc,
                    x + 26,
                    y + 346,
                    330,
                    40,
                    self.colors.field,
                    self.colors.border,
                );
                self.label(
                    dc,
                    "Включите «Переходы клавишами» в настройках.",
                    x + 26,
                    y + 396,
                    w - 52,
                    28,
                    self.colors.muted,
                    self.font_small,
                    false,
                );
            }
            self.label(
                dc,
                &self.editor_error,
                x + 26,
                if self.config.navigation.card_editor_enabled() {
                    y + 430
                } else {
                    y + 318
                },
                w - 52,
                40,
                self.colors.red,
                self.font_small,
                false,
            );
        }
    }
}
