use super::{payload, Lang, Mode};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc,
    },
};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

pub const EVENT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 1;

pub enum Event {
    Line(String),
    Progress(u32),
    Finished(Result<bool, String>),
}

pub struct Job {
    pub lang: Lang,
    pub shortcuts: super::msi::Shortcuts,
    pub cancel: Arc<AtomicBool>,
    pub sender: Sender<Event>,
    pub window: usize,
}
impl Job {
    pub fn send(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            unsafe {
                PostMessageW(self.window as HWND, EVENT, 0, 0);
            }
        }
    }
    pub fn line(&self, line: impl Into<String>) {
        self.send(Event::Line(line.into()));
    }
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(self
                .lang
                .s("Installation canceled.", "Установка отменена.")
                .into())
        } else {
            Ok(())
        }
    }
}

pub fn run(job: &Job, mode: Mode, folder: &Path) -> Result<bool, String> {
    if !folder.is_absolute()
        || folder.parent().is_none()
        || folder
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        || folder.to_string_lossy().contains('"')
    {
        return Err(job
            .lang
            .s(
                "Choose an absolute folder path below a drive root.",
                "Укажите полный путь к папке на диске.",
            )
            .into());
    }
    job.line(folder.display().to_string());
    if mode == Mode::Full {
        super::msi::install(job, folder)
    } else {
        if let (Ok(dest), Some(installed)) = (folder.canonicalize(), super::msi::existing()) {
            if installed.path.canonicalize().is_ok_and(|path| path == dest) {
                return Err(job
                    .lang
                    .s(
                        "Choose a separate folder for the portable copy.",
                        "Выберите отдельную папку для portable-копии.",
                    )
                    .into());
            }
        }
        portable(job, folder).map(|_| false)
    }
}

fn at(path: &Path, err: io::Error) -> String {
    format!("{} — {err}", path.display())
}
fn regular(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_attributes() & 0x400 != 0 => Err(io::Error::other("Reparse point")),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// Scan only paths named in the portable manifest. Other files in the folder are user data.
fn ensure_parents(root: &Path, rel: &Path, created: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut dir = root.to_path_buf();
    for part in rel.parent().into_iter().flat_map(|p| p.components()) {
        dir.push(part);
        match regular(&dir).map_err(|e| at(&dir, e))? {
            Some(meta) if meta.is_dir() => {}
            Some(_) => return Err(at(&dir, io::ErrorKind::AlreadyExists.into())),
            None => {
                fs::create_dir(&dir).map_err(|e| at(&dir, e))?;
                created.push(dir.clone());
            }
        }
    }
    Ok(())
}

pub fn cache_msi(job: &Job) -> Result<PathBuf, String> {
    let cache = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA")?;
    let dir = PathBuf::from(cache)
        .join("ScreenLink")
        .join("InstallerCache")
        .join(payload::VERSION)
        .join("shortcuts");
    fs::create_dir_all(&dir).map_err(|e| at(&dir, e))?;
    let path = dir.join(format!("ScreenLink-{}-x64.msi", payload::VERSION));
    if fs::read(&path).is_ok_and(|data| data == payload::MSI) {
        return Ok(path);
    }
    job.check()?;
    let temp = dir.join(format!("package-{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| at(&temp, e))?;
    let written = file.write_all(payload::MSI).and_then(|_| file.sync_all());
    drop(file);
    if let Err(err) = written.and_then(|_| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(temp);
        return Err(at(&path, err));
    }
    Ok(path)
}

fn portable(job: &Job, dest: &Path) -> Result<(), String> {
    let new_root = !dest.exists();
    fs::create_dir_all(dest).map_err(|e| at(dest, e))?;
    let result = portable_into(job, dest);
    if result.is_err() && new_root {
        let _ = fs::remove_dir(dest);
    }
    result
}

fn portable_into(job: &Job, dest: &Path) -> Result<(), String> {
    // Exclusive, delete-on-close lock; a second wizard cannot interleave a rollback.
    let lock = dest.join(".screenlink-install.lock");
    let _lock = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .custom_flags(0x0400_0000)
        .open(&lock)
        .map_err(|e| at(&lock, e))?;
    let stage = dest.join(format!(
        ".screenlink-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir(&stage).map_err(|e| at(&stage, e))?;
    let mut replaced: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut dirs = Vec::new();
    let result = (|| {
        for (index, (name, bytes)) in payload::FILES.iter().enumerate() {
            job.check()?;
            let relative = Path::new(name);
            let target = dest.join(relative);
            ensure_parents(dest, relative, &mut dirs)?;
            let exists = regular(&target).map_err(|e| at(&target, e))?;
            if exists.is_some_and(|m| !m.is_file()) {
                return Err(at(&target, io::ErrorKind::AlreadyExists.into()));
            }
            let temp = stage.join("next");
            File::create(&temp)
                .and_then(|mut f| f.write_all(bytes).and_then(|_| f.sync_all()))
                .map_err(|e| at(&target, e))?;
            let mut backup = None;
            if target.exists() {
                let old = stage.join(index.to_string());
                fs::rename(&target, &old).map_err(|e| at(&target, e))?;
                backup = Some(old);
            }
            replaced.push((target.clone(), backup));
            fs::rename(temp, &target).map_err(|e| at(&target, e))?;
            job.line(format!("[+] {name}"));
            job.send(Event::Progress(
                ((index + 1) * 99 / payload::FILES.len()) as u32,
            ));
        }
        job.check()
    })();
    if let Err(reason) = result {
        job.line(job.lang.s(
            "Restoring previous files…",
            "Восстановление прежних файлов…",
        ));
        let mut failures = Vec::new();
        for (target, old) in replaced.into_iter().rev() {
            let was_replaced = old.is_some();
            let restored = if let Some(old) = old {
                fs::rename(old, &target)
            } else {
                fs::remove_file(&target)
            };
            if let Err(e) = restored {
                if was_replaced || e.kind() != io::ErrorKind::NotFound {
                    failures.push(at(&target, e))
                }
            }
        }
        for dir in dirs.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        if !failures.is_empty() {
            return Err(format!(
                "{reason}\r\n{}\r\n{}\r\n{}",
                job.lang.s("Backup folder:", "Папка резервных копий:"),
                stage.display(),
                failures.join("\r\n")
            ));
        }
        let _ = fs::remove_dir_all(&stage);
        return Err(reason);
    }
    // Only this unique staging directory is removed. It holds copies of replaced payload files.
    fs::remove_dir_all(&stage).map_err(|e| at(&stage, e))?;
    Ok(())
}
