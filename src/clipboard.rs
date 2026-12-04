//! Optional clipboard replication. Payloads and file names never enter diagnostic reports.
//! Files are copied into an owned cache, never interpreted as commands or destination paths.
use crate::{config::Config, lan::Data, platform::wide};
use ring::{
    digest::{Context, SHA256},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{Cursor, Read, Write},
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
    UI::{Shell::DragQueryFileW, WindowsAndMessaging::*},
};

pub const CONSENT: u8 = 90;
const BEGIN: u8 = 91;
const CHUNK: u8 = 92;
const END: u8 = 93;
const APPLIED: u8 = 94;
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_MEMORY: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 10000;
const MAX_MANIFEST: usize = 1024 * 1024;
const MAX_MEMORY_BUNDLE: u64 = (MAX_MEMORY + MAX_MANIFEST + 4) as u64;
const CACHE_QUOTA: u64 = 8 * 1024 * 1024 * 1024;
const CF_TEXT_UTF16: u32 = 13;
const CF_FILES: u32 = 15;
const CF_DIB_DATA: u32 = 8;
const CF_DIB_V5: u32 = 17;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Dib,
    DibV5,
    Png,
    File,
    Directory,
}
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    kind: Kind,
    name: String,
    size: u64,
}
enum Payload {
    Memory(Vec<u8>),
    File(PathBuf),
    Directory,
}
struct Item {
    entry: Entry,
    payload: Payload,
}
struct Snapshot {
    items: Vec<Item>,
}
struct Archive {
    id: String,
    body: Bundle,
    size: u64,
    hash: [u8; 32],
}
enum Bundle {
    Memory(Arc<[u8]>),
    Disk(PathBuf),
}
impl Bundle {
    fn reader(&self) -> Result<Box<dyn Read + Send>, String> {
        match self {
            Self::Memory(bytes) => Ok(Box::new(Cursor::new(Arc::clone(bytes)))),
            Self::Disk(path) => {
                crate::machine_startup::limit_clipboard()?;
                Ok(Box::new(File::open(path).map_err(err)?))
            }
        }
    }
}
impl Drop for Bundle {
    fn drop(&mut self) {
        let Self::Disk(path) = self else { return };
        if !crate::machine_startup::can_clean_clipboard() {
            return;
        }
        let _ = fs::remove_file(&*path);
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir(parent.join("files"));
            let _ = fs::remove_dir(parent);
        }
    }
}
enum BundleWriter {
    Memory(Vec<u8>),
    Disk(File, Bundle),
}
impl BundleWriter {
    fn disk(root: &Path, needed: u64) -> Result<Self, String> {
        crate::machine_startup::limit_clipboard()?;
        let dir = new_dir(root, needed)?;
        let path = dir.join("bundle");
        let file = File::create_new(&path).map_err(|e| {
            let _ = fs::remove_dir(dir);
            err(format!("Создание временного файла: {e}"))
        })?;
        Ok(Self::Disk(file, Bundle::Disk(path)))
    }
    fn append(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            Self::Memory(buffer) => {
                buffer.extend_from_slice(bytes);
                Ok(())
            }
            Self::Disk(file, _) => file.write_all(bytes).map_err(err),
        }
    }
    fn finish(self) -> Result<Bundle, String> {
        match self {
            Self::Memory(bytes) => Ok(Bundle::Memory(bytes.into())),
            Self::Disk(file, body) => {
                file.sync_all().map_err(err)?;
                Ok(body)
            }
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Offer {
    id: String,
    size: u64,
    hash: Vec<u8>,
}
struct Incoming {
    offer: Offer,
    writer: BundleWriter,
    received: u64,
    hash: Context,
    generation: u64,
}
struct Outgoing {
    file: Box<dyn Read + Send>,
    archive: Arc<Archive>,
    peer: usize,
    stage: u8,
    offset: u64,
}
pub enum Command {
    Enable(bool),
    Peers(Vec<usize>),
    Incoming(usize, Data),
}
struct Delivery {
    id: String,
    awaiting: HashSet<usize>,
    total: usize,
    sent_at: Option<Instant>,
}
impl Delivery {
    fn confirmed(&self) -> String {
        format!(
            "Буфер принят: {} из {} ПК",
            self.total - self.awaiting.len(),
            self.total
        )
    }
}
pub struct Service {
    pub events: Receiver<(usize, Data)>,
    status: Arc<Mutex<Option<String>>>,
    tx: SyncSender<Command>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    permissions: Arc<Mutex<Permissions>>,
}
#[derive(Default)]
struct Permissions {
    enabled: bool,
    peers: HashSet<usize>,
    revision: u64,
}
impl Service {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::sync_channel(128);
        let (out, events) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let permissions = Arc::new(Mutex::new(Permissions::default()));
        let permission_worker = permissions.clone();
        let status = Arc::new(Mutex::new(None));
        let worker_status = status.clone();
        let worker = thread::spawn(move || {
            let publish = |message| *worker_status.lock().unwrap() = Some(message);
            if let Err(e) = crate::machine_startup::limit_clipboard()
                .and_then(|()| unsafe { worker(rx, out, s, permission_worker, &publish) })
            {
                publish(e);
            }
        });
        Self {
            events,
            status,
            tx,
            stop,
            worker: Some(worker),
            permissions,
        }
    }
    pub fn take_status(&self) -> Option<String> {
        self.status.lock().unwrap().take()
    }
    pub fn command(&self, command: Command) -> bool {
        match command {
            Command::Enable(enabled) => {
                if let Ok(mut p) = self.permissions.lock() {
                    p.enabled = enabled;
                    p.revision += 1;
                    true
                } else {
                    false
                }
            }
            Command::Peers(peers) => {
                if let Ok(mut p) = self.permissions.lock() {
                    let peers = peers.into_iter().collect();
                    if p.peers != peers {
                        p.peers = peers;
                        p.revision += 1;
                    }
                    true
                } else {
                    false
                }
            }
            data => self.tx.try_send(data).is_ok(),
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}
fn err(e: impl std::fmt::Display) -> String {
    format!("Буфер обмена: {e}")
}
fn random_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| err("нет случайного ID"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn cache() -> PathBuf {
    Config::user_directory().join("clipboard")
}
fn cache_size(path: &Path) -> Result<u64, String> {
    use std::os::windows::fs::MetadataExt;
    let mut total = 0u64;
    if path.exists() {
        for e in fs::read_dir(path).map_err(err)? {
            let e = e.map_err(err)?;
            let m = fs::symlink_metadata(e.path()).map_err(err)?;
            if m.file_attributes() & 0x400 != 0 {
                return Err(err("ссылка в каталоге кэша"));
            }
            if m.is_dir() {
                total = total.saturating_add(cache_size(&e.path())?);
            } else {
                total = total.saturating_add(m.len());
            }
        }
    }
    Ok(total)
}
fn new_dir(root: &Path, needed: u64) -> Result<PathBuf, String> {
    use std::os::windows::fs::MetadataExt;
    // A regular file from an older/conflicting installation must be preserved.
    let alternate;
    let root = match fs::symlink_metadata(root) {
        Ok(m) if m.file_attributes() & 0x400 == 0 && m.is_file() => {
            alternate = root.with_file_name("clipboard-transfers");
            &alternate
        }
        _ => root,
    };
    fs::create_dir_all(root).map_err(|e| err(format!("Открытие каталога кэша: {e}")))?;
    if fs::symlink_metadata(root).map_err(err)?.file_attributes() & 0x400 != 0 {
        return Err(err("ссылка в каталоге кэша"));
    }
    if cache_size(root)?.saturating_add(needed) > CACHE_QUOTA {
        return Err(err("кэш заполнен (8 ГиБ). Удалите завершённые копии из %LOCALAPPDATA%\\NativeKVM\\clipboard после вставки файлов."));
    }
    for _ in 0..8 {
        let dir = root.join(random_id()?);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(format!("Создание каталога передачи: {e}"))),
        }
    }
    Err(err("Не удалось выделить новый каталог передачи"))
}
fn relative(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 16384 {
        return Err(err("неверное имя файла"));
    }
    for p in name.split('/') {
        let base = p.split('.').next().unwrap_or("").to_ascii_uppercase();
        if p.is_empty()
            || p == "."
            || p == ".."
            || p.ends_with([' ', '.'])
            || p.chars().any(|c| c < ' ' || "<>:\\|?*\"".contains(c))
            || matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
            )
            || ["COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³"].contains(&base.as_str())
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && matches!(base.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(err("недопустимый путь в буфере"));
        }
    }
    Ok(())
}
fn validate(entries: &[Entry]) -> Result<u64, String> {
    if entries.is_empty() || entries.len() > MAX_ENTRIES {
        return Err(err("неверное число элементов"));
    }
    let mut names = HashSet::new();
    let mut formats = HashSet::new();
    let mut total = 0u64;
    let mut memory = 0u64;
    for e in entries {
        match e.kind {
            Kind::File | Kind::Directory => {
                relative(&e.name)?;
                if !names.insert(e.name.to_lowercase()) {
                    return Err(err("повторное имя файла"));
                }
                if e.kind == Kind::Directory && e.size != 0 {
                    return Err(err("данные вместо каталога"));
                }
            }
            _ => {
                if !e.name.is_empty() || !formats.insert(format!("{:?}", e.kind)) {
                    return Err(err("повторный формат"));
                }
                memory = memory.checked_add(e.size).ok_or("Размер буфера")?;
            }
        }
        total = total.checked_add(e.size).ok_or("Размер буфера")?;
    }
    if total > MAX_BYTES || memory > MAX_MEMORY as u64 {
        return Err(err("лимит: 2 ГиБ файлов или 32 МиБ текста и изображений"));
    }
    Ok(total)
}
fn append_file(items: &mut Vec<Item>, path: &Path, name: String) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    relative(&name)?;
    if items.len() >= MAX_ENTRIES {
        return Err(err("слишком много файлов"));
    }
    let metadata = fs::symlink_metadata(path).map_err(err)?;
    if metadata.file_attributes() & 0x400 != 0 {
        return Err(err("ссылки и точки повторной обработки не передаются"));
    }
    let directory = metadata.is_dir();
    items.push(Item {
        entry: Entry {
            kind: if directory {
                Kind::Directory
            } else {
                Kind::File
            },
            name: name.clone(),
            size: if directory { 0 } else { metadata.len() },
        },
        payload: if directory {
            Payload::Directory
        } else {
            Payload::File(path.to_owned())
        },
    });
    if directory {
        for child in fs::read_dir(path).map_err(err)? {
            let child = child.map_err(err)?;
            let part = child
                .file_name()
                .into_string()
                .map_err(|_| err("имя файла не Unicode"))?;
            append_file(items, &child.path(), format!("{name}/{part}"))?;
        }
    }
    Ok(())
}
fn pack(root: &Path, snapshot: Snapshot, stop: &AtomicBool) -> Result<Archive, String> {
    let entries: Vec<_> = snapshot.items.iter().map(|i| i.entry.clone()).collect();
    let payload_size = validate(&entries)?;
    let manifest = serde_json::to_vec(&entries).map_err(err)?;
    if manifest.len() > MAX_MANIFEST {
        return Err(err("слишком большой список файлов"));
    }
    let id = random_id()?;
    let size = payload_size + manifest.len() as u64 + 4;
    let mut writer = if snapshot
        .items
        .iter()
        .all(|i| matches!(i.payload, Payload::Memory(_)))
    {
        BundleWriter::Memory(Vec::with_capacity(size as usize))
    } else {
        BundleWriter::disk(root, size)?
    };
    let mut hash = Context::new(&SHA256);
    let mut write = |bytes: &[u8]| -> Result<(), String> {
        writer.append(bytes)?;
        hash.update(bytes);
        Ok(())
    };
    write(&(manifest.len() as u32).to_be_bytes())?;
    write(&manifest)?;
    let mut buffer = [0u8; 16384];
    for item in snapshot.items {
        if stop.load(Ordering::Acquire) {
            return Err(err("операция отменена"));
        }
        match item.payload {
            Payload::Memory(bytes) => write(&bytes)?,
            Payload::Directory => (),
            Payload::File(p) => {
                let mut source = File::open(p).map_err(err)?;
                let mut remaining = item.entry.size;
                while remaining != 0 {
                    if stop.load(Ordering::Acquire) {
                        return Err(err("операция отменена"));
                    }
                    let n = source
                        .read(&mut buffer[..remaining.min(16384) as usize])
                        .map_err(err)?;
                    if n == 0 {
                        return Err(err("файл изменился при копировании"));
                    }
                    write(&buffer[..n])?;
                    remaining -= n as u64;
                }
                if source.read(&mut buffer[..1]).map_err(err)? != 0 {
                    return Err(err("файл изменился при копировании"));
                }
            }
        }
    }
    Ok(Archive {
        id,
        body: writer.finish()?,
        size,
        hash: hash.finish().as_ref().try_into().unwrap(),
    })
}
fn unpack(archive: &Archive, cache_root: &Path) -> Result<Vec<(Kind, Vec<u8>)>, String> {
    let mut source = archive.body.reader()?;
    let mut head = [0u8; 4];
    source.read_exact(&mut head).map_err(err)?;
    let len = u32::from_be_bytes(head) as usize;
    if len == 0 || len > MAX_MANIFEST {
        return Err(err("неверный манифест"));
    }
    let mut manifest = vec![0u8; len];
    source.read_exact(&mut manifest).map_err(err)?;
    let entries: Vec<Entry> = serde_json::from_slice(&manifest).map_err(err)?;
    let total = validate(&entries)?;
    if total + len as u64 + 4 != archive.size {
        return Err(err("размеры архива не совпадают"));
    }
    let root = if entries
        .iter()
        .any(|e| matches!(e.kind, Kind::File | Kind::Directory))
    {
        crate::machine_startup::limit_clipboard()?;
        let dir = match &archive.body {
            Bundle::Memory(_) => new_dir(cache_root, total)?,
            Bundle::Disk(path) => path.parent().ok_or("Нет каталога кэша")?.to_owned(),
        };
        let files = dir.join("files");
        fs::create_dir(&files).map_err(|e| err(format!("Распаковка файлов: {e}")))?;
        Some(files)
    } else {
        None
    };
    let mut formats = Vec::new();
    let mut roots = Vec::new();
    let mut root_names = HashSet::new();
    for entry in entries {
        match entry.kind {
            Kind::File | Kind::Directory => {
                let root = root.as_ref().ok_or("Нет каталога кэша")?;
                let path = root.join(entry.name.replace('/', "\\"));
                if !path.starts_with(root) {
                    return Err(err("путь вне кэша"));
                }
                let first = entry.name.split('/').next().unwrap();
                if root_names.insert(first.to_lowercase()) {
                    roots.push(root.join(first));
                }
                if entry.kind == Kind::Directory {
                    fs::create_dir_all(&path).map_err(err)?;
                } else {
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent).map_err(err)?;
                    }
                    let mut output = File::create_new(&path).map_err(err)?;
                    let n = std::io::copy(&mut (&mut source).take(entry.size), &mut output)
                        .map_err(err)?;
                    if n != entry.size {
                        return Err(err("обрезанный файл"));
                    }
                }
            }
            kind => {
                let mut bytes = vec![0; entry.size as usize];
                source.read_exact(&mut bytes).map_err(err)?;
                validate_memory(&kind, &bytes)?;
                formats.push((kind, bytes));
            }
        }
    }
    if !roots.is_empty() {
        formats.push((Kind::File, drop_files(&roots)?));
    }
    Ok(formats)
}
fn validate_memory(kind: &Kind, bytes: &[u8]) -> Result<(), String> {
    let valid = match kind {
        Kind::Text => bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes.ends_with(&[0, 0]),
        Kind::Png => valid_png(bytes),
        Kind::Dib | Kind::DibV5 => valid_dib(bytes),
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(err("неверные данные формата"))
    }
}
fn valid_png(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.len() < 33 {
        return false;
    }
    let mut offset = 8;
    let mut first = true;
    while bytes.len().saturating_sub(offset) >= 12 {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        if len > bytes.len() - offset - 12 {
            return false;
        }
        let kind = &bytes[offset + 4..offset + 8];
        if first {
            if kind != b"IHDR" || len != 13 {
                return false;
            }
            let w = u32::from_be_bytes(bytes[offset + 8..offset + 12].try_into().unwrap());
            let h = u32::from_be_bytes(bytes[offset + 12..offset + 16].try_into().unwrap());
            if w == 0 || h == 0 || w > 32768 || h > 32768 {
                return false;
            }
            first = false;
        }
        offset += len + 12;
        if kind == b"IEND" {
            return len == 0 && offset == bytes.len();
        }
    }
    false
}
fn valid_dib(bytes: &[u8]) -> bool {
    if bytes.len() < 40 {
        return false;
    }
    let u32_at = |n| u32::from_le_bytes(bytes[n..n + 4].try_into().unwrap());
    let h = u32_at(0) as u64;
    let width = u32_at(4) as i32;
    let height = u32_at(8) as i32;
    let planes = u16::from_le_bytes(bytes[12..14].try_into().unwrap());
    let bits = u16::from_le_bytes(bytes[14..16].try_into().unwrap());
    let compression = u32_at(16);
    if ![40, 52, 56, 108, 124].contains(&h)
        || h > bytes.len() as u64
        || width <= 0
        || width > 32768
        || height == 0
        || height.unsigned_abs() > 32768
        || planes != 1
        || ![1, 4, 8, 16, 24, 32].contains(&bits)
        || ![0, 3, 6].contains(&compression)
    {
        return false;
    }
    let colors = u32_at(32) as u64;
    let palette = if bits <= 8 {
        if colors == 0 {
            1u64 << bits
        } else if colors <= 1u64 << bits {
            colors
        } else {
            return false;
        }
    } else {
        colors
    };
    let masks = if h == 40 {
        match compression {
            3 => 12,
            6 => 16,
            _ => 0,
        }
    } else {
        0
    };
    let rows = (width as u64 * bits as u64).div_ceil(32) * 4 * height.unsigned_abs() as u64;
    h + masks + palette * 4 + rows <= bytes.len() as u64
}
fn drop_files(paths: &[PathBuf]) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; 20];
    bytes[..4].copy_from_slice(&20u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        let text = path.to_str().ok_or("Путь не Unicode")?;
        for unit in wide(text) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    Ok(bytes)
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
unsafe fn open(hwnd: HWND) -> Result<Open, String> {
    if OpenClipboard(hwnd) == 0 {
        Err(err("буфер занят другим приложением"))
    } else {
        Ok(Open)
    }
}
unsafe fn read_native(hwnd: HWND) -> Result<Snapshot, String> {
    let _open = open(hwnd)?;
    let mut items = Vec::new();
    if IsClipboardFormatAvailable(CF_FILES) != 0 {
        let handle = GetClipboardData(CF_FILES);
        if handle.is_null() {
            return Err(err("нет списка файлов"));
        }
        let count = DragQueryFileW(handle, 0xffff_ffff, null_mut(), 0);
        if count as usize > MAX_ENTRIES {
            return Err(err("слишком много файлов"));
        }
        for i in 0..count {
            let n = DragQueryFileW(handle, i, null_mut(), 0);
            if n > 32767 {
                return Err(err("слишком длинный путь"));
            }
            let mut path = vec![0u16; n as usize + 1];
            DragQueryFileW(handle, i, path.as_mut_ptr(), n + 1);
            let path = PathBuf::from(String::from_utf16(&path[..n as usize]).map_err(err)?);
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Некорректное имя файла")?
                .to_owned();
            // Enumeration and file IO happen after closing the clipboard, on the packing thread.
            items.push(Item {
                entry: Entry {
                    kind: Kind::File,
                    name,
                    size: 0,
                },
                payload: Payload::File(path),
            });
        }
    } else {
        let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        for (format, kind) in [
            (CF_TEXT_UTF16, Kind::Text),
            (CF_DIB_DATA, Kind::Dib),
            (CF_DIB_V5, Kind::DibV5),
            (png, Kind::Png),
        ] {
            if format == 0 || IsClipboardFormatAvailable(format) == 0 {
                continue;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return Err(err("формат недоступен"));
            }
            let size = GlobalSize(handle);
            if size > MAX_MEMORY {
                return Err(err("формат больше 32 МиБ"));
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err(err("не удалось прочитать формат"));
            }
            let mut bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
            GlobalUnlock(handle);
            if kind == Kind::Text {
                if let Some(n) = bytes.as_chunks::<2>().0.iter().position(|p| *p == [0, 0]) {
                    bytes.truncate((n + 1) * 2);
                }
            }
            validate_memory(&kind, &bytes)?;
            items.push(Item {
                entry: Entry {
                    kind,
                    name: String::new(),
                    size: bytes.len() as u64,
                },
                payload: Payload::Memory(bytes),
            });
        }
    }
    if items.is_empty() {
        return Err(err("нет поддерживаемого текста, изображения или файлов"));
    }
    Ok(Snapshot { items })
}
unsafe fn write_native(hwnd: HWND, formats: &[(Kind, Vec<u8>)]) -> Result<(), String> {
    let _open = open(hwnd)?;
    let mut allocations = Vec::new();
    for (kind, bytes) in formats {
        let format = match kind {
            Kind::Text => CF_TEXT_UTF16,
            Kind::Dib => CF_DIB_DATA,
            Kind::DibV5 => CF_DIB_V5,
            Kind::Png => RegisterClipboardFormatW(wide("PNG").as_ptr()),
            Kind::File => CF_FILES,
            Kind::Directory => continue,
        };
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        let ptr = if handle.is_null() {
            null_mut()
        } else {
            GlobalLock(handle)
        };
        if ptr.is_null() {
            if !handle.is_null() {
                GlobalFree(handle);
            }
            for (_, h) in allocations {
                GlobalFree(h);
            }
            return Err(err("нет памяти для буфера"));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
        GlobalUnlock(handle);
        allocations.push((format, handle));
    }
    if EmptyClipboard() == 0 {
        for (_, h) in allocations {
            GlobalFree(h);
        }
        return Err(err("не удалось заменить буфер"));
    }
    let mut success = true;
    for (format, handle) in allocations {
        if SetClipboardData(format, handle).is_null() {
            GlobalFree(handle);
            success = false;
        }
    }
    if success {
        Ok(())
    } else {
        Err(err("Windows отклонила формат"))
    }
}

unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, w, l)
}
unsafe fn worker(
    commands: Receiver<Command>,
    events: SyncSender<(usize, Data)>,
    stop: Arc<AtomicBool>,
    permissions: Arc<Mutex<Permissions>>,
    status: &impl Fn(String),
) -> Result<(), String> {
    let instance = GetModuleHandleW(null());
    let class = wide("KvmClipboardListener");
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(window);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        class.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(err("не удалось создать обработчик"));
    }
    if AddClipboardFormatListener(hwnd) == 0 {
        DestroyWindow(hwnd);
        return Err(err("не удалось слушать изменения"));
    }
    let mut enabled = false;
    let mut peers = HashSet::new();
    let mut sequence = GetClipboardSequenceNumber();
    let mut dirty = false;
    let mut incoming: HashMap<usize, Incoming> = HashMap::new();
    let mut outgoing = VecDeque::new();
    let mut pending: Option<(usize, Data)> = None;
    let mut acknowledgements = VecDeque::<(usize, Data)>::new();
    let mut delivery: Option<Delivery> = None;
    let mut seen = VecDeque::<String>::new();
    let mut generation = 0u64;
    let mut permission_revision = 0;
    let (jobs_tx, jobs) = mpsc::sync_channel::<(
        u64,
        Option<usize>,
        Result<(Archive, Option<Vec<(Kind, Vec<u8>)>>), String>,
    )>(8);
    let mut busy = false;
    let mut job_count = 0usize;
    let mut retries = 0u8;
    let mut ready_jobs = VecDeque::new();
    let mut last_progress = Instant::now();
    while !stop.load(Ordering::Acquire) {
        {
            let p = permissions
                .lock()
                .map_err(|_| err("состояние разрешений недоступно"))?;
            if p.revision != permission_revision {
                enabled = p.enabled;
                peers = p.peers.clone();
                permission_revision = p.revision;
                sequence = GetClipboardSequenceNumber();
                dirty = false;
                generation += 1;
                incoming.clear();
                outgoing.clear();
                pending = None;
                acknowledgements.retain(|(peer, _)| enabled && peers.contains(peer));
                if delivery.take().is_some() && enabled {
                    status("Список получателей изменился. Скопируйте ещё раз.".into());
                }
            }
        }
        for command in commands.try_iter().take(64) {
            match command {
                Command::Incoming(peer, data) if enabled && peers.contains(&peer) => {
                    let result = (|| -> Result<(), String> {
                        match data.kind {
                            BEGIN => {
                                incoming.remove(&peer);
                                let offer: Offer =
                                    serde_json::from_slice(&data.bytes).map_err(err)?;
                                if !valid_id(&offer.id)
                                    || offer.hash.len() != 32
                                    || offer.size < 4
                                    || offer.size > MAX_BYTES + MAX_MANIFEST as u64 + 4
                                {
                                    return Err(err("неверное предложение"));
                                }
                                if seen.contains(&offer.id) {
                                    return Ok(());
                                }
                                let reserved: u64 = incoming
                                    .values()
                                    .filter(|transfer| {
                                        matches!(transfer.writer, BundleWriter::Memory(_))
                                    })
                                    .map(|transfer| transfer.offer.size)
                                    .sum();
                                let writer = if offer.size <= MAX_MEMORY_BUNDLE
                                    && reserved + offer.size <= 2 * MAX_MEMORY_BUNDLE
                                {
                                    BundleWriter::Memory(Vec::new())
                                } else {
                                    BundleWriter::disk(&cache(), offer.size.saturating_mul(2))?
                                };
                                incoming.insert(
                                    peer,
                                    Incoming {
                                        offer,
                                        writer,
                                        received: 0,
                                        hash: Context::new(&SHA256),
                                        generation,
                                    },
                                );
                            }
                            CHUNK => {
                                if let Some(i) = incoming.get_mut(&peer) {
                                    if data.bytes.len() < 8 {
                                        return Err(err("обрезанный блок"));
                                    }
                                    let offset =
                                        u64::from_be_bytes(data.bytes[..8].try_into().unwrap());
                                    let bytes = &data.bytes[8..];
                                    if offset != i.received
                                        || i.received + bytes.len() as u64 > i.offer.size
                                    {
                                        return Err(err("порядок или размер блока"));
                                    }
                                    i.writer.append(bytes)?;
                                    i.hash.update(bytes);
                                    i.received += bytes.len() as u64;
                                    if last_progress.elapsed() > Duration::from_millis(500) {
                                        status(format!(
                                            "Получение буфера: {}%",
                                            i.received.saturating_mul(100) / i.offer.size
                                        ));
                                        last_progress = Instant::now();
                                    }
                                }
                            }
                            END => {
                                if let Some(i) = incoming.remove(&peer) {
                                    if seen.contains(&i.offer.id) {
                                        return Ok(());
                                    }
                                    if !data.bytes.is_empty()
                                        || i.received != i.offer.size
                                        || i.hash.clone().finish().as_ref() != i.offer.hash
                                    {
                                        return Err(err("контрольная сумма не совпала"));
                                    }
                                    if job_count >= 4 {
                                        return Err(err("обработка занята, повторите копирование"));
                                    }
                                    let archive = Archive {
                                        id: i.offer.id.clone(),
                                        body: i.writer.finish()?,
                                        size: i.offer.size,
                                        hash: i.offer.hash.clone().try_into().unwrap(),
                                    };
                                    seen.push_back(archive.id.clone());
                                    while seen.len() > 128 {
                                        seen.pop_front();
                                    }
                                    let tx = jobs_tx.clone();
                                    let g = i.generation;
                                    job_count += 1;
                                    thread::spawn(move || {
                                        let result = crate::machine_startup::limit_clipboard()
                                            .and_then(|()| unpack(&archive, &cache()))
                                            .map(|f| (archive, Some(f)));
                                        let _ = tx.send((g, Some(peer), result));
                                    });
                                }
                            }
                            APPLIED => {
                                if let Some(current) = &mut delivery {
                                    if data.bytes == current.id.as_bytes()
                                        && current.awaiting.remove(&peer)
                                    {
                                        status(current.confirmed());
                                        if current.awaiting.is_empty() {
                                            delivery = None;
                                        }
                                    }
                                }
                            }
                            _ => return Err(err("неизвестное сообщение")),
                        }
                        Ok(())
                    })();
                    if let Err(e) = result {
                        incoming.remove(&peer);
                        status(e);
                    }
                }
                _ => (),
            }
        }
        let mut message: MSG = zeroed();
        for _ in 0..64 {
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            if message.message == WM_CLIPBOARDUPDATE
                && GetClipboardSequenceNumber() != sequence
                && GetClipboardOwner() != hwnd
            {
                dirty = true;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if enabled && dirty && !busy && job_count < 4 && !peers.is_empty() {
            sequence = GetClipboardSequenceNumber();
            dirty = false;
            generation += 1;
            let g = generation;
            match read_native(hwnd) {
                Ok(snapshot) => {
                    busy = true;
                    job_count += 1;
                    retries = 0;
                    let tx = jobs_tx.clone();
                    let s = stop.clone();
                    thread::spawn(move || {
                        let result = (|| {
                            crate::machine_startup::limit_clipboard()?;
                            let mut expanded = Vec::new();
                            for item in snapshot.items {
                                match item.payload {
                                    Payload::File(p) => {
                                        append_file(&mut expanded, &p, item.entry.name)?
                                    }
                                    _ => expanded.push(item),
                                }
                            }
                            pack(&cache(), Snapshot { items: expanded }, &s).map(|a| (a, None))
                        })();
                        let _ = tx.send((g, None, result));
                    });
                    status("Подготовка буфера…".into());
                }
                Err(e) => {
                    if e.contains("буфер занят") && retries < 30 {
                        dirty = true;
                        retries += 1;
                    } else {
                        retries = 0;
                        status(e);
                    }
                }
            }
        }
        for result in jobs.try_iter() {
            job_count = job_count.saturating_sub(1);
            if result.1.is_none() {
                busy = false;
            }
            ready_jobs.push_back((result, 0u8));
        }
        if let Some(((g, origin, result), attempt)) = ready_jobs.pop_front() {
            if origin.is_none() {
                busy = false;
            }
            if !enabled || dirty || g != generation || origin.is_some_and(|p| !peers.contains(&p)) {
                continue;
            }
            match result {
                Ok((archive, formats)) => {
                    if let Some(f) = &formats {
                        let permission = permissions
                            .lock()
                            .map_err(|_| err("состояние разрешений недоступно"))?;
                        if !permission.enabled || permission.revision != permission_revision {
                            continue;
                        }
                        match write_native(hwnd, f) {
                            Ok(()) => {
                                sequence = GetClipboardSequenceNumber();
                                dirty = false;
                                status("Буфер получен: можно вставлять".into());
                                if let Some(peer) = origin {
                                    // Only the most recent copy from each peer needs a receipt.
                                    acknowledgements.retain(|(p, _)| *p != peer);
                                    acknowledgements.push_back((
                                        peer,
                                        Data {
                                            kind: APPLIED,
                                            bytes: archive.id.as_bytes().to_vec(),
                                        },
                                    ));
                                }
                            }
                            Err(e) => {
                                if e.contains("буфер занят") && attempt < 100 {
                                    ready_jobs.push_front((
                                        (g, origin, Ok((archive, formats))),
                                        attempt + 1,
                                    ));
                                } else {
                                    status(e);
                                }
                                thread::sleep(Duration::from_millis(5));
                                continue;
                            }
                        }
                    }
                    seen.push_back(archive.id.clone());
                    while seen.len() > 128 {
                        seen.pop_front();
                    }
                    outgoing.clear();
                    pending = None;
                    delivery = None;
                    let archive = Arc::new(archive);
                    for peer in &peers {
                        if origin == Some(*peer) {
                            continue;
                        }
                        match archive.body.reader() {
                            Ok(file) => outgoing.push_back(Outgoing {
                                archive: archive.clone(),
                                file,
                                peer: *peer,
                                stage: 0,
                                offset: 0,
                            }),
                            Err(e) => {
                                outgoing.clear();
                                status(err(e));
                                break;
                            }
                        }
                    }
                    if origin.is_none() && !outgoing.is_empty() {
                        delivery = Some(Delivery {
                            id: archive.id.clone(),
                            awaiting: outgoing.iter().map(|o| o.peer).collect(),
                            total: outgoing.len(),
                            sent_at: None,
                        });
                    }
                }
                Err(e) => status(e),
            }
        }
        if let Some(receipt) = acknowledgements.pop_front() {
            match events.try_send(receipt) {
                Ok(()) => (),
                Err(mpsc::TrySendError::Full(r)) => acknowledgements.push_front(r),
                Err(_) => break,
            }
        }
        if let Some((peer, data)) = pending.take() {
            let last_end = data.kind == END && outgoing.is_empty();
            match events.try_send((peer, data)) {
                Ok(()) if last_end => {
                    if let Some(current) = &mut delivery {
                        current.sent_at = Some(Instant::now());
                        status(format!(
                            "Ожидаем подтверждение: {} из {} ПК приняли буфер",
                            current.total - current.awaiting.len(),
                            current.total
                        ));
                    }
                }
                Ok(()) => (),
                Err(mpsc::TrySendError::Full(e)) => pending = Some(e),
                Err(_) => break,
            }
        }
        if pending.is_none() {
            if let Some(mut o) = outgoing.pop_front() {
                let result = (|| -> Result<Data, String> {
                    match o.stage {
                        0 => {
                            o.stage = 1;
                            Ok(Data {
                                kind: BEGIN,
                                bytes: serde_json::to_vec(&Offer {
                                    id: o.archive.id.clone(),
                                    size: o.archive.size,
                                    hash: o.archive.hash.to_vec(),
                                })
                                .map_err(err)?,
                            })
                        }
                        1 => {
                            let mut bytes = vec![0u8; crate::lan::MAX_DATA];
                            bytes[..8].copy_from_slice(&o.offset.to_be_bytes());
                            let n = o.file.read(&mut bytes[8..]).map_err(err)?;
                            bytes.truncate(n + 8);
                            o.offset += n as u64;
                            if last_progress.elapsed() > Duration::from_millis(500) {
                                status(format!(
                                    "Отправка буфера: {}%",
                                    o.offset.saturating_mul(100) / o.archive.size
                                ));
                                last_progress = Instant::now();
                            }
                            if o.offset == o.archive.size {
                                o.stage = 2;
                            }
                            if n == 0 {
                                return Err(err("архив оборван"));
                            }
                            Ok(Data { kind: CHUNK, bytes })
                        }
                        _ => {
                            o.stage = 3;
                            Ok(Data {
                                kind: END,
                                bytes: Vec::new(),
                            })
                        }
                    }
                })();
                match result {
                    Ok(data) => {
                        pending = Some((o.peer, data));
                        if o.stage < 3 {
                            outgoing.push_back(o);
                        }
                    }
                    Err(e) => {
                        delivery = None;
                        outgoing.clear();
                        status(e);
                    }
                }
            }
        }
        if let Some(current) = &mut delivery {
            if current
                .sent_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(120))
            {
                current.sent_at = None;
                status(format!(
                    "Подтверждение получено от {} из {} ПК. Проверьте вставку на остальных.",
                    current.total - current.awaiting.len(),
                    current.total
                ));
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    RemoveClipboardFormatListener(hwnd);
    DestroyWindow(hwnd);
    Ok(())
}

#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_transfer_survives_occupied_cache_without_disk_io() {
        let root =
            std::env::temp_dir().join(format!("clipboard-conflict-{}", random_id().unwrap()));
        fs::write(&root, b"keep").unwrap();
        let bytes = vec![65, 0, 0, 0];
        let snapshot = Snapshot {
            items: vec![Item {
                entry: Entry {
                    kind: Kind::Text,
                    name: String::new(),
                    size: bytes.len() as u64,
                },
                payload: Payload::Memory(bytes.clone()),
            }],
        };
        let archive = pack(&root, snapshot, &AtomicBool::new(false)).unwrap();
        assert!(matches!(archive.body, Bundle::Memory(_)));
        assert_eq!(unpack(&archive, &root).unwrap(), vec![(Kind::Text, bytes)]);
        assert_eq!(fs::read(&root).unwrap(), b"keep");
        fs::remove_file(root).unwrap();
    }
    #[test]
    fn archive_roundtrip_text_image_files_and_empty_directory() {
        let base =
            std::env::temp_dir().join(format!("kvm-clipboard-test-{}", random_id().unwrap()));
        fs::create_dir(&base).unwrap();
        let original = base.join("original.bin");
        let content: Vec<u8> = (0..70000).map(|i| (i % 251) as u8).collect();
        fs::write(&original, &content).unwrap();
        let text: Vec<u8> = "Текст 😀\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut dib = vec![0u8; 44];
        dib[..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..].copy_from_slice(&[20, 80, 180, 255]);
        let snapshot = Snapshot {
            items: vec![
                Item {
                    entry: Entry {
                        kind: Kind::Text,
                        name: String::new(),
                        size: text.len() as u64,
                    },
                    payload: Payload::Memory(text.clone()),
                },
                Item {
                    entry: Entry {
                        kind: Kind::Dib,
                        name: String::new(),
                        size: dib.len() as u64,
                    },
                    payload: Payload::Memory(dib.clone()),
                },
                Item {
                    entry: Entry {
                        kind: Kind::File,
                        name: "Тест/данные.bin".into(),
                        size: content.len() as u64,
                    },
                    payload: Payload::File(original),
                },
                Item {
                    entry: Entry {
                        kind: Kind::Directory,
                        name: "Пустая папка".into(),
                        size: 0,
                    },
                    payload: Payload::Directory,
                },
            ],
        };
        let archive = pack(&base, snapshot, &AtomicBool::new(false)).unwrap();
        let Bundle::Disk(path) = &archive.body else {
            panic!("file bundle must be streamed")
        };
        assert_eq!(
            ring::digest::digest(&SHA256, &fs::read(path).unwrap()).as_ref(),
            archive.hash
        );
        let formats = unpack(&archive, &base).unwrap();
        assert!(formats.contains(&(Kind::Text, text)));
        assert!(formats.contains(&(Kind::Dib, dib)));
        assert_eq!(
            fs::read(path.parent().unwrap().join("files/Тест/данные.bin")).unwrap(),
            content
        );
        assert!(path.parent().unwrap().join("files/Пустая папка").is_dir());
        drop(archive);
        let absolute = base.canonicalize().unwrap();
        assert!(absolute.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(absolute).unwrap();
    }
    #[test]
    fn rejects_truncated_dib_and_archive_path_escape() {
        let mut bytes = vec![0u8; 40];
        bytes[..4].copy_from_slice(&40u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&400i32.to_le_bytes());
        bytes[8..12].copy_from_slice(&400i32.to_le_bytes());
        bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&32u16.to_le_bytes());
        assert!(!valid_dib(&bytes));
        assert!(validate(&[Entry {
            kind: Kind::File,
            name: "../outside.txt".into(),
            size: 0
        }])
        .is_err());
    }
    #[test]
    fn rejects_windows_paths_aliases_and_duplicate_names() {
        for p in [
            "../x", "C:/x", "/x", "x\\y", "CON.txt", "a/aux", "x:stream", "a.", "a ", "a//b",
        ] {
            assert!(relative(p).is_err(), "{p}");
        }
        relative("каталог/файл.txt").unwrap();
        let entry = Entry {
            kind: Kind::File,
            name: "a".into(),
            size: 1,
        };
        assert!(validate(&[entry.clone(), entry]).is_err());
    }
    #[test]
    fn bounds_memory_and_total_and_rejects_invalid_images() {
        assert!(validate(&[Entry {
            kind: Kind::Text,
            name: String::new(),
            size: MAX_MEMORY as u64 + 1
        }])
        .is_err());
        assert!(validate_memory(&Kind::Png, b"not png").is_err());
        assert!(validate_memory(&Kind::Text, &[1, 2, 0]).is_err());
    }
    #[test]
    fn unicode_drop_files_is_wide_and_terminated() {
        let bytes = drop_files(&[PathBuf::from("C:\\Тест\\a.txt")]).unwrap();
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes());
        assert!(bytes.ends_with(&[0, 0, 0, 0]));
    }
}
