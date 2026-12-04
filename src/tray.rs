use crate::{i18n::Language, navigation::Shortcut, platform};
use std::{mem::zeroed, ptr::null};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

pub const CALLBACK: u32 = WM_APP + 82;
pub const EXIT: u32 = WM_APP + 83;
pub const KEY_SELECT: u32 = NIN_SELECT | 1;
pub const RETRY_TIMER: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Switching {
    Enabled,
    Paused,
    Receiver,
    Unavailable,
    Stopped,
}

#[derive(Default)]
pub struct Tray {
    hwnd: HWND,
    small_icon: HICON,
    paused_icon: HICON,
    presentation: Option<(Switching, Language, Option<Shortcut>)>,
    tip: String,
    pub taskbar_created: u32,
    pub registered: bool,
}

fn copy(dst: &mut [u16], text: &str) {
    let capacity = dst.len() - 1;
    for (out, unit) in dst[..capacity].iter_mut().zip(text.encode_utf16()) {
        *out = unit;
    }
}

impl Tray {
    pub unsafe fn attach(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        // Keep the window icon independent of the tray's pause badge.
        for (handle, id) in [
            (&mut self.small_icon, platform::APP_ICON_ID),
            (&mut self.paused_icon, platform::PAUSED_ICON_ID),
        ] {
            if !handle.is_null() {
                continue;
            }
            *handle = LoadImageW(
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()),
                id as *const u16,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            );
        }
        if !self.small_icon.is_null() {
            SendMessageW(
                hwnd,
                WM_SETICON,
                ICON_SMALL as usize,
                self.small_icon as isize,
            );
        }
        self.taskbar_created = RegisterWindowMessageW(platform::wide("TaskbarCreated").as_ptr());
        // Explorer runs at ordinary integrity even when ScreenLink runs elevated.
        // These two messages only restore the icon or display the interactive tray menu.
        if crate::machine_startup::profile().is_some() {
            ChangeWindowMessageFilterEx(hwnd, CALLBACK, MSGFLT_ALLOW, std::ptr::null_mut());
            if self.taskbar_created != 0 {
                ChangeWindowMessageFilterEx(
                    hwnd,
                    self.taskbar_created,
                    MSGFLT_ALLOW,
                    std::ptr::null_mut(),
                );
            }
        }
        self.register();
    }
    unsafe fn data(&self) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = zeroed();
        d.cbSize = size_of_val(&d) as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d
    }
    pub unsafe fn update(
        &mut self,
        state: Switching,
        language: Language,
        shortcut: Option<Shortcut>,
        caption: impl FnOnce(Shortcut) -> String,
    ) {
        let key = (state, language, shortcut);
        if self.presentation == Some(key) {
            return;
        }
        self.presentation = Some(key);
        let label = language.text(match state {
            Switching::Paused => "Переходы приостановлены",
            Switching::Enabled => "Переходы включены",
            Switching::Receiver => "Режим приёма ввода",
            Switching::Unavailable => "Переходы недоступны",
            Switching::Stopped => "ScreenLink остановлен",
        });
        self.tip = format!("ScreenLink\n{label}");
        if matches!(state, Switching::Enabled | Switching::Paused) {
            if let Some(shortcut) = shortcut {
                self.tip.push_str(&format!(
                    "\n{}: {}",
                    language.text("Пауза / продолжить"),
                    caption(shortcut)
                ));
            }
        }
        if self.registered && Shell_NotifyIconW(NIM_MODIFY, &self.presentation_data()) == 0 {
            self.registered = false;
            SetTimer(self.hwnd, RETRY_TIMER, 1500, None);
        }
    }
    unsafe fn presentation_data(&self) -> NOTIFYICONDATAW {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.hIcon = if matches!(self.presentation, Some((Switching::Paused, ..)))
            && !self.paused_icon.is_null()
        {
            self.paused_icon
        } else if !self.small_icon.is_null() {
            self.small_icon
        } else {
            platform::app_icon()
        };
        copy(
            &mut d.szTip,
            if self.tip.is_empty() {
                "ScreenLink"
            } else {
                &self.tip
            },
        );
        d
    }
    pub unsafe fn register(&mut self) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        let mut d = self.presentation_data();
        d.uFlags |= NIF_MESSAGE;
        d.uCallbackMessage = CALLBACK;
        if Shell_NotifyIconW(NIM_ADD, &d) == 0 && Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
            self.registered = false;
            return false;
        }
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.registered = Shell_NotifyIconW(NIM_SETVERSION, &d) != 0;
        if !self.registered {
            Shell_NotifyIconW(NIM_DELETE, &d);
        }
        self.registered
    }
    pub unsafe fn notice(&mut self, body: &str, sound: bool) {
        if !self.registered && !self.register() {
            return;
        }
        let mut d = self.data();
        d.uFlags = NIF_INFO | NIF_REALTIME;
        d.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME | if sound { 0 } else { NIIF_NOSOUND };
        copy(&mut d.szInfoTitle, "ScreenLink");
        copy(&mut d.szInfo, body);
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
    pub unsafe fn remove(&mut self) {
        if self.registered {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            self.registered = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        for icon in [self.small_icon, self.paused_icon] {
            if !icon.is_null() {
                unsafe { DestroyIcon(icon) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_tip_tracks_the_saved_shortcut_and_language_without_repainting_on_idle() {
        let mut tray = Tray::default();
        let key = Some(Shortcut {
            modifiers: 3,
            key: 118,
        });
        let chord = |_: Shortcut| "Ctrl + Shift + F7".to_owned();
        unsafe {
            tray.update(Switching::Enabled, Language::English, key, chord);
            assert!(tray.tip.contains("Screen switching enabled"));
            tray.update(Switching::Paused, Language::English, key, chord);
            tray.update(Switching::Paused, Language::English, key, |_| {
                panic!("idle update")
            });
            let data = tray.presentation_data();
            let length = data.szTip.iter().position(|&u| u == 0).unwrap();
            assert_eq!(
                String::from_utf16(&data.szTip[..length]).unwrap(),
                "ScreenLink\nScreen switching paused\nPause / resume: Ctrl + Shift + F7"
            );
            let new_key = Some(Shortcut {
                modifiers: 6,
                key: 120,
            });
            tray.update(Switching::Paused, Language::Russian, new_key, |_| {
                "Ctrl + Alt + F9".into()
            });
            assert!(tray.tip.contains("Переходы приостановлены"));
            assert!(tray.tip.ends_with("Ctrl + Alt + F9"));
            tray.update(Switching::Enabled, Language::Russian, new_key, |_| {
                "Ctrl + Alt + F9".into()
            });
            assert!(tray.tip.contains("Переходы включены"));
            tray.update(Switching::Stopped, Language::Russian, key, |_| {
                panic!("inactive shortcut")
            });
            assert!(!tray.tip.contains("F7"));
        }
    }
}

pub unsafe fn restore(hwnd: HWND) {
    ShowWindow(
        hwnd,
        if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    SetForegroundWindow(hwnd);
}

// TrackPopupMenu pumps a nested message loop. Only copied window state crosses it.
pub unsafe fn menu(
    hwnd: HWND,
    point: POINT,
    language: Language,
    running: bool,
    pause_enabled: bool,
    stop_id: usize,
) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (id, caption) in [
        (1, "Открыть"),
        (
            2,
            if running {
                "Приостановить"
            } else {
                "Возобновить"
            },
        ),
        (3, "Выйти"),
    ] {
        let flags = if id == 2 && !pause_enabled {
            MF_GRAYED
        } else {
            MF_STRING
        };
        AppendMenuW(
            menu,
            flags,
            id,
            platform::wide(&language.text(caption)).as_ptr(),
        );
    }
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    match command {
        1 => restore(hwnd),
        2 => {
            PostMessageW(hwnd, WM_COMMAND, stop_id, 0);
        }
        3 => {
            PostMessageW(hwnd, EXIT, 0, 0);
        }
        _ => {}
    }
}
