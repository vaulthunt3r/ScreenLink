//! Native button tooltips and stable peer binding during list updates.
use super::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

impl Ui {
    pub(super) unsafe fn add_tooltip(&mut self, hwnd: HWND) {
        if self.tooltip.is_null() {
            return;
        }
        // V2 size is accepted by both classic comctl32 and visual-styles controls.
        let info = TTTOOLINFOW {
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: self.hwnd,
            uId: hwnd as usize,
            lpszText: -1isize as *mut u16,
            ..zeroed()
        };
        SendMessageW(
            self.tooltip,
            TTM_ADDTOOLW,
            0,
            (&info as *const TTTOOLINFOW) as isize,
        );
        SetWindowSubclass(hwnd, Some(button_proc), 2, self as *mut Ui as usize);
    }
    pub(super) unsafe fn tooltip_text(&mut self, hwnd: HWND) {
        let id = GetDlgCtrlID(hwnd) as usize;
        let mut caption = self.value(id);
        if let Some(i) = if (ROW_ACTION..ROW_ACTION + 1000).contains(&id) {
            self.visible_peer(id - ROW_ACTION)
        } else if (ROW_FORGET..ROW_FORGET + 1000).contains(&id) {
            self.visible_peer(id - ROW_FORGET)
        } else {
            None
        } {
            caption = format!(
                "{caption}: {} ({})",
                self.peers[i].name, self.peers[i].address
            );
        }
        self.tooltip_buffer = wide(&caption);
    }
}
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(button_proc), 2);
        return DefSubclassProc(hwnd, msg, w, l);
    }
    if msg == WM_LBUTTONDOWN || msg == WM_KEYDOWN && matches!(w, 32 | 13) {
        let ui = &mut *(data as *mut Ui);
        let id = GetDlgCtrlID(hwnd) as usize;
        let peer = if (ROW_ACTION..ROW_ACTION + 1000).contains(&id) {
            ui.visible_peer(id - ROW_ACTION)
        } else if (ROW_FORGET..ROW_FORGET + 1000).contains(&id) {
            ui.visible_peer(id - ROW_FORGET)
        } else {
            None
        };
        ui.pressed_peer = peer.map(|i| (id, i));
    }
    DefSubclassProc(hwnd, msg, w, l)
}

// Keep the system combo's list, input handling and accessibility. Paint only its closed face.
pub(super) unsafe extern "system" fn combo_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(combo_proc), 1);
        return DefSubclassProc(hwnd, msg, w, l);
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if matches!(msg, WM_PAINT | WM_PRINT | WM_PRINTCLIENT) {
        let ui = &*(data as *const Ui);
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = if msg == WM_PAINT {
            BeginPaint(hwnd, &mut ps)
        } else {
            w as HDC
        };
        if !dc.is_null() {
            let mut r: RECT = zeroed();
            GetClientRect(hwnd, &mut r);
            let state = SaveDC(dc);
            ui.fill_rect(dc, &r, ui.colors.field);
            let focused = GetFocus() == hwnd;
            SetDCBrushColor(
                dc,
                if focused {
                    ui.colors.accent
                } else {
                    ui.colors.border
                },
            );
            FrameRect(dc, &r, GetStockObject(DC_BRUSH));
            let width = (r.right as f64 / ui.scale).round() as i32;
            let height = (r.bottom as f64 / ui.scale).round() as i32;
            ui.icon(
                dc,
                Icon::Down,
                width - 17,
                (height - 10) / 2,
                10,
                ui.colors.accent,
            );
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, ui.colors.text);
            SelectObject(dc, ui.font_settings);
            r.left += ui.px(6);
            r.right -= ui.px(22);
            DrawTextW(
                dc,
                wide(&ui.value(GetDlgCtrlID(hwnd) as usize)).as_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            RestoreDC(dc, state);
        }
        if msg == WM_PAINT {
            EndPaint(hwnd, &ps);
        }
        return 0;
    }
    let result = DefSubclassProc(hwnd, msg, w, l);
    if matches!(
        msg,
        CB_SETCURSEL | WM_SETFOCUS | WM_KILLFOCUS | CB_SHOWDROPDOWN | WM_KEYUP | WM_LBUTTONUP
    ) {
        InvalidateRect(hwnd, null(), 0);
    }
    result
}
