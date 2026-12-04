//! Transient, non-activating overlays. Only the latest confirmed transition is displayed.
use crate::{platform::wide, wake::Signal};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

#[derive(Default)]
pub struct Gate {
    sequence: u64,
    pending: Option<(usize, u64, String, Instant)>,
}
impl Gate {
    pub fn begin(&mut self, peer: usize, name: String) -> u64 {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.pending = Some((peer, self.sequence, name, Instant::now()));
        self.sequence
    }
    pub fn acknowledge(&mut self, peer: usize, token: u64) -> Option<String> {
        let pending = self.pending.as_ref()?;
        if (pending.0, pending.1) != (peer, token) {
            return None;
        }
        let (_, _, name, started) = self.pending.take()?;
        (started.elapsed() < Duration::from_secs(2)).then_some(name)
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn awaiting(&self, peer: usize) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.0 == peer && p.3.elapsed() < Duration::from_secs(2))
    }
}

pub struct Effect {
    pub text: String,
    pub palette: crate::theme::Palette,
    pub visual: bool,
    pub sound: bool,
}
enum Request {
    Show(Effect),
    Clear,
    Stop,
}
pub struct Service {
    latest: Arc<Mutex<Option<Request>>>,
    signal: Option<Arc<Signal>>,
}
impl Service {
    pub fn start(scale: f64) -> Option<Self> {
        let latest = Arc::new(Mutex::new(None));
        let signal = Signal::new();
        let (queue, wake) = (latest.clone(), signal.clone());
        thread::Builder::new()
            .name("transition-indicators".into())
            .spawn(move || unsafe { worker(queue, wake, scale.clamp(1., 4.)) })
            .ok()?;
        Some(Self { latest, signal })
    }
    fn submit(&self, request: Request) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(request);
        }
        if let Some(signal) = &self.signal {
            signal.notify();
        }
    }
    pub fn show(&self, effect: Effect) {
        self.submit(Request::Show(effect));
    }
    pub fn clear(&self) {
        self.submit(Request::Clear);
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.submit(Request::Stop);
    }
}

const STYLE: u32 =
    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
struct Overlay(HWND);
impl Overlay {
    unsafe fn new() -> Option<Self> {
        let class = wide("NativeKvmTransitionIndicator");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            STYLE,
            class.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            -32000,
            -32000,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        (!hwnd.is_null()).then_some(Self(hwnd))
    }
    unsafe fn present(&self, surface: &Surface, position: POINT, opacity: u8) -> bool {
        let size = SIZE {
            cx: surface.width,
            cy: surface.height,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if UpdateLayeredWindow(
            self.0,
            null_mut(),
            &position,
            &size,
            surface.dc,
            &origin,
            0,
            &blend,
            ULW_ALPHA,
        ) == 0
        {
            return false;
        }
        SetWindowPos(
            self.0,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        true
    }
    unsafe fn hide(&self) {
        ShowWindow(self.0, SW_HIDE);
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
    width: i32,
    height: i32,
}
impl Surface {
    unsafe fn new(width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            ..zeroed()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        Some(Self {
            dc,
            bitmap,
            old,
            pixels: bits.cast(),
            width,
            height,
        })
    }
    unsafe fn pixels(&mut self) -> &mut [u32] {
        std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize)
    }
    unsafe fn toast(text: &str, scale: f64, palette: crate::theme::Palette) -> Option<Self> {
        let width = (360. * scale).round() as i32;
        let height = (56. * scale).round() as i32;
        let mut s = Self::new(width, height)?;
        s.pixels().fill(0);
        let font = CreateFontW(
            -(15. * scale).round() as i32,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Consolas").as_ptr(),
        );
        if font.is_null() {
            return None;
        }
        let old_font = SelectObject(s.dc, font);
        SetBkMode(s.dc, TRANSPARENT as i32);
        SetTextColor(s.dc, 0xffffff);
        let mut rect = RECT {
            left: (20. * scale) as i32,
            top: 0,
            right: width - (20. * scale) as i32,
            bottom: height,
        };
        let text = wide(text);
        DrawTextW(
            s.dc,
            text.as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        GdiFlush();
        SelectObject(s.dc, old_font);
        DeleteObject(font);
        let rgb = |color: u32, index: usize| ((color >> (index * 8)) & 255) as f64;
        let radius = 12. * scale;
        for y in 0..height {
            for x in 0..width {
                let coverage = (s.pixels()[(y * width + x) as usize] & 255u32) as f64 / 255.;
                let dx = (x as f64 + 0.5 - width as f64 / 2.).abs() - (width as f64 / 2. - radius);
                let dy =
                    (y as f64 + 0.5 - height as f64 / 2.).abs() - (height as f64 / 2. - radius);
                let distance = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius;
                let edge = (0.5 - distance).clamp(0., 1.);
                let border = (distance + 1.5 * scale).clamp(0., 1.);
                let background: [f64; 3] = std::array::from_fn(|i| {
                    rgb(palette.panel, i) * (1. - border) + rgb(palette.border, i) * border
                });
                let channel = |i: usize| {
                    (background[i] * (1. - coverage) + rgb(palette.text, i) * coverage) as u8
                };
                s.pixels()[(y * width + x) as usize] =
                    pixel(channel(0), channel(1), channel(2), (edge * 245.) as u8);
            }
        }
        Some(s)
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
fn pixel(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let mul = |c: u8| (c as u32 * a as u32 + 127) / 255;
    (a as u32) << 24 | mul(r) << 16 | mul(g) << 8 | mul(b)
}
fn opacity(elapsed: Duration) -> u8 {
    let ms = elapsed.as_secs_f64() * 1000.;
    let (hold, end) = (760., 1040.);
    let t = (ms / 60.)
        .min(((end - ms) / (end - hold)).clamp(0., 1.))
        .clamp(0., 1.);
    (t * t * (3. - 2. * t) * 255.).round() as u8
}
unsafe fn cursor() -> POINT {
    let mut p = zeroed();
    GetCursorPos(&mut p);
    p
}
unsafe fn toast_position(surface: &Surface, scale: f64) -> POINT {
    let p = cursor();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..zeroed()
    };
    if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
        return p;
    }
    let r = info.rcWork;
    let margin = (24. * scale) as i32;
    let x = r.left + ((r.right - r.left - surface.width) / 2).max(0);
    let mut y = r.top + margin;
    if p.x >= x - margin && p.x <= x + surface.width + margin && p.y < y + surface.height + margin {
        y = r.bottom - surface.height - margin;
    }
    POINT { x, y }
}
struct Animation {
    surface: Surface,
    started: Instant,
    position: POINT,
}
unsafe fn worker(latest: Arc<Mutex<Option<Request>>>, signal: Option<Arc<Signal>>, scale: f64) {
    let Some(window) = Overlay::new() else {
        return;
    };
    let mut active: Option<Animation> = None;
    loop {
        let request = latest.lock().ok().and_then(|mut q| q.take());
        match request {
            Some(Request::Stop) => break,
            Some(Request::Clear) => {
                active = None;
                window.hide();
            }
            Some(Request::Show(effect)) => {
                let surface = {
                    if effect.sound {
                        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(
                            MB_ICONINFORMATION,
                        );
                    }
                    if effect.visual {
                        Surface::toast(&effect.text, scale, effect.palette)
                    } else {
                        None
                    }
                };
                active = surface.map(|surface| {
                    let position = toast_position(&surface, scale);
                    Animation {
                        surface,
                        started: Instant::now(),
                        position,
                    }
                });
                if active.is_none() {
                    window.hide();
                }
            }
            None => (),
        }
        let mut message = zeroed();
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if let Some(animation) = &active {
            let elapsed = animation.started.elapsed();
            let alpha = opacity(elapsed);
            let position = animation.position;
            if elapsed.as_millis() >= 1040
                || !crate::input::normal_desktop()
                || !window.present(&animation.surface, position, alpha)
            {
                active = None;
                window.hide();
            }
        }
        Signal::wait_messages(signal.as_deref(), if active.is_some() { 16 } else { 1000 });
    }
}

/// Exercise the native renderer offscreen; no real desktop overlay or input is used.
pub unsafe fn verify(path: &std::path::Path) -> Result<(), String> {
    let foreground = GetForegroundWindow();
    let window = Overlay::new().ok_or("Окно индикации")?;
    let light = Surface::toast("Controlling: Lenovo", 1., crate::theme::Palette::new(true))
        .ok_or("Светлая плашка")?;
    let toast = Surface::toast(
        "Переходы приостановлены",
        1.,
        crate::theme::Palette::new(false),
    )
    .ok_or("Плашка индикации")?;
    if GetWindowLongW(window.0, GWL_EXSTYLE) as u32 & STYLE != STYLE
        || SendMessageW(window.0, WM_NCHITTEST, 0, 0) != HTTRANSPARENT as isize
        || SendMessageW(window.0, WM_MOUSEACTIVATE, 0, 0) != MA_NOACTIVATE as isize
        || !window.present(
            &light,
            POINT {
                x: -32000,
                y: -32000,
            },
            255,
        )
        || !window.present(
            &toast,
            POINT {
                x: -32000,
                y: -32000,
            },
            255,
        )
        || GetForegroundWindow() != foreground
    {
        return Err("Индикация перехватила фокус или не прошла отрисовку".into());
    }
    window.hide();
    let (width, height) = (520usize, 200usize);
    let mut pixels = vec![0xff090d12u32; width * height];
    for (surface, left, top) in [(&light, 80usize, 12usize), (&toast, 80, 116)] {
        let data =
            std::slice::from_raw_parts(surface.pixels, (surface.width * surface.height) as usize);
        for y in 0..surface.height as usize {
            for x in 0..surface.width as usize {
                let p = data[y * surface.width as usize + x];
                let a = p >> 24;
                let dst = &mut pixels[(y + top) * width + x + left];
                let ch = |shift: u32| {
                    ((p >> shift) & 255u32) + (((*dst >> shift) & 255u32) * (255 - a) + 127) / 255
                };
                *dst = 0xff000000 | ch(16) << 16 | ch(8) << 8 | ch(0);
            }
        }
    }
    let mut bytes = Vec::new();
    bytes.extend(b"BM");
    bytes.extend((54 + width as u32 * height as u32 * 4).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(54u32.to_le_bytes());
    bytes.extend(40u32.to_le_bytes());
    bytes.extend((width as i32).to_le_bytes());
    bytes.extend((-(height as i32)).to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend([0; 24]);
    for p in pixels {
        bytes.extend(p.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_current_success_is_announced_once() {
        let mut gate = Gate::default();
        let old = gate.begin(1, "first".into());
        let current = gate.begin(2, "second".into());
        assert!(gate.acknowledge(1, old).is_none());
        assert!(gate.acknowledge(1, current).is_none());
        assert_eq!(gate.acknowledge(2, current).as_deref(), Some("second"));
        assert!(gate.acknowledge(2, current).is_none());
        let cancelled = gate.begin(0, "cancelled".into());
        gate.cancel();
        assert!(gate.acknowledge(0, cancelled).is_none());
        let expired = gate.begin(0, "expired".into());
        gate.pending.as_mut().unwrap().3 -= Duration::from_secs(3);
        assert!(gate.acknowledge(0, expired).is_none());
    }
    #[test]
    fn effects_have_one_smooth_envelope_and_finish() {
        {
            let values: Vec<_> = (0..1200)
                .map(|ms| opacity(Duration::from_millis(ms)))
                .collect();
            assert_eq!(values[0], 0);
            assert_eq!(*values.last().unwrap(), 0);
            let peak = values.iter().position(|v| *v == 255).unwrap();
            assert!(values[..=peak].windows(2).all(|v| v[0] <= v[1]));
            assert!(values[peak..].windows(2).all(|v| v[0] >= v[1]));
            assert!(values.windows(2).all(|v| v[0].abs_diff(v[1]) < 8));
        }
    }
}
