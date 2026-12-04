//! User-bound identity and certificate pins. Never stored beside the portable executable.
use crate::security::Identity;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub fingerprint: String,
    pub address: String,
    pub port: u16,
    pub dial: bool,
    pub name: String,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    schema: u32,
    certificate: Vec<u8>,
    key: Vec<u8>,
    devices: Vec<Device>,
    revoked: Vec<String>,
}
pub struct Store {
    pub identity: Arc<Identity>,
    pub devices: Vec<Device>,
    revoked: Vec<String>,
    path: Option<PathBuf>,
}
#[derive(Debug, PartialEq)]
pub enum Decision {
    Trusted,
    Compare,
    Reject,
}
impl Store {
    pub fn decision(&self, pin: &str, previous: Option<&str>, _manual: bool) -> Decision {
        let changed = previous.is_some_and(|old| old != pin);
        if !valid_pin(pin) {
            Decision::Reject
        } else if self.known(pin) && !self.revoked(pin) && !changed {
            Decision::Trusted
        } else {
            // Forget revokes automatic approval, not the user's ability to pair again.
            // Incoming requests also require an explicit comparison on this computer.
            Decision::Compare
        }
    }
    pub fn temporary() -> Result<Self, String> {
        Ok(Self {
            identity: Arc::new(Identity::generate("kvm-peer.local")?),
            devices: Vec::new(),
            revoked: Vec::new(),
            path: None,
        })
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err("Хранилище доверия слишком велико".into());
                }
                let mut plain = protect(&bytes, false)?;
                let parsed = serde_json::from_slice::<Saved>(&plain);
                erase(&mut plain);
                let saved =
                    parsed.map_err(|_| "Повреждено хранилище доверия; подключения остановлены")?;
                if saved.schema != 1
                    || saved.certificate.is_empty()
                    || saved.key.is_empty()
                    || saved.devices.iter().any(|d| {
                        !valid_pin(&d.fingerprint)
                            || d.port == 0
                            || d.address.parse::<std::net::Ipv4Addr>().is_err()
                    })
                    || saved.revoked.iter().any(|p| !valid_pin(p))
                {
                    return Err("Некорректное хранилище доверия".into());
                }
                let identity = Identity {
                    certificate: saved.certificate.into(),
                    private_key: saved.key.into(),
                };
                // Validate that the protected certificate and private key still form a usable pair.
                crate::security::lan_configs(&identity, identity.certificate.clone())?;
                Ok(Self {
                    identity: Arc::new(identity),
                    devices: saved.devices,
                    revoked: saved.revoked,
                    path: Some(path.into()),
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut store = Self::temporary()?;
                store.path = Some(path.into());
                store.save()?;
                Ok(store)
            }
            Err(e) => Err(format!("Чтение доверенных устройств: {e}")),
        }
    }
    pub fn known(&self, pin: &str) -> bool {
        self.devices.iter().any(|d| d.fingerprint == pin)
    }
    pub fn revoked(&self, pin: &str) -> bool {
        self.revoked.iter().any(|p| p == pin)
    }
    pub fn remember(&mut self, device: Device) -> Result<(), String> {
        if !valid_pin(&device.fingerprint) {
            return Err("Некорректный сертификат".into());
        }
        let previous = self.devices.clone();
        let revoked = self.revoked.clone();
        self.devices.retain(|d| d.fingerprint != device.fingerprint);
        self.revoked.retain(|p| *p != device.fingerprint);
        self.devices.push(device);
        if let Err(e) = self.save() {
            self.devices = previous;
            self.revoked = revoked;
            return Err(e);
        }
        Ok(())
    }
    pub fn forget(&mut self, pin: &str) -> Result<(), String> {
        let previous = self.devices.clone();
        let revoked = self.revoked.clone();
        self.devices.retain(|d| d.fingerprint != pin);
        if valid_pin(pin) && !self.revoked(pin) {
            self.revoked.push(pin.into());
        }
        if let Err(e) = self.save() {
            self.devices = previous;
            self.revoked = revoked;
            return Err(e);
        }
        Ok(())
    }
    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut saved = Saved {
            schema: 1,
            certificate: self.identity.certificate.to_vec(),
            key: self.identity.private_key.secret_pkcs8_der().to_vec(),
            devices: self.devices.clone(),
            revoked: self.revoked.clone(),
        };
        let serialized = serde_json::to_vec(&saved);
        erase(&mut saved.key);
        let mut bytes = serialized.map_err(|e| e.to_string())?;
        let encrypted = protect(&bytes, true);
        erase(&mut bytes);
        let encrypted = encrypted?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, encrypted).map_err(|e| e.to_string())?;
        std::fs::rename(temp, path).map_err(|e| format!("Сохранение доверия: {e}"))
    }
}
fn valid_pin(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn erase(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}
fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().map_err(|_| "Размер DPAPI")?,
            pbData: bytes.as_ptr() as *mut u8,
        };
        let mut output: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let success = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if success == 0 {
            return Err(format!(
                "Защищённое хранилище Windows: {}",
                std::io::Error::last_os_error()
            ));
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = data.to_vec();
        erase(data);
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_and_forgotten_certificates_never_auto_approve() {
        let mut store = Store::temporary().unwrap();
        let pin = "1".repeat(64);
        let changed = "2".repeat(64);
        let device = Device {
            fingerprint: pin.clone(),
            address: "192.168.50.17".into(),
            port: 48800,
            dial: true,
            name: "Windows 7".into(),
        };
        assert_eq!(store.decision(&pin, None, false), Decision::Compare);
        store.remember(device.clone()).unwrap();
        assert_eq!(store.decision(&pin, Some(&pin), false), Decision::Trusted);
        assert_eq!(
            store.decision(&changed, Some(&pin), false),
            Decision::Compare
        );
        assert_eq!(
            store.decision(&changed, Some(&pin), true),
            Decision::Compare
        );
        store.forget(&pin).unwrap();
        assert_eq!(store.decision(&pin, None, false), Decision::Compare);
        assert_eq!(store.decision(&pin, None, true), Decision::Compare);
        store.remember(device).unwrap();
        assert_eq!(store.decision(&pin, None, false), Decision::Trusted);
    }
    #[test]
    fn persists_identity_pins_and_revocation_without_plaintext_key() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("checks/results/trust-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.dpapi", std::process::id()));
        let mut store = Store::load(&path).unwrap();
        let local = store.identity.fingerprint();
        let remote = Identity::generate("kvm-peer.local").unwrap().fingerprint();
        let device = Device {
            fingerprint: remote.clone(),
            address: "192.168.50.17".into(),
            port: 48800,
            dial: true,
            name: "Windows 7".into(),
        };
        assert!(!store.known(&remote));
        store.remember(device).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes
            .windows(32)
            .any(|s| s == &store.identity.private_key.secret_pkcs8_der()[..32]));
        let mut read = Store::load(&path).unwrap();
        assert_eq!(read.identity.fingerprint(), local);
        assert!(read.known(&remote));
        assert!(!read.known(&"0".repeat(64)));
        read.forget(&remote).unwrap();
        let read = Store::load(&path).unwrap();
        assert!(!read.known(&remote));
        assert!(read.revoked(&remote));
        std::fs::write(&path, b"invalid protected data").unwrap();
        assert!(Store::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
