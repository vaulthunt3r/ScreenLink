use super::*;
use crate::navigation::Shortcut;
use windows_sys::Win32::UI::Controls::Dialogs::*;

impl Ui {
    pub(super) unsafe fn shortcut(&self, id: usize) -> Shortcut {
        Shortcut::from_word(SendMessageW(self.control(id), HKM_GETHOTKEY, 0, 0) as u16)
    }
    pub(super) unsafe fn set_shortcut(&self, id: usize, value: Option<Shortcut>) {
        SendMessageW(
            self.control(id),
            HKM_SETHOTKEY,
            value.map_or(0, Shortcut::word),
            0,
        );
    }
    pub(super) fn restore_trusted_peers(&mut self) {
        if let Some(store) = &self.trust {
            for device in &store.devices {
                let i = self
                    .peers
                    .iter()
                    .position(|p| p.address == device.address)
                    .unwrap_or_else(|| {
                        self.peers.push(Peer::new(device.address.clone()));
                        self.peers.len() - 1
                    });
                let peer = &mut self.peers[i];
                peer.pin = Some(device.fingerprint.clone());
                peer.dial = device.dial;
                peer.port = device.port;
                peer.name = device.name.clone();
            }
        }
    }
    pub(super) unsafe fn import_settings(&mut self, mut next: Config) -> Result<(), String> {
        // Geometry must describe the current PC, even when importing another PC's file.
        let local = self
            .config
            .layout
            .screens
            .iter()
            .filter(|s| s.owner == seamless::LOCAL)
            .cloned()
            .collect();
        next.layout.update_owner(seamless::LOCAL, local)?;
        next.ensure_screen_numbers();
        crate::settings_transfer::commit(&self.config, &next, &self.config_path)?;
        let running = self.running;
        let editor = self.editor.take();
        if running {
            self.command(STOP, 0)?;
        }
        self.end_all();
        self.source.take();
        self.listener.take();
        self.config = next;
        self.peers = self
            .config
            .addresses
            .iter()
            .cloned()
            .map(Peer::new)
            .collect();
        self.restore_trusted_peers();
        self.modal = None;
        self.selected = 0;
        self.peer_scroll = 0;
        self.selected_screen = None;
        self.crossing_draft = self.config.hotkeys.crossing;
        self.reload_settings_controls();
        self.set_shortcut(
            RETURN,
            Some(Shortcut {
                key: self.config.hotkeys.return_key,
                modifiers: self.config.hotkeys.return_modifiers,
            }),
        );
        self.text(LISTEN_PORT, &self.config.port.to_string());
        self.clip_enabled = self.config.clipboard_enabled;
        self.clip_pending = None;
        self.clipboard
            .command(clipboard::Command::Enable(self.clip_enabled));
        self.update_clipboard();
        self.clip_status = if self.clip_enabled {
            "Включён: скопируйте текст, изображение или файлы"
        } else {
            "Выключен"
        }
        .into();
        self.fit();
        self.refresh_theme();
        self.refresh_language();
        let restart = if running {
            self.command(RESTART, 0)
        } else {
            Ok(())
        };
        self.editor = editor;
        self.status = match restart {
            Ok(()) => {
                "Настройки импортированы. Предыдущие сохранены в settings.before-import.json".into()
            }
            Err(error) => format!("Настройки импортированы; подключение: {error}"),
        };
        self.editor_error.clear();
        self.sync_view();
        Ok(())
    }
}

unsafe fn choose_file(
    hwnd: HWND,
    save: bool,
    language: Language,
) -> Result<Option<PathBuf>, String> {
    let title = wide(&language.text(if save {
        "Экспорт настроек"
    } else {
        "Импорт настроек"
    }));
    let filter = wide("ScreenLink settings (*.json)\0*.json\0");
    let extension = wide("json");
    let mut name = vec![0u16; 32768];
    if save {
        for (dest, source) in name.iter_mut().zip(wide("ScreenLink-settings.json")) {
            *dest = source;
        }
    }
    let mut dialog: OPENFILENAMEW = zeroed();
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = hwnd;
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = name.as_mut_ptr();
    dialog.nMaxFile = name.len() as u32;
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.Flags = OFN_EXPLORER
        | OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    let ok = if save {
        GetSaveFileNameW(&mut dialog)
    } else {
        GetOpenFileNameW(&mut dialog)
    };
    if ok == 0 {
        let error = CommDlgExtendedError();
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("Окно выбора файла: {error}"))
        };
    }
    use std::os::windows::ffi::OsStringExt;
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    Ok(Some(std::ffi::OsString::from_wide(&name[..end]).into()))
}
pub(super) unsafe fn file_command(ptr: *mut Ui, id: usize) {
    let (hwnd, language) = {
        let ui = &mut *ptr;
        if ui.automated || ui.file_dialog_open || ui.editor != Some(Editor::Transfer) {
            return;
        }
        ui.end_all();
        ui.source.take();
        ui.file_dialog_open = true;
        (ui.hwnd, ui.config.language)
    };
    let path = choose_file(hwnd, id == SETTINGS_EXPORT, language);
    let ui = &mut *ptr;
    ui.file_dialog_open = false;
    let result = match path {
        Ok(Some(path)) if id == SETTINGS_EXPORT => {
            crate::settings_transfer::export(&ui.config, &path).map(|()| {
                ui.status = format!("Настройки экспортированы: {}", path.display());
                ui.editor_error.clear();
            })
        }
        Ok(Some(path)) => {
            crate::settings_transfer::import(&path).and_then(|next| ui.import_settings(next))
        }
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        ui.editor_error = error.clone();
        ui.status = error;
    }
    ui.sync_view();
}
