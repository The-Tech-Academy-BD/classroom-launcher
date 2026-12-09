//! Dedicated local checkout and explicit staging plan. Never executes generated code.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::identity::{exclusive_file, private_dir, NativeDevice};

const FILE_LIMIT: usize = 96 * 1024;
const PROJECT_LIMIT: usize = 512 * 1024;
const MAX_FILES: usize = 80;
const SUFFIXES: &[&str] = &["html", "css", "js", "mjs", "cjs", "json", "py", "md", "txt", "ts", "tsx", "jsx", "java", "ino"];
const EXCLUDED_DIRS: &[&str] = &["node_modules", "dist", "build", "out", "coverage", "target", "venv", "credentials", "keys", "tokens"];

pub(crate) struct Checkout {
    folder: PathBuf,
    metadata: PathBuf,
    project: String,
    owner: String,
    pub version: Option<u64>,
    pub baseline: BTreeMap<String, String>,
}
pub(crate) type Files = BTreeMap<String, String>;

pub(crate) fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn private_name(file: &str) -> bool {
    let file = file.to_ascii_lowercase();
    ["secret", "credential", "api_key", "api-key", "private_key", "private-key", "service-account",
        "refresh-token", "access-token", "id_rsa", "id_ed25519", "kubeconfig"]
        .iter().any(|term| file.contains(term))
}

fn private_text(content: &str) -> bool {
    if content.contains('\0') || content.contains("PRIVATE KEY-----") { return true; }
    let lower = content.to_ascii_lowercase();
    if ["\"client_secret\"", "\"private_key\"", "\"access_token\"", "\"refresh_token\"", "\"api_key\""]
        .iter().any(|term| lower.contains(term)) { return true; }
    content.split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))).any(|token| {
        [("sk-", 23), ("ghp_", 29), ("github_pat_", 35), ("AKIA", 19), ("AIza", 38)]
            .iter().any(|(prefix, length)| token.starts_with(prefix) && token.len() >= *length)
    })
}

fn segment(name: &str) -> bool {
    let first = name.as_bytes().first().copied();
    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT")) && base.len() == 4
            && matches!(base.as_bytes()[3], b'1'..=b'9'));
    first.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
        && name.len() <= 80 && !name.ends_with('.') && !device
        && name.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.' | b'-'))
}

fn tracked_directory(name: &str) -> bool {
    segment(name) && !EXCLUDED_DIRS.contains(&name.to_ascii_lowercase().as_str()) && !private_name(name)
}

pub(crate) fn source_path(name: &str, staging: bool) -> bool {
    if name.len() > 240 { return false; }
    let parts: Vec<_> = name.split('/').collect();
    let Some(file) = parts.last() else { return false; };
    let Some((_, suffix)) = file.rsplit_once('.') else { return false; };
    let suffix = suffix.to_ascii_lowercase();
    parts[..parts.len() - 1].iter().all(|name| tracked_directory(name))
        && segment(file) && !private_name(file) && SUFFIXES.contains(&suffix.as_str())
        && !(staging && matches!(suffix.as_str(), "java" | "ino"))
}

fn normal(path: &Path, dir: bool) -> Result<(), String> {
    let info = fs::symlink_metadata(path).map_err(|_| "A local project path is missing.")?;
    if info.file_type().is_symlink() || (dir && !info.is_dir()) || (!dir && !info.is_file()) {
        return Err("A local project path is redirected or has the wrong type.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 { return Err("A local project path is redirected.".into()); }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !dir && info.nlink() != 1 { return Err("A local project file is linked to another file.".into()); }
    }
    Ok(())
}

fn read_checked(path: &Path, limit: usize) -> Result<String, String> {
    normal(path, false)?;
    let mut result = String::new();
    File::open(path).map_err(|_| "Could not read local project content.")?
        .take((limit + 1) as u64).read_to_string(&mut result).map_err(|_| "Only UTF-8 source files are supported.")?;
    if result.len() > limit { return Err("A project file exceeds the permitted size.".into()); }
    Ok(result)
}

pub(crate) fn atomic(path: &Path, content: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("Choose a normal project path.")?;
    normal(parent, true)?;
    if fs::symlink_metadata(path).is_ok() { normal(path, false)?; }
    let mut pending = tempfile::NamedTempFile::new_in(parent).map_err(|_| "Could not prepare the project edit.")?;
    pending.write_all(content.as_bytes()).and_then(|_| pending.as_file().sync_all())
        .map_err(|_| "Could not prepare the project edit.")?;
    pending.persist(path).map_err(|_| "Could not save the project edit.")?;
    Ok(())
}

pub(crate) fn selected_root(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.parent().is_none() {
        return Err("Choose a dedicated local project folder.".into());
    }
    // Reject redirected path components before opening files inside the selected folder.
    for component in path.ancestors() {
        if !component.as_os_str().is_empty() { normal(component, true)?; }
    }
    let actual = path.canonicalize().map_err(|_| "The selected folder is unavailable.")?;
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        if PathBuf::from(home).canonicalize().is_ok_and(|home| home == actual) {
            return Err("Choose a dedicated local project folder.".into());
        }
    }
    Ok(actual)
}

impl Checkout {
    pub fn open(path: &Path, device: &NativeDevice, project: &str) -> Result<Self, String> {
        Self::bound(path, device.role().name(), device.seat(), project)
    }

    fn bound(path: &Path, role: &str, seat: &str, project: &str) -> Result<Self, String> {
        let folder = selected_root(path)?;
        // Require explicit re-selection if the previous archive uses a
        // different legacy layout or revision authority.
        if fs::symlink_metadata(folder.join(".tta-project")).is_ok() {
            return Err("This older checkout needs to be opened with the original supported launcher.".into());
        }
        let state = folder.join(".tta-local-project");
        private_dir(&state)?;
        let metadata = state.join("revision.json");
        let owner = hex(Sha256::digest(format!("{role}:{seat}")));
        let mut checkout = Self { folder, metadata, project: project.into(), owner, version: None, baseline: BTreeMap::new() };
        let lock = checkout.lock()?;
        if fs::symlink_metadata(&checkout.metadata).is_ok() {
            let saved: Value = serde_json::from_str(&read_checked(&checkout.metadata, 32_768)?)
                .map_err(|_| "The project baseline is invalid.")?;
            if saved.as_object().map(|value| value.len()) != Some(5) || saved["format"] != 2
                || saved["owner"] != checkout.owner || saved["project"] != project {
                return Err("This local folder belongs to another approved project or seat.".into());
            }
            checkout.version = if saved["version"].is_null() { None } else {
                Some(saved["version"].as_u64().filter(|value| *value < (1 << 53))
                    .ok_or("The project baseline version is invalid.")?)
            };
            checkout.baseline = serde_json::from_value(saved["files"].clone()).map_err(|_| "The project baseline is invalid.")?;
            if (checkout.version.is_none() && !checkout.baseline.is_empty()) || checkout.baseline.len() > MAX_FILES
                || checkout.baseline.iter().any(|(name, hash)| !source_path(name, true)
                    || hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_digit() || matches!(ch,b'a'..=b'f'))) {
                return Err("The project baseline is invalid.".into());
            }
        } else {
            checkout.save(None, &BTreeMap::new())?;
        }
        drop(lock);
        Ok(checkout)
    }

    pub fn lock(&self) -> Result<File, String> {
        normal(&self.folder, true)?;
        let state = self.metadata.parent().ok_or("Project baseline unavailable.")?;
        normal(state, true)?;
        exclusive_file(&state.join(".desktop-launch.lock"))
    }

    pub fn new_app_subdirectory(&self, folder: &str) -> Result<(),String> {
        if !tracked_directory(folder) { return Err("Choose one normal new app subfolder.".into()); }
        for entry in fs::read_dir(&self.folder).map_err(|_| "Could not verify the selected app subfolder.")? {
            let entry = entry.map_err(|_| "Could not verify the selected app subfolder.")?;
            let leaf = entry.file_name();
            if !leaf.to_string_lossy().eq_ignore_ascii_case(folder) { continue; }
            if leaf != folder { return Err("An existing app folder has the same name with different capitalization.".into()); }
            normal(&entry.path(), true)?;
            if fs::read_dir(entry.path()).map_err(|_| "Could not verify the selected app subfolder.")?.next().is_some() {
                return Err("This app folder already exists. Ask to edit it, continue the prior request, or choose a new folder.".into());
            }
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Files, String> {
        normal(&self.folder, true)?;
        let mut files = BTreeMap::new();
        let mut total = 0;
        let mut seen = BTreeSet::new();
        fn scan(root: &Path, prefix: &str, files: &mut Files, total: &mut usize, seen: &mut BTreeSet<String>) -> Result<(),String> {
            for entry in fs::read_dir(root).map_err(|_| "Could not list local project files.")? {
                let entry = entry.map_err(|_| "Could not list local project files.")?;
                let leaf = entry.file_name();
                let Some(leaf) = leaf.to_str() else { continue; };
                let name = format!("{prefix}{leaf}");
                if name.len() > 240 { continue; }
                let kind = entry.file_type().map_err(|_| "A project path became unavailable.")?;
                if kind.is_dir() && tracked_directory(leaf) {
                    normal(&entry.path(), true)?;
                    if !seen.insert(name.to_ascii_lowercase()) { return Err("Project paths differ only by case.".into()); }
                    scan(&entry.path(), &format!("{name}/"), files, total, seen)?;
                } else if source_path(&name, false) {
                    if !seen.insert(name.to_ascii_lowercase()) { return Err("Project paths differ only by case.".into()); }
                    let content = read_checked(&entry.path(), FILE_LIMIT)?;
                    if private_text(&content) { return Err("A project source file appears to contain private credentials.".into()); }
                    *total += content.len();
                    if *total > PROJECT_LIMIT || files.len() >= MAX_FILES {
                        return Err("This local project exceeds the supported source limit.".into());
                    }
                    files.insert(name, content);
                }
            }
            Ok(())
        }
        scan(&self.folder, "", &mut files, &mut total, &mut seen)?;
        Ok(files)
    }

    pub fn revision(files: &Files) -> u64 {
        let raw = serde_json::to_vec(files).expect("string map serializes");
        Sha256::digest(raw)[..6].iter().fold(0, |n, byte| (n << 8) | *byte as u64)
    }

    pub fn replace_file(&self, name: &str, before: Option<&str>, after: Option<&str>) -> Result<(), String> {
        if !source_path(name, false) || after.is_some_and(|value| value.len() > 32_768 || private_text(value)) {
            return Err("Choose an allowed UTF-8 source file without private credentials.".into());
        }
        let mut checked = self.folder.clone();
        for part in name.split('/').take(name.split('/').count() - 1) {
            normal(&checked, true)?;
            checked.push(part);
            if fs::symlink_metadata(&checked).is_err() && after.is_some() { private_dir(&checked)?; }
            normal(&checked, true)?;
        }
        normal(&checked, true)?;
        let path = self.folder.join(name);
        let existing = if fs::symlink_metadata(&path).is_ok() { Some(read_checked(&path, FILE_LIMIT)?) } else { None };
        if existing.as_deref() != before { return Err("The file changed outside Classroom. Read it again.".into()); }
        if let Some(value) = after { atomic(&path, value) } else {
            if existing.is_some() { fs::remove_file(path).map_err(|_| "Could not remove the selected file.")?; }
            Ok(())
        }
    }

    pub fn save(&self, version: Option<u64>, hashes: &BTreeMap<String, String>) -> Result<(), String> {
        atomic(&self.metadata, &json!({
            "format": 2, "project": self.project, "owner": self.owner, "version": version, "files": hashes,
        }).to_string())
    }

    pub fn changes(&self, files: &Files) -> Result<(BTreeMap<String, Option<String>>, BTreeMap<String, String>), String> {
        let hashes: BTreeMap<_, _> = files.iter().map(|(name, content)| (name.clone(), hex(Sha256::digest(content)))).collect();
        let names: BTreeSet<_> = self.baseline.keys().chain(hashes.keys()).collect();
        let mut edits = BTreeMap::new();
        for name in names {
            if hashes.get(name) != self.baseline.get(name) {
                if !source_path(name, true) { return Err("The VPS cannot stage one of the local source types. No files were uploaded.".into()); }
                edits.insert(name.clone(), files.get(name).cloned());
            }
        }
        Ok((edits, hashes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opened_checkout_cannot_be_borrowed_and_blocks_traversal() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().canonicalize().unwrap();
        let checkout = Checkout::bound(&folder, "student", "first", "test-project").unwrap();
        assert!(Checkout::bound(&folder, "student", "different", "test-project").is_err());
        assert!(Checkout::bound(&folder, "staff", "first", "test-project").is_err());
        assert!(checkout.replace_file("../out.txt", None, Some("escape")).is_err());
        assert!(checkout.replace_file("CON/main.js", None, Some("escape")).is_err());
        checkout.replace_file("app/main.js", None, Some("export const value = 5;")).unwrap();
        let files = checkout.snapshot().unwrap();
        assert!(checkout.replace_file("app/main.js", None, Some("wrong revision")).is_err());
        assert_eq!(checkout.changes(&files).unwrap().0.len(), 1);
    }
}
