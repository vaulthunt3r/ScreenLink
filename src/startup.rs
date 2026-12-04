use crate::platform::wide;
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, REG_BINARY, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY,
    },
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const MSCONFIG: &str = r"Software\Microsoft\Shared Tools\MSConfig\startupreg\ScreenLink";
const MAX_COMMAND: usize = 260;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Registration {
    Missing,
    ThisCopy,
    ThisCopyInTray,
    OtherCopy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Approval {
    Default,
    Disabled,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Status {
    pub entry: Registration,
    pub approval: Approval,
}

impl Status {
    pub fn tray(self) -> Option<bool> {
        match self.entry {
            Registration::ThisCopy => Some(false),
            Registration::ThisCopyInTray => Some(true),
            _ => None,
        }
    }

    pub fn manage_in_windows(self) -> bool {
        self.approval != Approval::Default
    }
}

fn command(exe: &Path, tray: bool) -> Vec<u16> {
    let quote = u16::from(b'"');
    std::iter::once(quote)
        .chain(exe.as_os_str().encode_wide())
        .chain([quote])
        .chain(if tray { " --tray" } else { "" }.encode_utf16())
        .chain([0])
        .collect()
}

fn windows_error(code: u32) -> String {
    format!("Автозапуск: {}", io::Error::from_raw_os_error(code as i32))
}

fn current_exe() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Автозапуск: {e}"))
}

pub fn registration(legacy: bool) -> Result<Status, String> {
    let exe = current_exe()?;
    let entry = read(RUN, &exe)?;
    let approval = if legacy && entry == Registration::Missing {
        // Windows 7 MSConfig moves a disabled Run command into its own archive.
        match read_command(HKEY_LOCAL_MACHINE, MSCONFIG, "command", &exe)? {
            Registration::ThisCopy | Registration::ThisCopyInTray => Approval::Disabled,
            _ => Approval::Default,
        }
    } else if !legacy && entry != Registration::Missing {
        read_approval(APPROVED)?
    } else {
        Approval::Default
    };
    Ok(Status { entry, approval })
}

fn read_approval(key: &str) -> Result<Approval, String> {
    let mut data = [0u8; 32];
    let mut bytes = data.len() as u32;
    let mut kind = 0;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide("ScreenLink").as_ptr(),
            RRF_RT_ANY | RRF_NOEXPAND,
            &mut kind,
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(Approval::Default),
        ERROR_SUCCESS if kind == REG_BINARY && bytes >= 4 => {
            Ok(match u32::from_le_bytes(data[..4].try_into().unwrap()) {
                2 | 6 => Approval::Default,
                3 | 7 => Approval::Disabled,
                _ => Approval::Unknown,
            })
        }
        ERROR_SUCCESS | ERROR_MORE_DATA => Ok(Approval::Unknown),
        code => Err(windows_error(code)),
    }
}

pub fn open_windows_settings(
    hwnd: windows_sys::Win32::Foundation::HWND,
    major: u32,
    build: u32,
) -> Result<(), String> {
    use std::ptr::null;
    use windows_sys::Win32::{
        System::SystemInformation::GetSystemDirectoryW,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let open = |target: &[u16]| unsafe {
        ShellExecuteW(hwnd, null(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) as isize > 32
    };
    if major >= 10 && build >= 17134 && open(&wide("ms-settings:startupapps")) {
        return Ok(());
    }
    let mut dir = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if len > 0 && len < dir.len() {
        let mut path = dir[..len].to_vec();
        path.extend(wide(if major == 6 && build < 9200 {
            r"\msconfig.exe"
        } else {
            r"\Taskmgr.exe"
        }));
        if open(&path) {
            return Ok(());
        }
    }
    Err("Не удалось открыть настройки автозагрузки Windows.".into())
}

pub fn set(enabled: bool, tray: bool) -> Result<(), String> {
    let exe = enabled.then(current_exe).transpose()?;
    write(RUN, exe.as_deref(), tray)
}

fn read(key: &str, exe: &Path) -> Result<Registration, String> {
    read_command(HKEY_CURRENT_USER, key, "ScreenLink", exe)
}

fn read_command(root: HKEY, key: &str, name: &str, exe: &Path) -> Result<Registration, String> {
    let mut buf = [0u16; MAX_COMMAND + 1];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    let mut kind = 0;
    let status = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_ANY | RRF_NOEXPAND,
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(Registration::Missing),
        ERROR_SUCCESS if kind == REG_SZ && buf[..bytes as usize / 2] == command(exe, false) => {
            Ok(Registration::ThisCopy)
        }
        ERROR_SUCCESS if kind == REG_SZ && buf[..bytes as usize / 2] == command(exe, true) => {
            Ok(Registration::ThisCopyInTray)
        }
        ERROR_SUCCESS | ERROR_MORE_DATA => Ok(Registration::OtherCopy),
        code => Err(windows_error(code)),
    }
}

fn write(key: &str, exe: Option<&Path>, tray: bool) -> Result<(), String> {
    let key = wide(key);
    let name = wide("ScreenLink");
    let status = if let Some(exe) = exe {
        let cmd = command(exe, tray);
        if cmd.len() - 1 > MAX_COMMAND {
            return Err("Путь слишком длинный для автозапуска Windows. Переместите приложение в папку с более коротким путём.".into());
        }
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                cmd.as_ptr().cast(),
                (cmd.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    };
    match status {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if exe.is_none() => Ok(()),
        code => Err(windows_error(code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteKeyW;

    #[test]
    fn registration_roundtrips_and_can_follow_a_portable_move() {
        // Use an isolated ordinary HKCU key. Windows never executes these values.
        let key = format!(r"Software\ScreenLink-Startup-Test-{}", std::process::id());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.0).as_ptr());
                }
            }
        }
        let _cleanup = Cleanup(key.clone());
        let first = Path::new(r"C:\Мои программы\ScreenLink.exe");
        let next = Path::new(r"D:\New folder\ScreenLink.exe");
        assert_eq!(read(&key, first).unwrap(), Registration::Missing);
        assert_eq!(read_approval(&key).unwrap(), Approval::Default);
        for (value, expected) in [
            (3u32, Approval::Disabled),
            (2, Approval::Default),
            (255, Approval::Unknown),
        ] {
            let mut data = [0u8; 12];
            data[..4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                unsafe {
                    RegSetKeyValueW(
                        HKEY_CURRENT_USER,
                        wide(&key).as_ptr(),
                        wide("ScreenLink").as_ptr(),
                        REG_BINARY,
                        data.as_ptr().cast(),
                        data.len() as u32,
                    )
                },
                ERROR_SUCCESS
            );
            assert_eq!(read_approval(&key).unwrap(), expected);
        }
        assert_eq!(
            command(first, false),
            wide(r#""C:\Мои программы\ScreenLink.exe""#)
        );
        write(&key, Some(first), false).unwrap();
        assert_eq!(read(&key, first).unwrap(), Registration::ThisCopy);
        assert_eq!(read(&key, next).unwrap(), Registration::OtherCopy);
        assert!(write(&key, Some(Path::new(&"x".repeat(MAX_COMMAND))), true).is_err());
        assert_eq!(read(&key, first).unwrap(), Registration::ThisCopy);
        write(&key, Some(next), true).unwrap();
        assert_eq!(read(&key, next).unwrap(), Registration::ThisCopyInTray);
        write(&key, Some(next), false).unwrap();
        assert_eq!(read(&key, next).unwrap(), Registration::ThisCopy);
        write(&key, None, false).unwrap();
        write(&key, None, false).unwrap();
        assert_eq!(read(&key, next).unwrap(), Registration::Missing);
    }
}
