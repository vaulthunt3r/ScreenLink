use super::{
    install::{cache_msi, Event, Job},
    payload, wide,
};
use std::{
    ffi::c_void,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::Ordering,
};
use windows_sys::Win32::{
    Foundation::*,
    System::ApplicationInstallationAndServicing::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const FAMILY: &str = "{55B147CA-4CFB-4A5B-9B93-1553C8A80112}";

#[derive(Clone, Copy)]
pub struct Shortcuts {
    pub start: bool,
    pub desktop: bool,
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            start: true,
            desktop: false,
        }
    }
}

pub struct Existing {
    pub path: PathBuf,
    pub same: bool,
    pub shortcuts: Shortcuts,
}
pub fn existing() -> Option<Existing> {
    unsafe {
        let mut product = [0u16; 39];
        if MsiEnumRelatedProductsW(wide(FAMILY).as_ptr(), 0, 0, product.as_mut_ptr()) != 0 {
            return None;
        }
        let info = |name: &str| {
            let mut buf = vec![0u16; 32768];
            let mut n = buf.len() as u32;
            (MsiGetProductInfoW(
                product.as_ptr(),
                wide(name).as_ptr(),
                buf.as_mut_ptr(),
                &mut n,
            ) == 0)
                .then(|| String::from_utf16_lossy(&buf[..n as usize]))
        };
        let path = PathBuf::from(info("InstallLocation")?);
        let feature = |name: &str| MsiQueryFeatureStateW(product.as_ptr(), wide(name).as_ptr());
        let start = feature("StartMenuLink");
        let legacy = start == INSTALLSTATE_UNKNOWN;
        path.is_absolute().then(|| Existing {
            path,
            same: !legacy && info("VersionString").as_deref() == Some(payload::VERSION),
            shortcuts: Shortcuts {
                // The first MSI installed its Start shortcut as part of Application.
                start: legacy || start == INSTALLSTATE_LOCAL,
                desktop: feature("DesktopLink") == INSTALLSTATE_LOCAL,
            },
        })
    }
}

#[derive(Default)]
struct Progress {
    total: i64,
    pos: i64,
    step: i64,
    backwards: bool,
    planning: bool,
}
impl Progress {
    fn advance(&mut self, n: i64) {
        self.pos = (self.pos + if self.backwards { -n } else { n }).clamp(0, self.total);
    }
    fn record(&mut self, typ: i32, n: i32, flag: i32, phase: i32) {
        let n = i64::from(n.max(0));
        match typ {
            0 => {
                self.total = n;
                self.planning = phase == 1;
                self.backwards = flag != 0;
                self.pos = if self.backwards { n } else { 0 };
                self.step = 0;
            }
            1 => self.step = if flag != 0 { n } else { 0 },
            2 => self.advance(n),
            3 => self.total += n,
            _ => {}
        }
    }
}
struct Context<'a> {
    job: &'a Job,
    progress: Progress,
    action: String,
    last_percent: Option<u32>,
    error: String,
}
unsafe fn field(rec: MSIHANDLE, id: u32) -> String {
    let mut buf = [0u16; 2048];
    let mut size = buf.len() as u32;
    if MsiRecordGetStringW(rec, id, buf.as_mut_ptr(), &mut size) == 0 {
        String::from_utf16_lossy(&buf[..size as usize])
    } else {
        String::new()
    }
}
unsafe fn formatted(rec: MSIHANDLE) -> String {
    let mut buf = [0u16; 4096];
    let mut size = buf.len() as u32;
    if MsiFormatRecordW(0, rec, buf.as_mut_ptr(), &mut size) == 0 {
        String::from_utf16_lossy(&buf[..size as usize])
    } else {
        field(rec, 0)
    }
}

unsafe extern "system" fn callback(ptr: *mut c_void, msg: u32, rec: MSIHANDLE) -> i32 {
    let ctx = &mut *(ptr as *mut Context<'_>);
    let job = ctx.job;
    let lang = job.lang;
    match (msg as i32) & INSTALLMESSAGE_TYPEMASK {
        INSTALLMESSAGE_ACTIONSTART => {
            ctx.action = field(rec, 1);
            ctx.progress.step = 0;
            let caption = match ctx.action.as_str() {
                "InstallFiles" => lang.s(
                    "Installing application files",
                    "Установка файлов приложения",
                ),
                "CreateShortcuts" => lang.s("Creating shortcuts", "Создание ярлыков"),
                "WriteRegistryValues" => lang.s(
                    "Writing installation settings",
                    "Запись параметров установки",
                ),
                "PublishProduct" | "RegisterProduct" => lang.s(
                    "Registering ScreenLink in Windows",
                    "Регистрация ScreenLink в Windows",
                ),
                "InstallFinalize" => lang.s("Completing the transaction", "Завершение транзакции"),
                "CostFinalize" => lang.s("Checking disk space", "Проверка места на диске"),
                "InstallValidate" => lang.s("Checking the installation", "Проверка установки"),
                "RemoveExistingProducts" => {
                    lang.s("Updating the previous version", "Обновление прежней версии")
                }
                _ => "",
            };
            if !caption.is_empty() {
                job.line(format!("> {caption}"))
            } else if !ctx.action.is_empty() {
                job.line(format!("  MSI / {}", ctx.action))
            }
        }
        INSTALLMESSAGE_ACTIONDATA => {
            ctx.progress.advance(ctx.progress.step);
            let item = field(rec, 1);
            if !item.is_empty() {
                if ctx.action == "InstallFiles" {
                    let dir = field(rec, 9);
                    job.line(format!("[+] {dir}{item}"));
                } else {
                    job.line(format!("  {} / {item}", ctx.action))
                }
            }
        }
        INSTALLMESSAGE_PROGRESS => {
            ctx.progress.record(
                MsiRecordGetInteger(rec, 1),
                MsiRecordGetInteger(rec, 2),
                MsiRecordGetInteger(rec, 3),
                MsiRecordGetInteger(rec, 4),
            );
        }
        INSTALLMESSAGE_ERROR | INSTALLMESSAGE_FATALEXIT | INSTALLMESSAGE_WARNING => {
            let error = formatted(rec);
            if !error.is_empty() {
                job.line(format!("! {error}"));
                ctx.error = error
            }
        }
        INSTALLMESSAGE_FILESINUSE | INSTALLMESSAGE_RMFILESINUSE => {
            ctx.error = lang
                .s(
                    "Close ScreenLink on this PC, then retry.",
                    "Закройте ScreenLink на этом ПК и повторите установку.",
                )
                .into();
            job.line(ctx.error.clone());
            return IDCANCEL;
        }
        _ => {}
    }
    if ctx.progress.total > 0 {
        let progress = &ctx.progress;
        let ticks = if progress.backwards {
            progress.total - progress.pos
        } else {
            progress.pos
        };
        let (start, span) = if progress.planning { (0, 10) } else { (10, 80) };
        let percent = (start + span * ticks / progress.total) as u32;
        if ctx.last_percent.is_none_or(|prior| percent > prior) {
            job.send(Event::Progress(percent));
            ctx.last_percent = Some(percent);
        }
    }
    if job.cancel.load(Ordering::Relaxed) {
        IDCANCEL
    } else {
        IDOK
    }
}

fn shortcut_path(folder: u32) -> Result<PathBuf, String> {
    let mut buf = [0u16; 260];
    let status =
        unsafe { SHGetFolderPathW(null_mut(), folder as i32, null_mut(), 0, buf.as_mut_ptr()) };
    if status != 0 {
        return Err(format!("Windows Shell / 0x{:08X}", status as u32));
    }
    let len = buf.iter().position(|&ch| ch == 0).unwrap_or(buf.len());
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])).join("ScreenLink.lnk"))
}

pub fn install(job: &Job, folder: &Path) -> Result<bool, String> {
    let old = existing();
    if old.as_ref().is_some_and(|e| e.path != folder) {
        return Err(job
            .lang
            .s(
                "Use the existing ScreenLink installation folder.",
                "Выберите папку уже установленного ScreenLink.",
            )
            .into());
    }
    job.line(job.lang.s(
        "Preparing Windows Installer…",
        "Подготовка Windows Installer…",
    ));
    let path = cache_msi(job)?;
    // Only this worker uses MSI's process-wide external UI; the wizard prevents a second job.
    let mut ctx = Context {
        job,
        progress: Progress::default(),
        action: String::new(),
        last_percent: None,
        error: String::new(),
    };
    let filter = INSTALLLOGMODE_ACTIONSTART
        | INSTALLLOGMODE_ACTIONDATA
        | INSTALLLOGMODE_PROGRESS
        | INSTALLLOGMODE_ERROR
        | INSTALLLOGMODE_WARNING
        | INSTALLLOGMODE_FATALEXIT
        | INSTALLLOGMODE_FILESINUSE
        | INSTALLLOGMODE_RMFILESINUSE;
    let mut options = format!(
        "REBOOT=ReallySuppress INSTALLFOLDER=\"{}\"",
        folder.display()
    );
    let previous = old.as_ref().map(|e| e.shortcuts);
    let mut add = vec!["Application"];
    let mut repair = vec!["Application"];
    let mut remove = Vec::new();
    let mut links = Vec::new();
    for (feature, selected, owned, location) in [
        (
            "StartMenuLink",
            job.shortcuts.start,
            previous.is_some_and(|s| s.start),
            CSIDL_PROGRAMS,
        ),
        (
            "DesktopLink",
            job.shortcuts.desktop,
            previous.is_some_and(|s| s.desktop),
            CSIDL_DESKTOPDIRECTORY,
        ),
    ] {
        if selected {
            let path = shortcut_path(location)?;
            if !owned
                && path
                    .try_exists()
                    .map_err(|e| format!("{} — {e}", path.display()))?
            {
                return Err(format!(
                    "{} — {}",
                    path.display(),
                    job.lang.s(
                        "A shortcut already exists here. Move it or clear this option.",
                        "Здесь уже есть ярлык. Переместите его или снимите эту галочку.",
                    )
                ));
            }
            links.push(path);
            add.push(feature);
            if owned {
                repair.push(feature);
            }
        } else {
            remove.push(feature);
        }
    }
    options.push_str(&format!(" ADDLOCAL={}", add.join(",")));
    if !remove.is_empty() {
        options.push_str(&format!(" REMOVE={}", remove.join(",")));
    }
    if old.is_some_and(|e| e.same) {
        options.push_str(&format!(
            " REINSTALL={} REINSTALLMODE=vomus",
            repair.join(",")
        ));
    }
    job.check()?;
    let code = unsafe {
        let previous = MsiSetInternalUI(INSTALLUILEVEL_NONE, null_mut());
        let result = MsiSetExternalUIRecord(
            Some(callback),
            filter as u32,
            (&mut ctx as *mut Context<'_>).cast(),
            None,
        );
        let code = if result == 0 {
            let rc = MsiInstallProductW(wide(path.as_os_str()).as_ptr(), wide(&options).as_ptr());
            MsiSetExternalUIRecord(None, 0, null(), None);
            rc
        } else {
            result
        };
        MsiSetInternalUI(previous, null_mut());
        code
    };
    match code {
        ERROR_SUCCESS => {
            job.line(job.lang.s(
                "Verifying installed files…",
                "Проверка установленных файлов…",
            ));
            for (i, (name, expected)) in payload::FILES.iter().enumerate() {
                let path = folder.join(name);
                let data = std::fs::read(&path).map_err(|e| format!("{} — {e}", path.display()))?;
                if data != *expected {
                    return Err(format!(
                        "{} — {}",
                        path.display(),
                        job.lang.s(
                            "Installed file differs from the package. Run Repair.",
                            "Файл отличается от пакета. Запустите восстановление.",
                        )
                    ));
                }
                job.line(format!("[ok] {name}"));
                job.send(Event::Progress(
                    90 + (i + 1) as u32 * 9 / payload::FILES.len() as u32,
                ));
            }
            for path in links {
                if !path.is_file() {
                    return Err(format!(
                        "{} — {}",
                        path.display(),
                        job.lang.s("Shortcut was not created.", "Ярлык не создан.")
                    ));
                }
                job.line(format!(
                    "[{}] {}",
                    job.lang.s("Shortcut", "Ярлык"),
                    path.display()
                ));
            }
            Ok(false)
        }
        ERROR_SUCCESS_REBOOT_REQUIRED => Ok(true),
        _ if !ctx.error.is_empty() => Err(format!("{} (MSI {code})", ctx.error)),
        ERROR_INSTALL_USEREXIT => Err(job
            .lang
            .s("Installation canceled.", "Установка отменена.")
            .into()),
        other => Err(format!(
            "Windows Installer / {other}: {}",
            std::io::Error::from_raw_os_error(other as i32)
        )),
    }
}
