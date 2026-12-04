//! Event-driven waits: input and socket readiness wake workers without a polling timer.
use std::os::windows::io::AsRawSocket;
use std::{
    ptr::null,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows_sys::Win32::{
    Foundation::*, Networking::WinSock::*, System::Threading::*, UI::WindowsAndMessaging::*,
};

pub const INPUT_MESSAGE: u32 = WM_APP + 17;
pub struct Signal(HANDLE);
// Kernel event handles support concurrent SetEvent/wait; the last Arc closes the handle.
unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}
impl Signal {
    pub fn new() -> Option<Arc<Self>> {
        let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
        (!handle.is_null()).then(|| Arc::new(Self(handle)))
    }
    pub fn notify(&self) {
        unsafe {
            SetEvent(self.0);
        }
    }
    pub fn wait_messages(signal: Option<&Self>, timeout: u32) {
        let handles = signal.map(|s| [s.0]);
        unsafe {
            MsgWaitForMultipleObjectsEx(
                handles.as_ref().map_or(0, |_| 1),
                handles.as_ref().map_or(null(), |h| h.as_ptr()),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct SocketReady {
    socket: SOCKET,
    event: WSAEVENT,
}
impl SocketReady {
    pub fn new(socket: &std::net::TcpStream) -> Option<Self> {
        unsafe {
            let event = WSACreateEvent();
            if event == 0 {
                return None;
            }
            let raw = socket.as_raw_socket() as SOCKET;
            if WSAEventSelect(raw, event, (FD_READ | FD_WRITE | FD_CLOSE) as i32) != 0 {
                WSACloseEvent(event);
                return None;
            }
            Some(Self { socket: raw, event })
        }
    }
    pub fn wait(socket: Option<&Self>, signal: Option<&Signal>, timeout: u32) {
        let mut handles = [std::ptr::null_mut(); 2];
        let mut count = 0;
        if let Some(s) = socket {
            handles[count] = s.event as HANDLE;
            count += 1;
        }
        if let Some(s) = signal {
            handles[count] = s.0;
            count += 1;
        }
        unsafe {
            if count == 0 {
                Sleep(timeout);
            } else {
                WaitForMultipleObjects(count as u32, handles.as_ptr(), 0, timeout);
            }
            if let Some(s) = socket {
                let mut events: WSANETWORKEVENTS = std::mem::zeroed();
                WSAEnumNetworkEvents(s.socket, s.event, &mut events);
            }
        }
    }
}
impl Drop for SocketReady {
    fn drop(&mut self) {
        unsafe {
            WSAEventSelect(self.socket, 0, 0);
            WSACloseEvent(self.event);
        }
    }
}
#[derive(Clone)]
pub struct Window {
    hwnd: usize,
    pending: Arc<AtomicBool>,
}
impl Window {
    pub fn new(hwnd: usize) -> Self {
        Self {
            hwnd,
            pending: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn notify(&self) {
        if self.hwnd != 0
            && !self.pending.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(self.hwnd as HWND, INPUT_MESSAGE, 0, 0) } == 0
        {
            self.pending.store(false, Ordering::Release);
        }
    }
    pub fn acknowledge(&self) {
        self.pending.store(false, Ordering::Release);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{Ipv4Addr, TcpListener, TcpStream},
        time::{Duration, Instant},
    };
    #[test]
    fn socket_readiness_wakes_without_waiting_for_poll_timeout() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut sender = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut receiver, _) = listener.accept().unwrap();
        receiver.set_nonblocking(true).unwrap();
        let ready = SocketReady::new(&receiver).unwrap();
        SocketReady::wait(Some(&ready), None, 0); // consume initial writable event
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            sender.write_all(b"ready").unwrap();
            sender
        });
        let now = Instant::now();
        SocketReady::wait(Some(&ready), None, 2000);
        assert!(now.elapsed() < Duration::from_millis(500));
        let mut bytes = [0; 5];
        assert_eq!(receiver.read(&mut bytes).unwrap(), 5);
        assert_eq!(&bytes, b"ready");
        worker.join().unwrap();
    }
    #[test]
    fn queued_work_wakes_worker_without_poll_timeout() {
        let signal = Signal::new().unwrap();
        signal.notify();
        let now = Instant::now();
        SocketReady::wait(None, Some(&signal), 2000);
        assert!(now.elapsed() < Duration::from_millis(100));
    }
}
