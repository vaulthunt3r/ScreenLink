use super::*;
impl Ui {
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn box_at(
        &self,
        dc: HDC,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        fill: u32,
        border: u32,
    ) {
        let rect = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        };
        self.fill_rect(dc, &rect, fill);
        if fill != border {
            SetDCBrushColor(dc, border);
            FrameRect(dc, &rect, GetStockObject(DC_BRUSH));
        }
    }
    pub(super) unsafe fn fill_rect(&self, dc: HDC, rect: &RECT, color: u32) {
        SetDCBrushColor(dc, color);
        FillRect(dc, rect, GetStockObject(DC_BRUSH));
    }
    pub(super) unsafe fn section_legend(&self, dc: HDC, name: &str, x: i32, y: i32) {
        let text = wide(&self.config.language.text(name).to_uppercase());
        SelectObject(dc, self.font_settings);
        let mut size = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size);
        let mut r = RECT {
            left: self.px(x),
            top: self.px(y) - size.cy / 2,
            right: self.px(x + 12) + size.cx,
            bottom: self.px(y) + (size.cy + 1) / 2,
        };
        self.fill_rect(dc, &r, self.colors.bg);
        r.left += self.px(6);
        SetTextColor(dc, self.colors.accent);
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut r,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    pub(super) unsafe fn dot(&self, dc: HDC, x: i32, y: i32, color: u32) {
        self.box_at(dc, x, y, 6, 6, color, color);
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn label(
        &self,
        dc: HDC,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        font: HFONT,
        center: bool,
    ) {
        self.literal_label(
            dc,
            &self.config.language.text(text),
            x,
            y,
            w,
            h,
            color,
            font,
            center,
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn literal_label(
        &self,
        dc: HDC,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        font: HFONT,
        center: bool,
    ) {
        SelectObject(dc, font);
        SetTextColor(dc, color);
        let mut r = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        };
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut r,
            DT_NOPREFIX | DT_END_ELLIPSIS | DT_WORDBREAK | if center { DT_CENTER } else { DT_LEFT },
        );
    }
}
