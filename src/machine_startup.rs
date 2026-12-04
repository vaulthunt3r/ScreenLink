use crate::platform::wide;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_INVALID_PARAMETER, HWND},
    System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_WITH_ALTERED_SEARCH_PATH,
    },
    UI::Shell::{IsUserAnAdmin, SHGetFolderPathW, CSIDL_PROGRAM_FILES},
};

// Only the protected machine installation supplies this library. Keep the ordinary
// executable free of static imports from Task Scheduler and Windows Installer.
struct Integration {
    state: unsafe extern "system" fn() -> i32,
    change: unsafe extern "system" fn(i32, HWND) -> u32,
    profile: unsafe extern "system" fn(*mut u16, u32) -> u32,
    limit: unsafe extern "system" fn() -> u32,
}
static INTEGRATION: OnceLock<Option<Integration>> = OnceLock::new();
static PROFILE: OnceLock<PathBuf> = OnceLock::new();
thread_local! { static USER_FILE_ACCESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub fn can_clean_clipboard() -> bool {
    profile().is_none() || USER_FILE_ACCESS.get()
}

fn integration() -> Option<&'static Integration> {
    INTEGRATION
        .get_or_init(|| unsafe {
            let mut chars = [0u16; 260];
            if SHGetFolderPathW(
                ptr::null_mut(),
                CSIDL_PROGRAM_FILES as i32,
                ptr::null_mut(),
                0,
                chars.as_mut_ptr(),
            ) < 0
            {
                return None;
            }
            let len = chars.iter().position(|&ch| ch == 0)?;
            let dir = PathBuf::from(OsString::from_wide(&chars[..len])).join("ScreenLink");
            if !std::env::current_exe()
                .ok()?
                .as_os_str()
                .eq_ignore_ascii_case(dir.join("ScreenLink.exe").as_os_str())
            {
                return None;
            }
            let dll = dir.join("ScreenLink.Startup.dll");
            let path = wide(dll.to_str()?);
            let mut library = LoadLibraryExW(
                path.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            // Windows 7 SP1 without KB2533623 rejects the newer search flags.
            // The absolute DLL and its application directory are in Program Files.
            // Its imports are core Windows DLLs present on every supported system.
            if library.is_null() && GetLastError() == ERROR_INVALID_PARAMETER {
                library = LoadLibraryExW(
                    path.as_ptr(),
                    ptr::null_mut(),
                    LOAD_WITH_ALTERED_SEARCH_PATH,
                );
            }
            if library.is_null() {
                return None;
            }
            macro_rules! export {
                ($symbol:literal, $ty:ty) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(
                        GetProcAddress(library, concat!($symbol, "\0").as_ptr())?,
                    )
                };
            }
            Some(Integration {
                state: export!("AdminState", unsafe extern "system" fn() -> i32),
                change: export!("ChangeStartup", unsafe extern "system" fn(i32, HWND) -> u32),
                profile: export!(
                    "ProtectedProfile",
                    unsafe extern "system" fn(*mut u16, u32) -> u32
                ),
                limit: export!("LimitClipboard", unsafe extern "system" fn() -> u32),
            })
        })
        .as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AdminLogin {
    Off,
    Active,
    Inactive,
}

impl AdminLogin {
    pub fn selected(self) -> bool {
        self != Self::Off
    }
}

pub fn state() -> Option<AdminLogin> {
    match unsafe { (integration()?.state)() } {
        0 => Some(AdminLogin::Off),
        1 => Some(AdminLogin::Active),
        2 => Some(AdminLogin::Inactive),
        _ => None,
    }
}

pub fn change(enable: bool, parent: HWND) -> u32 {
    integration().map_or(50, |api| unsafe { (api.change)(enable.into(), parent) })
}

pub fn profile() -> Option<&'static PathBuf> {
    PROFILE.get()
}

pub fn initialize(required: bool) -> Result<(), String> {
    let api = integration();
    if let Some(api) = api.filter(|_| unsafe { IsUserAnAdmin() } != 0) {
        let mut buf = [0u16; 1024];
        let code = unsafe { (api.profile)(buf.as_mut_ptr(), buf.len() as u32) };
        if code != 0 {
            return Err(std::io::Error::from_raw_os_error(code as i32).to_string());
        }
        let len = buf
            .iter()
            .position(|&ch| ch == 0)
            .ok_or("Invalid profile path")?;
        let dir = PathBuf::from(OsString::from_wide(&buf[..len]));
        let _ = PROFILE.set(dir.clone());
        let target = dir.join("settings.json");
        if !target.try_exists().map_err(|e| e.to_string())? {
            // Import preferences under the limited token. Trust for elevated input
            // is established separately through the normal pairing dialog.
            let pref = std::thread::spawn(|| {
                limit_clipboard().ok()?;
                let path = crate::config::Config::user_directory().join("settings.json");
                if std::fs::metadata(&path).ok()?.len() > 4 * 1024 * 1024 {
                    return None;
                }
                crate::config::Config::load(&path).ok()
            })
            .join()
            .unwrap_or(None)
            .unwrap_or_default();
            pref.save(&target)?;
        }
    } else if required {
        return Err(
            "Administrator startup requires the Program Files installation and an elevated account."
                .into(),
        );
    }
    Ok(())
}

pub fn limit_clipboard() -> Result<(), String> {
    if !can_clean_clipboard() {
        let api = integration().ok_or("ScreenLink.Startup.dll")?;
        let code = unsafe { (api.limit)() };
        if code != 0 {
            return Err(std::io::Error::from_raw_os_error(code as i32).to_string());
        }
        USER_FILE_ACCESS.set(true);
    }
    Ok(())
}
