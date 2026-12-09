use serde::Deserialize;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::fs;
use std::{
    env,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const CATALOG: &str = "https://pilot.thetechacademy.net/ct183/classroom/library.json";
const VERSIONED_CATALOG: &str = "https://pilot.thetechacademy.net/ct183/classroom/library-v3.json";
const MAX_CATALOG: u64 = 32_768;
#[cfg(any(windows, test))]
const OPENCODE_VENDOR: &str = "Anomaly Innovations, Inc https://anoma.ly/";
#[cfg(any(windows, test))]
struct VendorInstaller {
    version: &'static str,
    extension: &'static str,
    url: &'static str,
    sha256: &'static str,
    publishers: &'static [&'static str],
}

#[cfg(any(windows, test))]
fn vendor_installer(id: &str, arm64: bool) -> Option<VendorInstaller> {
    // Immutable upstream bytes, selected by built-in ID and the native target.
    // OpenCode and Arduino are pinned to upstream release asset digests.
    // VS Code uses Microsoft's stable updater digests. Blender uses the reviewed
    // WinGet installer manifest for the downloads at download.blender.org.
    let (version, extension, url, sha256, publishers): (_, _, _, _, &[_]) = match (id, arm64) {
        ("opencode", false) => ("2.4.6", "exe",
            "https://github.com/anomalyco/opencode/releases/download/v2.4.6/opencode-desktop-win-x64.exe",
            "20f979e4451d8cf7077875a6dcb88c0b73b3083636ff5ef9d3902ed97abde75d", &[OPENCODE_VENDOR]),
        ("opencode", true) => ("2.4.6", "exe",
            "https://github.com/anomalyco/opencode/releases/download/v2.4.6/opencode-desktop-win-arm64.exe",
            "d7bfb1f8585369ed9c9f364caef70b63f36746125e97480a21f33a1aa3955be9", &[OPENCODE_VENDOR]),
        ("vscode", false) => ("1.149.1", "exe",
            "https://vscode.download.prss.microsoft.com/dbazure/download/stable/b26542a094470aaf60ce086474e7ff20588b3d0f/VSCodeUserSetup-x64-1.149.1.exe",
            "b79b0a2c05ec3a32b1eaf6b94a8f0ba993570bf1549a856b36b8eb913f559f0b", &["Microsoft Corporation"]),
        ("vscode", true) => ("1.149.1", "exe",
            "https://vscode.download.prss.microsoft.com/dbazure/download/stable/b26542a094470aaf60ce086474e7ff20588b3d0f/VSCodeUserSetup-arm64-1.149.1.exe",
            "94d1b4ed2f57f4af27077871031ff5c461e519dbd7f5e0b3f62accb808dfcc0c", &["Microsoft Corporation"]),
        ("blender", false) => ("5.3.0", "msi",
            "https://download.blender.org/release/Blender5.3/blender-5.3.0-windows-x64.msi",
            "3ff4ec8a488be1148aa2bdb2cb229be21b8050e75931da617934cac254dd726c", &["Blender Foundation", "Stichting Blender Foundation"]),
        ("blender", true) => ("5.3.0", "msi",
            "https://download.blender.org/release/Blender5.3/blender-5.3.0-windows-arm64.msi",
            "82bf9c0057e288c44d066c201abe2ea1278d1ebe5df6cfd54571fca14dba27de", &["Blender Foundation", "Stichting Blender Foundation"]),
        ("arduino", false) => ("2.3.11", "exe",
            "https://github.com/arduino/arduino-ide/releases/download/2.3.11/arduino-ide_2.3.11_Windows_64bit.exe",
            "7a7f471522a1a278553bd5d233f0d7155c2ac5b3aa8f88dee2b4acb9a9bb56f0", &["Arduino SA"]),
        _ => return None,
    };
    Some(VendorInstaller { version, extension, url, sha256, publishers })
}

const OPENCODE_DESKTOP_SHAS: &[&str] = &[
    "96960f35ac70be5d520c14fc0cd6c57d568eb36ac05b3d3c809b9b0a5ca85f18",
    "110d4f4c4cdfaa8950aa55cf8c95ab1e777cc681b3ebe5ca9feeddff7eefbf2b",
];

struct BuiltIn {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    publisher_url: &'static str,
    winget: Option<&'static str>,
    names: &'static [&'static str],
    directories: &'static [&'static str],
}

const BUILT_INS: &[BuiltIn] = &[
    BuiltIn {
        id: "opencode",
        title: "OpenCode",
        description: "Build and test coding projects",
        publisher_url: "https://github.com/anomalyco/opencode/releases/tag/v2.4.6",
        winget: Some("Anomaly.OpenCode.Desktop"),
        names: &["OpenCode.exe", "OpenCode Desktop.exe"],
        directories: &[
            "Programs/ai.opencode.desktop",
            "Programs/@opencode-aidesktop",
            "Programs/@opencode-ai/desktop",
            "OpenCode",
        ],
    },
    BuiltIn {
        id: "vscode",
        title: "Visual Studio Code",
        description: "Write and debug code",
        publisher_url: "https://code.visualstudio.com/download",
        winget: Some("Microsoft.VisualStudioCode"),
        names: &["Code.exe"],
        directories: &["Microsoft VS Code", "Programs/Microsoft VS Code"],
    },
    BuiltIn {
        id: "blender",
        title: "Blender",
        description: "Model and animate in 3D",
        publisher_url: "https://www.blender.org/download/",
        winget: Some("BlenderFoundation.Blender"),
        names: &["blender.exe"],
        directories: &["Blender Foundation", "Blender"],
    },
    BuiltIn {
        id: "arduino",
        title: "Arduino IDE",
        description: "Program microcontrollers",
        publisher_url: "https://www.arduino.cc/en/software/",
        winget: Some("ArduinoSA.IDE.stable"),
        names: &["Arduino IDE.exe", "arduino.exe"],
        directories: &["Arduino IDE", "arduino-ide", "Arduino", "Programs/Arduino IDE", "Programs/arduino-ide"],
    },
    BuiltIn {
        id: "processing",
        title: "Processing",
        description: "Creative coding and sketches",
        publisher_url: "https://processing.org/download/",
        winget: None,
        names: &["processing.exe"],
        directories: &["Processing", "Programs/Processing"],
    },
    BuiltIn {
        id: "godot",
        title: "Godot",
        description: "Design and run games",
        publisher_url: "https://godotengine.org/download/windows/",
        winget: Some("GodotEngine.GodotEngine"),
        names: &["Godot.exe"],
        directories: &["Godot", "Programs/Godot", "Microsoft/WinGet/Packages"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: String,
    pub title: String,
    pub description: String,
    pub publisher_url: String,
    pub windows_version: Option<String>,
    pub macos_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCatalog {
    version: u8,
    apps: Vec<WireApp>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireApp {
    id: String,
    title: String,
    publisher_url: String,
    enabled: bool,
    windows_version: Option<String>,
    macos_version: Option<String>,
}

fn builtin(id: &str) -> Option<&'static BuiltIn> {
    BUILT_INS.iter().find(|app| app.id == id)
}

fn listing(app: &BuiltIn, title: &str) -> Listing {
    Listing {
        id: app.id.into(),
        title: title.into(),
        description: app.description.into(),
        publisher_url: app.publisher_url.into(),
        windows_version: None,
        macos_version: None,
    }
}

pub fn placeholders() -> Vec<Listing> {
    BUILT_INS
        .iter()
        .map(|app| listing(app, app.title))
        .collect()
}

fn physical_url(url: &str) -> bool {
    if url.len() > 240 || !url.is_ascii() || !url.starts_with("https://") {
        return false;
    }
    let (host, path) = url[8..].split_once('/').unwrap_or((&url[8..], ""));
    if host.len() > 253 || !host.contains('.') {
        return false;
    }
    if !host.split('.').all(|part| {
        !part.is_empty()
            && part.len() <= 63
            && part
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && part
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    }) {
        return false;
    }
    let top = host.rsplit('.').next().unwrap_or_default();
    if top.len() < 2
        || !top.bytes().all(|byte| byte.is_ascii_lowercase())
        || matches!(
            top,
            "local" | "localhost" | "internal" | "test" | "invalid" | "example" | "onion"
        )
    {
        return false;
    }
    if path.starts_with('/')
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._~+-".contains(&byte))
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return false;
    }
    let filename = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    ![
        "exe",
        "msi",
        "msix",
        "msixbundle",
        "app",
        "appinstaller",
        "bat",
        "cmd",
        "ps1",
        "vbs",
        "js",
        "jar",
        "lnk",
        "url",
        "sh",
        "pkg",
        "dmg",
        "deb",
        "rpm",
        "zip",
        "gz",
        "bz2",
        "xz",
        "tar",
        "7z",
        "iso",
        "bin",
        "apk",
    ]
    .iter()
    .any(|extension| filename.ends_with(&format!(".{extension}")))
}

fn valid_title(title: &str) -> bool {
    !title.is_empty()
        && title.trim() == title
        && title.chars().count() <= 80
        && !title.chars().any(|ch| {
            ch.is_control()
                || matches!(ch, '\u{200b}'..='\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

fn parse_catalog(raw: &[u8], version: u8) -> Result<Vec<Listing>, String> {
    if raw.len() as u64 > MAX_CATALOG {
        return Err("The school app catalogue exceeded its size limit.".into());
    }
    let doc: WireCatalog =
        serde_json::from_slice(raw).map_err(|_| "The school app catalogue is invalid.")?;
    if doc.version != version || doc.apps.len() > BUILT_INS.len() + 40 {
        return Err("The school app catalogue has an unsupported format.".into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for app in doc.apps {
        if !seen.insert(app.id.clone()) || !valid_title(&app.title) {
            return Err("The school app catalogue has an invalid entry.".into());
        }
        let mut entry = if let Some(built_in) = builtin(&app.id) {
            if !app.publisher_url.is_empty() {
                return Err("The official publisher for a built-in app cannot change.".into());
            }
            listing(built_in, &app.title)
        } else {
            let valid_id = app.id.strip_prefix("custom-").is_some_and(|tail| {
                tail.len() == 32
                    && tail
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            });
            if !valid_id || !physical_url(&app.publisher_url) {
                return Err("The school app catalogue has an invalid custom entry.".into());
            }
            Listing {
                id: app.id,
                title: app.title,
                description: "School-approved app".into(),
                publisher_url: app.publisher_url,
                windows_version: None,
                macos_version: None,
            }
        };
        if let Some(version) = &app.windows_version {
            parse_version(version).ok_or("The school app catalogue has an invalid Windows version.")?;
        }
        if let Some(version) = &app.macos_version {
            parse_version(version).ok_or("The school app catalogue has an invalid Mac version.")?;
        }
        entry.windows_version = app.windows_version;
        entry.macos_version = app.macos_version;
        if app.enabled {
            result.push(entry);
        }
    }
    if version == 2 && BUILT_INS.iter().any(|app| !seen.contains(app.id)) {
        return Err("The school app catalogue is incomplete.".into());
    }
    Ok(result)
}

fn trusted_agent(timeout: Duration, maximum_redirects: u32) -> Result<ureq::Agent, String> {
    let connector = native_tls::TlsConnector::new()
        .map_err(|_| "The operating system trust store is unavailable.")?;
    Ok(ureq::AgentBuilder::new()
        .timeout(timeout)
        .redirects(maximum_redirects)
        .tls_connector(std::sync::Arc::new(connector))
        .build())
}

pub fn entries() -> Result<Vec<Listing>, String> {
    fetch_catalog(CATALOG, 2)
}

fn fetch_catalog(url: &str, version: u8) -> Result<Vec<Listing>, String> {
    let request = trusted_agent(Duration::from_secs(9), 0)?
        .get(url)
        .set("Accept", "application/json")
        .set("Cache-Control", "no-cache")
        .call();
    let response = match request {
        Ok(response) => response,
        // The original staff catalogue stays authoritative when the optional
        // versioned public route has not been installed on this server.
        Err(ureq::Error::Status(404, _)) if url == VERSIONED_CATALOG => return entries(),
        Err(_) => return Err("The school app catalogue is temporarily unavailable.".into()),
    };
    if response
        .header("Content-Type")
        .and_then(|value| value.split(';').next())
        != Some("application/json")
    {
        return Err("The school app catalogue returned an unexpected file.".into());
    }
    let mut data = Vec::new();
    response
        .into_reader()
        .take(MAX_CATALOG + 1)
        .read_to_end(&mut data)
        .map_err(|_| "The school app catalogue could not be read.")?;
    parse_catalog(&data, version)
}

pub fn store_entries(device: &crate::identity::NativeDevice) -> Result<Vec<Listing>, String> {
    store_entries_with(device, || fetch_catalog(VERSIONED_CATALOG, 3))
}

fn store_entries_with(device: &crate::identity::NativeDevice,
                      fetch: impl FnOnce() -> Result<Vec<Listing>, String>) -> Result<Vec<Listing>, String> {
    // The original launcher allowed both enrolled roles to use enabled public Store
    // entries only after the role-specific project endpoint authenticated the device.
    crate::coding::projects(device)?;
    let entries = fetch()?;
    if !device.active() { return Err("Sign in again.".into()); }
    Ok(entries)
}

pub fn refresh_store_listing(device: &crate::identity::NativeDevice, old: &Listing) -> Result<Listing, String> {
    store_entries(device)?.into_iter().find(|candidate| candidate == old)
        .ok_or_else(|| "The school changed or removed this app. Refresh and choose again.".into())
}

pub fn preview_entries() -> Vec<Listing> {
    let mut entries = placeholders();
    entries.push(Listing {
        id: "custom-0123456789abcdef0123456789abcdef".into(),
        title: "Krita".into(),
        description: "Digital painting and illustration".into(),
        publisher_url: "https://krita.org/en/".into(),
        windows_version: None,
        macos_version: None,
    });
    entries
}

pub fn matches_search(app: &Listing, query: &str) -> bool {
    let haystack = format!("{} {} {}", app.title, app.description, app.id).to_lowercase();
    query.split_whitespace().all(|part| haystack.contains(&part.to_lowercase()))
}

// Only compare ordered numeric releases. A vendor-specific or prerelease version
// is unknown and therefore never warrants an update prompt.
fn parse_version(value: &str) -> Option<[u32; 4]> {
    let value = value.strip_prefix('v').unwrap_or(value);
    if value.len() > 39 { return None; }
    let mut result = [0; 4];
    for (index, part) in value.split('.').enumerate() {
        if !(1..=9).contains(&part.len()) || !part.bytes().all(|b| b.is_ascii_digit()) { return None; }
        *result.get_mut(index)? = part.parse().ok()?;
    }
    Some(result)
}

fn has_newer(installed: Option<&str>, published: Option<&str>) -> bool {
    installed.and_then(parse_version).zip(published.and_then(parse_version))
        .is_some_and(|(installed, published)| published > installed)
}

#[derive(Clone, Default)]
pub struct AppStatus {
    pub path: Option<PathBuf>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
}

pub fn app_status(app: &Listing) -> AppStatus {
    status_for_path(app, discover(app))
}

pub fn status_for_path(app: &Listing, path: Option<PathBuf>) -> AppStatus {
    let installed_version = path.as_deref().and_then(installed_version);
    let latest_version = if cfg!(windows) { app.windows_version.clone() } else { app.macos_version.clone() };
    let update_available = has_newer(installed_version.as_deref(), latest_version.as_deref());
    AppStatus { path, installed_version, latest_version, update_available }
}

fn installed_version(path: &Path) -> Option<String> {
    #[cfg(windows)]
    let value = windows::version_fields(path).map(|(_, version)| version)
        .or_else(|| windows::fixed_product_version(path))?;
    #[cfg(target_os = "macos")]
    let value = {
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-", "--"])
            .arg(path.join("Contents/Info.plist")).output().ok()?;
        if !output.status.success() { return None; }
        String::from_utf8(output.stdout).ok()?.trim().to_owned()
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let value = { let _ = path; String::new() };
    parse_version(&value).map(|_| value)
}

fn name_matches(app: &Listing, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|path| path.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    match builtin(&app.id) {
        Some(built_in) => {
            built_in
                .names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&lower))
                || (app.id == "godot"
                    && lower.starts_with("godot_v")
                    && lower.ends_with(".exe")
                    && !lower.ends_with("_console.exe"))
        }
        None => lower.ends_with(".exe"),
    }
}

fn pinned_file(path: &Path, digests: &[&str]) -> Result<(), String> {
    let mut file = File::open(path).map_err(|_| "Windows could not read this application.")?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest).map_err(|_| "Windows could not read this application.")?;
    let actual = format!("{:x}", digest.finalize());
    if digests.contains(&actual.as_str()) {
        Ok(())
    } else {
        Err("This build did not match a verified OpenCode release.".into())
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{os::windows::fs::MetadataExt, path::Component};

    type Handle = *mut std::ffi::c_void;
    const HKEY_CURRENT_USER: Handle = 0x80000001u32 as i32 as isize as Handle;
    const HKEY_LOCAL_MACHINE: Handle = 0x80000002u32 as i32 as isize as Handle;

    #[link(name = "Kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetCurrentProcess() -> Handle;
        fn IsWow64Process2(process: Handle, process_machine: *mut u16, native_machine: *mut u16) -> i32;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub(super) fn native_arm64() -> bool {
        let mut process_machine = 0;
        let mut native_machine = 0;
        if unsafe { IsWow64Process2(GetCurrentProcess(), &mut process_machine, &mut native_machine) } != 0 {
            native_machine == 0xaa64
        } else {
            cfg!(target_arch = "aarch64")
        }
    }

    #[repr(C)]
    struct ShellExecuteInfo {
        size: u32,
        mask: u32,
        window: Handle,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: Handle,
        id_list: Handle,
        class: *const u16,
        class_key: Handle,
        hot_key: u32,
        icon_or_monitor: Handle,
        process: Handle,
    }

    #[link(name = "Shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }

    #[link(name = "Ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: Handle, concurrency: u32) -> i32;
        fn CoUninitialize();
    }

    // Use the ordinary Explorer path so Windows sees Zone.Identifier and can
    // enforce Attachment Manager, SmartScreen, App Control and UAC decisions.
    pub(super) fn launch_installer(path: &Path, directory: &Path) -> (InstallerStep, bool) {
        use std::{mem::size_of, os::windows::ffi::OsStrExt, ptr::null_mut};
        let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let directory: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
        let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
        let mut info: ShellExecuteInfo = unsafe { std::mem::zeroed() };
        info.size = size_of::<ShellExecuteInfo>() as u32;
        info.mask = 0x00000040 | 0x00000100; // NOCLOSEPROCESS | NOASYNC; leave zone checks enabled.
        info.verb = verb.as_ptr();
        info.file = file.as_ptr();
        info.directory = directory.as_ptr();
        info.show = 1;
        if unsafe { CoInitializeEx(null_mut(), 0x6) } < 0 {
            return (InstallerStep::Manual, true);
        }
        let launched = unsafe { ShellExecuteExW(&mut info) } != 0;
        let error = io::Error::last_os_error();
        unsafe { CoUninitialize(); }
        if !launched {
            let outcome = match error.raw_os_error() {
                Some(1223) => InstallerStep::Cancelled,
                Some(5 | 1260 | 577) => InstallerStep::Blocked,
                _ => InstallerStep::Manual,
            };
            return (outcome, true);
        }
        if info.process.is_null() {
            return (InstallerStep::Completed, false);
        }
        let mut code = 0;
        let reliable = unsafe {
            let finished = WaitForSingleObject(info.process, u32::MAX) == 0;
            let read = GetExitCodeProcess(info.process, &mut code) != 0;
            CloseHandle(info.process);
            finished && read
        };
        if reliable {
            (match code {
                0 | 1641 | 3010 => InstallerStep::Completed,
                5 | 1260 | 577 => InstallerStep::Blocked,
                other => winget_outcome(Some(other as i32)),
            }, true)
        } else {
            // The launched process may still need the staged file. Do not
            // trigger another installer or remove the file when no handle can confirm.
            (InstallerStep::Completed, false)
        }
    }
    #[link(name = "Advapi32")]
    extern "system" {
        fn RegGetValueW(
            root: Handle,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: Handle,
            bytes: *mut u32,
        ) -> i32;
    }

    pub fn check_path(path: &Path) -> Result<(), String> {
        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else {
            return Err("Choose an absolute Windows path.".into());
        };
        if !matches!(prefix.kind(), std::path::Prefix::Disk(_))
            || !path.is_absolute()
            || path
                .to_string_lossy()
                .chars()
                .skip(2)
                .any(|character| character == ':')
            || path
                .to_string_lossy()
                .split(['/', '\\'])
                .any(|part| part == ".." || part.ends_with(['.', ' ']))
        {
            return Err("Choose an application on this PC without redirection.".into());
        }
        let drive = format!("{}\\", prefix.as_os_str().to_string_lossy());
        let wide: Vec<u16> = drive.encode_utf16().chain([0]).collect();
        if unsafe { GetDriveTypeW(wide.as_ptr()) } != 3 {
            return Err("Choose an application on this PC’s fixed drive.".into());
        }
        for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let metadata = fs::symlink_metadata(part)
                .map_err(|_| "Windows could not find this application.")?;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(
                    "Choose the actual executable instead of a redirected file or shortcut.".into(),
                );
            }
        }
        Ok(())
    }

    pub fn registry_paths(name: &str) -> Vec<PathBuf> {
        let key: Vec<u16> =
            format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{name}")
                .encode_utf16()
                .chain([0])
                .collect();
        let mut paths = Vec::new();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [0x10000, 0x20000] {
                let mut words = vec![0u16; 32_768];
                let mut bytes = (words.len() * 2) as u32;
                let code = unsafe {
                    RegGetValueW(
                        hive,
                        key.as_ptr(),
                        std::ptr::null(),
                        0x6 | view,
                        std::ptr::null_mut(),
                        words.as_mut_ptr().cast(),
                        &mut bytes,
                    )
                };
                if code == 0 && bytes >= 2 && bytes % 2 == 0 && bytes as usize <= words.len() * 2 {
                    use std::os::windows::ffi::OsStringExt;
                    let name = std::ffi::OsString::from_wide(&words[..bytes as usize / 2 - 1]);
                    let clean = name.to_string_lossy();
                    paths.push(PathBuf::from(clean.trim_matches('"')));
                }
            }
        }
        paths
    }

    #[repr(C)]
    struct Guid {
        a: u32,
        b: u16,
        c: u16,
        d: [u8; 8],
    }
    #[repr(C)]
    struct TrustFile {
        cb: u32,
        path: *const u16,
        handle: Handle,
        subject: *const Guid,
    }
    #[repr(C)]
    struct TrustData {
        cb: u32,
        policy: Handle,
        sip: Handle,
        ui: u32,
        revocation: u32,
        choice: u32,
        file: *const TrustFile,
        state_action: u32,
        state: Handle,
        url: *const u16,
        flags: u32,
        context: u32,
        signatures: Handle,
    }
    #[repr(C)]
    struct Certificate {
        cb: u32,
        certificate: Handle,
    }
    #[link(name = "Wintrust")]
    extern "system" {
        fn WinVerifyTrust(owner: Handle, action: *const Guid, data: *mut TrustData) -> i32;
        fn WTHelperProvDataFromStateData(state: Handle) -> Handle;
        fn WTHelperGetProvSignerFromChain(
            provider: Handle,
            signer: u32,
            counter: i32,
            index: u32,
        ) -> Handle;
        fn WTHelperGetProvCertFromChain(signer: Handle, index: u32) -> *const Certificate;
    }
    #[link(name = "Crypt32")]
    extern "system" {
        fn CertGetNameStringW(
            cert: Handle,
            kind: u32,
            flags: u32,
            extra: Handle,
            name: *mut u16,
            length: u32,
        ) -> u32;
    }
    #[link(name = "Version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(filename: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(filename: *const u16, handle: u32, len: u32, data: Handle) -> i32;
        fn VerQueryValueW(
            data: Handle,
            key: *const u16,
            result: *mut Handle,
            length: *mut u32,
        ) -> i32;
    }

    pub fn version_fields(path: &Path) -> Option<(String, String)> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut handle = 0;
        let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut handle) };
        if size == 0 || size > 64 * 1024 {
            return None;
        }
        let mut bytes = vec![0_u32; (size as usize).div_ceil(4)];
        let data = bytes.as_mut_ptr().cast();
        if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data) } == 0 {
            return None;
        }
        let query = |key: &str| -> Option<(Handle, u32)> {
            let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
            let mut value = std::ptr::null_mut();
            let mut len = 0;
            (unsafe { VerQueryValueW(data, key.as_ptr(), &mut value, &mut len) } != 0
                && !value.is_null()
                && len > 0)
                .then_some((value, len))
        };
        let (translations, len) = query(r"\VarFileInfo\Translation")?;
        if len % 4 != 0 || len > 128 {
            return None;
        }
        for n in 0..len / 4 {
            let current = unsafe {
                translations
                    .cast::<[u16; 2]>()
                    .add(n as usize)
                    .read_unaligned()
            };
            let table = format!(r"\StringFileInfo\{:04x}{:04x}", current[0], current[1]);
            let field = |key: &str| -> Option<String> {
                let (value, len) = query(&format!(r"{table}\{key}"))?;
                if len > 256 {
                    return None;
                }
                let words =
                    unsafe { std::slice::from_raw_parts(value.cast::<u16>(), len as usize) };
                String::from_utf16(words.split(|ch| *ch == 0).next()?).ok()
            };
            if let (Some(name), Some(version)) = (field("ProductName"), field("ProductVersion")) {
                return Some((name, version));
            }
        }
        None
    }

    pub fn fixed_product_version(path: &Path) -> Option<String> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut handle = 0;
        let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut handle) };
        if !(52..=64 * 1024).contains(&size) { return None; }
        let mut bytes = vec![0u32; (size as usize).div_ceil(4)];
        let data = bytes.as_mut_ptr().cast();
        if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data) } == 0 { return None; }
        let key = [b'\\' as u16, 0];
        let mut value: Handle = std::ptr::null_mut();
        let mut length = 0;
        if unsafe { VerQueryValueW(data, key.as_ptr(), &mut value, &mut length) } == 0
            || value.is_null() || length < 52 { return None; }
        let words = unsafe { std::slice::from_raw_parts(value.cast::<u32>(), 13) };
        if words[0] != 0xFEEF04BD || words[4] == 0 && words[5] == 0 { return None; }
        let (high, low) = (words[4], words[5]);
        Some(format!("{}.{}.{}.{}", high >> 16, high & 0xffff, low >> 16, low & 0xffff))
    }

    fn verified_publisher(state: Handle) -> Option<String> {
        unsafe {
            let provider = WTHelperProvDataFromStateData(state);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if signer.is_null() {
                return None;
            }
            let result = WTHelperGetProvCertFromChain(signer, 0).as_ref()?;
            if result.certificate.is_null() {
                return None;
            }
            let mut buffer = [0u16; 512];
            let length = CertGetNameStringW(
                result.certificate,
                4,
                0,
                std::ptr::null_mut(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
            );
            if length <= 1 || length as usize > buffer.len() {
                return None;
            }
            String::from_utf16(&buffer[..length as usize - 1]).ok()
        }
    }

    pub fn authenticode(path: &Path, expected_publisher: &str) -> bool {
        use std::{
            mem::size_of,
            os::windows::ffi::OsStrExt,
            ptr::{null, null_mut},
        };
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let action = Guid {
            a: 0xaac56b,
            b: 0xcd44,
            c: 0x11d0,
            d: [0x8c, 0xc2, 0, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
        };
        let file = TrustFile {
            cb: size_of::<TrustFile>() as u32,
            path: path.as_ptr(),
            handle: null_mut(),
            subject: null(),
        };
        let mut data = TrustData {
            cb: size_of::<TrustData>() as u32,
            policy: null_mut(),
            sip: null_mut(),
            ui: 2,
            revocation: 1,
            choice: 1,
            file: &file,
            state_action: 1,
            state: null_mut(),
            url: null(),
            flags: 0x40,
            context: 0,
            signatures: null_mut(),
        };
        let status = unsafe { WinVerifyTrust(-1isize as Handle, &action, &mut data) };
        let verified =
            status == 0 && verified_publisher(data.state).as_deref().is_some_and(|publisher| publisher.eq_ignore_ascii_case(expected_publisher));
        data.state_action = 2;
        unsafe { WinVerifyTrust(-1isize as Handle, &action, &mut data) };
        verified
    }
}

#[cfg(any(windows, test))]
fn verify_windows_pe(mut file: impl Read + std::io::Seek) -> Result<(), String> {
    use std::io::SeekFrom;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|_| "Choose a normal Windows executable.")?;
    let offset = u32::from_le_bytes([header[60], header[61], header[62], header[63]]);
    if &header[..2] != b"MZ" || !(64..=4_194_304).contains(&offset) {
        return Err("Choose a normal Windows executable.".into());
    }
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|_| "Choose a normal Windows executable.")?;
    let mut pe = [0; 96];
    file.read_exact(&mut pe)
        .map_err(|_| "Choose a normal Windows executable.")?;
    let machine = u16::from_le_bytes([pe[4], pe[5]]);
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let subsystem = u16::from_le_bytes([pe[92], pe[93]]);
    if &pe[..4] != b"PE\0\0"
        || !matches!(machine, 0x14c | 0x8664 | 0xaa64)
        || flags & 2 == 0
        || flags & 0x2000 != 0
        || !matches!(subsystem, 2 | 3)
    {
        return Err("Choose a normal Windows desktop executable.".into());
    }
    Ok(())
}

#[cfg(windows)]
pub fn safe_executable(app: &Listing, path: &Path) -> Result<PathBuf, String> {
    if !name_matches(app, path) {
        return Err("Select the installed executable for this app.".into());
    }
    windows::check_path(path)?;
    verify_windows_pe(File::open(path).map_err(|_| "Windows could not open the selected app.")?)?;
    if app.id == "opencode" {
        if pinned_file(path, OPENCODE_DESKTOP_SHAS).is_err() {
            let supported = windows::version_fields(path).is_some_and(|(product, version)| {
                product == "OpenCode" && !version.trim().is_empty()
            });
            if !supported || !windows::authenticode(path, OPENCODE_VENDOR) {
                return Err(
                    "Choose a verified OpenCode Desktop installation.".into(),
                );
            }
        }
    }
    Ok(path.to_path_buf())
}

#[cfg(target_os = "macos")]
pub fn safe_executable(app: &Listing, path: &Path) -> Result<PathBuf, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let expected = match app.id.as_str() {
        "opencode" => "OpenCode.app",
        "vscode" => "Visual Studio Code.app",
        "blender" => "Blender.app",
        "arduino" => "Arduino IDE.app",
        "processing" => "Processing.app",
        "godot" => "Godot.app",
        _ => name,
    };
    if !path.is_absolute()
        || !name.ends_with(".app")
        || !name.eq_ignore_ascii_case(expected)
        || !path.join("Contents/Info.plist").is_file()
        || path.ancestors().any(|part| part.is_symlink())
    {
        return Err("Choose the installed app bundle from this Mac.".into());
    }
    Ok(path.to_path_buf())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn safe_executable(_app: &Listing, _path: &Path) -> Result<PathBuf, String> {
    Err("Local application launch is not supported on this operating system.".into())
}

#[cfg(windows)]
fn candidate_children(dir: &Path, app: &Listing) -> Vec<PathBuf> {
    if windows::check_path(dir).is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(256)
        .map(|entry| entry.path())
        .filter(|path| name_matches(app, path))
        .collect()
}

pub fn discover(app: &Listing) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let known = builtin(&app.id)?;
        for root in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(env::var_os)
        {
            for directory in known
                .directories
                .iter()
                .map(|folder| Path::new(&root).join(folder))
            {
                for path in candidate_children(&directory, app) {
                    if let Ok(path) = safe_executable(app, &path) {
                        return Some(path);
                    }
                }
                if windows::check_path(&directory).is_ok() {
                    if let Ok(children) = fs::read_dir(&directory) {
                        for entry in children.flatten().take(256) {
                            let child = entry.path();
                            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                            if name.starts_with("blender ")
                                || name.starts_with("godotengine.godotengine_")
                            {
                                for path in candidate_children(&child, app) {
                                    if let Ok(path) = safe_executable(app, &path) {
                                        return Some(path);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for name in known.names {
            for path in windows::registry_paths(name) {
                if let Ok(path) = safe_executable(app, &path) {
                    return Some(path);
                }
            }
        }
        if let Some(paths) = env::var_os("PATH") {
            for dir in env::split_paths(&paths).filter(|dir| dir.is_absolute()) {
                for path in candidate_children(&dir, app) {
                    if let Ok(path) = safe_executable(app, &path) {
                        return Some(path);
                    }
                }
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let names = [
            "OpenCode",
            "Visual Studio Code",
            "Blender",
            "Arduino IDE",
            "Processing",
            "Godot",
        ];
        let index = BUILT_INS.iter().position(|entry| entry.id == app.id)?;
        let suffix = format!("{}.app", names[index]);
        let mut candidates = vec![Path::new("/Applications").join(&suffix)];
        if let Some(home) = env::var_os("HOME") {
            candidates.push(Path::new(&home).join("Applications").join(&suffix));
        }
        candidates
            .into_iter()
            .find_map(|path| safe_executable(app, &path).ok())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app;
        None
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn direct_open_allowed(app: &Listing, installed: bool, verified_publisher: impl FnOnce() -> bool) -> bool {
    app.id == "arduino" && installed && verified_publisher()
}

/// Only skip the second confirmation for a discovered app with its expected publisher.
pub fn verified_direct_open(app: &Listing, path: &Path) -> bool {
    #[cfg(windows)]
    {
        let trusted_location = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter()
            .filter_map(env::var_os).any(|root| path.starts_with(Path::new(&root).join("Arduino IDE"))
                || path.starts_with(Path::new(&root).join("Arduino")));
        direct_open_allowed(app, trusted_location, || safe_executable(app, path).is_ok()
            && windows::authenticode(path, "Arduino SA"))
    }
    #[cfg(target_os = "macos")]
    {
        direct_open_allowed(app, path.parent() == Some(Path::new("/Applications")), ||
            safe_executable(app, path).is_ok() && Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict", r#"-R=identifier "cc.arduino.IDE2" and anchor apple generic and certificate leaf[subject.OU] = "7KT7ZWMCJT""#])
                .arg(path).output().is_ok_and(|result| result.status.success()))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (app, path);
        false
    }
}

pub fn open_program(app: &Listing, path: &Path) -> Result<(), String> {
    let value = safe_executable(app, path)?;
    #[cfg(windows)]
    let result = Command::new(&value)
        .current_dir(value.parent().ok_or("Choose a local application.")?)
        .spawn();
    #[cfg(target_os = "macos")]
    let result = Command::new("/usr/bin/open").arg(value).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result: io::Result<std::process::Child> = {
        let _ = value;
        Err(io::Error::other("unsupported platform"))
    };
    result
        .map(|_| ())
        .map_err(|_| "The installed application could not be started.".into())
}

#[cfg(windows)]
pub fn check_coding_editor(path: &Path) -> Result<(), String> {
    if pinned_file(path, OPENCODE_DESKTOP_SHAS).is_ok()
        || installed_version(path).as_deref().and_then(parse_version)
            .is_some_and(|version| matches!(version, [2, 4, 5, 0] | [2, 4, 6, 0])) {
        Ok(())
    } else {
        Err("The coding workspace supports OpenCode Desktop 2.4.5 or 2.4.6. Open starts other verified installed versions without the coding workspace.".into())
    }
}

pub fn update_publisher(app: &Listing) -> &str {
    if app.id == "opencode" { "https://github.com/anomalyco/opencode/releases/latest" }
    else { &app.publisher_url }
}

#[cfg(test)]
fn can_winget(app: &Listing) -> bool {
    builtin(&app.id).and_then(|item| item.winget).is_some()
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallerStep {
    Completed,
    Unavailable,
    Cancelled,
    Manual,
    Blocked,
}

#[cfg(any(windows, test))]
fn winget_outcome(code: Option<i32>) -> InstallerStep {
    match code.map(|value| value as u32) {
        Some(0 | 0x8a150061) => InstallerStep::Completed,
        Some(1223 | 1602 | 0x800704c7 | 0x8a150005 | 0x8a15010c | 0x8a150077 | 0x8a150041 | 0x8a150046) => InstallerStep::Cancelled,
        // An OS/organization prohibition or vendor integrity failure must never
        // trigger a second install method.
        Some(5 | 1260 | 577 | 0x80070005 | 0x800704ec | 0x80070241 | 0x8a15000a | 0x8a150011 | 0x8a15001a | 0x8a15001b | 0x8a15001c |
            0x8a15002d | 0x8a15002e | 0x8a15003a | 0x8a15003f | 0x8a150056 |
            0x8a15005e | 0x8a150060 | 0x8a15008d | 0x8a150086) => InstallerStep::Blocked,
        Some(0x8a150010 | 0x8a150014 | 0x8a150015 | 0x8a150017 | 0x8a150045 | 0x8a15006d) =>
            InstallerStep::Unavailable,
        _ => InstallerStep::Manual,
    }
}

#[cfg(windows)]
fn get_app(app: &Listing) -> InstallerStep {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let Some(id) = builtin(&app.id).and_then(|item| item.winget) else {
            return InstallerStep::Unavailable;
        };
        let Some(local) = env::var_os("LOCALAPPDATA") else {
            return InstallerStep::Unavailable;
        };
        let runner = Path::new(&local).join("Microsoft/WindowsApps/winget.exe");
        if !runner.is_absolute() {
            return InstallerStep::Unavailable;
        }
        let mut command = Command::new(runner);
        command.creation_flags(0x08000000) // CREATE_NO_WINDOW; installer UI and UAC remain available.
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command.args([
            "install",
            "--id",
            id,
            "--exact",
            "--source",
            "winget",
            "--interactive",
            "--disable-interactivity",
        ]);
        if app.id == "opencode" {
            command.args([
                "--version",
                "2.4.6",
                "--scope",
                "user",
                "--architecture",
                if windows::native_arm64() { "arm64" } else { "x64" },
            ]);
        }
        match command.status() {
            Ok(status) => winget_outcome(status.code()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => InstallerStep::Unavailable,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => InstallerStep::Blocked,
            Err(_) => InstallerStep::Manual,
        }
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
pub enum InstallResult<T> {
    Installed(T),
    Publisher,
    Locate,
    Cancelled,
    Blocked,
}

#[cfg(any(windows, test))]
fn install_sequence<T>(
    manager: InstallerStep,
    direct: impl FnOnce() -> Result<InstallerStep, String>,
    mut rediscover: impl FnMut() -> Option<T>,
) -> Result<InstallResult<T>, String> {
    if manager == InstallerStep::Blocked { return Ok(InstallResult::Blocked); }
    if manager == InstallerStep::Cancelled { return Ok(InstallResult::Cancelled); }
    if let Some(app) = rediscover() { return Ok(InstallResult::Installed(app)); }
    match manager {
        InstallerStep::Completed => Ok(InstallResult::Locate),
        InstallerStep::Unavailable => {
            let outcome = direct()?;
            if outcome == InstallerStep::Blocked { return Ok(InstallResult::Blocked); }
            if outcome == InstallerStep::Cancelled { return Ok(InstallResult::Cancelled); }
            if let Some(app) = rediscover() { return Ok(InstallResult::Installed(app)); }
            Ok(if outcome == InstallerStep::Completed { InstallResult::Locate } else { InstallResult::Publisher })
        }
        _ => Ok(InstallResult::Publisher),
    }
}

#[cfg(windows)]
pub fn install_windows_app(
    app: &Listing,
    phase: impl Fn(&'static str),
    still_signed_in: impl Fn() -> bool,
) -> Result<InstallResult<AppStatus>, String> {
    if !still_signed_in() { return Ok(InstallResult::Cancelled); }
    phase("Installing with Windows Package Manager…");
    let manager = get_app(app);
    install_sequence(manager, || {
        if !still_signed_in() { return Ok(InstallerStep::Cancelled); }
        let Some(asset) = vendor_installer(&app.id, windows::native_arm64())
            .filter(|asset| !has_newer(Some(asset.version), app.windows_version.as_deref()))
            else { return Ok(InstallerStep::Unavailable); };
        phase("Verifying and opening the official publisher installer…");
        verified_vendor_installer(asset, &still_signed_in)
    }, || {
        let found = app_status(app);
        found.path.is_some().then_some(found)
    })
}

// Only exact, architecture-specific, verified vendor binaries reach Explorer.
#[cfg(windows)]
fn verified_vendor_installer(asset: VendorInstaller, still_signed_in: impl Fn() -> bool) -> Result<InstallerStep, String> {
    use std::io::Write;
    const MAX_BYTES: u64 = 450 * 1024 * 1024;
    let dir = tempfile::Builder::new().prefix("tta-classroom-install-").tempdir()
        .map_err(|_| "Could not create a private installer directory.")?;
    let target = dir.path().join(format!("Classroom-Setup.{}", asset.extension));
    let response = match trusted_agent(Duration::from_secs(240), 5)?.get(asset.url).call() {
        Ok(response) => response,
        Err(_) => return Ok(InstallerStep::Unavailable),
    };
    let mut input = response.into_reader().take(MAX_BYTES + 1);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&target)
        .map_err(|_| "The installer download could not be saved.")?;
    let size = io::copy(&mut input, &mut file).map_err(|_| "The installer download did not complete.")?;
    file.flush().map_err(|_| "The installer download did not complete.")?;
    drop(file);
    if size > MAX_BYTES { return Err("The installer exceeded the expected download size.".into()); }
    pinned_file(&target, &[asset.sha256]).map_err(|_| "The publisher installer did not match its published SHA-256.")?;
    fs::write(format!("{}:Zone.Identifier", target.display()), "[ZoneTransfer]\r\nZoneId=3\r\n")
        .map_err(|_| "Windows did not preserve the installer’s internet provenance.")?;
    if !asset.publishers.iter().any(|publisher| windows::authenticode(&target, publisher)) {
        return Err("Windows did not validate the official installer’s publisher signature.".into());
    }
    if !still_signed_in() { return Ok(InstallerStep::Cancelled); }
    let (outcome, can_clean) = windows::launch_installer(&target, dir.path());
    if !can_clean { let _ = dir.keep(); }
    Ok(outcome)
}

#[cfg(test)]
mod tests {

    #[test]
    fn verified_roles_can_browse_seventh_store_title_but_revoked_device_cannot() {
        for role in [crate::identity::Role::Student, crate::identity::Role::Staff] {
            let device = crate::identity::fixture_portal(role, |op, _| {
                assert_eq!(op, "projects");
                Ok(serde_json::json!({"projects":[]}))
            });
            assert_eq!(store_entries_with(&device, || Ok(preview_entries())).unwrap().len(), 7);
            let denied = crate::identity::fixture_portal(role, |op, _| {
                assert_eq!(op, "projects");
                Err(crate::identity::ApiError { status: Some(401), message: "Revoked".into(), retry_after: None })
            });
            assert!(store_entries_with(&denied, || panic!("No fetch after denied identity")).is_err());
            assert!(!denied.active());
        }
    }

    use super::*;
    use serde_json::json;

    fn sample() -> serde_json::Value {
        json!({"version":2,"apps":BUILT_INS.iter().map(|app|
            json!({"id":app.id,"title":app.title,"publisher_url":"","enabled":true})).collect::<Vec<_>>()})
    }

    #[test]
    #[ignore = "read-only public HTTPS smoke; requires network"]
    fn live_catalogue_https() {
        let staff = crate::identity::fixture_portal(crate::identity::Role::Staff, |op, _| {
            assert_eq!(op, "projects");
            Ok(json!({"projects":[]}))
        });
        let student = crate::identity::fixture_portal(crate::identity::Role::Student, |op, _| {
            assert_eq!(op, "projects");
            Ok(json!({"projects":[]}))
        });
        let rows = store_entries(&staff).unwrap();
        assert_eq!(rows, store_entries(&student).unwrap());
        println!("The same {} live Store titles reached both role fixtures.", rows.len());
    }

    #[test]
    fn direct_open_requires_expected_publisher_in_known_install_location() {
        let mut app = parse_catalog(sample().to_string().as_bytes(), 2).unwrap().into_iter()
            .find(|app| app.id == "arduino").unwrap();
        assert!(direct_open_allowed(&app, true, || true));
        assert!(!direct_open_allowed(&app, true, || false));
        assert!(!direct_open_allowed(&app, false, || panic!("Verify only a known installed app")));
        app.id = "custom-app".into();
        assert!(!direct_open_allowed(&app, true, || panic!("Custom apps require confirmation")));
    }

    #[test]
    fn accepts_six_approved_titles_and_hides_disabled_entry() {
        let mut doc = sample();
        doc["apps"][2]["enabled"] = false.into();
        let rows = parse_catalog(doc.to_string().as_bytes(), 2).unwrap();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|app| app.id != "blender"));
    }

    #[test]
    fn remote_metadata_cannot_choose_program_arguments_or_override_publishers() {
        let mut doc = sample();
        doc["apps"][0]["publisher_url"] = "https://untrusted.net/".into();
        assert!(parse_catalog(doc.to_string().as_bytes(), 2).is_err());
        let mut doc = sample();
        doc["apps"][0]["args"] = json!(["/launch"]);
        assert!(parse_catalog(doc.to_string().as_bytes(), 2).is_err());
        let mut doc = sample();
        doc["apps"][1]["id"] = "opencode".into();
        assert!(parse_catalog(doc.to_string().as_bytes(), 2).is_err());
    }

    #[test]
    fn versioned_store_supports_seventh_local_only_title_for_both_roles() {
        use crate::identity::{fixture_portal, Role};
        let mut doc = sample();
        doc["version"] = 3.into();
        doc["apps"][0]["windows_version"] = "2.4.10".into();
        doc["apps"][0]["macos_version"] = "2.4.8".into();
        doc["apps"].as_array_mut().unwrap().push(json!({
            "id": "custom-0123456789abcdef0123456789abcdef", "title":"Krita",
            "publisher_url":"https://krita.org/en/", "enabled":true
        }));
        let wire = doc.to_string();
        for role in [Role::Staff, Role::Student] {
            let session = fixture_portal(role, |operation, _| {
                assert_eq!(operation, "projects");
                Ok(json!({"projects":[]}))
            });
            let entries = store_entries_with(&session, || parse_catalog(wire.as_bytes(), 3)).unwrap();
            assert_eq!(entries.len(), 7);
            assert_eq!(entries[0].windows_version.as_deref(), Some("2.4.10"));
            assert_eq!(entries[0].macos_version.as_deref(), Some("2.4.8"));
            assert_eq!(entries.iter().filter(|entry| matches_search(entry, "KRITA")).count(), 1);
            assert!(!can_winget(&entries[6]));
            assert_eq!(entries[6].publisher_url, "https://krita.org/en/");
        }
    }

    #[test]
    fn newer_versions_require_two_comparable_known_release_versions() {
        assert!(has_newer(Some("2.4.9.0"), Some("v2.4.10")));
        assert!(has_newer(Some("4.2"), Some("4.2.1")));
        assert!(has_newer(Some("4.2.1"), Some("5")));
        assert!(!has_newer(Some("4.2.0.0"), Some("4.2")));
        assert!(!has_newer(Some("4.3"), Some("4.2.1")));
        assert!(!has_newer(None, Some("4.3")));
        assert!(!has_newer(Some("4.2"), None));
        assert!(!has_newer(Some("4.2-nightly"), Some("4.3")));
        assert!(!has_newer(Some("4.2"), Some("4.3-beta")));
    }

    #[test]
    fn versioned_catalogue_rejects_paths_commands_and_unparseable_versions() {
        for (key, value) in [("path", "C:/arbitrary.exe"), ("windows_version", "1.0;run"), ("macos_version", "update-latest")] {
            let mut doc = sample();
            doc["version"] = 3.into();
            doc["apps"][0][key] = value.into();
            assert!(parse_catalog(doc.to_string().as_bytes(), 3).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn actual_macos_bundle_metadata_controls_update_without_launch() {
        let folder = tempfile::tempdir().unwrap();
        let app_path = folder.path().join("Blender.app");
        std::fs::create_dir_all(app_path.join("Contents")).unwrap();
        std::fs::write(app_path.join("Contents/Info.plist"), r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>4.2.9</string></dict></plist>"#).unwrap();
        let mut blender = listing(builtin("blender").unwrap(), "Blender");
        blender.macos_version = Some("4.2.10".into());
        let state = status_for_path(&blender, Some(app_path.clone()));
        assert_eq!(state.installed_version.as_deref(), Some("4.2.9"));
        assert!(state.update_available);
        std::fs::write(app_path.join("Contents/Info.plist"), b"invalid plist").unwrap();
        let state = status_for_path(&blender, Some(app_path.clone()));
        assert_eq!(state.path, Some(app_path));
        assert!(!state.update_available);
    }

    #[test]
    fn windows_discovery_rejects_non_pe_dll_and_wrong_desktop_type() {
        use std::io::Cursor;
        assert!(verify_windows_pe(Cursor::new(b"not a PE")).is_err());
        let mut header = [0; 160];
        header[..2].copy_from_slice(b"MZ");
        header[60] = 64;
        header[64..68].copy_from_slice(b"PE\0\0");
        header[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
        header[86] = 2;
        header[156] = 2;
        assert!(verify_windows_pe(Cursor::new(header)).is_ok());
        header[87] = 0x20;
        assert!(verify_windows_pe(Cursor::new(header)).is_err());
        header[87] = 0;
        header[156] = 1;
        assert!(verify_windows_pe(Cursor::new(header)).is_err());
    }

    #[test]
    fn direct_windows_installers_are_pinned_to_real_builtin_architecture_and_publisher() {
        for app in ["opencode", "vscode", "blender", "arduino"] {
            let x64 = vendor_installer(app, false).unwrap();
            assert_eq!(x64.sha256.len(), 64);
            assert!(x64.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(!x64.publishers.is_empty());
            assert!(x64.url.starts_with("https://") && x64.url.ends_with(x64.extension));
            assert!(has_newer(Some(x64.version), Some("99.0.0")));
            if let Some(arm64) = vendor_installer(app, true) {
                assert_ne!(arm64.sha256, x64.sha256);
                assert!(arm64.url.contains("arm64"));
            } else {
                assert_eq!(app, "arduino");
            }
        }
        for app in ["godot", "processing", "custom-title"] {
            assert!(vendor_installer(app, false).is_none());
            assert!(vendor_installer(app, true).is_none());
        }
    }

    #[test]
    fn windows_setup_requires_a_detected_application_after_the_install_attempt() {
        let never_called = || -> Result<InstallerStep, String> { panic!("should not run another installer") };
        assert_eq!(install_sequence(winget_outcome(Some(0)), never_called, || Some("Blender")).unwrap(),
            InstallResult::Installed("Blender"));
        assert_eq!(install_sequence(InstallerStep::Completed, never_called, || None::<&str>).unwrap(),
            InstallResult::Locate);
        let mut probes = 0;
        let fallback = install_sequence(winget_outcome(Some(0x8a150010u32 as i32)),
            || Ok(InstallerStep::Completed), || {
                probes += 1;
                (probes == 2).then_some("OpenCode")
            }).unwrap();
        assert_eq!(fallback, InstallResult::Installed("OpenCode"));
        assert_eq!(install_sequence(InstallerStep::Unavailable, || Ok(InstallerStep::Unavailable), || None::<&str>).unwrap(),
            InstallResult::Publisher);
    }

    #[test]
    fn cancellation_and_integrity_denial_never_switch_to_another_installer() {
        for (raw_code, expected) in [
            (0x8a150005u32, InstallResult::Cancelled),
            (0x8a15010c, InstallResult::Cancelled),
            (0x8a150011, InstallResult::Blocked),
            (0x8a15003a, InstallResult::Blocked),
            (0x800704ec, InstallResult::Blocked),
            (0x8a150041, InstallResult::Cancelled),
        ] {
            assert_eq!(install_sequence(winget_outcome(Some(raw_code as i32)),
                || panic!("fallback may not run"), || -> Option<()> { panic!("no application may be added") }).unwrap(),
                expected);
        }
        assert_eq!(install_sequence(InstallerStep::Unavailable, || Ok(InstallerStep::Cancelled), || None::<()>).unwrap(),
            InstallResult::Cancelled);
        assert!(install_sequence(InstallerStep::Unavailable, || Err("Invalid signer".into()), || None::<()>).is_err());
    }

    #[test]
    fn publisher_validation_denies_installer_payloads_and_network_addresses() {
        assert!(physical_url("https://krita.org/en/"));
        for bad in [
            "https://example.com/run.EXE",
            "https://127.0.0.1/a",
            "https://a.local/",
            "https://x.com:8443/a",
            "https://x.com/%2e%2e/a",
            "https://x.com/?a=1",
            "https://x.com//example.com",
            "https://user@host.com/",
            "file:///C:/run.exe",
        ] {
            assert!(!physical_url(bad), "{bad}");
        }
    }
}
