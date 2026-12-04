//! One interactive ScreenLink per Windows logon session, regardless of the portable directory.
use crate::platform::wide;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

pub struct Guard(HANDLE);
impl Guard {
    fn claim(name: &str) -> Result<Option<Self>, String> {
        let handle = unsafe { CreateMutexW(null(), 0, wide(name).as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            Ok(None)
        } else {
            Ok(Some(Self(handle)))
        }
    }
    pub fn enter(show: bool) -> Result<Option<Self>, String> {
        let guard = Self::claim("Local\\NativeKVM.Interactive");
        // Older releases do not own our mutex, but have the same window class.
        let window = unsafe { FindWindowW(wide("KvmDesktopWindow").as_ptr(), null()) };
        if !window.is_null() {
            if show {
                unsafe {
                    crate::tray::restore(window);
                }
            }
            return Ok(None);
        }
        let guard = guard?;
        if guard.is_none() && show {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(
                        &crate::i18n::Language::saved()
                            .text("ScreenLink уже запускается в этом сеансе Windows."),
                    )
                    .as_ptr(),
                    wide("ScreenLink").as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        Ok(guard)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[derive(serde::Serialize)]
pub struct PortOwner {
    pub pid: u32,
    pub executable: String,
}
pub fn port_owners(port: u16) -> Vec<PortOwner> {
    use windows_sys::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_INET};
    unsafe {
        let mut size = 0;
        GetExtendedTcpTable(
            null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size == 0 || size > 4 * 1024 * 1024 {
            return Vec::new();
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        if GetExtendedTcpTable(
            buffer.as_mut_ptr().cast(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        ) != 0
        {
            return Vec::new();
        }
        let ptr = buffer.as_ptr().cast::<u8>();
        let offset = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        let count = ptr.cast::<u32>().read_unaligned() as usize;
        if size as usize > buffer.len() * 8
            || offset + count.saturating_mul(std::mem::size_of::<MIB_TCPROW_OWNER_PID>())
                > size as usize
        {
            return Vec::new();
        }
        let mut owners = Vec::new();
        for i in 0..count {
            let row = ptr
                .add(offset + i * std::mem::size_of::<MIB_TCPROW_OWNER_PID>())
                .cast::<MIB_TCPROW_OWNER_PID>()
                .read_unaligned();
            if u16::from_be(row.dwLocalPort as u16) != port
                || owners.iter().any(|o: &PortOwner| o.pid == row.dwOwningPid)
            {
                continue;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.dwOwningPid);
            let mut name = String::new();
            if !process.is_null() {
                let mut chars = [0u16; 32768];
                let mut count = chars.len() as u32;
                if QueryFullProcessImageNameW(process, 0, chars.as_mut_ptr(), &mut count) != 0 {
                    let path = String::from_utf16_lossy(&chars[..count as usize]);
                    name = path.rsplit(['\\', '/']).next().unwrap_or("").into();
                }
                CloseHandle(process);
            }
            owners.push(PortOwner {
                pid: row.dwOwningPid,
                executable: name,
            });
        }
        owners
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn second_instance_cannot_claim_until_first_exits() {
        let name = format!("Local\\NativeKVM.Test.{}", std::process::id());
        let first = Guard::claim(&name).unwrap().unwrap();
        assert!(Guard::claim(&name).unwrap().is_none());
        drop(first);
        assert!(Guard::claim(&name).unwrap().is_some());
    }
    #[test]
    fn identifies_owner_of_loopback_listener() {
        let socket = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let owners = port_owners(socket.local_addr().unwrap().port());
        assert!(owners
            .iter()
            .any(|o| o.pid == std::process::id() && !o.executable.is_empty()));
    }
}
