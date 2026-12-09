use crate::{
    coding::{self, Project},
    identity::{self, AccountProfile, NativeDevice},
    library::{self, AppStatus, InstallResult, Listing},
    personal_library::LibraryState,
};
use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::{c_void, OsString},
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread,
};

type Handle = *mut c_void;
type ResultText = Result<(), String>;
type Session = Arc<NativeDevice>;

const WM_CREATE: u32 = 1;
const WM_DESTROY: u32 = 2;
const WM_PAINT: u32 = 0x0f;
const WM_CLOSE: u32 = 0x10;
const WM_COMMAND: u32 = 0x111;
const WM_TIMER: u32 = 0x113;
const WM_MOUSEWHEEL: u32 = 0x020a;
const WM_SETFONT: u32 = 0x30;
const WS_CHILD: u32 = 0x40000000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_TABSTOP: u32 = 0x10000;
const ID_SIGN_IN: u16 = 10;
const ID_SIGN_OUT: u16 = 11;
const ID_REMEMBER: u16 = 12;
const ID_FOLDER: u16 = 13;
const ID_REFRESH: u16 = 14;
const ID_PREV: u16 = 15;
const ID_NEXT: u16 = 16;
const ID_COMBO: u16 = 17;
const ID_STAGE: u16 = 18;
const ID_SHARED: u16 = 19;
const ID_CHANGELOG: u16 = 20;
const ID_MODEL: u16 = 21;
const ID_WORKSPACE: u16 = 22;
const ID_STORE: u16 = 23;
const ID_LIBRARY: u16 = 26;
const ID_SEARCH: u16 = 24;
const ID_CODING: u16 = 25;
const FIRST_DETAILS: u16 = 130;
const FIRST_UPDATE: u16 = 140;
const FIRST_OPEN: u16 = 100;
const FIRST_GET: u16 = 120;

#[repr(C)]
struct WindowClass {
    size: u32,
    style: u32,
    procedure: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    class: *const u16,
    small_icon: Handle,
}
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct Msg {
    hwnd: Handle,
    message: u32,
    w: usize,
    l: isize,
    time: u32,
    pt: Point,
    private: u32,
}
#[repr(C)]
struct Paint {
    dc: Handle,
    erase: i32,
    clip: Rect,
    restore: i32,
    update: i32,
    reserved: [u8; 32],
}
#[repr(C)]
struct Browse {
    hwnd: Handle,
    root: Handle,
    display: *mut u16,
    title: *const u16,
    flags: u32,
    callback: Handle,
    extra: isize,
    image: i32,
}
#[repr(C)]
struct FileName {
    size: u32,
    owner: Handle,
    instance: Handle,
    filter: *const u16,
    custom: Handle,
    custom_size: u32,
    index: u32,
    file: *mut u16,
    file_size: u32,
    file_title: Handle,
    file_title_size: u32,
    initial: *const u16,
    title: *const u16,
    flags: u32,
    offset: u16,
    extension: u16,
    default_ext: *const u16,
    custom_data: isize,
    hook: Handle,
    template: *const u16,
    reserved: Handle,
    reserved_flags: u32,
    extra: u32,
}

#[link(name = "User32")]
extern "system" {
    fn RegisterClassExW(info: *const WindowClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        params: Handle,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
    fn IsDialogMessageW(hwnd: Handle, msg: *mut Msg) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn ShowWindow(hwnd: Handle, mode: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn PostQuitMessage(code: i32);
    fn GetDlgItem(hwnd: Handle, id: i32) -> Handle;
    fn GetWindowLongW(hwnd: Handle, index: i32) -> i32;
    fn IsWindowEnabled(hwnd: Handle) -> i32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, max: i32) -> i32;
    fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    fn EnableWindow(hwnd: Handle, enable: i32) -> i32;
    fn SetFocus(hwnd: Handle) -> Handle;
    fn SendMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn MessageBoxW(hwnd: Handle, text: *const u16, title: *const u16, style: u32) -> i32;
    fn SetTimer(hwnd: Handle, id: usize, millis: u32, cb: Handle) -> usize;
    fn KillTimer(hwnd: Handle, id: usize) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(hwnd: Handle, paint: *mut Paint) -> Handle;
    fn EndPaint(hwnd: Handle, paint: *const Paint) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
}
#[link(name = "Gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn GetStockObject(index: i32) -> Handle;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn StretchDIBits(dc: Handle, x: i32, y: i32, width: i32, height: i32,
        source_x: i32, source_y: i32, source_width: i32, source_height: i32,
        pixels: *const u8, bitmap_info: *const u32, use_color: u32, raster_code: u32) -> i32;
}
#[link(name = "Kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "Shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: Handle,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> Handle;
    fn SHBrowseForFolderW(info: *mut Browse) -> Handle;
    fn SHGetPathFromIDListW(pidl: Handle, path: *mut u16) -> i32;
}
#[link(name = "Ole32")]
extern "system" {
    fn CoInitializeEx(reserved: Handle, mode: u32) -> i32;
    fn CoTaskMemFree(ptr: Handle);
    fn CoUninitialize();
}
#[link(name = "Comdlg32")]
extern "system" {
    fn GetOpenFileNameW(info: *mut FileName) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn ctrl(hwnd: Handle, id: u16) -> Handle {
    unsafe { GetDlgItem(hwnd, id as i32) }
}
fn label(hwnd: Handle, id: u16, text: &str) {
    unsafe {
        SetWindowTextW(ctrl(hwnd, id), wide(text).as_ptr());
    }
}
fn enable(hwnd: Handle, id: u16, on: bool) {
    unsafe {
        EnableWindow(ctrl(hwnd, id), on as i32);
    }
}
fn show(hwnd: Handle, id: u16, on: bool) {
    unsafe {
        ShowWindow(ctrl(hwnd, id), if on { 5 } else { 0 });
    }
}
fn ask(hwnd: Handle, title: &str, text: &str, style: u32) -> i32 {
    unsafe { MessageBoxW(hwnd, wide(text).as_ptr(), wide(title).as_ptr(), style) }
}
fn browser(url: &str) -> ResultText {
    if !url.starts_with("https://") || url.contains('\0') {
        return Err("The browser link is invalid.".into());
    }
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            1,
        )
    };
    if result as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not open your default browser.".into())
    }
}
fn read_path(buffer: &[u16]) -> PathBuf {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    OsString::from_wide(&buffer[..end]).into()
}

fn pick_folder(hwnd: Handle) -> Option<PathBuf> {
    let title = wide("Choose or create a local coding folder");
    let mut text = [0u16; 260];
    let mut info = Browse {
        hwnd,
        root: null_mut(),
        display: text.as_mut_ptr(),
        title: title.as_ptr(),
        flags: 0x41,
        callback: null_mut(),
        extra: 0,
        image: 0,
    };
    let pidl = unsafe { SHBrowseForFolderW(&mut info) };
    if pidl.is_null() {
        return None;
    }
    let mut path = [0u16; 260];
    let ok = unsafe {
        let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr());
        CoTaskMemFree(pidl);
        ok != 0
    };
    ok.then(|| read_path(&path))
}
fn pick_application(hwnd: Handle) -> Option<PathBuf> {
    let mut input = vec![0u16; 32_768];
    let title = wide("Choose the installed application");
    let filter = wide("Windows executables\0*.exe\0");
    let mut info: FileName = unsafe { zeroed() };
    info.size = size_of::<FileName>() as u32;
    info.owner = hwnd;
    info.title = title.as_ptr();
    info.filter = filter.as_ptr();
    info.file = input.as_mut_ptr();
    info.file_size = input.len() as u32;
    info.flags = 0x00081800; // Existing local file, preserve the app's working directory.
    (unsafe { GetOpenFileNameW(&mut info) } != 0).then(|| read_path(&input))
}

type Catalogue = (Vec<(Listing, AppStatus)>, HashSet<String>, Vec<Project>, Option<AccountProfile>);

enum Event {
    Catalogue(Option<Session>, Result<Catalogue, String>),
    SignedIn(Result<Option<(NativeDevice, LibraryState, Vec<Project>)>, String>),
    SignedOut(ResultText),
    AppReady(Session, Result<(Listing, AppStatus, Vec<Project>, AppAction), String>),
    ModelOptions(String, Result<Vec<String>, String>),
    SetupPhase(Session, &'static str),
    SetupDone(Session, Listing, Result<InstallResult<AppStatus>, String>),
    StagePlan(Result<(String, PathBuf, coding::StagePlan), String>),
    Staged(Result<u64, String>),
    EditorStarted,
    Finished(ResultText, bool),
}
#[derive(Clone, Copy)]
enum AppAction { Open, Add, Install, Update, Details, Coding }

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryTab { Store, Library }

struct Window {
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    shared_only: bool,
    smoke: bool,
    entries: Vec<(Listing, AppStatus)>,
    search: String,
    selected_app: Option<String>,
    approved: bool,
    verified: bool,
    busy: bool,
    editor_open: bool,
    page: usize,
    projects: Vec<Project>,
    model_project: Option<String>,
    hosted_models: Vec<String>,
    folder: Option<(String, PathBuf)>,
    device: Option<Session>,
    profile: Option<AccountProfile>,
    library: Option<Arc<LibraryState>>,
    members: HashSet<String>,
    tab: LibraryTab,
    installing: Option<String>,
}
thread_local! { static GUI: RefCell<Option<Window>> = const { RefCell::new(None) }; }

impl Window {
    fn new(shared_only: bool, smoke: bool) -> Self {
        let (sender, receiver) = channel();
        Self {
            sender,
            receiver,
            shared_only,
            smoke,
            entries: if smoke { library::preview_entries() } else { library::placeholders() }.into_iter()
                .map(|app| (app, AppStatus::default())).collect(),
            search: String::new(),
            selected_app: None,
            approved: false,
            verified: false,
            busy: false,
            editor_open: false,
            page: 0,
            projects: Vec::new(),
            model_project: None,
            hosted_models: Vec::new(),
            folder: None,
            device: None,
            profile: None,
            library: None,
            members: HashSet::new(),
            tab: LibraryTab::Store,
            installing: None,
        }
    }
    fn is_member(&self, app: &Listing) -> bool {
        self.members.contains(&app.id)
    }
    fn visible_entries(&self) -> impl Iterator<Item = &(Listing, AppStatus)> {
        self.entries.iter().filter(|(app, state)| library::matches_search(app, &self.search)
            && match self.tab {
                LibraryTab::Store => true,
                LibraryTab::Library => self.is_member(app) && state.path.is_some(),
            })
    }
    fn choose_tab(&mut self, hwnd: Handle, tab: LibraryTab) {
        self.tab = tab;
        self.page = 0;
        self.search.clear();
        self.selected_app = None;
        label(hwnd, ID_SEARCH, "");
        self.redraw(hwnd);
    }
    fn remember_app(&mut self, app: &Listing, status: AppStatus) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("Sign in before adding an app.")?;
        let state = self.library.as_ref().ok_or("Your personal Library is unavailable.")?;
        let path = status.path.as_ref().ok_or("Choose the installed app to add it to your Library.")?;
        state.remember_detected(device, app, path)?;
        self.members.insert(app.id.clone());
        if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
            entry.1 = status;
        }
        Ok(())
    }
    fn current_device(&self, source: Option<&Session>) -> bool {
        match (self.device.as_ref(), source) {
            (Some(current), Some(source)) => Arc::ptr_eq(current, source),
            (None, None) => true,
            _ => false,
        }
    }
    fn same_device(&self, device: &Session) -> bool {
        self.current_device(Some(device)) && device.active()
    }
    fn clear_app_access(&mut self) {
        self.approved = false;
        self.verified = false;
        self.members.clear();
        self.profile = None;
        self.page = 0;
        if self.device.is_some() { self.entries.clear(); }
    }
    fn current_app(&self, slot: usize) -> Option<(Listing, AppStatus)> {
        self.visible_entries().nth(self.page * 6 + slot).cloned()
    }
    fn status(&self, hwnd: Handle, value: &str) {
        label(hwnd, 1004, value);
    }
    fn redraw(&self, hwnd: Handle) {
        let visible = self.visible_entries().count();
        let signed = self.device.is_some();
        show(hwnd, ID_SIGN_IN, !signed);
        show(hwnd, ID_SIGN_OUT, signed);
        show(hwnd, ID_REMEMBER, !signed && !self.shared_only);
        show(hwnd, ID_SHARED, !signed && !self.shared_only);
        enable(hwnd, ID_SHARED, !self.busy);
        enable(hwnd, ID_SIGN_IN, !self.busy && !self.editor_open);
        enable(hwnd, ID_SIGN_OUT, !self.busy);
        enable(hwnd, ID_REMEMBER, !self.busy);
        enable(hwnd, ID_FOLDER, !self.busy);
        enable(hwnd, ID_REFRESH, !self.busy && self.installing.is_none());
        enable(hwnd, ID_SEARCH, !self.busy);
        enable(hwnd, ID_STORE, !self.busy && self.tab != LibraryTab::Store);
        enable(hwnd, ID_LIBRARY, !self.busy && self.tab != LibraryTab::Library);
        label(hwnd, 1009, match self.tab {
            LibraryTab::Store => "School-approved apps",
            LibraryTab::Library => "Personal Library",
        });
        let empty_message = match (self.tab, self.device.is_some(), self.search.is_empty()) {
            (_, _, false) => "No apps match your search.",
            (LibraryTab::Library, false, _) => "Sign in to see your personal Library.",
            (LibraryTab::Library, true, _) => "Your Library is empty. Install or add an app from the TTA Store.",
            _ => "No apps are available from the school for this account.",
        };
        label(hwnd, 1010, empty_message);
        show(hwnd, 1010, visible == 0);
        enable(
            hwnd,
            ID_MODEL,
            !self.busy && !self.hosted_models.is_empty() && self.verified,
        );
        enable(hwnd, ID_WORKSPACE, !self.busy && self.verified);
        enable(hwnd, ID_CODING, !self.busy && !self.editor_open && self.verified && self.approved
            && self.entries.iter().any(|(app, _)| app.id == "opencode"));
        let selected = self.selected_project(hwnd);
        let write_grant = selected.as_ref().is_some_and(|project| project.permissions.contains("write")
            && self.folder_for(&project.id).is_some());
        enable(
            hwnd,
            ID_STAGE,
            self.verified && write_grant && !self.busy,
        );
        enable(hwnd, ID_PREV, !self.busy && self.page > 0);
        enable(
            hwnd,
            ID_NEXT,
            !self.busy && (self.page + 1) * 6 < visible,
        );
        label(
            hwnd,
            1006,
            &if visible == 0 { "No apps match".to_owned() } else {
                format!("Page {} of {} · {visible} apps", self.page + 1, visible.div_ceil(6))
            },
        );
        for slot in 0..6u16 {
            let app = self.current_app(slot as usize);
            let on = app.is_some();
            for id in [
                FIRST_OPEN + slot,
                FIRST_DETAILS + slot,
                200 + slot,
                210 + slot,
                220 + slot,
            ] {
                show(hwnd, id, on);
            }
            let usable = on && self.approved && self.verified && !self.busy;
            show(hwnd, FIRST_GET + slot, app.as_ref().is_some_and(|(entry, status)|
                self.tab != LibraryTab::Library && status.path.is_none() && !self.is_member(entry)));
            show(hwnd, FIRST_UPDATE + slot, app.as_ref().is_some_and(|(_, status)| status.update_available));
            enable(hwnd, FIRST_OPEN + slot, usable);
            enable(hwnd, FIRST_GET + slot, usable && self.installing.is_none());
            enable(hwnd, FIRST_UPDATE + slot, usable);
            enable(hwnd, FIRST_DETAILS + slot, on && !self.busy);
            if let Some((app, status)) = app {
                let category = match app.id.as_str() {
                    "opencode" => "CODING",
                    "vscode" => "EDITOR",
                    "blender" => "3D DESIGN",
                    "arduino" => "ROBOTICS",
                    "processing" => "CREATIVE CODING",
                    "godot" => "GAME DESIGN",
                    _ => "CLASSROOM APP",
                };
                label(hwnd, 220 + slot, category);
                label(hwnd, 200 + slot, &app.title);
                let detail = match status.installed_version {
                    Some(version) => format!("Installed · {version}"),
                    None if status.path.is_some() => "Installed · Version unknown".to_owned(),
                    None => app.description.clone(),
                };
                label(hwnd, 210 + slot, &detail);
                let member = self.is_member(&app);
                let action = if member { "Open" } else if status.path.is_some() { "Add to Library" } else { "Locate app…" };
                let install = if self.installing.as_deref() == Some(&app.id) { "Installing…" } else { "Install" };
                label(hwnd, FIRST_OPEN + slot, action);
                label(hwnd, FIRST_GET + slot, install);
            }
        }
        let account = if self.verified {
            self.device
                .as_ref()
                .map(|device| {
                    let role = match device.role() {
                        identity::Role::Staff => "Staff",
                        identity::Role::Student => "Student",
                    };
                    let mode = if device.remembered() { "Private PC" } else { "Shared session" };
                    let mut account = self.profile.as_ref().and_then(|value| value.display_name.clone())
                        .map_or_else(|| role.to_owned(), |name| format!("{name} · {role}"));
                    if let Some(student_id) = self.profile.as_ref().and_then(|value| value.student_id.as_ref()) {
                        account.push_str(&format!(" · {student_id}"));
                    }
                    format!("{account} · {mode}")
                })
        } else {
            None
        };
        label(
            hwnd,
            1000,
            account.as_deref().unwrap_or(if self.device.is_some() {
                "Approval could not be verified"
            } else if self.shared_only {
                "Shared PC · Signed out"
            } else {
                "Signed out"
            }),
        );
        unsafe {
            InvalidateRect(hwnd, null(), 1);
        }
    }
    fn project_options(&mut self, hwnd: Handle, projects: Vec<Project>) {
        let selected = self.selected_project(hwnd).map(|project| project.id);
        self.projects = projects;
        let combo = ctrl(hwnd, ID_COMBO);
        unsafe {
            SendMessageW(combo, 0x014b, 0, 0);
        } // CB_RESETCONTENT
        for project in &self.projects {
            unsafe {
                SendMessageW(combo, 0x0143, 0, wide(&project.id).as_ptr() as isize);
            }
        }
        let prior =
            selected.and_then(|id| self.projects.iter().position(|project| project.id == id));
        if let Some(index) = prior.or_else(|| (self.projects.len() == 1).then_some(0)) {
            unsafe {
                SendMessageW(combo, 0x014e, index, 0);
            }
        }
        self.show_folder(hwnd);
    }
    fn selected_project(&self, hwnd: Handle) -> Option<Project> {
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_COMBO), 0x0147, 0, 0) };
        usize::try_from(index)
            .ok()
            .and_then(|index| self.projects.get(index))
            .cloned()
    }
    fn folder_for(&self, id: &str) -> Option<PathBuf> {
        self.folder.as_ref().filter(|(project, _)| project == id).map(|(_, folder)| folder.clone())
    }
    fn show_folder(&self, hwnd: Handle) {
        let folder = self.selected_project(hwnd).and_then(|project| self.folder_for(&project.id));
        label(hwnd, 1003, &folder.map_or_else(
            || "No local coding folder selected".into(),
            |path| path.display().to_string(),
        ));
    }
    fn set_models(&mut self, hwnd: Handle, aliases: Vec<String>) {
        self.hosted_models = aliases;
        let combo = ctrl(hwnd, ID_MODEL);
        unsafe {
            SendMessageW(combo, 0x014b, 0, 0);
            SendMessageW(
                combo,
                0x0143,
                0,
                wide("Private local Qwen").as_ptr() as isize,
            );
            for alias in &self.hosted_models {
                SendMessageW(combo, 0x0143, 0, wide(alias).as_ptr() as isize);
            }
            SendMessageW(combo, 0x014e, 0, 0);
        }
    }
    fn load_models(&mut self, hwnd: Handle) {
        let Some(project) = self.selected_project(hwnd) else {
            self.set_models(hwnd, vec![]);
            return;
        };
        let Some(device) = self.device.clone().filter(|_| self.verified) else {
            return;
        };
        self.model_project = Some(project.id.clone());
        self.set_models(hwnd, vec![]);
        self.busy = true;
        self.status(
            hwnd,
            "Checking the approved coding models for this workspace…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::hosted_models(&device, &project.id);
            let _ = tx.send(Event::ModelOptions(project.id, result));
        });
    }
    fn open_workspace(&mut self, hwnd: Handle) {
        let Some(device) = self
            .device
            .as_ref()
            .filter(|_| self.verified)
        else {
            return;
        };
        let url = match device.role() {
            identity::Role::Staff => "https://pilot.thetechacademy.net/ct183/workspace",
            identity::Role::Student => "https://pilot.thetechacademy.net/ct183/student/workspace",
        };
        if let Err(error) = browser(url) {
            self.status(hwnd, &error);
        }
    }
    fn load_catalogue(&mut self, hwnd: Handle) {
        self.busy = true;
        self.status(hwnd, "Checking the school’s approved catalogue…");
        self.redraw(hwnd);
        let (tx, device) = (self.sender.clone(), self.device.clone());
        let member_state = self.library.clone();
        thread::spawn(move || {
            let result = (|| {
                let signed = device.is_some();
                let (store, projects) = match device.as_ref() {
                    Some(device) => (library::store_entries(device)?, account_projects(device)?),
                    None => (library::entries()?, vec![]),
                };
                let mut members = HashSet::new();
                let entries = store.into_iter().map(|app| {
                    let prior = member_state.as_ref().and_then(|state| state.path(&app));
                    let status = match prior {
                        Some(path) => {
                            members.insert(app.id.clone());
                            library::status_for_path(&app, Some(path))
                        }
                        None if signed => library::app_status(&app),
                        None => AppStatus::default(),
                    };
                    (app, status)
                }).collect();
                let profile = device.as_ref().and_then(|device| device.profile().ok());
                Ok((entries, members, projects, profile))
            })();
            let _ = tx.send(Event::Catalogue(device, result));
        });
    }
    fn sign_in(&mut self, hwnd: Handle, restore: bool) {
        if self.busy || self.editor_open || self.device.is_some() {
            return;
        }
        let remember =
            !self.shared_only && unsafe { SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf0, 0, 0) } == 1;
        self.busy = true;
        self.status(
            hwnd,
            if restore {
                "Checking for a saved private approval…"
            } else {
                "Complete school Google sign-in in your browser."
            },
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = (|| {
                let identity = if restore {
                    identity::restore()?
                } else {
                    Some(identity::sign_in(remember, browser)?)
                };
                let Some(identity) = identity else {
                    return Ok(None);
                };
                match coding::projects(&identity) {
                    Ok(projects) => {
                        let library = LibraryState::open(&identity)?;
                        Ok(Some((identity, library, projects)))
                    }
                    Err(error) => {
                        if !identity.remembered() {
                            let _ = identity::sign_out(&identity);
                        }
                        Err(error)
                    }
                }
            })();
            let _ = tx.send(Event::SignedIn(result));
        });
    }
    fn sign_out(&mut self, hwnd: Handle) {
        let Some(device) = self.device.clone() else {
            return;
        };
        if ask(
            hwnd,
            "Sign out",
            "End this Classroom session on this PC? Google browser sign-in is separate.",
            0x124,
        ) != 6
        {
            return;
        }
        self.busy = true;
        self.status(hwnd, "Revoking the Classroom session…");
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = identity::sign_out(&device);
            let _ = tx.send(Event::SignedOut(result));
        });
    }
    fn start_action(&mut self, hwnd: Handle, app: Listing, action: AppAction) {
        let Some(device) = self
            .device
            .clone()
            .filter(|_| self.verified && self.approved)
        else {
            return;
        };
        self.selected_app = Some(app.id.clone());
        self.busy = true;
        self.status(
            hwnd,
            "Confirming the enrolled account and current app catalogue…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        let prior = self.library.as_ref().and_then(|state| state.path(&app))
            .or_else(|| self.entries.iter().find(|(entry, _)| entry.id == app.id)
                .and_then(|(_, status)| status.path.clone()));
        thread::spawn(move || {
            let result = (|| {
                let projects = account_projects(&device)?;
                let app = library::refresh_store_listing(&device, &app)?;
                let status = if let Some(path) = prior.and_then(|prior| library::safe_executable(&app, &prior).ok()) {
                    library::status_for_path(&app, Some(path))
                } else { library::app_status(&app) };
                Ok((app, status, projects, action))
            })();
            let _ = tx.send(Event::AppReady(device, result));
        });
    }
    fn setup(&mut self, hwnd: Handle, app: Listing) {
        if self.installing.is_some() { return; }
        let Some(device) = self.device.clone() else { return; };
        self.installing = Some(app.id.clone());
        self.status(hwnd, &format!("Preparing to install {}…", app.title));
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = (|| {
                let verified = library::refresh_store_listing(&device, &app)?;
                library::install_windows_app(&verified, |phase| {
                    let _ = tx.send(Event::SetupPhase(device.clone(), phase));
                }, || device.active())
            })();
            let _ = tx.send(Event::SetupDone(device, app, result));
        });
    }
    fn add_app(&mut self, hwnd: Handle, app: &Listing, found: Option<PathBuf>) {
        let Some(path) = found.or_else(|| pick_application(hwnd)) else { return; };
        let result = (|| {
            let path = library::safe_executable(app, &path)?;
            if ask(hwnd, &format!("Add {} to Library", app.title),
                &format!("Add this installed application?

{}", path.display()), 0x124) != 6 {
                return Ok(false);
            }
            self.remember_app(app, library::status_for_path(app, Some(path)))?;
            Ok::<_, String>(true)
        })();
        match result {
            Ok(true) => {
                self.choose_tab(hwnd, LibraryTab::Library);
                self.status(hwnd, &format!("{} added to your Library.", app.title));
            }
            Ok(false) => {}
            Err(error) => self.status(hwnd, &error),
        }
    }
    fn show_details(hwnd: Handle, app: &Listing, status: &AppStatus) {
        let installed = status.installed_version.as_deref().unwrap_or(if status.path.is_some() { "Unknown version" } else { "Not detected" });
        let published = status.latest_version.as_deref().unwrap_or("Unknown");
        ask(hwnd, &app.title, &format!("{}

Installed: {installed}
Published: {published}

Publisher
{}", app.description, app.publisher_url), 0x40);
    }
    fn open(&mut self, hwnd: Handle, app: Listing, path: Option<PathBuf>, coding: bool) {
        if coding && self.editor_open {
            self.status(hwnd, "Return to the current OpenCode window, or close it to open another.");
            return;
        }
        let discovered = path.is_some();
        if path.is_none() {
            match ask(hwnd,&app.title,
                "No installed app was found. Yes: choose an executable on this PC. No: see installation options.",
                0x123) {
                6 => {}
                7 => { self.setup(hwnd,app); return; }
                _ => return,
            }
        }
        let Some(path) = path.or_else(|| pick_application(hwnd)) else {
            return;
        };
        let path = match library::safe_executable(&app, &path) {
            Ok(path) => path,
            Err(error) => {
                self.status(hwnd, &error);
                return;
            }
        };
        let approved = app.id == "opencode" || discovered && library::verified_direct_open(&app, &path);
        if !approved && ask(
            hwnd,
            &format!("Open {}", app.title),
            &format!("Open this local application?\n\n{}", path.display()),
            0x124,
        ) != 6
        {
            return;
        }
        if !coding {
            match library::open_program(&app, &path) {
                Ok(()) => {
                    if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
                        entry.1 = library::status_for_path(&app, Some(path));
                    }
                    self.status(hwnd, &format!("Opened {}.", app.title));
                }
                Err(error) => self.status(hwnd, &error),
            }
            return;
        }
        if let Err(error) = library::check_coding_editor(&path) {
            self.status(hwnd, &error);
            return;
        }
        let Some(project) = self.selected_project(hwnd) else {
            self.status(
                hwnd,
                "Choose an approved workspace before opening OpenCode.",
            );
            return;
        };
        let Some(device) = self.device.clone() else {
            return;
        };
        let remembered = coding::remembered_folder(&device, &project.id).ok().flatten();
        let Some(folder) = self.folder_for(&project.id).or(remembered) else {
            self.status(
                hwnd,
                "Choose a local coding folder first. Nothing was sent to staging.",
            );
            return;
        };
        label(hwnd, 1003, &folder.display().to_string());
        self.folder = Some((project.id.clone(), folder.clone()));
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x0147, 0, 0) };
        let mut model = None;
        if index > 0 && self.model_project.as_deref() == Some(project.id.as_str()) {
            let Some(alias) = self.hosted_models.get(index as usize - 1) else {
                return;
            };
            let prompt=format!("Allow {alias} to process this project’s prompts and selected tool outputs in a separate hosted session?");
            if ask(hwnd, "Confirm hosted AI", &prompt, 0x124) != 6 {
                return;
            }
            model = Some(alias.clone());
        }
        // A hosted selection and its consent apply only to this launch.
        unsafe {
            SendMessageW(ctrl(hwnd, ID_MODEL), 0x014e, 0, 0);
        }
        self.busy = true;
        self.status(
            hwnd,
            "Starting OpenCode in your selected folder…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let mut started = false;
            let result = coding::launch_project(&device, project, folder, path, model.as_deref(), || {
                started = true;
                let _ = tx.send(Event::EditorStarted);
            });
            let _ = tx.send(Event::Finished(result, started));
        });
    }
    fn review_stage(&mut self, hwnd: Handle) {
        let (Some(device), Some(project)) = (self.device.clone(), self.selected_project(hwnd)) else { return; };
        let Some(folder) = self.folder_for(&project.id) else { return; };
        if !self.verified || !project.permissions.contains("write") {
            return;
        }
        self.busy = true;
        self.status(
            hwnd,
            "Checking which local files would go to private staging…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::plan_stage(&device, &project.id, &folder)
                .map(|plan| (project.id, folder, plan));
            let _ = tx.send(Event::StagePlan(result));
        });
    }
    fn submit_stage(&mut self, hwnd: Handle, id: String, folder: PathBuf, plan: coding::StagePlan) {
        if plan.files.is_empty() {
            self.status(hwnd, "No local files changed. Nothing was uploaded.");
            return;
        }
        let files = plan.files.join("\n");
        if files.len() > 10_000 {
            self.status(
                hwnd,
                "Too many paths to review in this window. Use a smaller staging change.",
            );
            return;
        }
        let confirmation=format!("Upload these paths from your local folder to the private staging workspace {id}?\n\n{files}");
        if ask(hwnd, "Review staging files", &confirmation, 0x124) != 6 {
            return;
        }
        let Some(device) = self.device.clone() else {
            return;
        };
        self.busy = true;
        self.status(hwnd, "Uploading the confirmed paths to private staging…");
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::stage_project(&device, &id, &folder, plan);
            let _ = tx.send(Event::Staged(result));
        });
    }
    fn progress(&mut self, hwnd: Handle) {
        while let Ok(event) = self.receiver.try_recv() {
            match &event {
                Event::Catalogue(device, _) if !self.current_device(device.as_ref()) => continue,
                Event::AppReady(device, _) if !self.current_device(Some(device)) => continue,
                _ => {}
            }
            if !matches!(&event, Event::Finished(_, true) | Event::SetupPhase(..) | Event::SetupDone(..) | Event::ModelOptions(..)) {
                self.busy = false;
            }
            match event {
                Event::Catalogue(device, Ok((entries, members, projects, profile))) if device.as_ref().is_none_or(|device| device.active()) => {
                    self.approved = true;
                    self.verified = self.device.is_some();
                    self.entries = entries;
                    self.members = members;
                    self.profile = profile;
                    self.page = self.page.min(self.visible_entries().count().max(1).div_ceil(6) - 1);
                    self.project_options(hwnd, projects);
                    self.status(
                        hwnd,
                        if self.entries.is_empty() {
                            "No apps are currently enabled by the school."
                        } else if self.device.is_some() {
                            "Choose an app or your approved coding workspace."
                        } else {
                            "Sign in to open a school-approved app."
                        },
                    );
                    if self.device.is_some() {
                        self.load_models(hwnd);
                    }
                }
                Event::Catalogue(_, result) => {
                    let error = result.err().unwrap_or_else(|| "This Classroom sign-in ended.".into());
                    self.clear_app_access();
                    self.status(hwnd, &format!("{error} App controls stay disabled until Refresh succeeds."));
                }
                Event::SignedIn(Ok(Some((device, library, projects)))) => {
                    self.verified = true;
                    self.device = Some(Arc::new(device));
                    self.library = Some(Arc::new(library));
                    self.project_options(hwnd, projects);
                    self.load_catalogue(hwnd);
                }
                Event::SignedIn(Ok(None)) => self.load_catalogue(hwnd),
                Event::SignedIn(Err(error)) => {
                    self.verified = false;
                    self.status(hwnd, &error);
                }
                Event::SignedOut(Ok(())) => {
                    self.device = None;
                    self.profile = None;
                    self.library = None;
                    self.members.clear();
                    self.tab = LibraryTab::Store;
                    self.search.clear();
                    label(hwnd, ID_SEARCH, "");
                    self.verified = false;
                    self.approved = false;
                    self.selected_app = None;
                    self.entries = library::placeholders().into_iter().map(|app| (app, AppStatus::default())).collect();
                    self.page = 0;
                    self.folder = None;
                    label(hwnd, 1003, "No local coding folder selected");
                    self.project_options(hwnd, Vec::new());
                    self.model_project = None;
                    self.set_models(hwnd, Vec::new());
                    unsafe {
                        SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf1, 0, 0);
                    }
                    unsafe { SetFocus(ctrl(hwnd, ID_SIGN_IN)); }
                    self.status(hwnd, if self.editor_open {
                        "Signed out. Close OpenCode before switching accounts."
                    } else {
                        "Signed out of Classroom. Sign out of Google separately on a shared PC."
                    });
                }
                Event::SignedOut(Err(error)) => {
                    self.clear_app_access();
                    self.library = None;
                    self.status(hwnd, &format!("{error} Local access is closed. Retry Sign out."));
                }
                Event::AppReady(device, Ok((app, status, projects, action))) if device.active() => {
                    self.project_options(hwnd, projects);
                    if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
                        entry.1 = status.clone();
                    }
                    if status.path.is_none() { self.members.remove(&app.id); }
                    match action {
                        AppAction::Install if status.path.is_none() => self.setup(hwnd, app),
                        AppAction::Add | AppAction::Install => self.add_app(hwnd, &app, status.path),
                        AppAction::Open if status.path.is_some() => self.open(hwnd, app, status.path, false),
                        AppAction::Open => self.add_app(hwnd, &app, None),
                        AppAction::Coding => self.open(hwnd, app, status.path, true),
                        AppAction::Details => Self::show_details(hwnd, &app, &status),
                        AppAction::Update if status.update_available => {
                            if ask(hwnd, &format!("Update {}", app.title),
                                "Open the official publisher page to install the newer version?", 0x124) == 6 {
                                if let Err(error) = browser(library::update_publisher(&app)) { self.status(hwnd, &error); }
                            }
                        }
                        AppAction::Update => self.status(hwnd, "A newer version could not be verified. Use Open for your installed app."),
                    }
                }
                Event::ModelOptions(id, result) => {
                    if self.model_project.as_deref() == Some(id.as_str()) {
                        match result {
                            Ok(aliases)=>{
                                let info=if aliases.is_empty() {"Private local Qwen is available for this workspace."}
                                    else {"Private local Qwen is selected. Approved hosted models are optional."};
                                self.set_models(hwnd,aliases);
                                self.status(hwnd,info);
                            }
                            Err(_)=>self.status(hwnd,"Hosted choices could not be verified. You can try the private local model."),
                        }
                    }
                }
                Event::AppReady(_, result) => {
                    let error = result.err().unwrap_or_else(|| "This Classroom sign-in ended.".into());
                    self.clear_app_access();
                    self.status(hwnd, &format!("{error} Refresh the catalogue to check access again."));
                }
                Event::SetupPhase(device, phase) => {
                    if self.same_device(&device) { self.status(hwnd, phase); }
                }
                Event::SetupDone(device, app, result) => {
                    self.installing = None;
                    if self.same_device(&device) {
                        match result {
                            Ok(InstallResult::Installed(status)) => match self.remember_app(&app, status) {
                                Ok(()) => {
                                    self.choose_tab(hwnd, LibraryTab::Library);
                                    self.status(hwnd, &format!("{} installed and added to your Library.", app.title));
                                }
                                Err(error) => self.status(hwnd, &error),
                            },
                            Ok(InstallResult::Locate) => {
                                self.status(hwnd, "When setup is complete, choose Locate app to add the installed copy.");
                            }
                            Ok(InstallResult::Publisher) => {
                                if ask(hwnd, "Official publisher",
                                    "Open the publisher’s website to finish installing? Then use Locate app.", 0x124) == 6 {
                                    if let Err(error) = browser(&app.publisher_url) { self.status(hwnd, &error); }
                                }
                            }
                            Ok(InstallResult::Cancelled) => self.status(hwnd, "Installation cancelled."),
                            Ok(InstallResult::Blocked) => self.status(hwnd, "Windows stopped installation for a policy or integrity check."),
                            Err(error) => self.status(hwnd, &error),
                        }
                    }
                }
                Event::StagePlan(Ok((id, folder, plan))) => {
                    self.submit_stage(hwnd, id, folder, plan)
                }
                Event::StagePlan(Err(error)) | Event::Staged(Err(error)) => {
                    self.status(hwnd, &error)
                }
                Event::Staged(Ok(revision)) => self.status(
                    hwnd,
                    &format!("Private staging confirmed revision {revision}."),
                ),
                Event::EditorStarted => {
                    self.editor_open = true;
                    self.status(hwnd, "OpenCode is open. You can still use the Classroom library.");
                }
                Event::Finished(result, _) => {
                    self.editor_open = false;
                    if !self.busy {
                        match result {
                            Ok(()) => self.status(hwnd, "OpenCode closed. Your local project stays in its chosen folder."),
                            Err(error) => self.status(hwnd, &error),
                        }
                    }
                }
            }
            self.redraw(hwnd);
        }
    }
}

fn account_projects(session: &Session) -> Result<Vec<Project>, String> {
    coding::projects(session)
}

fn child(
    hwnd: Handle,
    class: &str,
    title: &str,
    id: u16,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    style: u32,
) {
    let child = unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            hwnd,
            id as usize as Handle,
            GetModuleHandleW(null()),
            null_mut(),
        )
    };
    unsafe {
        SendMessageW(child, WM_SETFONT, GetStockObject(17) as usize, 1);
    }
}
fn populate(hwnd: Handle) {
    child(
        hwnd,
        "STATIC",
        &format!("TTA Classroom  /  TTA Store  ·  {}", crate::VERSION),
        1001,
        191,
        22,
        360,
        28,
        0,
    );
    child(hwnd, "STATIC", "Signed out", 1000, 191, 55, 335, 23, 0);
    child(
        hwnd,
        "BUTTON",
        "Continue with Google",
        ID_SIGN_IN,
        573,
        22,
        168,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Sign out / switch",
        ID_SIGN_OUT,
        573,
        22,
        168,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Remember on this private PC",
        ID_REMEMBER,
        535,
        60,
        211,
        23,
        WS_TABSTOP | 3,
    );
    child(
        hwnd,
        "BUTTON",
        "Use shared PC",
        ID_SHARED,
        749,
        58,
        125,
        27,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Refresh library",
        ID_REFRESH,
        749,
        22,
        125,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Your coding folder",
        1002,
        25,
        98,
        500,
        20,
        0,
    );
    child(
        hwnd,
        "STATIC",
        "No local coding folder selected",
        1003,
        25,
        125,
        572,
        24,
        0,
    );
    child(
        hwnd,
        "BUTTON",
        "Choose local folder…",
        ID_FOLDER,
        695,
        105,
        179,
        36,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Stage selected folder…",
        ID_STAGE,
        695,
        156,
        179,
        29,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Approved coding workspace",
        1005,
        25,
        163,
        280,
        24,
        0,
    );
    child(
        hwnd,
        "COMBOBOX",
        "",
        ID_COMBO,
        280,
        156,
        399,
        200,
        WS_TABSTOP | 0x200000 | 3,
    );
    child(hwnd, "STATIC", "Coding model", 1007, 25, 207, 280, 23, 0);
    child(
        hwnd,
        "COMBOBOX",
        "",
        ID_MODEL,
        280,
        198,
        399,
        180,
        WS_TABSTOP | 0x200000 | 3,
    );
    child(
        hwnd,
        "BUTTON",
        "Open pilot workspace",
        ID_WORKSPACE,
        695,
        198,
        179,
        29,
        WS_TABSTOP,
    );
    child(hwnd, "BUTTON", "TTA Store", ID_STORE, 24, 243, 105, 29, WS_TABSTOP);
    child(hwnd, "BUTTON", "Library", ID_LIBRARY, 136, 243, 105, 29, WS_TABSTOP);
    child(hwnd, "STATIC", "Search apps", 1008, 259, 246, 88, 24, 0);
    child(hwnd, "EDIT", "", ID_SEARCH, 350, 243, 329, 29, WS_TABSTOP | 0x00800000 | 0x80);
    child(hwnd, "STATIC", "", 1009, 24, 283, 450, 25, 0);
    child(hwnd, "STATIC", "", 1010, 24, 340, 850, 30, 0);
    child(hwnd, "BUTTON", "Coding workspace…", ID_CODING, 695, 243, 179, 29, WS_TABSTOP);
    for slot in 0..6u16 {
        let x = 24 + 289 * i32::from(slot % 3);
        let y = 308 + 146 * i32::from(slot / 3);
        child(hwnd, "STATIC", "", 220 + slot, x + 12, y + 15, 177, 20, 0);
        child(hwnd, "STATIC", "", 200 + slot, x + 12, y + 47, 244, 24, 0);
        child(hwnd, "STATIC", "", 210 + slot, x + 12, y + 78, 250, 36, 0);
        child(
            hwnd,
            "BUTTON",
            "Open",
            FIRST_OPEN + slot,
            x + 12,
            y + 102,
            94,
            30,
            WS_TABSTOP,
        );
        for (id, caption, offset) in [
            (FIRST_GET, "Install", 111),
            (FIRST_UPDATE, "Update", 111),
            (FIRST_DETAILS, "Details", 186),
        ] {
            child(hwnd, "BUTTON", caption, id + slot, x + offset, y + 102, 70, 30, WS_TABSTOP);
        }
    }
    child(
        hwnd, "BUTTON", "Previous", ID_PREV, 24, 610, 108, 28, WS_TABSTOP,
    );
    child(
        hwnd, "BUTTON", "Next", ID_NEXT, 142, 610, 108, 28, WS_TABSTOP,
    );
    child(hwnd, "STATIC", "", 1006, 272, 616, 205, 24, 0);
    child(
        hwnd,
        "BUTTON",
        "What’s new",
        ID_CHANGELOG,
        748,
        610,
        126,
        28,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Checking the school catalogue…",
        1004,
        25,
        655,
        850,
        52,
        0,
    );
}
fn panel(dc: Handle, color: u32, x: i32, y: i32, width: i32, height: i32) {
    let rect = Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

fn draw_bitmap(dc: Handle, bitmap: &[u8], x: i32, y: i32, width: i32, height: i32) {
    if bitmap.len() < 54 { return; }
    let mut info = [0u32; 10];
    for (word, bytes) in info.iter_mut().zip(bitmap[14..54].chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("embedded BMP header"));
    }
    unsafe {
        StretchDIBits(dc, x, y, width, height, 0, 0, info[1] as i32, info[2] as i32,
            bitmap[54..].as_ptr(), info.as_ptr(), 0, 0x00cc0020);
    }
}

fn brand_logo(dc: Handle) {
    draw_bitmap(dc, include_bytes!("../assets/tta-logo.bmp"), 26, 21, 144, 61);
}

fn app_icon(dc: Handle, app: &Listing, x: i32, y: i32) {
    if let Some(bitmap) = crate::app_icons::bmp(&app.id) {
        draw_bitmap(dc, bitmap, x, y, 38, 38);
    } else {
        panel(dc, 0x00ffffff, x, y, 38, 38);
        panel(dc, 0x00a38d4f, x + 8, y + 9, 22, 20);
        panel(dc, 0x00ffffff, x + 11, y + 14, 16, 12);
    }
}
unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
    if msg == 0x138 {
        SetBkMode(w as Handle, 1);
        SetTextColor(w as Handle, 0x00201f23);
        return GetStockObject(5) as isize;
    }
    if msg == WM_PAINT {
        let mut paint: Paint = zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut rect: Rect = zeroed();
        GetClientRect(hwnd, &mut rect);
        panel(dc, 0x00f9f7f5, 0, 0, rect.right, rect.bottom);
        panel(dc, 0x00ffffff, 14, 12, 870, 137);
        panel(dc, 0x0046e2ee, 14, 12, 870, 4);
        brand_logo(dc);
        GUI.with(|cell| {
            let Ok(state) = cell.try_borrow() else { return; };
            let Some(view) = state.as_ref() else { return; };
            for slot in 0..6 {
                let Some((app, _)) = view.current_app(slot) else { break; };
                let x = 24 + 289 * (slot % 3) as i32;
                let y = 308 + 146 * (slot / 3) as i32;
                if view.selected_app.as_deref() == Some(&app.id) {
                    panel(dc, 0x00a38d4f, x - 2, y - 2, 277, 144);
                }
                panel(dc, 0x00ffffff, x, y, 273, 140);
                app_icon(dc, &app, x + 220, y + 11);
            }
        });
        EndPaint(hwnd, &paint);
        return 0;
    }
    if msg == WM_DESTROY {
        KillTimer(hwnd, 1);
        PostQuitMessage(0);
        return 0;
    }
    if matches!(msg, WM_CREATE | WM_COMMAND | WM_TIMER | WM_CLOSE | WM_MOUSEWHEEL) {
        let outcome=GUI.with(|cell| {
            let mut data=cell.try_borrow_mut().ok()?;
            let model=data.as_mut()?;
            match msg {
                WM_CREATE=>{
                    populate(hwnd);
                    model.set_models(hwnd,Vec::new());
                    if model.smoke {
                        model.redraw(hwnd);
                    } else {
                        SetTimer(hwnd,1,80,null_mut());
                        if model.shared_only {model.load_catalogue(hwnd)} else {model.sign_in(hwnd,true)}
                    }
                }
                WM_TIMER=>model.progress(hwnd),
                WM_MOUSEWHEEL if !model.busy => {
                    let delta = ((w >> 16) & 0xffff) as i16;
                    if delta > 0 { model.page = model.page.saturating_sub(1); }
                    else if delta < 0 && (model.page + 1) * 6 < model.visible_entries().count() { model.page += 1; }
                    model.redraw(hwnd);
                }
                WM_CLOSE=>{
                    if model.busy || model.editor_open {
                        model.status(hwnd,"Finish the current operation or close OpenCode before closing Classroom.");
                    } else if model.device.as_ref().is_some_and(|device|!device.remembered()) {
                        model.sign_out(hwnd);
                    } else {DestroyWindow(hwnd);}
                }
                WM_COMMAND if !model.busy=>{
                    let id=(w&0xffff) as u16;
                    match id {
                        ID_SEARCH if (w>>16)&0xffff==0x0300 => {
                            let mut input = [0u16; 160];
                            let size = GetWindowTextW(ctrl(hwnd, ID_SEARCH), input.as_mut_ptr(), input.len() as i32);
                            model.search = String::from_utf16_lossy(&input[..size.max(0) as usize]);
                            model.page = 0;
                            model.redraw(hwnd);
                        }
                        ID_SIGN_IN=>model.sign_in(hwnd,false),
                        ID_SIGN_OUT=>model.sign_out(hwnd),
                        ID_SHARED=>{
                            model.shared_only=true;
                            model.status(hwnd,"Shared mode is active. This session will not use a saved approval.");
                            model.redraw(hwnd);
                        }
                        ID_REFRESH if model.installing.is_none()=>model.load_catalogue(hwnd),
                        ID_CHANGELOG=>{ask(hwnd,&format!("TTA Classroom {}",crate::VERSION),crate::CHANGELOG,0x40);},
                        ID_STAGE=>model.review_stage(hwnd),
                        ID_STORE=>model.choose_tab(hwnd,LibraryTab::Store),
                        ID_LIBRARY=>model.choose_tab(hwnd,LibraryTab::Library),
                        ID_COMBO if (w>>16)&0xffff==1=>{
                            model.show_folder(hwnd);
                            model.load_models(hwnd);
                        },
                        ID_WORKSPACE=>model.open_workspace(hwnd),
                        ID_CODING=>if let Some((app,_))=model.entries.iter().find(|(app,_)| app.id == "opencode").cloned() {
                            model.start_action(hwnd,app,AppAction::Coding);
                        },
                        ID_PREV if model.page>0=>{model.page-=1; model.redraw(hwnd);}
                        ID_NEXT if (model.page+1)*6<model.visible_entries().count()=>{model.page+=1; model.redraw(hwnd);}
                        ID_FOLDER=>if let Some(project)=model.selected_project(hwnd) {
                            if let Some(folder)=pick_folder(hwnd) {
                                model.folder=Some((project.id,folder));
                                model.show_folder(hwnd);
                                model.status(hwnd,"Local folder selected. Uploads require a separate explicit action.");
                                model.redraw(hwnd);
                            }
                        } else {
                            model.status(hwnd,"Choose an approved coding workspace first.");
                        },
                        FIRST_OPEN..=105=>if let Some((app,_))=model.current_app((id-FIRST_OPEN) as usize) {
                            let action = if model.is_member(&app) { AppAction::Open } else { AppAction::Add };
                            if model.installing.as_deref() != Some(&app.id) { model.start_action(hwnd,app,action); }
                        },
                        FIRST_GET..=125=>if let Some((app,_))=model.current_app((id-FIRST_GET) as usize) {
                            if model.installing.is_none() { model.start_action(hwnd,app,AppAction::Install); }
                        },
                        FIRST_DETAILS..=135=>if let Some((app,status))=model.current_app((id-FIRST_DETAILS) as usize) {
                            if model.device.is_some() { model.start_action(hwnd,app,AppAction::Details); }
                            else {
                                model.selected_app = Some(app.id.clone());
                                model.redraw(hwnd);
                                Window::show_details(hwnd,&app,&status);
                            }
                        },
                        FIRST_UPDATE..=145=>if let Some((app,status))=model.current_app((id-FIRST_UPDATE) as usize) {
                            if status.update_available { model.start_action(hwnd,app,AppAction::Update); }
                        },
                        _=>{}
                    }
                }
                _=>{}
            }
            Some(0)
        });
        if let Some(result) = outcome {
            return result;
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

// Check actual HWNDs from the normal window procedure without displaying a window
// or starting catalogue requests, browser sign-in, or saved-device restoration.
unsafe fn verify_hidden_controls(hwnd: Handle) -> ResultText {
    let visible = |id| {
        let handle = ctrl(hwnd, id);
        !handle.is_null() && GetWindowLongW(handle, -16) as u32 & WS_VISIBLE != 0
    };
    for id in [ID_SIGN_IN, ID_FOLDER, ID_REFRESH, ID_CHANGELOG, ID_SEARCH] {
        if !visible(id) {
            return Err(format!("Expected Classroom control {id} is missing."));
        }
    }
    for id in [ID_SIGN_OUT, ID_SHARED, ID_REMEMBER] {
        if ctrl(hwnd, id).is_null() || visible(id) {
            return Err(format!("Signed-out shared Classroom control {id} is incorrect."));
        }
    }
    let control_text = |id| {
        let mut buffer = [0; 128];
        let count = GetWindowTextW(ctrl(hwnd, id), buffer.as_mut_ptr(), buffer.len() as i32) as usize;
        String::from_utf16_lossy(&buffer[..count])
    };
    if !visible(ID_STORE) || !visible(ID_LIBRARY) || control_text(ID_STORE) != "TTA Store"
        || control_text(ID_LIBRARY) != "Library" {
        return Err("The Store and personal Library controls are not available.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_LIBRARY as usize, 0);
    if visible(200) || !control_text(1010).contains("Sign in") {
        return Err("The signed-out personal Library exposed an app.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_STORE as usize, 0);
    let placeholders = library::placeholders();
    if placeholders.len() != 6 {
        return Err("Expected six built-in classroom apps.".into());
    }
    for (slot, app) in placeholders.iter().enumerate() {
        let slot = slot as u16;
        if !visible(200 + slot) || control_text(200 + slot) != app.title {
            return Err(format!("Missing Classroom tile {}.", app.title));
        }
        for id in [FIRST_OPEN + slot, FIRST_GET + slot] {
            if !visible(id) || IsWindowEnabled(ctrl(hwnd, id)) != 0 {
                return Err(format!("Signed-out Classroom tile action {id} is incorrect."));
            }
        }
    }
    if visible(FIRST_UPDATE) { return Err("An unknown version incorrectly offers Update.".into()); }
    if !visible(ID_NEXT) || IsWindowEnabled(ctrl(hwnd, ID_NEXT)) == 0 {
        return Err("The seventh Classroom title cannot be reached.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_NEXT as usize, 0);
    if control_text(200) != "Krita" { return Err("The second library page did not open.".into()); }
    SetWindowTextW(ctrl(hwnd, ID_SEARCH), wide("Blender").as_ptr());
    if control_text(200) != "Blender" || visible(201) {
        return Err("Searching did not isolate the matching installed app tile.".into());
    }
    GUI.with(|cell| {
        let mut data = cell.borrow_mut();
        let view = data.as_mut().expect("initialized Classroom window");
        let (_, blender) = view.entries.iter_mut().find(|(app, _)| app.id == "blender").expect("fixture Blender");
        blender.path = Some(PathBuf::from(r"C:\fixture\blender.exe"));
        blender.installed_version = Some("4.1".into());
        blender.latest_version = Some("4.2".into());
        blender.update_available = true;
        view.members.insert("blender".into());
        view.redraw(hwnd);
    });
    if !visible(FIRST_UPDATE) || visible(FIRST_GET) || control_text(FIRST_OPEN) != "Open" {
        return Err("An older installed app must show Open and a separate Update action.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_LIBRARY as usize, 0);
    if control_text(200) != "Blender" || visible(201) {
        return Err("The Library did not isolate the recorded installed app.".into());
    }
    Ok(())
}

pub fn run() -> ResultText {
    let smoke = std::env::args_os().any(|arg| arg == "--smoke-hidden");
    let shared_only = smoke || std::env::args_os().any(|arg| arg == "--shared");
    GUI.with(|cell| *cell.borrow_mut() = Some(Window::new(shared_only, smoke)));
    unsafe {
        let initialized = CoInitializeEx(null_mut(), 2) >= 0;
        let result: ResultText = (|| {
            let instance = GetModuleHandleW(null());
            let class = wide("TTAClassroomNative");
            let window = WindowClass {
                size: size_of::<WindowClass>() as u32,
                style: 0,
                procedure: Some(window_proc),
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: null_mut(),
                cursor: LoadCursorW(null_mut(), 32512 as *const u16),
                background: 6usize as Handle,
                menu: null(),
                class: class.as_ptr(),
                small_icon: null_mut(),
            };
            if RegisterClassExW(&window) == 0 {
                return Err("Windows could not register the Classroom window.".into());
            }
            let hwnd = CreateWindowExW(
                0x10000,
                class.as_ptr(),
                wide("TTA Classroom").as_ptr(),
                0x00ca0000,
                i32::MIN,
                i32::MIN,
                910,
                750,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err("Windows could not open Classroom.".into());
            }
            if smoke {
                let result = verify_hidden_controls(hwnd);
                DestroyWindow(hwnd);
                return result;
            }
            ShowWindow(hwnd, 5);
            SetFocus(ctrl(hwnd, ID_SIGN_IN));
            UpdateWindow(hwnd);
            let mut msg: Msg = zeroed();
            loop {
                let result = GetMessageW(&mut msg, null_mut(), 0, 0);
                if result < 0 {
                    return Err("Windows stopped the Classroom message loop.".into());
                }
                if result == 0 {
                    break;
                }
                if IsDialogMessageW(hwnd, &mut msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            Ok(())
        })();
        if initialized {
            CoUninitialize();
        }
        if !smoke {
            if let Err(message) = &result {
                ask(null_mut(), "TTA Classroom", message, 0x10);
            }
        }
        result
    }
}
