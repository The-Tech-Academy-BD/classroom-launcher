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
pub const CHANGELOG: &str = "First native classroom preview. Includes the school app library, enrolled Google sign-in, private folder selection, private local coding, explicitly approved hosted models where eligible, and confirmed private staging. Use the pilot workspace to access hosted preview controls. Embedded preview and general executable project tests are still pending.";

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
