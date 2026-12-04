#![windows_subsystem = "windows"]

mod clipboard;
mod config;
mod desktop_gui;
mod diagnostics;
mod discovery;
mod display;
mod gui;
mod i18n;
mod indication;
mod input;
mod input_link;
mod instance;
mod lan;
mod lan_gui;
mod machine_startup;
mod navigation;
mod network;
mod platform;
mod raw_mouse;
mod reporting;
mod seamless;
mod security;
mod settings_transfer;
mod startup;
mod theme;
mod tray;
mod trust;
mod wake;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let mut start_in_tray = false;
    let mut admin_sign_in = false;
    let mut automated = false;
    let mut compatibility = false;
    let mut lan_test = false;
    let mut desktop_test = false;
    let mut ui_test = false;
    let mut report_path = None;
    let mut screenshot = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--self-test" => {
                automated = true;
                compatibility = true;
            }
            "--tray" => start_in_tray = true,
            "--admin-tray" => {
                start_in_tray = true;
                admin_sign_in = true;
            }
            "--compatibility" => compatibility = true,
            "--lan-self-test" => lan_test = true,
            "--desktop-self-test" => desktop_test = true,
            "--ui-self-test" => ui_test = true,
            "--report" | "--snapshot" => {
                let path = arguments
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .unwrap_or_else(|| std::process::exit(2));
                if argument == "--report" {
                    report_path = Some(std::path::PathBuf::from(path));
                } else {
                    screenshot = Some(std::path::PathBuf::from(path));
                }
            }
            _ => std::process::exit(2),
        }
    }
    if compatibility && lan_test {
        std::process::exit(2);
    }
    let _instance = if !compatibility && !lan_test && !desktop_test && !ui_test {
        match instance::Guard::enter(!start_in_tray) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => return,
            Err(e) => {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                        std::ptr::null_mut(),
                        platform::wide(
                            &i18n::Language::saved()
                                .text(&format!("Не удалось запустить ScreenLink: {e}")),
                        )
                        .as_ptr(),
                        platform::wide("ScreenLink").as_ptr(),
                        0x10,
                    );
                }
                return;
            }
        }
    } else {
        None
    };
    if let Err(message) = machine_startup::initialize(admin_sign_in) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                platform::wide(&message).as_ptr(),
                platform::wide("ScreenLink").as_ptr(),
                0x10,
            );
        }
        std::process::exit(1);
    }
    let report_path = report_path.unwrap_or_else(|| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        std::env::current_exe()
            .unwrap_or_default()
            .with_file_name(format!(
                "{}-{stamp}.json",
                if compatibility {
                    "compatibility-report"
                } else {
                    "lan-report"
                }
            ))
    });
    let panic_path = report_path.with_extension("panic.txt");
    std::panic::set_hook(Box::new(move |info| {
        // Location only: never log a panic payload that might contain clipboard/input data.
        let location = info
            .location()
            .map(|p| format!("{}:{}:{}", p.file(), p.line(), p.column()))
            .unwrap_or_default();
        let _ = std::fs::write(
            &panic_path,
            format!(
                "ScreenLink {}\nRust panic at {}\n",
                env!("CARGO_PKG_VERSION"),
                location
            ),
        );
    }));
    let code = if compatibility {
        gui::run(automated, report_path, screenshot)
    } else if lan_test {
        lan_gui::run(lan_test, report_path, screenshot)
    } else {
        desktop_gui::run(
            desktop_test || ui_test,
            ui_test,
            start_in_tray,
            report_path,
            screenshot,
        )
    };
    std::process::exit(code);
}
