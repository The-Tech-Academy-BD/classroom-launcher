#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod browser_check;
mod checkout;
mod coding;
mod device;
mod identity;
mod library;
#[cfg(target_os = "macos")]
mod mac_ui;
#[cfg(target_os = "macos")]
mod mac_keychain;
#[cfg(target_os = "windows")]
mod windows_ui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CHANGELOG: &str = "Preview 0.1.1 adds repeatable release builds for Windows x64, Windows ARM64, and universal macOS. The classroom library, enrolled Google sign-in, coding workspaces and explicit private staging remain available under your existing permissions.";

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
