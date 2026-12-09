//! A user's chosen installed apps, isolated from the public Store and other seats.
use crate::{identity::{self, NativeDevice}, library::{self, Listing}};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap, fs::{self, File, OpenOptions}, io::{Read, Write},
    path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
};

const MAX_BYTES: u64 = 262_144;
const MAX_ITEMS: usize = 128;
type Applications = BTreeMap<String, Installed>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    publisher: String,
    path: PathBuf,
}

pub struct LibraryState {
    owner: String,
    ended: Arc<AtomicBool>,
    location: Option<PathBuf>,
    items: Mutex<Applications>,
}

fn owner(device: &NativeDevice) -> String {
    format!("{:x}", Sha256::digest(format!("classroom-library-v1\0{}\0{}",
        device.role().name(), device.seat())))
}

impl LibraryState {
    pub fn open(device: &NativeDevice) -> Result<Self, String> {
        if !device.active() { return Err("Sign in again.".into()); }
        let location = if device.remembered() {
            Some(identity::storage_root()?.join("personal-libraries"))
        } else {
            None
        };
        Self::open_at(device, location)
    }

    fn open_at(device: &NativeDevice, directory: Option<PathBuf>) -> Result<Self, String> {
        let owner = owner(device);
        let location = directory.map(|dir| -> Result<_, String> {
            identity::private_dir(&dir)?;
            Ok(dir.join(format!("{owner}.json")))
        }).transpose()?;
        let items = location.as_deref().map(read).transpose()?.unwrap_or_default();
        Ok(Self { owner, ended: device.session_end_marker(), location, items: Mutex::new(items) })
    }

    pub fn path(&self, app: &Listing) -> Option<PathBuf> {
        if self.ended.load(Ordering::Acquire) { return None; }
        let items = self.items.lock().ok()?;
        let item = items.get(&app.id)?;
        if item.publisher != app.publisher_url { return None; }
        library::safe_executable(app, &item.path).ok()
    }

    pub fn contains(&self, app: &Listing) -> bool {
        self.path(app).is_some()
    }

    pub fn items(&self, current_store: &[Listing]) -> Vec<Listing> {
        current_store.iter().filter(|app| self.contains(app)).cloned().collect()
    }

    pub fn remember_detected(&self, device: &NativeDevice, app: &Listing, path: &Path) -> Result<(), String> {
        if !device.active() || self.ended.load(Ordering::Acquire) ||
            !Arc::ptr_eq(&self.ended, &device.session_end_marker()) || self.owner != owner(device) {
            return Err("The Classroom account changed. Try again from the current account.".into());
        }
        let path = library::safe_executable(app, path)?;
        self.store(app, path)
    }

    fn store(&self, app: &Listing, path: PathBuf) -> Result<(), String> {
        let mut items = self.items.lock().map_err(|_| "Could not update your Library.")?;
        if self.ended.load(Ordering::Acquire) { return Err("Sign in again.".into()); }
        let mut updated = items.clone();
        // Lock only this seat's file and merge any changes made in another launcher instance.
        let _lock = if let Some(path) = &self.location {
            let lock = identity::exclusive_file(&path.with_extension("lock"))?;
            updated = read(path)?;
            Some(lock)
        } else {
            None
        };
        updated.insert(app.id.clone(), Installed { publisher: app.publisher_url.clone(), path });
        if updated.len() > MAX_ITEMS { return Err("Your Library has reached its local capacity.".into()); }
        if self.ended.load(Ordering::Acquire) { return Err("Sign in again.".into()); }
        if let Some(path) = &self.location { write_atomic(path, &updated)?; }
        *items = updated;
        Ok(())
    }
}

fn read(path: &Path) -> Result<Applications, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Applications::new()),
        Err(_) => return Err("Could not check your Library.".into()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_BYTES {
        return Err("Your Library file is invalid.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err("Your Library file was redirected.".into()); }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 { return Err("Your Library file must be private.".into()); }
    }
    let mut bytes = Vec::new();
    File::open(path).map_err(|_| "Could not open your Library.")?.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes).map_err(|_| "Could not read your Library.")?;
    if bytes.len() as u64 > MAX_BYTES { return Err("Your Library file is too large.".into()); }
    let items: Applications = serde_json::from_slice(&bytes).map_err(|_| "Your Library file is invalid.")?;
    if items.len() > MAX_ITEMS { return Err("Your Library has reached its local capacity.".into()); }
    Ok(items)
}

fn write_atomic(path: &Path, items: &Applications) -> Result<(), String> {
    let bytes = serde_json::to_vec(items).map_err(|_| "Could not save your Library.")?;
    if bytes.len() as u64 > MAX_BYTES { return Err("Your Library file is too large.".into()); }
    let temp = path.with_extension(format!("{}.part", identity::random()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temp).map_err(|_| "Could not prepare your Library.")?;
        file.write_all(&bytes).and_then(|()| file.sync_all()).map_err(|_| "Could not save your Library.")?;
        drop(file);
        fs::rename(&temp, path).map_err(|_| "Could not replace your Library.")?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(temp); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{self, Role};
    use tempfile::tempdir;

    fn app() -> Listing {
        Listing { id: "custom-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(), title: "Fixture editor".into(),
            description: String::new(), publisher_url: "https://example.org/app".into(), windows_version: None, macos_version: None }
    }

    #[test]
    fn persists_distinct_seats_and_roles_without_importing_other_accounts() {
        let dir = tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let staff = identity::fixture_seat(Role::Staff, "same-seat", true);
        let student = identity::fixture_seat(Role::Student, "same-seat", true);
        let other_student = identity::fixture_seat(Role::Student, "other-seat", true);
        let at = |device| LibraryState::open_at(device, Some(folder.join("library"))).unwrap();
        let staff_library = at(&staff);
        let student_library = at(&student);
        let app = app();
        let path = folder.join("Fixture.app");
        staff_library.store(&app, path.clone()).unwrap();
        assert_eq!(at(&staff).items.lock().unwrap()[&app.id].path, path);
        assert!(student_library.items.lock().unwrap().is_empty());
        assert!(at(&other_student).items.lock().unwrap().is_empty());
        assert!(staff_library.remember_detected(&student, &app, &path).is_err());
        let reopened = identity::fixture_seat(Role::Staff, "same-seat", true);
        assert!(staff_library.remember_detected(&reopened, &app, &path).is_err());
        assert_eq!(at(&reopened).items.lock().unwrap()[&app.id].path, path);
        identity::sign_out(&staff).unwrap();
        assert!(staff_library.store(&app, path).is_err());
        assert!(staff_library.items(&[app]).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn locally_adopted_path_is_revalidated_and_removed_titles_hide() {
        let dir = tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let path = folder.join("Fixture.app");
        fs::create_dir_all(path.join("Contents")).unwrap();
        fs::write(path.join("Contents/Info.plist"), "fixture metadata").unwrap();
        let device = identity::fixture_seat(Role::Student, "fixture-title", false);
        let library = LibraryState::open(&device).unwrap();
        let app = app();
        assert!(!library.contains(&app));
        library.remember_detected(&device, &app, &path).unwrap();
        assert_eq!(library.path(&app), Some(path.clone()));
        assert_eq!(library.items(&[app.clone()]), vec![app.clone()]);
        assert!(library.items(&[]).is_empty());
        let mut reassigned_publisher = app.clone();
        reassigned_publisher.publisher_url = "https://example.org/another".into();
        assert!(!library.contains(&reassigned_publisher));
        fs::remove_dir_all(path).unwrap();
        assert!(!library.contains(&app));
    }
}
