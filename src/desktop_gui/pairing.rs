use super::*;

impl Ui {
    pub(super) fn start_listener(&mut self) -> Result<(), String> {
        if self.automated || !self.running || self.trust.is_none() {
            return Ok(());
        }
        if self.listener.is_none() {
            self.listener_retry = Instant::now() + Duration::from_secs(3);
            let listener =
                TcpListener::bind((Ipv4Addr::UNSPECIFIED, self.config.port)).map_err(|e| {
                    self.listener_error = if e.raw_os_error() == Some(10048) {
                        format!(
                            "Порт {} занят. Закройте другую копию ScreenLink.",
                            self.config.port
                        )
                    } else {
                        format!("Порт {}: {e}", self.config.port)
                    };
                    self.port_owners = crate::instance::port_owners(self.config.port);
                    if let Some(owner) = self.port_owners.first() {
                        self.listener_error = format!(
                            "Порт {} занят: {} (PID {}). Закройте эту программу.",
                            self.config.port,
                            if owner.executable.is_empty() {
                                "процесс"
                            } else {
                                &owner.executable
                            },
                            owner.pid
                        );
                    }
                    self.listener_error.clone()
                })?;
            listener.set_nonblocking(true).map_err(|e| e.to_string())?;
            self.listener = Some(listener);
            self.listener_error.clear();
            self.port_owners.clear();
        }
        if let Some(d) = &self.discovery {
            d.advertise(self.config.port);
        } else {
            self.discovery = Some(discovery::Service::start(
                self.config.port,
                self.local_name.clone(),
            ));
        }
        self.update_discovery_targets();
        Ok(())
    }
    pub(super) fn update_discovery_targets(&self) {
        if let Some(d) = &self.discovery {
            d.set_targets(self.peers.iter().filter_map(|p| p.address.parse().ok()));
        }
    }
    pub(super) fn poll_discovery(&mut self) {
        let Some(service) = &self.discovery else {
            return;
        };
        let snapshot = service.snapshot();
        self.local_addresses = snapshot
            .local_addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("   ·   ");
        if snapshot == self.discovery_snapshot {
            return;
        }
        if self.editor == Some(Editor::Discover) {
            // Keep existing buttons attached to the same address while this dialog is open.
            // Expired entries stay in place, disabled, until Refresh/reopen.
            for found in &snapshot.devices {
                if let Some(old) = self
                    .discovery_rows
                    .iter_mut()
                    .find(|old| old.address == found.address)
                {
                    *old = found.clone();
                } else {
                    self.discovery_rows.push(found.clone());
                }
            }
            self.last_view.clear();
        }
        self.discovery_snapshot = snapshot;
    }
    pub(super) unsafe fn select_discovered(&mut self, row: usize) -> Result<(), String> {
        let found = self
            .discovery_rows
            .get(self.discovery_page + row)
            .ok_or("Компьютер больше не доступен")?;
        if !self.discovery_snapshot.devices.contains(found) {
            return Err("Компьютер больше не отвечает. Обновите список.".into());
        }
        self.text(ADDRESS, &found.address.ip().to_string());
        self.text(PORT, &found.address.port().to_string());
        Ok(())
    }
    pub(super) fn network_tick(&mut self) {
        if self.automated || !self.running {
            return;
        }
        if self.listener.is_none() && Instant::now() >= self.listener_retry {
            match self.start_listener() {
                Ok(()) => self.status = "Приём соединений восстановлен".into(),
                Err(error) => self.status = error,
            }
        }
        // Accept at most one socket per UI tick; handshakes run on worker threads.
        if let Some(Ok((socket, std::net::SocketAddr::V4(address)))) =
            self.listener.as_ref().map(TcpListener::accept)
        {
            let ip = address.ip().to_string();
            if crate::lan::is_lan_ip(*address.ip())
                && !self
                    .peers
                    .iter()
                    .any(|p| p.address == ip && p.session.is_some())
            {
                if let Some(store) = &self.trust {
                    if let Ok(session) = Session::accepted(socket, store.identity.clone()) {
                        let i = self
                            .peers
                            .iter()
                            .position(|p| p.address == ip && p.session.is_none())
                            .or_else(|| {
                                self.peers
                                    .iter()
                                    .position(|p| p.address.is_empty() && p.session.is_none())
                            })
                            .unwrap_or_else(|| {
                                self.peers.push(Peer::new(ip.clone()));
                                self.peers.len() - 1
                            });
                        let p = &mut self.peers[i];
                        if p.address.is_empty() {
                            p.paused = false;
                        }
                        if !p.accepts_incoming() {
                            session.stop();
                        } else {
                            p.address = ip.clone();
                            p.owner = ip;
                            p.session = Some(session);
                            p.dial = false;
                            p.manual = false;
                            p.approved = false;
                            p.remember = false;
                            p.pair_error = None;
                            p.code = None;
                            p.status = "Проверяем защищённое соединение…".into();
                        }
                    }
                }
            }
        }
        for i in 0..self.peers.len() {
            let p = &self.peers[i];
            if p.session.is_none()
                && !p.paused
                && p.available_after_stop(&self.discovery_snapshot.devices)
                && !p.pair_request
                && p.dial
                && p.retry <= Instant::now()
                && p.pin
                    .as_ref()
                    .is_some_and(|pin| self.trust.as_ref().is_some_and(|s| s.known(pin)))
            {
                if let Err(e) = self.connect_peer(i, false) {
                    self.peers[i].status = e;
                    self.peers[i].retry = Instant::now() + Duration::from_secs(5);
                }
            }
        }
    }
    pub(super) fn connect_peer(&mut self, i: usize, manual: bool) -> Result<(), String> {
        let store = self.trust.as_ref().ok_or("Хранилище доверия недоступно")?;
        let p = &mut self.peers[i];
        let ip = p
            .address
            .parse::<Ipv4Addr>()
            .map_err(|_| "Введите IPv4 компьютера")?;
        p.session = Some(Session::connect(
            SocketAddrV4::new(ip, p.port),
            store.identity.clone(),
        )?);
        p.dial = true;
        p.manual = manual;
        p.remote_stopped = None;
        p.paused = false;
        p.approved = false;
        p.remember = false;
        p.code = None;
        p.pair_request = false;
        p.pair_error = None;
        p.status = "Подключаемся…".into();
        self.running = true;
        Ok(())
    }
    pub(super) fn pairing_event(&mut self, i: usize, event: &Event) {
        if self.automated {
            return;
        }
        match event {
            Event::Pairing {
                peer_fingerprint, ..
            } => {
                let duplicate = self.peers.iter().enumerate().any(|(n, p)| {
                    n != i && p.connected && p.pin.as_ref() == Some(peer_fingerprint)
                });
                let p = &mut self.peers[i];
                let decision = self
                    .trust
                    .as_ref()
                    .map_or(trust::Decision::Reject, |store| {
                        store.decision(peer_fingerprint, p.pin.as_deref(), p.manual)
                    });
                // Address is only a route. Never transfer trust when its certificate changes.
                let changed = p.pin.as_ref().is_some_and(|pin| pin != peer_fingerprint);
                p.pin = Some(peer_fingerprint.clone());
                if duplicate || decision == trust::Decision::Reject {
                    p.send(Command::Reject);
                    p.paused = true;
                    p.code = None;
                    p.pair_request = false;
                    p.status =
                        "Автоподключение отклонено. Для нового сопряжения нажмите «Подключить»."
                            .into();
                } else if decision == trust::Decision::Trusted {
                    // A trusted reconnect must never surface a manual comparison dialog,
                    // including when its command queue closes between these two events.
                    p.pair_request = false;
                    p.code = None;
                    p.approved = p.send(Command::Approve);
                    if !p.approved {
                        p.paused = true;
                        if let Some(s) = &p.session {
                            s.stop();
                        }
                    }
                    p.status = "Доверенное устройство · проверяем связь".into();
                } else {
                    p.status = if self
                        .trust
                        .as_ref()
                        .is_some_and(|store| store.revoked(peer_fingerprint))
                    {
                        "Ранее забытое устройство. Сравните код для нового разрешения."
                    } else if changed {
                        "Сертификат изменился. Сравните новый код."
                    } else {
                        "Новое устройство · сравните код"
                    }
                    .into();
                }
            }
            Event::Connected => {
                let p = &self.peers[i];
                if p.remember {
                    if let (Some(store), Some(pin)) = (&mut self.trust, p.pin.clone()) {
                        let device = trust::Device {
                            fingerprint: pin,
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
                let p = &self.peers[i];
                if !self.config.source_enabled
                    && (p.remember
                        || p.pin
                            .as_ref()
                            .is_some_and(|pin| self.trust.as_ref().is_some_and(|s| s.known(pin))))
                {
                    p.send(Command::AllowInput(true));
                }
                self.settings();
            }
            Event::Finished { .. } => {
                let p = &mut self.peers[i];
                p.retry = Instant::now() + Duration::from_secs(5);
                p.code = None;
                p.approved = false;
                p.remember = false;
            }
            _ => (),
        }
    }
    pub(super) fn forget(&mut self, i: usize) -> Result<(), String> {
        // Stop first even when disk persistence fails, then report the save failure clearly.
        self.peers[i].paused = true;
        self.stop_peer(i);
        if let Some(pin) = self.peers[i].pin.clone() {
            self.trust
                .as_mut()
                .ok_or("Хранилище доверия недоступно")?
                .forget(&pin)?;
        }
        self.peers[i].pin = None;
        self.peers[i].code = None;
        self.peers[i].pair_request = false;
        self.peers[i].pair_error = None;
        self.peers[i].remember = false;
        self.peers[i].status =
            "Устройство забыто. Для связи потребуется новое подтверждение.".into();
        let owner = self.peers[i].owner.clone();
        self.peers[i].address.clear();
        self.peers[i].owner.clear();
        self.peer_scroll = self
            .peer_scroll
            .min(self.visible_count().saturating_sub(1) / self.peer_rows() * self.peer_rows());
        if self.drag.take().is_some() {
            unsafe {
                ReleaseCapture();
            }
        }
        self.config.layout.screens.retain(|s| s.owner != owner);
        if self
            .selected_screen
            .as_ref()
            .is_some_and(|key| !self.config.layout.screens.iter().any(|s| &s.key() == key))
        {
            self.selected_screen = None;
        }
        self.config.layout.pack_row();
        self.fit();
        self.settings();
        self.update_source();
        self.status = "Доверие удалено; автоматическое подключение запрещено".into();
        Ok(())
    }
    pub(super) unsafe fn set_source(&mut self, enabled: bool) -> Result<(), String> {
        self.end_all();
        if enabled {
            if self
                .peers
                .iter()
                .any(|p| p.mode == "receiving" || p.mode == "stopping")
            {
                return Err("Дождитесь возврата управления и повторите".into());
            }
            for p in &self.peers {
                if p.connected {
                    p.send(Command::AllowInput(false));
                }
            }
            if self.source.is_none() && !self.automated && input_available() {
                self.source = Some(Source::start(
                    self.config.layout.clone(),
                    self.ready(),
                    self.config.hotkeys,
                    self.config.navigation.clone(),
                    self.transitions_paused,
                    self.hwnd as usize,
                )?);
            }
        } else {
            self.source.take();
            for p in &self.peers {
                if p.connected {
                    p.send(Command::AllowInput(true));
                }
            }
        }
        self.config.source_enabled = enabled;
        self.source_error.clear();
        self.source_retry = Instant::now();
        self.settings();
        self.status = if enabled && self.transitions_paused {
            "Переходы приостановлены"
        } else if enabled {
            "Переходы включены: удерживайте модификатор и ведите мышь за край."
        } else {
            "Этот компьютер принимает ввод от доверенных устройств."
        }
        .into();
        Ok(())
    }
}

impl Peer {
    fn available_after_stop(&self, devices: &[discovery::Found]) -> bool {
        self.remote_stopped.is_none_or(|stopped| {
            devices.iter().any(|d| {
                d.address.ip().to_string() == self.address
                    && d.address.port() == self.port
                    && d.observed.is_some_and(|seen| seen > stopped)
            })
        })
    }

    pub(super) fn accepts_incoming(&self) -> bool {
        !self.paused && (!self.pair_request || self.pair_error.is_some())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_pairing_can_retry_but_explicit_rejection_stays_blocked() {
        let mut peer = Peer::new("192.168.50.17".into());
        assert!(peer.accepts_incoming());
        peer.pair_request = true;
        assert!(!peer.accepts_incoming());
        peer.pair_error = Some("Timeout".into());
        assert!(peer.accepts_incoming());
        peer.paused = true;
        assert!(!peer.accepts_incoming());
    }
    #[test]
    fn explicit_stop_waits_for_a_new_announcement() {
        let mut peer = Peer::new("192.168.50.20".into());
        assert!(peer.available_after_stop(&[]));
        let stopped = Instant::now();
        peer.remote_stopped = Some(stopped);
        assert!(!peer.available_after_stop(&[]));
        let mut found = discovery::Found {
            name: "test".into(),
            system: "Windows 10".into(),
            address: "192.168.50.20:48800".parse().unwrap(),
            observed: Some(stopped - Duration::from_secs(1)),
        };
        assert!(!peer.available_after_stop(&[found.clone()]));
        found.observed = Some(stopped + Duration::from_secs(1));
        assert!(peer.available_after_stop(&[found]));
    }
}
