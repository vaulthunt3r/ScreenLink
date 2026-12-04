use crate::{network::TlsReport, platform::PlatformReport};
use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct Report {
    pub schema: u32,
    pub application_version: &'static str,
    pub build_target: &'static str,
    pub unix_time_ms: u128,
    pub scope: &'static str,
    pub gui_window_created: bool,
    pub gui_painted: bool,
    pub platform: Option<PlatformReport>,
    pub tls: Option<TlsReport>,
    pub errors: Vec<String>,
    pub passed: bool,
}

impl Report {
    pub fn collect() -> Self {
        let mut report = Self {
            schema: 1, application_version: env!("CARGO_PKG_VERSION"),
            build_target: "x86_64-win7-windows-msvc",
            unix_time_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(),
            scope: "Native window, display enumeration, ephemeral certificates, loopback TLS 1.3; no LAN/input sharing",
            gui_window_created: false, gui_painted: false, platform: None, tls: None, errors: vec![], passed: false,
        };
        match crate::platform::probe() {
            Ok(p) => report.platform = Some(p),
            Err(e) => report.errors.push(e),
        }
        match crate::network::probe() {
            Ok(t) => report.tls = Some(t),
            Err(e) => report.errors.push(e),
        }
        report
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        self.passed = self.errors.is_empty()
            && self.gui_window_created
            && self.gui_painted
            && self.platform.is_some()
            && self.tls.is_some();
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, bytes)
            .map_err(|e| format!("Report write failed ({}): {e}", path.display()))
    }
}
