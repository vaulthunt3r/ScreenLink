#![windows_subsystem = "windows"]
mod install;
mod msi;
mod ui;
mod payload {
    include!(concat!(env!("OUT_DIR"), "/payload.rs"));
}

use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Ru,
}
impl Lang {
    pub fn s(self, en: &'static str, ru: &'static str) -> &'static str {
        if self == Self::Ru {
            ru
        } else {
            en
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Full,
    Portable,
}
fn main() {
    std::process::exit(unsafe { ui::run() })
}
