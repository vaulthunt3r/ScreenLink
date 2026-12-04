//! Unclipped motion for remote control. The local cursor can remain at the exit edge.
use crate::input::{Packet, MARKER};
use windows_sys::Win32::{Foundation::HWND, UI::Input::*};

pub struct Registration;
impl Registration {
    pub unsafe fn start(hwnd: HWND) -> Result<Self, String> {
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        if RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32) == 0 {
            Err(format!(
                "Не удалось включить движение мыши: {}",
                std::io::Error::last_os_error()
            ))
        } else {
            Ok(Self)
        }
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let device = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 2,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: std::ptr::null_mut(),
            };
            RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }
    }
}
#[derive(Default)]
pub struct Motion {
    absolute: Option<(usize, u16, i32, i32)>,
}
impl Motion {
    pub fn delta(
        &mut self,
        device: usize,
        mouse: &RAWMOUSE,
        width: i32,
        height: i32,
    ) -> Option<(f64, f64)> {
        if mouse.ulExtraInformation == MARKER as u32 {
            return None;
        }
        if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
            self.absolute = None;
            Some((mouse.lLastX as f64, mouse.lLastY as f64))
        } else {
            let previous =
                self.absolute
                    .replace((device, mouse.usFlags, mouse.lLastX, mouse.lLastY));
            let (old_device, flags, x, y) = previous?;
            if old_device != device || flags != mouse.usFlags {
                return None;
            }
            Some((
                (mouse.lLastX as f64 - x as f64) * (width - 1).max(1) as f64 / 65535.,
                (mouse.lLastY as f64 - y as f64) * (height - 1).max(1) as f64 / 65535.,
            ))
        }
    }
}
pub fn buttons(flags: u16, data: u16) -> Vec<Packet> {
    let mut packets = Vec::new();
    for id in 0..5 {
        if flags & (1 << (id * 2)) != 0 {
            packets.push(Packet::Button { id, down: true });
        }
        if flags & (2 << (id * 2)) != 0 {
            packets.push(Packet::Button { id, down: false });
        }
    }
    if flags & 0x400 != 0 {
        packets.push(Packet::Wheel {
            delta: data as i16,
            horizontal: false,
        });
    }
    if flags & 0x800 != 0 {
        packets.push(Packet::Wheel {
            delta: data as i16,
            horizontal: true,
        });
    }
    packets
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_motion_is_unclipped_and_own_injection_is_ignored() {
        let mut motion = Motion::default();
        let mut mouse: RAWMOUSE = unsafe { std::mem::zeroed() };
        mouse.lLastX = 300;
        mouse.lLastY = -120;
        assert_eq!(motion.delta(1, &mouse, 100, 100), Some((300., -120.)));
        mouse.ulExtraInformation = MARKER as u32;
        assert_eq!(motion.delta(1, &mouse, 100, 100), None);
    }
    #[test]
    fn absolute_devices_are_normalized_without_jumping_on_first_sample_or_device_change() {
        let mut motion = Motion::default();
        let mut mouse: RAWMOUSE = unsafe { std::mem::zeroed() };
        mouse.usFlags = MOUSE_MOVE_ABSOLUTE;
        assert_eq!(motion.delta(1, &mouse, 1920, 1080), None);
        mouse.lLastX = 65535;
        mouse.lLastY = 65535;
        assert_eq!(motion.delta(1, &mouse, 1920, 1080), Some((1919., 1079.)));
        assert_eq!(motion.delta(2, &mouse, 1920, 1080), None);
    }
    #[test]
    fn mouse_buttons_and_wheels_preserve_sign_and_order() {
        assert_eq!(
            buttons(1 | 2 | 0x400, (-120i16) as u16),
            vec![
                Packet::Button { id: 0, down: true },
                Packet::Button { id: 0, down: false },
                Packet::Wheel {
                    delta: -120,
                    horizontal: false
                }
            ]
        );
    }
}
