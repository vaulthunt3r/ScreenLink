use crate::{config::Theme, platform::wide};
use windows_sys::Win32::{Graphics::Gdi::*, System::Registry::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub light: bool,
    pub bg: u32,
    pub panel: u32,
    pub field: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub green: u32,
    pub red: u32,
    pub selected: u32,
    pub pressed: u32,
    pub disabled: u32,
    pub on_accent: u32,
}
impl Palette {
    pub fn resolve(mode: Theme) -> Self {
        match mode {
            Theme::System => Self::new(system_light()),
            Theme::Light => Self::new(true),
            Theme::Dark => Self::new(false),
            Theme::Hacker => Self {
                bg: 0,
                panel: 0x030803,
                field: 0x010501,
                text: 0x64f65b,
                muted: 0x67b967,
                accent: 0x83ff70,
                green: 0x59df43,
                selected: 0x123919,
                pressed: 0x204b24,
                border: 0x2d702e,
                disabled: 0x507d50,
                on_accent: 0x051005,
                ..Self::new(false)
            },
            other => {
                let (_, _, base, accent) = THEMES.iter().find(|(t, ..)| *t == other).unwrap();
                Self::tinted(*base, *accent)
            }
        }
    }
    fn tinted(base: u32, accent: u32) -> Self {
        // Palette constants below are conventional RGB; GDI uses COLORREF (BGR).
        fn bgr(rgb: u32) -> u32 {
            (rgb & 255) << 16 | (rgb & 0xff00) | (rgb >> 16)
        }
        fn blend(a: u32, b: u32, n: u32) -> u32 {
            [0, 8, 16]
                .into_iter()
                .map(|s| ((((a >> s) & 255) * (100 - n) + ((b >> s) & 255) * n) / 100) << s)
                .sum()
        }
        let light = ((base >> 16) * 299 + ((base >> 8) & 255) * 587 + (base & 255) * 114) > 125000;
        let bg = bgr(base);
        let accent = bgr(accent);
        let ink = if light { 0 } else { 0xffffff };
        let panel = blend(bg, ink, 4);
        Self {
            light,
            bg,
            panel,
            field: blend(bg, ink, 2),
            border: blend(bg, accent, 40),
            text: blend(ink, accent, 16),
            muted: blend(bg, ink, 66),
            accent,
            selected: blend(panel, accent, 12),
            pressed: blend(panel, accent, 19),
            disabled: blend(bg, ink, 43),
            on_accent: if light { 0xffffff } else { 0x080808 },
            ..Self::new(light)
        }
    }
    pub fn new(light: bool) -> Self {
        if light {
            Self {
                light,
                bg: 0xf9f6f3,
                panel: 0xffffff,
                field: 0xfaf8f5,
                border: 0xdcd1c6,
                text: 0x302418,
                muted: 0x786757,
                accent: 0xb87500,
                green: 0x60891b,
                red: 0x474ac2,
                selected: 0xf8ecdb,
                pressed: 0xf2dfc8,
                disabled: 0xa89d92,
                on_accent: 0xffffff,
            }
        } else {
            Self {
                light,
                bg: 0x121212,
                panel: 0x1c1c1c,
                field: 0x171717,
                border: 0x363636,
                text: 0xf0f0f0,
                muted: 0xaaaaaa,
                accent: 0xf0ba38,
                green: 0xa6d442,
                red: 0x8d88ef,
                selected: 0x292929,
                pressed: 0x323232,
                disabled: 0x777777,
                on_accent: 0x121212,
            }
        }
    }
}
fn system_light() -> bool {
    unsafe {
        let mut value = 1u32;
        let mut size = 4u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        ) == 0
        {
            return value != 0;
        }
        // Windows 7 has no application light/dark preference: follow its window colour.
        let c = GetSysColor(COLOR_WINDOW);
        (c & 255) * 299 + ((c >> 8) & 255) * 587 + ((c >> 16) & 255) * 114 >= 128000
    }
}

pub const THEMES: &[(Theme, &str, u32, u32)] = &[
    (Theme::System, "Системная", 0, 0),
    (Theme::Light, "Светлая", 0, 0),
    (Theme::Dark, "Тёмная", 0, 0),
    (Theme::Phosphor, "Phosphor", 0x071409, 0x72ee92),
    (Theme::Amber, "Amber", 0x20180d, 0xf5bd59),
    (Theme::Cyan, "Cyan", 0x09181e, 0x62dcec),
    (Theme::Midnight, "Midnight", 0x111420, 0xacbaff),
    (Theme::Ocean, "Ocean", 0x0d2124, 0x5ee6d4),
    (Theme::Cobalt, "Cobalt", 0x101d33, 0x77adff),
    (Theme::Arctic, "Arctic", 0xeff4f8, 0x096785),
    (Theme::Violet, "Violet", 0x201925, 0xc4a1ff),
    (Theme::Orchid, "Orchid", 0x251c26, 0xe7a3df),
    (Theme::Rose, "Rose", 0x271b22, 0xf5a6bb),
    (Theme::Ember, "Ember", 0x271a14, 0xffa07b),
    (Theme::Copper, "Copper", 0x281f18, 0xe4bc82),
    (Theme::Sand, "Sand", 0xf6efdf, 0x845325),
    (Theme::Olive, "Olive", 0x222317, 0xc6d881),
    (Theme::Forest, "Forest", 0x16251a, 0x88d8a1),
    (Theme::Mint, "Mint", 0xdff3e7, 0x21664e),
    (Theme::Slate, "Slate", 0x1d252b, 0xacc4d7),
    (Theme::Paper, "Paper", 0xf4f0e9, 0x6a5545),
    (Theme::Lavender, "Lavender", 0xf2edf7, 0x694a9d),
    (Theme::Hacker, "Hacker", 0x000700, 0x39ff56),
    (Theme::Orange, "Orange", 0x120b00, 0xffa331),
    (Theme::Redline, "Redline", 0x14070a, 0xff6377),
    (Theme::Ice, "Ice", 0x06161b, 0x96eeff),
    (Theme::Ultraviolet, "Ultraviolet", 0x0d0719, 0xb889ff),
    (Theme::Ghost, "Ghost", 0x090909, 0xf3f3f3),
    (Theme::Cga, "CGA", 0x080416, 0x55ffff),
    (Theme::Commodore, "Commodore", 0x413883, 0xc4b6ff),
    (Theme::GameBoy, "Game Boy", 0x9bbc0f, 0x283d0b),
    (Theme::Norton, "Norton", 0x05298c, 0xf8ef52),
    (Theme::Dos, "DOS", 0x050505, 0xabbcdb),
    (Theme::Synthwave, "Synthwave", 0x1f132d, 0xf392ed),
    (Theme::Blueprint, "Blueprint", 0x102840, 0xa6d8ff),
    (Theme::Industrial, "Industrial", 0x24221d, 0xffda5a),
];
