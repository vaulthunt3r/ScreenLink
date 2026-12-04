use super::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
pub(super) unsafe extern "system" fn hotkey_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(hotkey_proc), 1);
        return DefSubclassProc(hwnd, msg, w, l);
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if matches!(msg, WM_PAINT | WM_PRINTCLIENT | WM_PRINT) {
        let ui = &*(data as *const Ui);
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = if msg == WM_PAINT {
            BeginPaint(hwnd, &mut ps)
        } else {
            w as HDC
        };
        let mut rect: RECT = zeroed();
        GetClientRect(hwnd, &mut rect);
        let brush = CreateSolidBrush(ui.colors.field);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
        let key = SendMessageW(hwnd, HKM_GETHOTKEY, 0, 0) as u16;
        let text = caption(key, ui.config.language);
        SelectObject(dc, ui.font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, ui.colors.text);
        rect.left += ui.px(8);
        DrawTextW(
            dc,
            wide(&ui.config.language.text(&text)).as_ptr(),
            -1,
            &mut rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if msg == WM_PAINT {
            EndPaint(hwnd, &ps);
        }
        return 0;
    }
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
        let ui = &*(data as *const Ui);
        if let Some(source) = &ui.source {
            source.capture_shortcuts(msg == WM_SETFOCUS);
        }
    }
    let result = DefSubclassProc(hwnd, msg, w, l);
    if matches!(
        msg,
        WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_KEYUP
            | WM_SYSKEYUP
            | HKM_SETHOTKEY
            | WM_SETFOCUS
            | WM_KILLFOCUS
    ) {
        InvalidateRect(hwnd, null(), 0);
    }
    result
}

pub(super) unsafe fn caption(key: u16, language: Language) -> String {
    let mut parts = Vec::new();
    if key & (HOTKEYF_CONTROL as u16) << 8 != 0 {
        parts.push("Ctrl".to_owned());
    }
    if key & (HOTKEYF_ALT as u16) << 8 != 0 {
        parts.push("Alt".to_owned());
    }
    if key & (HOTKEYF_SHIFT as u16) << 8 != 0 {
        parts.push("Shift".to_owned());
    }
    if key as u8 != 0 {
        let scan = MapVirtualKeyW((key as u8) as u32, MAPVK_VK_TO_VSC);
        let extended = if key & ((HOTKEYF_EXT as u16) << 8) != 0 {
            1 << 24
        } else {
            0
        };
        let mut name = [0u16; 64];
        let n = GetKeyNameTextW(((scan << 16) | extended) as i32, name.as_mut_ptr(), 64);
        if n > 0 {
            let name = match key as u8 {
                37 => "Влево".into(),
                38 => "Вверх".into(),
                39 => "Вправо".into(),
                40 => "Вниз".into(),
                _ => String::from_utf16_lossy(&name[..n as usize]),
            };
            parts.push(language.text(&name).into_owned());
        }
    }
    if parts.is_empty() {
        "Нажмите сочетание".into()
    } else {
        parts.join(" + ")
    }
}
