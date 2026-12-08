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
const MAX_CATALOG: u64 = 32_768;
#[cfg(windows)]
const OPENCODE_VENDOR: &str = "Anomaly Innovations, Inc https://anoma.ly/";
#[cfg(windows)]
fn vendor_asset() -> (&'static str, &'static str) {
    if cfg!(target_arch = "aarch64") {
        (
            "arm64",
            "d7bfb1f8585369ed9c9f364caef70b63f36746125e97480a21f33a1aa3955be9",
        )
    } else {
        (
            "x64",
            "20f979e4451d8cf7077875a6dcb88c0b73b3083636ff5ef9d3902ed97abde75d",
        )
    }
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
        directories: &["Arduino IDE", "Arduino", "Programs/Arduino IDE"],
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

fn parse_catalog(raw: &[u8]) -> Result<Vec<Listing>, String> {
    if raw.len() as u64 > MAX_CATALOG {
        return Err("The school app catalogue exceeded its size limit.".into());
    }
    let doc: WireCatalog =
        serde_json::from_slice(raw).map_err(|_| "The school app catalogue is invalid.")?;
    if doc.version != 2 || doc.apps.len() > BUILT_INS.len() + 40 {
        return Err("The school app catalogue has an unsupported format.".into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for app in doc.apps {
        if !seen.insert(app.id.clone()) || !valid_title(&app.title) {
            return Err("The school app catalogue has an invalid entry.".into());
        }
        let entry = if let Some(built_in) = builtin(&app.id) {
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
            }
        };
        if app.enabled {
            result.push(entry);
        }
    }
    if BUILT_INS.iter().any(|app| !seen.contains(app.id)) {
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
    let response = trusted_agent(Duration::from_secs(9), 0)?
        .get(CATALOG)
        .set("Accept", "application/json")
        .set("Cache-Control", "no-cache")
        .call()
        .map_err(|_| "The school app catalogue is temporarily unavailable.")?;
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
    parse_catalog(&data)
}

pub fn refresh_listing(old: &Listing) -> Result<Listing, String> {
    entries()?
        .into_iter()
        .find(|candidate| candidate == old)
        .ok_or_else(|| "The school changed or removed this app. Refresh and choose again.".into())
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

    pub fn authenticode(path: &Path) -> bool {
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
            status == 0 && verified_publisher(data.state).as_deref() == Some(OPENCODE_VENDOR);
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
                product == "OpenCode"
                    && matches!(version.as_str(), "2.4.5" | "2.4.5.0" | "2.4.6" | "2.4.6.0")
            });
            if !supported || !windows::authenticode(path) {
                return Err(
                    "Choose a verified OpenCode Desktop 2.4.5 or 2.4.6 installation.".into(),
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

pub fn open_program(app: &Listing, path: &Path) -> Result<(), String> {
    if app.id == "opencode" {
        return Err("Start OpenCode from your approved project.".into());
    }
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

pub fn can_winget(app: &Listing) -> bool {
    builtin(&app.id).and_then(|item| item.winget).is_some()
}

pub fn get_app(app: &Listing) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let Some(id) = builtin(&app.id).and_then(|item| item.winget) else {
            return Ok(false);
        };
        let Some(local) = env::var_os("LOCALAPPDATA") else {
            return Ok(false);
        };
        let runner = Path::new(&local).join("Microsoft/WindowsApps/winget.exe");
        if !runner.is_absolute() {
            return Ok(false);
        }
        let mut command = Command::new(runner);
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
                vendor_asset().0,
            ]);
        }
        Ok(command.status().is_ok_and(|status| status.success()))
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(false)
    }
}

// The only automatic vendor download is the pinned immutable official architecture-matched asset.
// The caller separately obtains user confirmation before invoking this function.
#[cfg(windows)]
pub fn verified_opencode_installer() -> Result<bool, String> {
    use std::io::Write;
    let mut suffix = [0u8; 16];
    getrandom::getrandom(&mut suffix)
        .map_err(|_| "Could not create a private installer directory.")?;
    let id: String = suffix.iter().map(|byte| format!("{byte:02x}")).collect();
    let dir = env::temp_dir().join(format!("tta-opencode-{id}"));
    fs::create_dir(&dir).map_err(|_| "Could not create a private installer directory.")?;
    let target = dir.join("OpenCode-Setup.exe");
    let attempt = (|| {
        let (architecture, digest) = vendor_asset();
        let url = format!("https://github.com/anomalyco/opencode/releases/download/v2.4.6/opencode-desktop-win-{architecture}.exe");
        let response = trusted_agent(Duration::from_secs(240), 5)?
            .get(&url)
            .call()
            .map_err(|_| "The official installer could not be downloaded.")?;
        let mut input = response.into_reader().take(350 * 1024 * 1024 + 1);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|_| "The installer download could not be saved.")?;
        let size = io::copy(&mut input, &mut file)
            .map_err(|_| "The installer download did not complete.")?;
        file.flush()
            .map_err(|_| "The installer download did not complete.")?;
        drop(file);
        if size > 350 * 1024 * 1024 {
            return Err("The installer exceeded the expected download size.".into());
        }
        pinned_file(&target, &[digest])?;
        fs::write(
            format!("{}:Zone.Identifier", target.display()),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .map_err(|_| "Windows did not preserve the installer’s internet provenance.")?;
        if !windows::authenticode(&target) {
            return Err("Windows did not validate the official installer signature.".into());
        }
        Command::new(&target)
            .current_dir(&dir)
            .status()
            .map(|code| code.success())
            .map_err(|_| "Windows could not start the verified installer.".into())
    })();
    let _ = fs::remove_dir_all(dir);
    attempt
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> serde_json::Value {
        json!({"version":2,"apps":BUILT_INS.iter().map(|app|
            json!({"id":app.id,"title":app.title,"publisher_url":"","enabled":true})).collect::<Vec<_>>()})
    }

    #[test]
    #[ignore = "read-only public HTTPS smoke; requires network"]
    fn live_catalogue_https() {
        let rows = entries().unwrap();
        assert!(rows.iter().any(|row| row.id == "opencode"));
        println!(
            "{} approved titles from the live CT-183 catalogue",
            rows.len()
        );
    }

    #[test]
    fn accepts_six_approved_titles_and_hides_disabled_entry() {
        let mut doc = sample();
        doc["apps"][2]["enabled"] = false.into();
        let rows = parse_catalog(doc.to_string().as_bytes()).unwrap();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|app| app.id != "blender"));
    }

    #[test]
    fn remote_metadata_cannot_choose_program_arguments_or_override_publishers() {
        let mut doc = sample();
        doc["apps"][0]["publisher_url"] = "https://untrusted.net/".into();
        assert!(parse_catalog(doc.to_string().as_bytes()).is_err());
        let mut doc = sample();
        doc["apps"][0]["args"] = json!(["/launch"]);
        assert!(parse_catalog(doc.to_string().as_bytes()).is_err());
        let mut doc = sample();
        doc["apps"][1]["id"] = "opencode".into();
        assert!(parse_catalog(doc.to_string().as_bytes()).is_err());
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
