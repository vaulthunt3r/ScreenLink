use serde::Serialize;
use std::mem::size_of;
use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetDC, GetDeviceCaps, GetMonitorInfoW, ReleaseDC, HDC, HMONITOR,
    LOGPIXELSX, MONITORINFOEXW,
};

// Icon resource ID in app.rc. LoadIcon returns a shared handle.
pub const APP_ICON_ID: usize = 101;
pub const PAUSED_ICON_ID: usize = 102;
pub unsafe fn app_icon() -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::LoadIconW,
    };
    LoadIconW(
        GetModuleHandleW(std::ptr::null()),
        APP_ICON_ID as *const u16,
    )
}

#[repr(C)]
struct OsVersion {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
    service_pack_major: u16,
    service_pack_minor: u16,
    suite_mask: u16,
    product_type: u8,
    reserved: u8,
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersion) -> i32;
}

#[derive(Debug, Serialize)]
pub struct Monitor {
    pub id: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

#[derive(Debug, Serialize)]
pub struct PlatformReport {
    pub name: &'static str,
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub service_pack_major: u16,
    pub system_dpi: i32,
    pub monitors: Vec<Monitor>,
}

pub fn probe() -> Result<PlatformReport, String> {
    let mut version: OsVersion = unsafe { std::mem::zeroed() };
    version.size = size_of::<OsVersion>() as u32;
    if unsafe { RtlGetVersion(&mut version) } != 0 {
        return Err("RtlGetVersion failed".into());
    }
    let mut monitors = Vec::<Monitor>::new();
    unsafe extern "system" fn enumerate(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let mut extended: MONITORINFOEXW = std::mem::zeroed();
        extended.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, &mut extended.monitorInfo) == 0 {
            return 0;
        }
        let list = &mut *(data as *mut Vec<Monitor>);
        let info = extended.monitorInfo;
        list.push(Monitor {
            id: String::from_utf16_lossy(
                &extended.szDevice[..extended.szDevice.iter().position(|c| *c == 0).unwrap_or(32)],
            ),
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            width: info.rcMonitor.right - info.rcMonitor.left,
            height: info.rcMonitor.bottom - info.rcMonitor.top,
            primary: info.dwFlags & 1 != 0,
        });
        1
    }
    if unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enumerate),
            &mut monitors as *mut _ as isize,
        )
    } == 0
        || monitors.is_empty()
    {
        return Err("EnumDisplayMonitors/GetMonitorInfoW failed".into());
    }
    let dc = unsafe { GetDC(std::ptr::null_mut()) };
    if dc.is_null() {
        return Err("GetDC failed".into());
    }
    let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) };
    unsafe {
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    Ok(PlatformReport {
        name: if version.product_type != 1 {
            "Windows Server"
        } else {
            match (version.major, version.minor, version.build) {
                (6, 1, _) => "Windows 7",
                (10, 0, build) if build >= 22000 => "Windows 11",
                (10, 0, _) => "Windows 10",
                _ => "Windows (other version)",
            }
        },
        major: version.major,
        minor: version.minor,
        build: version.build,
        service_pack_major: version.service_pack_major,
        system_dpi: dpi,
        monitors,
    })
}

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

/// GetAdaptersAddresses is available on Win7. Only operational private IPv4
/// interfaces are offered as addresses for connecting from another LAN computer.
pub fn lan_addresses() -> Result<Vec<std::net::Ipv4Addr>, String> {
    Ok(lan_interfaces()?.into_iter().map(|i| i.address).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LanInterface {
    pub address: std::net::Ipv4Addr,
    pub prefix: u8,
}
impl LanInterface {
    pub fn broadcast(self) -> Option<std::net::Ipv4Addr> {
        if !(1..=30).contains(&self.prefix) {
            return None;
        }
        Some(std::net::Ipv4Addr::from(
            u32::from(self.address) | (u32::MAX >> self.prefix),
        ))
    }
    pub fn contains(self, ip: std::net::Ipv4Addr) -> bool {
        if !(1..=32).contains(&self.prefix) {
            return false;
        }
        let mask = u32::MAX << (32 - self.prefix);
        u32::from(ip) & mask == u32::from(self.address) & mask
    }
}
pub fn lan_interfaces() -> Result<Vec<LanInterface>, String> {
    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut bytes = 16_384u32;
    for _ in 0..3 {
        // u64 storage guarantees the alignment required by the adapter structures.
        let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
        let head = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let result = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER,
                std::ptr::null(),
                head,
                &mut bytes,
            )
        };
        if result == ERROR_BUFFER_OVERFLOW {
            if bytes > 1_048_576 {
                return Err("Слишком большой список сетевых адаптеров".into());
            }
            continue;
        }
        if result != 0 {
            return Err(format!("GetAdaptersAddresses: {result}"));
        }
        let mut addresses = Vec::new();
        let mut adapter = head;
        unsafe {
            while !adapter.is_null() {
                if (*adapter).OperStatus == IfOperStatusUp {
                    let mut unicast = (*adapter).FirstUnicastAddress;
                    while !unicast.is_null() {
                        let address = &(*unicast).Address;
                        if !address.lpSockaddr.is_null()
                            && address.iSockaddrLength as usize >= size_of::<SOCKADDR_IN>()
                            && (*address.lpSockaddr).sa_family == AF_INET
                        {
                            let socket = &*address.lpSockaddr.cast::<SOCKADDR_IN>();
                            let ip =
                                std::net::Ipv4Addr::from(socket.sin_addr.S_un.S_addr.to_ne_bytes());
                            if crate::lan::is_lan_ip(ip) {
                                addresses.push(LanInterface {
                                    address: ip,
                                    prefix: (*unicast).OnLinkPrefixLength,
                                });
                            }
                        }
                        unicast = (*unicast).Next;
                    }
                }
                adapter = (*adapter).Next;
            }
        }
        addresses.sort();
        addresses.dedup();
        return Ok(addresses);
    }
    Err("Список сетевых адаптеров изменился во время чтения; повторите запуск".into())
}
