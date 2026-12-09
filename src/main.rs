#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app_icons;
mod browser_check;
mod checkout;
mod coding;
mod device;
mod identity;
mod library;
mod next_build;
mod personal_library;
#[cfg(target_os = "macos")]
mod mac_ui;
#[cfg(target_os = "macos")]
mod mac_keychain;
#[cfg(target_os = "windows")]
mod windows_ui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CHANGELOG: &str = "Browse TTA Store, keep your installed apps in Library, and open your coding workspace from OpenCode.";

fn main() {
    #[cfg(target_os = "windows")]
    let result = windows_ui::run();
    #[cfg(target_os = "macos")]
    let result = mac_ui::run();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result: Result<(), String> = Err("Use a supported native Windows or macOS build.".into());

    if let Err(message) = result {
        #[cfg(not(target_os = "windows"))]
        eprintln!("{message}");
        #[cfg(target_os = "windows")]
        let _ = message;
        std::process::exit(1);
    }
}
