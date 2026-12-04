use super::*;
impl Ui {
    /// Renders only this application's own GDI client and native child controls.
    pub(super) unsafe fn snapshot_to(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.sync_view();
        UpdateWindow(self.hwnd);
        // Exercise the production layout for every fixture: status, settings, discovery,
        // pairing and editors, in both themes and at each tested window size.
        for (_, control) in &self.controls {
            UpdateWindow(*control);
        }
        let before = (
            self.control_moves,
            self.paint_requests,
            self.button_paints.get(),
        );
        for _ in 0..100 {
            self.sync_view();
            UpdateWindow(self.hwnd);
            for (_, control) in &self.controls {
                UpdateWindow(*control);
            }
        }
        if (
            self.control_moves,
            self.paint_requests,
            self.button_paints.get(),
        ) != before
        {
            return Err(format!("Нестабильные кнопки: {}", path.display()));
        }
        self.button_layout_verified = true;
        let dc = GetDC(self.hwnd);
        let surface = Surface::new(dc, self.px(self.width), self.px(self.height))
            .ok_or("Нет буфера отрисовки")?;
        self.paint(surface.dc);
        for (id, control) in &self.controls {
            if IsWindowVisible(*control) == 0 {
                continue;
            }
            let saved = SaveDC(surface.dc);
            let mut r: RECT = zeroed();
            GetWindowRect(*control, &mut r);
            let mut p = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(self.hwnd, &mut p);
            SetViewportOrgEx(surface.dc, p.x, p.y, null_mut());
            SendMessageW(
                *control,
                WM_PRINT,
                surface.dc as usize,
                (PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN | PRF_NONCLIENT) as isize,
            );
            // The subclass paints HOTKEY through WM_PRINT; PrintWindow can overwrite
            // that custom surface with a black native backing buffer.
            if matches!(*id, ADDRESS | PORT | LISTEN_PORT | SCREEN_NAME) {
                PrintWindow(*control, surface.dc, 0);
            }
            RestoreDC(surface.dc, saved);
        }
        // GetDIBits requires a bitmap which is not selected in a DC.
        SelectObject(surface.dc, surface.old);
        let result = save_bitmap(
            dc,
            surface.bitmap,
            self.px(self.width),
            self.px(self.height),
            path,
        );
        ReleaseDC(self.hwnd, dc);
        result
    }
    pub(super) unsafe fn exercise_appearance(&mut self) -> Result<(), String> {
        if !self.render_only {
            return Err("Нужен режим проверки интерфейса".into());
        }
        if crate::platform::app_icon().is_null() {
            return Err("Missing pixel window icon in the executable".into());
        }
        // Exercise the production minimize and shell callbacks on this isolated preview window.
        self.tray.attach(self.hwnd);
        if SendMessageW(self.hwnd, WM_GETICON, ICON_SMALL as usize, 0) == 0 {
            return Err("Missing small title-bar and notification-area icon".into());
        }
        if !self.tray.registered {
            return Err("Explorer did not register the tray icon".into());
        }
        let running = self.running;
        SendMessageW(self.hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        if IsWindowVisible(self.hwnd) != 0 || self.running != running {
            return Err("Minimize did not hide the window and preserve its state".into());
        }
        let shell_message = self.tray.taskbar_created;
        self.tray.remove();
        SendMessageW(self.hwnd, shell_message, 0, 0);
        if !self.tray.registered {
            return Err("Tray icon was not restored".into());
        }
        SendMessageW(
            self.hwnd,
            crate::tray::CALLBACK,
            0,
            ((1 << 16) | crate::tray::KEY_SELECT) as isize,
        );
        if IsWindowVisible(self.hwnd) == 0 {
            return Err("Tray selection did not show the window".into());
        }
        self.config.close_to_tray = true;
        SendMessageW(self.hwnd, WM_CLOSE, 0, 0);
        self.config.close_to_tray = false;
        if IsWindowVisible(self.hwnd) != 0 || IsWindow(self.hwnd) == 0 {
            return Err("Close-to-tray did not preserve the hidden window".into());
        }
        SendMessageW(
            self.hwnd,
            crate::tray::CALLBACK,
            0,
            ((1 << 16) | WM_LBUTTONUP) as isize,
        );
        if IsWindowVisible(self.hwnd) == 0 {
            return Err("Left click did not reopen the tray window".into());
        }
        self.tray.remove();
        self.local_addresses = "192.0.2.21".into();
        self.peers = vec![
            Peer::new("192.168.50.17".into()),
            Peer::new("192.168.50.20".into()),
        ];
        self.config.layout.screens.clear();
        for (i, (owner, name, x, w, h)) in [
            ("192.168.50.17", "Windows 7", -1920., 1920., 1080.),
            (seamless::LOCAL, "Windows 11", 0., 1440., 1600.),
            ("192.168.50.20", "Windows 10", 1440., 1920., 1080.),
        ]
        .into_iter()
        .enumerate()
        {
            let physical = Rect {
                x: 0.,
                y: 0.,
                width: w,
                height: h,
            };
            self.config.layout.screens.push(Screen {
                owner: owner.into(),
                id: "DISPLAY1".into(),
                physical,
                area: Rect {
                    x,
                    y: 0.,
                    ..physical
                },
                primary: true,
            });
            if i != 1 {
                let p = &mut self.peers[if i == 0 { 0 } else { 1 }];
                p.connected = true;
                p.local_ready = true;
                p.mode = "ready".into();
                p.name = name.into();
            }
        }
        self.config.layout.migrate_row();
        self.local_name = "Windows 11".into();
        self.config.source_enabled = true;
        // Capture the public example from the native UI with documentation addresses.
        let screenshot = self
            .snapshot
            .as_ref()
            .ok_or("Missing snapshot path")?
            .with_file_name("public-status.bmp");
        let previous_theme = self.config.theme;
        let previous_status = self.status.clone();
        self.config.theme = Theme::Hacker;
        self.colors = crate::theme::Palette::resolve(self.config.theme);
        let original_layout = self.config.layout.clone();
        let owners: Vec<_> = self.peers.iter().map(|p| p.owner.clone()).collect();
        for (peer, example) in self.peers.iter_mut().zip(["192.0.2.17", "192.0.2.20"]) {
            for screen in &mut self.config.layout.screens {
                if screen.owner == peer.owner {
                    screen.owner = example.into();
                }
            }
            peer.address = example.into();
            peer.owner = example.into();
        }
        self.status.clear();
        self.fit();
        self.snapshot_to(&screenshot)?;
        self.status = previous_status;
        self.config.layout = original_layout;
        for (peer, owner) in self.peers.iter_mut().zip(owners) {
            peer.address = owner.clone();
            peer.owner = owner;
        }
        self.config.theme = previous_theme;
        self.colors = crate::theme::Palette::resolve(previous_theme);
        self.source_event(seamless::Event::Stopped);
        self.sync_view();
        if self.value(SOURCE) != self.config.language.text("Включено")
            || !self.config.source_enabled
        {
            return Err("Остановка перехвата сбросила выбранную роль".into());
        }
        self.config.source_enabled = false;
        // Exercise actual mouse handlers: vertical movement cannot move a screen vertically.
        self.fit();
        let key = self.config.layout.screens[0].key();
        let (cx, cy, cw, ch) = self.card_rect(0);
        let x = self.px(cx + cw / 2);
        let y = self.px(cy + ch / 2);
        self.mouse_down(x, y);
        self.mouse_move(x, y + 400);
        if self.config.layout.screens.iter().any(|s| s.area.y != 0.) {
            return Err("Вертикальное перемещение экрана".into());
        }
        self.mouse_move(self.px(self.map_rect().0 + self.map_rect().2), y);
        self.mouse_up();
        if self.config.layout.screens.last().unwrap().key() != key {
            return Err("Перестановка экрана не изменила порядок".into());
        }
        for pair in self.config.layout.screens.windows(2) {
            if pair[0].area.overlap(pair[1].area) {
                return Err("Экраны перекрываются".into());
            }
        }
        self.command(EDIT_NAME, 0)?;
        if self.value(SCREEN_NAME) != "Windows 7" {
            return Err("Editor did not show the Windows 7 card's automatic name".into());
        }
        // A number-only edit must not freeze the old peer name across a reconnect.
        self.peers[0].name = "Updated peer".into();
        self.text(SCREEN_POSITION, "41");
        self.command(RENAME, 0)?;
        self.command(EDIT_NAME, 0)?;
        if self.config.screen_names.contains_key(&key) || self.value(SCREEN_NAME) != "Updated peer"
        {
            return Err("Saving an unchanged automatic name created a custom name".into());
        }
        self.peers[0].name = "Windows 7".into();
        if self.value(SCREEN_POSITION) != self.config.screen_number(&key).to_string() {
            return Err("Редактор не показывает номер выбранного экрана".into());
        }
        self.text(SCREEN_POSITION, "0");
        if self.command(RENAME, 0).is_ok()
            || self.config.layout.screens.last().unwrap().key() != key
        {
            return Err("Недопустимая позиция изменила схему".into());
        }
        self.text(SCREEN_POSITION, "42");
        self.text(SCREEN_NAME, "Рабочий компьютер");
        self.command(RENAME, 0)?;
        if self.config.screen_names.get(&key).map(String::as_str) != Some("Рабочий компьютер")
        {
            return Err("Название не сохранено".into());
        }
        if self.config.layout.screens.last().unwrap().key() != key
            || self.config.screen_number(&key) != 42
        {
            return Err("Номер изменил расположение или не сохранился".into());
        }
        let encoded = serde_json::to_vec(&self.config).map_err(|e| e.to_string())?;
        let decoded: Config = serde_json::from_slice(&encoded).map_err(|e| e.to_string())?;
        if decoded.layout.screens.last().unwrap().key() != key || decoded.screen_number(&key) != 42
        {
            return Err("Порядок не сохраняется в настройках".into());
        }
        self.command(EDIT_NAME, 0)?;
        let editor_path = self
            .snapshot
            .clone()
            .unwrap_or_else(|| self.report.with_extension("bmp"))
            .with_file_name("ui-screen-editor.bmp");
        self.snapshot_to(&editor_path)?;
        if self.value(SCREEN_NAME) != "Рабочий компьютер" {
            return Err("Editor did not preserve the custom screen name".into());
        }
        self.text(SCREEN_NAME, "");
        self.command(RENAME, 0)?;
        self.command(EDIT_NAME, 0)?;
        if self.config.screen_names.contains_key(&key) || self.value(SCREEN_NAME) != "Windows 7" {
            return Err("Clearing the custom name did not restore the automatic name".into());
        }
        self.command(CANCEL, 0)?;

        self.selected = 0;
        self.fit();
        self.status = "Проверка интерфейса · демонстрационные ПК, без сетевых подключений".into();
        self.clip_status = "Буфер выключен".into();
        self.sync_view();
        UpdateWindow(self.hwnd);
        let before = self.paint_requests;
        // Incoming statistics/report writes must not change any visible control or invalidate the canvas.
        for i in 0..1000 {
            self.apply_event(
                0,
                Event::InputStats {
                    sent: i,
                    received: i,
                    injected: i,
                    released: 0,
                    pending_release: 0,
                    simulated: true,
                },
            );
            self.mouse_move(self.px(80), self.px(90));
            self.sync_view();
        }
        if self.paint_requests != before {
            return Err("Лишняя перерисовка интерфейса в покое".into());
        }
        self.idle_verified = true;
        let path = self
            .snapshot
            .clone()
            .unwrap_or_else(|| self.report.with_extension("bmp"));
        self.snapshot_to(&path)?;
        self.discovery_snapshot = discovery::Snapshot {
            devices: vec![
                discovery::Found {
                    observed: None,
                    name: "DESKTOP-WIN7".into(),
                    system: "Windows 7".into(),
                    address: "192.168.50.17:48800".parse().unwrap(),
                },
                discovery::Found {
                    observed: None,
                    name: "DESKTOP-WIN10".into(),
                    system: "Windows 10".into(),
                    address: "192.168.50.20:48800".parse().unwrap(),
                },
            ],
            status: "Найдено компьютеров: 2".into(),
            ..discovery::Snapshot::default()
        };
        self.command(ADD, 0)?;
        if self.editor != Some(Editor::Discover) || IsWindowVisible(self.control(ADDRESS)) != 0 {
            return Err("Добавление не открыло автопоиск".into());
        }
        self.snapshot_to(&path.with_file_name("ui-discovery.bmp"))?;
        self.select_discovered(1)?;
        if self.value(ADDRESS) != "192.168.50.20" || self.value(PORT) != "48800" {
            return Err("Выбран неверный адрес найденного ПК".into());
        }
        let found = self.discovery_snapshot.devices.remove(1);
        if self.select_discovered(1).is_ok() {
            return Err("Разрешён выбор устаревшего результата поиска".into());
        }
        self.discovery_snapshot.devices.push(found);
        self.command(DISC_MANUAL, 0)?;
        if self.editor != Some(Editor::Add) {
            return Err("Нет ручного ввода IP".into());
        }
        self.snapshot_to(&path.with_file_name("ui-add.bmp"))?;
        self.discovery_verified = true;
        self.command(CANCEL, 0)?;
        self.settings_page = true;
        self.text(ADDRESS, "192.168.50.17");
        self.sync_view();
        // Native overlay creation/presentation is confined to offscreen fixture windows.
        crate::indication::verify(&path.with_file_name("ui-indication.bmp"))?;
        self.command(NOTIFY_TAB, 0)?;
        self.command(NOTICE_SYSTEM, 0)?;
        if !self.config.system_notice || self.config.transition_sound {
            return Err("Windows notice selected unexpected audio".into());
        }
        self.command(NOTICE_SOUND, 0)?;
        self.command(NOTICE_OFF, 0)?;
        if self.config.transition_indicators || !self.config.transition_sound {
            return Err("Sound must be independent".into());
        }
        self.command(PAUSE_BANNER, 0)?;
        if !self.config.pause_banner
            || !self.config.transition_sound
            || self.config.transition_indicators
        {
            return Err("Pause banner setting changed arrival indications".into());
        }
        self.command(PAUSE_BANNER, 0)?;
        self.command(NOTICE_SOUND, 0)?;
        self.command(NOTICE_KVM, 0)?;
        let saved = self.config.transition_indicators;
        self.config.transition_indicators = true;
        self.peers[0].mode = "receiving".into();
        self.apply_event(
            0,
            Event::InputArrival {
                token: 1,
                receiving: true,
            },
        );
        if self.toast_requests != 1 {
            return Err("Нет плашки на принимающем ПК после подтверждения".into());
        }
        self.command(NOTICE_OFF, 0)?;
        let token = self.indication_gate.begin(0, "late".into());
        self.apply_event(
            0,
            Event::InputArrival {
                token,
                receiving: true,
            },
        );
        self.local_notice_pending = Some("local".into());
        self.source_event(seamless::Event::LocalReady);
        if self.toast_requests != 1 || self.arrival_confirmations != 0 {
            return Err("Эффект при выключенной индикации".into());
        }
        self.clear_indication();
        self.command(NOTICE_KVM, 0)?;
        self.active = Some(0);
        self.peers[0].mode = "sending".into();
        self.apply_event(
            0,
            Event::InputArrival {
                token,
                receiving: false,
            },
        );
        if self.toast_requests != 1 || self.arrival_confirmations != 0 {
            return Err("Позднее подтверждение после выключения".into());
        }
        self.local_notice_pending = Some("Основной".into());
        self.source_event(seamless::Event::LocalReady);
        self.source_event(seamless::Event::LocalReady);
        if self.toast_requests != 2 {
            return Err("Локальный возврат не однократный".into());
        }
        self.active = None;
        self.peers[0].mode = "ready".into();
        self.config.transition_indicators = saved;
        self.clear_indication();
        self.indication_verified = true;
        self.snapshot_to(&path.with_file_name("ui-settings.bmp"))?;
        self.exercise_preferences(&path)?;

        self.settings_page = false;
        self.peers[0].connected = false;
        self.peers[0].pair_request = true;
        self.peers[0].code = Some("A42C 1F90 53B8 702D 9E16 C0A4".into());
        self.sync_view();
        if self.modal != Some(0) {
            return Err("Не показан запрос сопряжения".into());
        }
        self.command(TAB_SETTINGS, 0)?;
        if self.settings_page {
            return Err("Модальное окно не блокирует фон".into());
        }
        self.snapshot_to(&path.with_file_name("ui-pairing.bmp"))?;
        self.apply_event(0, Event::LocalApproved);
        self.sync_view();
        if self.modal != Some(0)
            || self.peers[0].code.is_none()
            || IsWindowEnabled(self.control(APPROVE)) != 0
        {
            return Err("Подтверждение скрыло запрос до ответа второго ПК".into());
        }
        // Failed pairing is a stable, non-actionable dialog, even after many UI ticks.
        self.apply_event(
            0,
            Event::Finished {
                reason: "Тест: соединение прервалось".into(),
                error: true,
            },
        );
        for _ in 0..100 {
            self.sync_view();
        }
        if self.modal != Some(0)
            || self.peers[0].code.is_some()
            || IsWindowEnabled(self.control(APPROVE)) != 0
        {
            return Err("Сбой сопряжения скрыл ошибку или оставил действующий код".into());
        }
        self.snapshot_to(&path.with_file_name("ui-pairing-failed.bmp"))?;
        if !self.peers[0].accepts_incoming() {
            return Err("Ошибка блокирует новое входящее соединение".into());
        }
        self.command(REJECT, 0)?;
        if self.peers[0].paused {
            return Err("Закрытие ошибки отключило повторное сопряжение".into());
        }
        self.peers[0].manual = true;
        self.apply_event(
            0,
            Event::Finished {
                reason: "Тест: TCP недоступен".into(),
                error: true,
            },
        );
        self.sync_view();
        if self.modal != Some(0) || self.peers[0].pair_error.is_none() {
            return Err("Ошибка подключения до кода не показана".into());
        }
        self.command(REJECT, 0)?;
        self.peers[0].manual = false;
        self.peers[0].connected = true;
        self.peers[0].local_ready = true;
        self.peers[0].mode = "ready".into();
        self.peers[0].paused = false;
        self.sync_view();
        self.pairing_ui_verified = true;
        // Trusted retry with a closing worker must not flash a manual request.
        let trusted_pin = "a".repeat(64);
        self.trust.as_mut().unwrap().remember(trust::Device {
            fingerprint: trusted_pin.clone(),
            address: self.peers[1].address.clone(),
            port: 48800,
            dial: true,
            name: "Windows 10".into(),
        })?;
        self.peers[1].pin = Some(trusted_pin.clone());
        self.peers[1].connected = false;
        self.automated = false;
        self.apply_event(
            1,
            Event::Pairing {
                code: "INVALID IF TRUSTED".into(),
                protocol: "test".into(),
                cipher: "test".into(),
                peer_fingerprint: trusted_pin,
            },
        );
        self.automated = true;
        self.sync_view();
        if self.modal.is_some() || self.peers[1].code.is_some() {
            return Err("Доверенное подключение показало код".into());
        }
        self.peers[1].paused = false;
        self.peers[1].connected = true;
        let forgotten = "b".repeat(64);
        self.trust.as_mut().unwrap().forget(&forgotten)?;
        self.peers[0].connected = false;
        self.peers[0].manual = false;
        self.peers[0].pin = None;
        self.peers[0].approved = false;
        self.automated = false;
        self.apply_event(
            0,
            Event::Pairing {
                code: "A42C 1F90 53B8 702D 9E16 C0A4".into(),
                peer_fingerprint: forgotten.clone(),
                protocol: "test".into(),
                cipher: "test".into(),
            },
        );
        self.automated = true;
        self.sync_view();
        if self.modal != Some(0)
            || self.peers[0].approved
            || self.peers[0].paused
            || !self.trust.as_ref().unwrap().revoked(&forgotten)
        {
            return Err("Повторное сопряжение было отвергнуто или автоматически разрешено".into());
        }
        self.snapshot_to(&path.with_file_name("ui-pair-again.bmp"))?;
        self.command(REJECT, 0)?;
        self.peers[0].connected = true;
        self.peers[0].paused = false;
        self.peers[0].pin = None;
        self.sync_view();
        // All peers remain accessible with pagination; there is no array of two connection slots.
        for n in 2..40 {
            self.peers.push(Peer::new(format!("192.168.1.{}", n + 10)));
        }
        for _ in 0..40 {
            self.command(NEXT, 0)?;
        }
        if self.visible_peer(0).is_none() || self.peer_scroll + self.peer_rows() < 40 {
            return Err("Список ПК обрезан".into());
        }
        self.peers.truncate(2);
        self.peer_scroll = 0;
        let layout = self.config.layout.clone();
        let address = self.peers[0].address.clone();
        let owner = self.peers[0].owner.clone();
        let pin = "1".repeat(64);
        self.trust.as_mut().unwrap().remember(trust::Device {
            fingerprint: pin.clone(),
            address: address.clone(),
            port: 48800,
            dial: true,
            name: "Windows 7".into(),
        })?;
        self.peers[0].pin = Some(pin.clone());
        self.forget(0)?;
        if self.visible_count() != 1
            || self.trust.as_ref().unwrap().known(&pin)
            || !self.trust.as_ref().unwrap().revoked(&pin)
        {
            return Err("Удаление устройства не отозвало доверие".into());
        }
        self.peers[0].address = address;
        self.peers[0].owner = owner;
        self.peers[0].connected = true;
        self.peers[0].local_ready = true;
        self.peers[0].mode = "ready".into();
        self.peers[0].paused = false;
        self.config.layout = layout;
        self.fit();
        self.status = "Проверка интерфейса · демонстрационные ПК, без сетевых подключений".into();
        self.exercise_responsive(&path)?;
        self.exercise_languages(&path)?;
        self.exercise_shortcuts_transfer(&path)?;
        self.peers[0].sent = 0;
        self.peers[0].received = 0;
        self.peers[0].injected = 0;
        self.sync_view();
        Ok(())
    }
}

impl Ui {
    unsafe fn exercise_shortcuts_transfer(&mut self, path: &std::path::Path) -> Result<(), String> {
        let original = self.config.clone();
        let settings_page = self.settings_page;
        self.settings_page = true;
        self.command(NAVIGATION, 0)?;
        let (cx, cy, cw, ch) = self.card_rect(0);
        let point = (self.px(cx + cw / 2) as isize) | ((self.px(cy + ch / 2) as isize) << 16);
        for (mode, policy, opens) in [
            (MODE_OFF, CLICK_ALWAYS, true),
            (NAV_ENABLED, CLICK_PER_SCREEN, false),
            (MODE_DIRECT, CLICK_PER_SCREEN, true),
            (MODE_OFF, CLICK_PER_SCREEN, false),
            (MODE_DIRECT, CLICK_NEVER, false),
        ] {
            self.command(NAVIGATION, 0)?;
            self.command(mode, 0)?;
            self.sync_view();
            if IsWindowVisible(self.control(policy)) == 0 {
                return Err("Double-click setting is hidden".into());
            }
            self.command(policy, 0)?;
            self.command(TAB_STATUS, 0)?;
            for event in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP] {
                SendMessageW(self.hwnd, event, 0, point);
            }
            if (self.editor == Some(Editor::Rename)) != opens {
                return Err(format!(
                    "Unexpected double-click result for {mode}/{policy}"
                ));
            }
            if !opens {
                self.sync_view();
                if IsWindowVisible(self.control(EDIT_NAME)) == 0 {
                    return Err("Edit screen button is hidden".into());
                }
                self.command(EDIT_NAME, 0)?;
                if self.editor != Some(Editor::Rename) {
                    return Err("Selected card cannot be opened with its button".into());
                }
            }
            self.command(CANCEL, 0)?;
        }
        self.command(NAVIGATION, 0)?;
        self.command(CLICK_PER_SCREEN, 0)?;
        self.command(NAV_ENABLED, 0)?;
        let general = self.config.navigation.clone();
        self.set_shortcut(NAV_NEXT, Some(self.config.navigation.previous));
        if self.command(NAV_SAVE, 0).is_ok() || self.config.navigation != general {
            return Err("Duplicate shortcuts changed live preferences".into());
        }
        self.set_shortcut(NAV_NEXT, Some(self.config.navigation.next));
        self.command(NAV_SAVE, 0)?;
        if !self.config.navigation.enabled {
            return Err("Navigation toggle did not persist".into());
        }
        let key = self.config.layout.screens[0].key();
        self.selected_screen = Some(key.clone());
        self.command(MODE_DIRECT, 0)?;
        self.sync_view();
        let direct = crate::navigation::Shortcut {
            modifiers: 6,
            key: 112,
        };
        let index = self
            .picker_rows
            .iter()
            .position(|(k, _)| k == &key)
            .ok_or("Missing screen picker row")?;
        SendMessageW(self.control(SCREEN_LIST), CB_SETCURSEL, index, 0);
        self.command(SCREEN_LIST, CBN_SELCHANGE as u16)?;
        self.set_shortcut(DIRECT_KEY, Some(direct));
        self.command(NAV_SAVE, 0)?;
        self.command(EDIT_NAME, 0)?;
        self.sync_view();
        if IsWindowVisible(self.control(SCREEN_SHORTCUT)) != 0 {
            return Err("Card shortcut editor must be opt-in".into());
        }
        self.set_shortcut(SCREEN_SHORTCUT, None);
        self.command(RENAME, 0)?;
        if self.config.navigation.screens.get(&key) != Some(&direct) {
            return Err("Renaming cleared the shortcut".into());
        }
        self.command(MODE_OFF, 0)?;
        if self.config.navigation.enabled {
            return Err("Navigation is still enabled".into());
        }
        self.command(MODE_DIRECT, 0)?;
        self.command(CARD_EDIT, 0)?;
        for (language, code) in [(Language::English, "en"), (Language::Russian, "ru")] {
            self.config.language = language;
            self.refresh_language();
            self.command(NAVIGATION, 0)?;
            self.snapshot_to(&path.with_file_name(format!("ui-shortcuts-{code}.bmp")))?;
            self.command(CANCEL, 0)?;
            self.command(EDIT_NAME, 0)?;
            self.snapshot_to(&path.with_file_name(format!("ui-screen-shortcut-{code}.bmp")))?;
            self.command(CANCEL, 0)?;
            self.command(TRANSFER, 0)?;
            self.snapshot_to(&path.with_file_name(format!("ui-transfer-{code}.bmp")))?;
            self.command(CANCEL, 0)?;
        }
        self.command(EDIT_NAME, 0)?;
        self.command(SHORTCUT_CLEAR, 0)?;
        self.command(RENAME, 0)?;
        if self.config.navigation.screens.contains_key(&key) {
            return Err("Clear shortcut failed".into());
        }
        self.config.navigation.screens.insert(key, direct);
        let export = path.with_file_name("settings-export-071.json");
        crate::settings_transfer::export(&self.config, &export)?;
        let imported = crate::settings_transfer::import(&export)?;
        if imported.navigation != self.config.navigation {
            return Err("Shortcut export changed bindings".into());
        }
        let old_path = std::mem::replace(
            &mut self.config_path,
            path.with_file_name("settings-import-071.json"),
        );
        let peers = std::mem::take(&mut self.peers);
        let trust = self.trust.as_ref().map(|s| {
            s.devices
                .iter()
                .map(|d| d.fingerprint.clone())
                .collect::<Vec<_>>()
        });
        let running = self.running;
        self.import_settings(imported)?;
        if self.config.language != Language::Russian
            || !self.config.navigation.enabled
            || !self
                .config_path
                .with_extension("before-import.json")
                .exists()
            || Config::load(&self.config_path)?.navigation != self.config.navigation
            || trust
                != self.trust.as_ref().map(|s| {
                    s.devices
                        .iter()
                        .map(|d| d.fingerprint.clone())
                        .collect::<Vec<_>>()
                })
        {
            return Err("Import did not preserve preferences, backup or local trust".into());
        }
        self.config_path = old_path;
        self.peers = peers;
        self.running = running;
        self.config = original;
        self.crossing_draft = self.config.hotkeys.crossing;
        self.clip_enabled = self.config.clipboard_enabled;
        self.settings_page = settings_page;
        self.status = "Проверка интерфейса · демонстрационные ПК, без сетевых подключений".into();
        self.fit();
        self.refresh_theme();
        self.refresh_language();
        self.shortcuts_transfer_verified = true;
        Ok(())
    }
    unsafe fn exercise_languages(&mut self, path: &std::path::Path) -> Result<(), String> {
        let language = self.config.language;
        let settings_page = self.settings_page;
        let mut window: RECT = zeroed();
        GetWindowRect(self.hwnd, &mut window);
        let key = self.config.layout.screens[0].key();
        let old_name = self
            .config
            .screen_names
            .insert(key.clone(), "Настройки".into());
        let fields = [SCREEN_NAME, ADDRESS, PORT, SCREEN_POSITION].map(|id| (id, self.value(id)));
        self.text(SCREEN_NAME, "Настройки");
        self.text(ADDRESS, "192.168.50.17");
        self.text(PORT, "48800");
        self.text(SCREEN_POSITION, "42");
        for (id, expected, code) in [
            (LANGUAGE_EN, Language::English, "en"),
            (LANGUAGE_RU, Language::Russian, "ru"),
        ] {
            self.command(APPEARANCE, 0)?;
            self.command(id, 0)?;
            if self.config.language != expected
                || self.value(TAB_SETTINGS) != expected.text("Настройки")
                || self.value(SCREEN_NAME) != "Настройки"
                || self.value(ADDRESS) != "192.168.50.17"
                || self.value(PORT) != "48800"
                || self.value(SCREEN_POSITION) != "42"
                || self.screen_name(&self.config.layout.screens[0]) != "Настройки"
            {
                return Err("Смена языка изменила данные или оставила старые кнопки".into());
            }
            self.snapshot_to(&path.with_file_name(format!("ui-language-{code}.bmp")))?;
            self.command(CANCEL, 0)?;
            self.settings_page = false;
            self.snapshot_to(&path.with_file_name(format!("ui-status-{code}.bmp")))?;
            self.settings_page = true;
            for (width, height, size) in [(MIN_WIDTH, MIN_HEIGHT, "compact"), (1600, 900, "wide")] {
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: self.px(width),
                    bottom: self.px(height),
                };
                AdjustWindowRectEx(&mut r, GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32, 0, 0);
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    0,
                    0,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                self.sync_view();
                let (left, body_width) = self.settings_rect();
                if left < self.rail() || left + body_width > self.width {
                    return Err("Настройки не ограничены по ширине".into());
                }
                for section in TABS {
                    self.command(section, 0)?;
                    self.sync_view();
                    let mut visible = Vec::new();
                    for (_, control) in &self.controls {
                        if IsWindowVisible(*control) == 0 {
                            continue;
                        }
                        let mut r: RECT = zeroed();
                        GetWindowRect(*control, &mut r);
                        for previous in &visible {
                            let mut overlap: RECT = zeroed();
                            if IntersectRect(&mut overlap, &r, previous) != 0 {
                                return Err("Кнопки настроек перекрываются".into());
                            }
                        }
                        visible.push(r);
                    }
                    self.snapshot_to(
                        &path.with_file_name(format!("ui-settings-{code}-{size}-{section}.bmp")),
                    )?;
                }
                self.snapshot_to(&path.with_file_name(format!("ui-settings-{code}-{size}.bmp")))?;
            }
        }
        SetWindowPos(
            self.hwnd,
            null_mut(),
            0,
            0,
            window.right - window.left,
            window.bottom - window.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if let Some(name) = old_name {
            self.config.screen_names.insert(key, name);
        } else {
            self.config.screen_names.remove(&key);
        }
        for (id, value) in fields {
            self.text(id, &value);
        }
        self.config.language = language;
        self.settings_page = settings_page;
        self.refresh_language();
        self.localization_verified = true;
        Ok(())
    }
    unsafe fn exercise_preferences(&mut self, path: &std::path::Path) -> Result<(), String> {
        let original = self.config.theme;
        let blocked = self.config.block_local_input;
        self.command(LOCAL_INPUT, 0)?;
        self.command(BLOCK_LOCAL_INPUT, 0)?;
        if self.config.block_local_input == blocked {
            return Err("Блокировка местного ввода не изменилась".into());
        }
        self.snapshot_to(&path.with_file_name("ui-local-input-blocked.bmp"))?;
        self.command(BLOCK_LOCAL_INPUT, 0)?;
        if self.config.block_local_input != blocked {
            return Err("Блокировка местного ввода не отключилась".into());
        }
        self.snapshot_to(&path.with_file_name("ui-local-input.bmp"))?;
        self.command(CANCEL, 0)?;
        self.command(APPEARANCE, 0)?;
        for (theme, name) in [
            (THEME_FIRST + 1, "ui-appearance-light.bmp"),
            (THEME_FIRST + 2, "ui-appearance-dark.bmp"),
        ] {
            self.command(theme, 0)?;
            self.sync_view();
            if self.colors.light != (theme == THEME_FIRST + 1) {
                return Err("Настройка оформления не применена".into());
            }
            self.snapshot_to(&path.with_file_name(name))?;
        }
        for (index, (expected, ..)) in crate::theme::THEMES.iter().enumerate() {
            SendMessageW(self.control(THEME_LIST), CB_SETCURSEL, index, 0);
            self.command(THEME_LIST, CBN_SELCHANGE as u16)?;
            if *expected == Theme::Hacker {
                self.snapshot_to(&path.with_file_name("ui-terminal-appearance.bmp"))?;
                self.command(TAB_STATUS, 0)?;
                self.snapshot_to(&path.with_file_name("ui-terminal-status.bmp"))?;
                self.command(APPEARANCE, 0)?;
            }
            if self.config.theme != *expected {
                return Err("Theme list does not match the gallery".into());
            }
        }
        self.command(THEME_FIRST, 0)?;
        if self.config.theme != Theme::System
            || self.colors != crate::theme::Palette::resolve(Theme::System)
        {
            return Err("Системная тема не применена".into());
        }
        self.command(CANCEL, 0)?;
        self.settings_page = false;
        for (theme, name) in [
            (Theme::Light, "ui-status-light-text.bmp"),
            (Theme::Dark, "ui-status-dark-text.bmp"),
        ] {
            self.config.theme = theme;
            self.refresh_theme();
            self.snapshot_to(&path.with_file_name(name))?;
        }
        self.peers[0].connected = false;
        self.peers[1].connected = true;
        self.sync_view();
        if self.visible_peer(0) != Some(1) || self.visible_peer(1) != Some(0) {
            return Err("Список не поднял подключённый ПК".into());
        }
        let mut tool = TTTOOLINFOW {
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            hwnd: self.hwnd,
            uId: self.control(ROW_ACTION) as usize,
            ..zeroed()
        };
        if SendMessageW(
            self.tooltip,
            TTM_GETTOOLINFOW,
            0,
            (&mut tool as *mut TTTOOLINFOW) as isize,
        ) == 0
            || tool.uFlags & TTF_IDISHWND == 0
        {
            return Err(format!(
                "Нативная подсказка кнопки не зарегистрирована: window={}, tools={}",
                !self.tooltip.is_null(),
                SendMessageW(self.tooltip, TTM_GETTOOLCOUNT, 0, 0)
            ));
        }
        self.tooltip_text(self.control(ROW_ACTION));
        if !String::from_utf16_lossy(&self.tooltip_buffer).contains(&self.peers[1].address) {
            return Err("Подсказка указывает на другой ПК после сортировки".into());
        }
        self.peers[0].connected = true;
        self.config.theme = original;
        self.settings_page = true;
        self.refresh_theme();
        self.command(NAVIGATION, 0)?;
        for theme in [Theme::Light, Theme::Dark] {
            self.config.theme = theme;
            self.refresh_theme();
            let ctrl = self.control(RETURN);
            let mut rect: RECT = zeroed();
            GetClientRect(ctrl, &mut rect);
            let dc = GetDC(ctrl);
            let surface = Surface::new(dc, rect.right, rect.bottom).ok_or("Нет буфера hotkey")?;
            SendMessageW(
                ctrl,
                WM_PRINT,
                surface.dc as usize,
                (PRF_CLIENT | PRF_ERASEBKGND) as isize,
            );
            let mut text_pixels = 0;
            for y in 0..rect.bottom {
                for x in 0..rect.right {
                    if GetPixel(surface.dc, x, y) == self.colors.text {
                        text_pixels += 1;
                    }
                }
            }
            ReleaseDC(ctrl, dc);
            if GetPixel(surface.dc, rect.right - 1, rect.bottom - 1) != self.colors.field
                || text_pixels < 10
            {
                return Err("Поле сочетания клавиш не отрисовано после смены темы".into());
            }
        }
        self.config.theme = original;
        self.refresh_theme();
        self.preferences_verified = true;
        Ok(())
    }
    unsafe fn exercise_responsive(&mut self, path: &std::path::Path) -> Result<(), String> {
        let original = (self.width, self.height);
        let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
        if style & WS_THICKFRAME == 0 || style & WS_MAXIMIZEBOX == 0 {
            return Err("Окно не поддерживает изменение размера и восстановление".into());
        }
        for (width, height, name) in [
            (MIN_WIDTH, MIN_HEIGHT, "ui-compact.bmp"),
            (1200, 850, "ui-wide.bmp"),
        ] {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: self.px(width),
                bottom: self.px(height),
            };
            AdjustWindowRectEx(
                &mut rect,
                style,
                0,
                GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32,
            );
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            self.sync_view();
            for (_, control) in &self.controls {
                if IsWindowVisible(*control) == 0 {
                    continue;
                }
                let mut r: RECT = zeroed();
                GetWindowRect(*control, &mut r);
                let mut pt = POINT {
                    x: r.left,
                    y: r.top,
                };
                ScreenToClient(self.hwnd, &mut pt);
                if pt.x < 0
                    || pt.y < 0
                    || pt.x + r.right - r.left > self.px(self.width) + 1
                    || pt.y + r.bottom - r.top > self.px(self.height) + 1
                {
                    return Err("Элемент интерфейса вышел за границы окна".into());
                }
            }
            self.snapshot_to(&path.with_file_name(name))?;
            if width == MIN_WIDTH {
                self.settings_page = true;
                self.snapshot_to(&path.with_file_name("ui-settings-compact.bmp"))?;
                self.settings_page = false;
            }
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: self.px(original.0),
            bottom: self.px(original.1),
        };
        AdjustWindowRectEx(
            &mut rect,
            style,
            0,
            GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32,
        );
        SetWindowPos(
            self.hwnd,
            null_mut(),
            0,
            0,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let layout = self.config.layout.clone();
        let key = self.config.layout.screens[0].key();
        let (x, y, w, h) = self.card_rect(0);
        self.mouse_down(self.px(x + w / 2), self.px(y + h / 2));
        self.mouse_move(self.px(self.width - 64), self.px(y + h / 2));
        self.snapshot_to(&path.with_file_name("ui-drag.bmp"))?;
        self.cancel_drag();
        if self.config.layout.screens[0].key() != key {
            return Err("Отмена перетаскивания изменила порядок".into());
        }
        for i in 3..40 {
            let mut screen = self.config.layout.screens[0].clone();
            screen.id = format!("DISPLAY{i}");
            self.config.layout.screens.push(screen);
        }
        self.config.layout.pack_row();
        self.fit();
        let initial_card = self.card_rect(0);
        let map = self.map_rect();
        let mut cursor = POINT {
            x: self.px(map.0 + 30),
            y: self.px(map.1 + 30),
        };
        ClientToScreen(self.hwnd, &mut cursor);
        let at = ((cursor.y as u16 as usize) << 16) | (cursor.x as u16 as usize);
        let wheel = ((-120i16 as u16 as usize) << 16) as WPARAM;
        for _ in 0..100 {
            SendMessageW(self.hwnd, WM_MOUSEWHEEL, wheel, at as LPARAM);
        }
        let last = self.card_rect(39);
        if last.0 < map.0
            || last.0 + last.2 > map.0 + map.2
            || (last.2, last.3) != (initial_card.2, initial_card.3)
        {
            return Err("Прокрутка обрезала ряд или изменила размер карточек".into());
        }
        self.snapshot_to(&path.with_file_name("ui-many-screens.bmp"))?;
        self.config.layout = layout.clone();
        self.fit();
        self.selected_screen = None;
        self.config.layout.screens.truncate(1);
        self.fit();
        self.snapshot_to(&path.with_file_name("ui-one-screen.bmp"))?;
        self.config.layout = layout;
        self.fit();
        self.responsive_verified = true;
        if self.reporter.is_some() {
            return Err("Запись отчётов включена без запроса".into());
        }
        let original_report = self.report.clone();
        self.report = original_report.with_extension("manual.json");
        self.command(NETWORK_TAB, 0)?;
        self.sync_view();
        for id in [STARTUP_ADD, STARTUP_REMOVE] {
            if IsWindowVisible(self.control(id)) == 0 || self.value(id).is_empty() {
                return Err("Missing startup action on General".into());
            }
        }
        if IsWindowVisible(self.control(EXPORT_REPORT)) == 0 {
            return Err("Нет кнопки экспорта отчёта".into());
        }
        // Exercise the normal async export with only a project test path and a temporary trust store.
        self.automated = false;
        let result = self.command(EXPORT_REPORT, 0);
        self.automated = true;
        result?;
        if !self
            .reporter
            .as_ref()
            .is_some_and(|w| w.flush(Duration::from_secs(2)))
        {
            return Err("Экспорт не завершился".into());
        }
        self.tick();
        let before = std::fs::read(&self.report).map_err(|e| e.to_string())?;
        let before_time = std::fs::metadata(&self.report)
            .and_then(|m| m.modified())
            .map_err(|e| e.to_string())?;
        for i in 0..1000 {
            self.apply_event(
                0,
                Event::InputStats {
                    sent: i,
                    received: i,
                    injected: i,
                    released: 0,
                    pending_release: 0,
                    simulated: true,
                },
            );
            self.tick();
        }
        if self.export_pending
            || self
                .reporter
                .as_ref()
                .is_some_and(|w| !w.flush(Duration::ZERO))
            || std::fs::read(&self.report).map_err(|e| e.to_string())? != before
            || std::fs::metadata(&self.report)
                .and_then(|m| m.modified())
                .map_err(|e| e.to_string())?
                != before_time
        {
            return Err("Отчёт обновился без нового запроса".into());
        }
        self.reporter.take();
        self.report = original_report;
        self.settings_page = false;
        self.manual_report_verified = true;
        self.status = "Проверены интерфейс, сопряжение и сохранение отчёта по кнопке".into();
        Ok(())
    }
}
