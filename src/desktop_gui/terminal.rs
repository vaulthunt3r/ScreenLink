//! Small, theme-coloured pixel symbols. Win32 still owns button input, focus and accessible names.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Monitor,
    Grid,
    Settings,
    Network,
    Keyboard,
    Bell,
    Palette,
    Link,
    Unlink,
    Add,
    Stop,
    Play,
    Restart,
    Edit,
    Close,
    Check,
    Previous,
    Next,
    File,
    Copy,
    Grip,
    Down,
    Trash,
    Save,
}

impl Icon {
    fn rows(self) -> [u8; 8] {
        match self {
            Self::Monitor => [0xff, 0x81, 0x81, 0x81, 0x81, 0xff, 0x18, 0x7e],
            Self::Grid => [0xee, 0xee, 0xee, 0x00, 0xee, 0xee, 0xee, 0x00],
            Self::Settings => [0x18, 0x5a, 0x7e, 0xe7, 0xe7, 0x7e, 0x5a, 0x18],
            Self::Network => [0x3c, 0x24, 0x3c, 0x18, 0x7e, 0x42, 0xe7, 0xa5],
            Self::Keyboard => [0x00, 0xff, 0x81, 0xdb, 0xa5, 0xbd, 0xff, 0x00],
            Self::Bell => [0x18, 0x3c, 0x24, 0x24, 0x66, 0x7e, 0x00, 0x18],
            Self::Palette => [0x3c, 0x7e, 0xdb, 0xff, 0xb7, 0xf0, 0x70, 0x38],
            Self::Link => [0x0e, 0x13, 0x25, 0x16, 0x68, 0xa4, 0xc8, 0x70],
            Self::Unlink => [0x46, 0x2b, 0x13, 0x06, 0x60, 0xc8, 0xd4, 0x62],
            Self::Add => [0x00, 0x18, 0x18, 0x7e, 0x7e, 0x18, 0x18, 0x00],
            Self::Stop => [0x00, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x7e, 0x00],
            Self::Play => [0x40, 0x60, 0x70, 0x78, 0x78, 0x70, 0x60, 0x40],
            Self::Restart => [0x3c, 0x42, 0x81, 0x87, 0x87, 0x80, 0x42, 0x3c],
            Self::Edit => [0x06, 0x0b, 0x15, 0x2a, 0x54, 0xa8, 0xd0, 0xe0],
            Self::Close => [0x00, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x00],
            Self::Check => [0x00, 0x01, 0x03, 0x46, 0x6c, 0x38, 0x10, 0x00],
            Self::Previous => [0x08, 0x18, 0x30, 0x7f, 0x7f, 0x30, 0x18, 0x08],
            Self::Next => [0x10, 0x18, 0x0c, 0xfe, 0xfe, 0x0c, 0x18, 0x10],
            Self::File => [0x7c, 0x46, 0x47, 0x41, 0x5d, 0x41, 0x5d, 0x7f],
            Self::Copy => [0xfc, 0x84, 0xbf, 0xa1, 0xa1, 0xe1, 0x21, 0x3f],
            Self::Grip => [0x00, 0x66, 0x66, 0x00, 0x66, 0x66, 0x00, 0x00],
            Self::Down => [0, 0, 0x81, 0x42, 0x24, 0x18, 0, 0],
            Self::Trash => [0x18, 0x7e, 0x00, 0x42, 0x5a, 0x5a, 0x42, 0x3c],
            Self::Save => [0xfe, 0xb2, 0xb2, 0xfe, 0x82, 0xba, 0xba, 0xfe],
        }
    }
}

// Device-pixel rectangles keep all the strokes sharp at fractional desktop scaling.
unsafe fn raster(dc: HDC, rows: &[u8], columns: i32, x: i32, y: i32, size: i32, color: u32) {
    SetDCBrushColor(dc, color);
    let brush = GetStockObject(DC_BRUSH);
    for (row, &mask) in rows.iter().enumerate() {
        let mut first = 0;
        while first < columns {
            let lit = |col| mask & (1u8 << (columns - 1 - col)) != 0;
            if !lit(first) {
                first += 1;
                continue;
            }
            let mut end = first + 1;
            while end < columns && lit(end) {
                end += 1;
            }
            let top = y + row as i32 * size / columns;
            let rect = RECT {
                left: x + first * size / columns,
                top,
                right: x + end * size / columns,
                bottom: y + (row as i32 + 1) * size / columns,
            };
            FillRect(dc, &rect, brush);
            first = end;
        }
    }
}

impl Ui {
    pub(super) unsafe fn icon(&self, dc: HDC, icon: Icon, x: i32, y: i32, size: i32, color: u32) {
        raster(
            dc,
            &icon.rows(),
            8,
            self.px(x),
            self.px(y),
            self.px(size),
            color,
        );
    }
    pub(super) fn button_icon(&self, id: usize) -> Option<Icon> {
        Some(match id {
            TAB_STATUS => Icon::Grid,
            TAB_SETTINGS => Icon::Settings,
            NETWORK_TAB => Icon::Network,
            INPUT_TAB | CLIPBOARD => Icon::Copy,
            NAVIGATION | LOCAL_INPUT | DISC_MANUAL => Icon::Keyboard,
            NOTIFY_TAB | NOTICE_SOUND => Icon::Bell,
            APPEARANCE => Icon::Palette,
            RESTART | DISC_REFRESH => Icon::Restart,
            STOP if self.running => Icon::Stop,
            STOP | STARTUP_ADD => Icon::Play,
            STARTUP_REMOVE => Icon::Close,
            ADD => Icon::Add,
            EDIT_NAME => Icon::Edit,
            RECEIVE | APPROVE | LISTEN => Icon::Check,
            RENAME | NAV_SAVE | APPLY => Icon::Save,
            CONNECT => Icon::Link,
            CANCEL | REJECT | DIRECT_CLEAR | SHORTCUT_CLEAR => Icon::Close,
            SCROLL_LEFT | PREVIOUS | DISC_PREVIOUS => Icon::Previous,
            SCROLL_RIGHT | NEXT | DISC_NEXT => Icon::Next,
            EXPORT_REPORT | SETTINGS_EXPORT | SETTINGS_IMPORT | TRANSFER => Icon::File,
            id if (DISC_CONNECT..DISC_CONNECT + 3).contains(&id) => Icon::Link,
            id if (ROW_FORGET..ROW_FORGET + 1000).contains(&id) => Icon::Trash,
            id if (ROW_ACTION..ROW_ACTION + 1000).contains(&id) => {
                if self
                    .visible_peer(id - ROW_ACTION)
                    .is_some_and(|i| self.peers[i].connected || self.peers[i].session.is_some())
                {
                    Icon::Unlink
                } else {
                    Icon::Link
                }
            }
            _ => return None,
        })
    }
    pub(super) unsafe fn paint_shell(&self, dc: HDC) {
        let c = self.colors;
        let rail = self.rail();
        let (x, w) = self.settings_rect();
        self.box_at(dc, 0, 0, rail, self.height, c.bg, c.border);
        let mark_size = self.px(24);
        DrawIconEx(
            dc,
            self.px(10),
            self.px(19),
            GetClassLongPtrW(self.hwnd, GCLP_HICON) as HICON,
            mark_size,
            mark_size,
            0,
            null_mut(),
            DI_NORMAL,
        );
        if rail >= 168 {
            self.pixel_heading(dc, "ScreenLink", 42, 24, 2, c.text);
        } else {
            self.pixel_heading(dc, "Screen", 40, 14, 2, c.text);
            self.pixel_heading(dc, "Link", 40, 32, 2, c.text);
        }
        let page = self.config.language.text(if self.settings_page {
            "Настройки"
        } else {
            "Статус"
        });
        self.pixel_heading(dc, &page, x, 22, 3, c.accent);
        self.box_at(dc, x, 58, w, 1, c.border, c.border);
        let y = self.height - 35;
        self.box_at(dc, 0, y, self.width, 1, c.border, c.border);
        self.literal_label(
            dc,
            concat!("v", env!("CARGO_PKG_VERSION")),
            14,
            y + 9,
            rail - 20,
            20,
            c.muted,
            self.font_small,
            false,
        );
        self.label(
            dc,
            &self.status,
            x,
            y + 9,
            w,
            20,
            c.muted,
            self.font_small,
            false,
        );
    }
    unsafe fn pixel_heading(&self, dc: HDC, text: &str, x: i32, y: i32, cell: i32, color: u32) {
        // Fixed headings only. Names and all user-entered text use the Unicode body font.
        for (index, ch) in text.to_uppercase().chars().enumerate() {
            let rows = match ch {
                'A' | 'А' => [14, 17, 17, 31, 17, 17, 17],
                'C' | 'С' => [15, 16, 16, 16, 16, 16, 15],
                'E' | 'Е' => [31, 16, 16, 30, 16, 16, 31],
                'G' => [14, 17, 16, 23, 17, 17, 15],
                'I' => [31, 4, 4, 4, 4, 4, 31],
                'K' | 'К' => [17, 18, 20, 24, 20, 18, 17],
                'M' => [17, 27, 21, 21, 17, 17, 17],
                'N' => [17, 25, 25, 21, 19, 19, 17],
                'L' => [16, 16, 16, 16, 16, 16, 31],
                'R' => [30, 17, 17, 30, 20, 18, 17],
                'S' => [15, 16, 16, 14, 1, 1, 30],
                'T' | 'Т' => [31, 4, 4, 4, 4, 4, 4],
                'U' => [17, 17, 17, 17, 17, 17, 14],
                'V' => [17, 17, 17, 17, 17, 10, 4],
                'Н' => [17, 17, 17, 31, 17, 17, 17],
                'Р' => [30, 17, 17, 30, 16, 16, 16],
                'О' => [14, 17, 17, 17, 17, 17, 14],
                'Й' => [10, 4, 17, 19, 21, 25, 17],
                'И' => [17, 17, 19, 21, 25, 17, 17],
                'У' => [17, 17, 17, 15, 1, 2, 28],
                _ => [0; 7],
            };
            raster(
                dc,
                &rows,
                5,
                self.px(x + index as i32 * 6 * cell),
                self.px(y),
                self.px(5 * cell),
                color,
            );
        }
    }
    pub(super) unsafe fn paint_button_face(&self, item: &DRAWITEMSTRUCT, selected: bool) {
        let id = item.CtlID as usize;
        let c = self.colors;
        let dc = item.hDC;
        let mut r = item.rcItem;
        let disabled = item.itemState & ODS_DISABLED != 0;
        let pressed = item.itemState & ODS_SELECTED != 0;
        let nav = matches!(id, TAB_STATUS | TAB_SETTINGS) || TABS.contains(&id);
        let primary = matches!(id, ADD | APPROVE | CONNECT | RENAME);
        let filled = (nav && selected || primary) && !disabled;
        let bg = if disabled {
            c.panel
        } else if pressed {
            c.pressed
        } else if filled {
            c.accent
        } else if selected {
            c.selected
        } else {
            c.field
        };
        let fg = if disabled {
            c.disabled
        } else if filled && !pressed {
            c.on_accent
        } else if id == STOP && self.running || id == REJECT {
            c.red
        } else if selected || primary {
            c.accent
        } else {
            c.text
        };
        self.fill_rect(dc, &r, bg);
        SetDCBrushColor(
            dc,
            if disabled {
                c.border
            } else if selected || primary || pressed {
                c.accent
            } else {
                c.border
            },
        );
        FrameRect(dc, &r, GetStockObject(DC_BRUSH));
        if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
            let mut inner = r;
            InflateRect(&mut inner, -self.px(3), -self.px(3));
            DrawFocusRect(dc, &inner);
        }
        let caption = self.value(id);
        let action = self.button_icon(id);
        let sidebar = matches!(id, TAB_STATUS | TAB_SETTINGS);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, fg);
        let width = r.right - r.left;
        SelectObject(dc, self.font_settings);
        let measure = |s: &str| {
            let wide = wide(s);
            let mut size = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, wide.as_ptr(), (wide.len() - 1) as i32, &mut size);
            size.cx
        };
        // Reserve the label first. Omit decoration before shrinking a long translation.
        let inset = self.px(if sidebar { 8 } else { 3 });
        let icon_slot = self.px(16);
        let available = width - inset - self.px(3);
        let mut text_width = measure(&caption);
        if text_width > available || sidebar && text_width + icon_slot > available {
            SelectObject(dc, self.font_small);
            text_width = measure(&caption);
        }
        let show_icon = action.is_some() && text_width + icon_slot <= available;
        let icon_space = if show_icon { icon_slot } else { 0 };
        let mark = self.px(7);
        let brackets = !nav && action.is_some() && text_width + icon_space + mark * 2 <= available;
        let total = text_width + icon_space + if brackets { mark * 2 } else { 0 };
        let start = r.left
            + if sidebar {
                inset
            } else {
                ((width - total) / 2).max(inset)
            };
        if brackets {
            // These are part of the painted face, not part of the accessible button name.
            let top = r.top + (r.bottom - r.top - self.px(10)) / 2;
            for (x, arm) in [
                (start, start),
                (start + total - 1, start + total - self.px(3)),
            ] {
                self.fill_rect(
                    dc,
                    &RECT {
                        left: x,
                        top,
                        right: x + 1,
                        bottom: top + self.px(10),
                    },
                    fg,
                );
                for y in [top, top + self.px(10) - 1] {
                    self.fill_rect(
                        dc,
                        &RECT {
                            left: arm,
                            top: y,
                            right: arm + self.px(3),
                            bottom: y + 1,
                        },
                        fg,
                    );
                }
            }
        }
        let content = start + if brackets { mark } else { 0 };
        if let Some(icon) = action.filter(|_| show_icon) {
            let size = self.px(12);
            raster(
                dc,
                &icon.rows(),
                8,
                content,
                r.top + (r.bottom - r.top - size) / 2,
                size,
                fg,
            );
        }
        r.left = content + icon_space;
        r.right -= self.px(2);
        DrawTextW(
            dc,
            wide(&caption).as_ptr(),
            -1,
            &mut r,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
}
