//! Consent and ownership for one input stream. TLS pairing alone never enables input.
use crate::{
    input::{self, Mode, Packet, Runtime, Stats},
    lan::{Event, Wire},
};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

pub const READY: u8 = 10;
pub const START: u8 = 11;
pub const STARTED: u8 = 12;
pub const END: u8 = 13;
pub const ENDED: u8 = 14;
pub const ARRIVE: u8 = 15;
pub const ARRIVED: u8 = 16;
pub const PAUSE_BANNER: u8 = 17;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Requesting,
    Sending,
    Receiving,
    Stopping,
}
pub struct Link {
    state: State,
    local_ready: bool,
    peer_ready: bool,
    runtime: Option<Runtime>,
    simulated: bool,
    external: bool,
    controller_pulse: Instant,
    events: SyncSender<Event>,
    sent: u64,
    received: u64,
    totals: Stats,
    last_stats: Instant,
    expected_arrival: Option<u64>,
    block_local: bool,
    receive_hotkeys: crate::config::Hotkeys,
}
impl Link {
    pub fn new(simulated: bool, events: SyncSender<Event>) -> Self {
        Self {
            state: State::Idle,
            local_ready: false,
            peer_ready: false,
            runtime: None,
            simulated,
            external: false,
            controller_pulse: Instant::now(),
            events,
            sent: 0,
            received: 0,
            totals: Stats::default(),
            last_stats: Instant::now(),
            expected_arrival: None,
            block_local: false,
            receive_hotkeys: crate::config::Hotkeys::default(),
        }
    }
    fn announce(&self, reason: &str) -> Result<(), String> {
        let mode = match self.state {
            State::Idle if self.local_ready => "ready",
            State::Idle => "local",
            State::Requesting => "requesting",
            State::Sending => "sending",
            State::Receiving => "receiving",
            State::Stopping => "stopping",
        };
        self.events
            .try_send(Event::InputState {
                mode: mode.into(),
                local_ready: self.local_ready,
                peer_ready: self.peer_ready,
                reason: reason.into(),
            })
            .map_err(|_| "Окно не обрабатывает состояние ввода".into())
    }
    fn finish_runtime(&mut self) -> bool {
        self.expected_arrival = None;
        if let Some(mut runtime) = self.runtime.take() {
            let stats = runtime.finish();
            self.totals.injected += stats.injected;
            self.totals.released += stats.released;
            self.totals.pending_release += stats.pending_release;
        }
        self.publish_stats();
        self.totals.pending_release == 0
    }
    fn publish_stats(&self) {
        let current = self
            .runtime
            .as_ref()
            .map_or(Stats::default(), Runtime::stats);
        let _ = self.events.try_send(Event::InputStats {
            sent: self.sent,
            received: self.received,
            injected: self.totals.injected + current.injected,
            released: self.totals.released + current.released,
            pending_release: self.totals.pending_release + current.pending_release,
            simulated: self.simulated,
        });
    }
    pub fn allow(&mut self, enabled: bool, wire: &mut Wire) -> Result<(), String> {
        if self.state != State::Idle {
            return Ok(());
        }
        self.local_ready = enabled;
        wire.send(READY, u64::from(enabled))?;
        self.announce(if enabled {
            "Приём разрешён до отключения или локального возврата"
        } else {
            "Разрешение принимать ввод отозвано"
        })
    }
    pub fn receive_options(
        &mut self,
        blocked: bool,
        hotkeys: crate::config::Hotkeys,
    ) -> Result<(), String> {
        hotkeys.validate()?;
        self.block_local = blocked;
        self.receive_hotkeys = hotkeys;
        if self.state == State::Receiving {
            if let Some(runtime) = &self.runtime {
                runtime.set_receive_options(blocked, hotkeys);
            }
        }
        Ok(())
    }
    pub fn control(&mut self, wire: &mut Wire) -> Result<(), String> {
        if self.state == State::Idle && self.peer_ready && !self.local_ready {
            self.state = State::Requesting;
            wire.send(START, 0)?;
            self.announce("Запрашиваем управление")?;
        }
        Ok(())
    }
    pub fn control_external(&mut self, wire: &mut Wire) -> Result<(), String> {
        if self.state == State::Idle {
            self.external = true;
            self.controller_pulse = Instant::now();
        }
        self.control(wire)
    }
    pub fn indicate_arrival(&mut self, token: u64, wire: &mut Wire) -> Result<(), String> {
        if token != 0 && self.state == State::Sending {
            self.expected_arrival = Some(token);
            wire.send(ARRIVE, token)?;
        }
        Ok(())
    }
    pub fn controller_pulse(&mut self) {
        self.controller_pulse = Instant::now();
    }
    pub fn pause_banner(&self, paused: bool, wire: &mut Wire) -> Result<(), String> {
        if self.state == State::Sending {
            wire.send(PAUSE_BANNER, u64::from(paused))?;
        }
        Ok(())
    }
    pub fn external_input(&mut self, packet: Packet, wire: &mut Wire) -> Result<(), String> {
        if self.external && self.state == State::Sending {
            let (kind, value) = packet.encode();
            wire.send(kind, value)?;
            self.sent += 1;
        }
        Ok(())
    }
    pub fn end(&mut self, wire: &mut Wire, reason: &str) -> Result<(), String> {
        if matches!(
            self.state,
            State::Requesting | State::Sending | State::Receiving
        ) {
            if !self.finish_runtime() {
                return Err("Windows заблокировала отпускание клавиш; сеанс закрыт".into());
            }
            self.state = State::Stopping;
            wire.send(END, 0)?;
            self.announce(reason)?;
        }
        Ok(())
    }
    pub fn pulse(&self) {
        if let Some(runtime) = &self.runtime {
            runtime.pulse();
        }
    }
    pub fn tick(&mut self, wire: &mut Wire) -> Result<(), String> {
        if self.external
            && matches!(self.state, State::Sending | State::Requesting)
            && self.controller_pulse.elapsed() > Duration::from_millis(1500)
        {
            self.end(wire, "Источник ввода не отвечает")?;
        }
        if (self.runtime.is_some() || self.external)
            && self.last_stats.elapsed() >= Duration::from_millis(500)
        {
            self.publish_stats();
            self.last_stats = Instant::now();
        }
        if let Some(reason) = self.runtime.as_ref().and_then(Runtime::stopped) {
            if self.state == State::Receiving {
                self.local_ready = false;
                wire.send(READY, 0)?;
            }
            self.end(wire, reason)?;
        }
        if self.state == State::Receiving {
            if let Some(runtime) = &self.runtime {
                let token = runtime.take_arrival();
                if token != 0 && runtime.stopped().is_none() {
                    wire.send(ARRIVED, token)?;
                    let _ = self.events.try_send(Event::InputArrival {
                        token,
                        receiving: true,
                    });
                }
            }
        }
        if self.state == State::Sending {
            if let Some(runtime) = &self.runtime {
                for packet in runtime.outgoing.try_iter().take(128) {
                    let (kind, value) = packet.encode();
                    wire.send(kind, value)?;
                    self.sent += 1;
                }
            }
        }
        Ok(())
    }
    pub fn diagnostic_input(&mut self, packet: Packet, wire: &mut Wire) -> Result<(), String> {
        // Reachable only in internally constructed loopback sessions, never a LAN session.
        if self.simulated && self.state == State::Sending {
            let (kind, value) = packet.encode();
            wire.send(kind, value)?;
            self.sent += 1;
        }
        Ok(())
    }
    pub fn incoming(&mut self, kind: u8, value: u64, wire: &mut Wire) -> Result<(), String> {
        match kind {
            READY if value <= 1 => {
                self.peer_ready = value == 1;
                if !self.peer_ready && matches!(self.state, State::Sending | State::Requesting) {
                    self.end(wire, "Сосед отозвал разрешение")?;
                }
                self.announce("")?;
            }
            START if value == 0 && self.local_ready && self.state == State::Idle => {
                self.runtime = Some(Runtime::receive(
                    self.simulated,
                    self.block_local,
                    self.receive_hotkeys,
                )?);
                self.state = State::Receiving;
                wire.send(STARTED, 0)?;
                self.announce("Принимаем ввод. Местные устройства работают согласно настройке «Блокировать местный ввод».")?;
            }
            STARTED if value == 0 && self.state == State::Requesting => {
                if !self.external {
                    self.runtime = Some(Runtime::start(Mode::Capture, self.simulated)?);
                }
                self.state = State::Sending;
                self.announce(if self.external {
                    "Управление передаётся по схеме экранов"
                } else {
                    "Управляем соседом. Ctrl+Alt+F12 — вернуть управление."
                })?;
            }
            STARTED if value == 0 && self.state == State::Stopping => (),
            END if value == 0 => {
                if !self.finish_runtime() {
                    return Err("Windows заблокировала отпускание клавиш; сеанс закрыт".into());
                }
                if self.state != State::Stopping {
                    self.state = State::Idle;
                }
                wire.send(ENDED, 0)?;
                self.announce("Управление возвращено; соединение сохранено")?;
            }
            ENDED if value == 0 && self.state == State::Stopping => {
                self.state = State::Idle;
                self.announce("Управление возвращено; соединение сохранено")?;
            }
            ARRIVE if value != 0 && self.state == State::Receiving => {
                self.runtime
                    .as_ref()
                    .ok_or("Нет обработчика ввода")?
                    .mark_arrival(value)?;
            }
            ARRIVED if value != 0 && self.state == State::Sending => {
                if self.expected_arrival == Some(value) {
                    self.expected_arrival = None;
                    let _ = self.events.try_send(Event::InputArrival {
                        token: value,
                        receiving: false,
                    });
                }
            }
            PAUSE_BANNER if value <= 1 => {
                if self.state == State::Receiving {
                    let _ = self
                        .events
                        .try_send(Event::PauseBanner { paused: value == 1 });
                }
            }
            ARRIVE | ARRIVED
                if value != 0 && matches!(self.state, State::Stopping | State::Idle) => {}
            input::MOVE..=input::ABSOLUTE if self.state == State::Receiving => {
                let packet = Packet::decode(kind, value)?;
                self.runtime
                    .as_ref()
                    .ok_or("Нет обработчика ввода")?
                    .push(packet)?;
                self.received += 1;
            }
            input::MOVE..=input::ABSOLUTE if self.state == State::Stopping => {
                // In-flight events sent before the peer received END are intentionally discarded.
                Packet::decode(kind, value)?;
            }
            _ => {
                return Err("Ввод без отдельного разрешения или неверное состояние передачи".into())
            }
        }
        Ok(())
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.finish_runtime();
    }
}
