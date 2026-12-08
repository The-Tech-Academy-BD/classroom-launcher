use crate::{
    coding::{self, Project},
    identity::{self, NativeDevice},
    library::{self, Listing},
};
use std::{
    cell::RefCell,
    ffi::{c_void, OsString},
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
};

type Handle = *mut c_void;
type ResultText = Result<(), String>;
type Session = Arc<Mutex<NativeDevice>>;

const WM_CREATE: u32 = 1;
const WM_DESTROY: u32 = 2;
const WM_PAINT: u32 = 0x0f;
const WM_CLOSE: u32 = 0x10;
const WM_COMMAND: u32 = 0x111;
const WM_TIMER: u32 = 0x113;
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
    fn CreatePen(kind: i32, width: i32, color: u32) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn MoveToEx(dc: Handle, x: i32, y: i32, old: *mut Point) -> i32;
    fn LineTo(dc: Handle, x: i32, y: i32) -> i32;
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

enum Event {
    Catalogue(Result<(Vec<Listing>, Vec<Project>), String>),
    SignedIn(Result<Option<(NativeDevice, Vec<Project>)>, String>),
    SignedOut(ResultText),
    AppReady(Result<(Listing, Option<PathBuf>, Vec<Project>, bool), String>),
    ModelOptions(String, Result<Vec<String>, String>),
    SetupDone(Listing, Result<bool, String>, bool),
    StagePlan(Result<(String, PathBuf, coding::StagePlan), String>),
    Staged(Result<u64, String>),
    Finished(ResultText),
}
struct Window {
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    shared_only: bool,
    smoke: bool,
    entries: Vec<Listing>,
    approved: bool,
    verified: bool,
    busy: bool,
    page: usize,
    projects: Vec<Project>,
    model_project: Option<String>,
    hosted_models: Vec<String>,
    folder: Option<PathBuf>,
    device: Option<Session>,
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
            entries: library::placeholders(),
            approved: false,
            verified: false,
            busy: false,
            page: 0,
            projects: Vec::new(),
            model_project: None,
            hosted_models: Vec::new(),
            folder: None,
            device: None,
        }
    }
    fn current_app(&self, slot: usize) -> Option<Listing> {
        self.entries.get(self.page * 6 + slot).cloned()
    }
    fn status(&self, hwnd: Handle, value: &str) {
        label(hwnd, 1004, value);
    }
    fn redraw(&self, hwnd: Handle) {
        let signed = self.device.is_some();
        show(hwnd, ID_SIGN_IN, !signed);
        show(hwnd, ID_SIGN_OUT, signed);
        show(hwnd, ID_REMEMBER, !signed && !self.shared_only);
        show(hwnd, ID_SHARED, !signed && !self.shared_only);
        enable(hwnd, ID_SHARED, !self.busy);
        enable(hwnd, ID_SIGN_IN, !self.busy);
        enable(hwnd, ID_SIGN_OUT, !self.busy);
        enable(hwnd, ID_REMEMBER, !self.busy);
        enable(hwnd, ID_FOLDER, !self.busy);
        enable(hwnd, ID_REFRESH, !self.busy);
        enable(
            hwnd,
            ID_MODEL,
            !self.busy && !self.hosted_models.is_empty() && self.verified,
        );
        enable(hwnd, ID_WORKSPACE, !self.busy && self.verified);
        let write_grant = self
            .selected_project(hwnd)
            .is_some_and(|project| project.permissions.contains("write"));
        enable(
            hwnd,
            ID_STAGE,
            self.verified && self.folder.is_some() && write_grant && !self.busy,
        );
        enable(hwnd, ID_PREV, !self.busy && self.page > 0);
        enable(
            hwnd,
            ID_NEXT,
            !self.busy && (self.page + 1) * 6 < self.entries.len(),
        );
        label(
            hwnd,
            1006,
            &format!(
                "Page {} of {}",
                self.page + 1,
                self.entries.len().max(1).div_ceil(6)
            ),
        );
        for slot in 0..6u16 {
            let app = self.current_app(slot as usize);
            let on = app.is_some();
            for id in [
                FIRST_OPEN + slot,
                FIRST_GET + slot,
                200 + slot,
                210 + slot,
                220 + slot,
            ] {
                show(hwnd, id, on);
            }
            if let Some(app) = app {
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
                label(hwnd, 210 + slot, &app.description);
            }
            let usable = on && self.approved && self.verified && !self.busy;
            enable(hwnd, FIRST_OPEN + slot, usable);
            enable(hwnd, FIRST_GET + slot, usable);
        }
        let account = if self.verified {
            self.device
                .as_ref()
                .and_then(|device| device.try_lock().ok())
                .map(|device| {
                    format!(
                        "Signed in as {} · {} · {}",
                        device.role().name(),
                        device.seat(),
                        if device.remembered() {
                            "Private PC"
                        } else {
                            "Shared session"
                        }
                    )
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
    }
    fn selected_project(&self, hwnd: Handle) -> Option<Project> {
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_COMBO), 0x0147, 0, 0) };
        usize::try_from(index)
            .ok()
            .and_then(|index| self.projects.get(index))
            .cloned()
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
            let result = device
                .lock()
                .map_err(|_| "The Classroom session is unavailable.".to_string())
                .and_then(|device| coding::hosted_models(&device, &project.id));
            let _ = tx.send(Event::ModelOptions(project.id, result));
        });
    }
    fn open_workspace(&mut self, hwnd: Handle) {
        let Some(device) = self
            .device
            .as_ref()
            .filter(|_| self.verified)
            .and_then(|device| device.try_lock().ok())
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
        thread::spawn(move || {
            let result = (|| {
                let projects = match device {
                    Some(device) => account_projects(&device)?,
                    None => vec![],
                };
                Ok((library::entries()?, projects))
            })();
            let _ = tx.send(Event::Catalogue(result));
        });
    }
    fn sign_in(&mut self, hwnd: Handle, restore: bool) {
        if self.busy {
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
                let Some(mut identity) = identity else {
                    return Ok(None);
                };
                match coding::projects(&identity) {
                    Ok(projects) => Ok(Some((identity, projects))),
                    Err(error) => {
                        if !identity.remembered() {
                            let _ = identity::sign_out(&mut identity);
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
            let result = device
                .lock()
                .map_err(|_| "The Classroom session is unavailable.".to_string())
                .and_then(|mut identity| identity::sign_out(&mut identity));
            let _ = tx.send(Event::SignedOut(result));
        });
    }
    fn start_action(&mut self, hwnd: Handle, app: Listing, get: bool) {
        let Some(device) = self
            .device
            .clone()
            .filter(|_| self.verified && self.approved)
        else {
            return;
        };
        self.busy = true;
        self.status(
            hwnd,
            "Confirming the enrolled account and current app catalogue…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = (|| {
                let projects = account_projects(&device)?;
                let app = library::refresh_listing(&app)?;
                let path = if get { None } else { library::discover(&app) };
                Ok((app, path, projects, get))
            })();
            let _ = tx.send(Event::AppReady(result));
        });
    }
    fn setup(&mut self, hwnd: Handle, app: Listing, vendor: bool) {
        self.busy = true;
        self.status(
            hwnd,
            if vendor {
                "Verifying the publisher’s Windows installer…"
            } else {
                "Windows Package Manager is working…"
            },
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        let Some(device) = self.device.clone() else {
            return;
        };
        thread::spawn(move || {
            let result = (|| {
                account_projects(&device)?;
                library::refresh_listing(&app)?;
                if vendor {
                    library::verified_opencode_installer()
                } else {
                    library::get_app(&app)
                }
            })();
            let _ = tx.send(Event::SetupDone(app, result, vendor));
        });
    }
    fn get(&mut self, hwnd: Handle, app: Listing) {
        if !library::can_winget(&app) {
            if let Err(error) = browser(&app.publisher_url) {
                self.status(hwnd, &error);
            }
            return;
        }
        match ask(hwnd,&format!("Get {}",app.title),
            "Yes: try the verified Windows Package Manager entry. No: open the official publisher page. Cancel: keep the library open.",
            0x123) {
            6=>self.setup(hwnd,app,false),
            7=>if let Err(error)=browser(&app.publisher_url) {self.status(hwnd,&error);},
            _=>{}
        }
    }
    fn open(&mut self, hwnd: Handle, app: Listing, path: Option<PathBuf>) {
        if path.is_none() {
            match ask(hwnd,&app.title,
                "No supported app was found. Yes: choose an installed executable. No: see installation options.",
                0x123) {
                6 => {}
                7 => { self.get(hwnd,app); return; }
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
        if ask(
            hwnd,
            &format!("Open {}", app.title),
            &format!("Open this local application?\n\n{}", path.display()),
            0x124,
        ) != 6
        {
            return;
        }
        if app.id != "opencode" {
            match library::open_program(&app, &path) {
                Ok(()) => self.status(hwnd, &format!("Opened {}.", app.title)),
                Err(error) => self.status(hwnd, &error),
            }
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
        let remembered = device.try_lock().ok().and_then(|device| {
            coding::remembered_folder(&device, &project.id)
                .ok()
                .flatten()
        });
        let Some(folder) = self.folder.clone().or(remembered) else {
            self.status(
                hwnd,
                "Choose a local coding folder first. Nothing was sent to staging.",
            );
            return;
        };
        label(hwnd, 1003, &folder.display().to_string());
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x0147, 0, 0) };
        let mut model = "staff-local".to_string();
        if index > 0 && self.model_project.as_deref() == Some(project.id.as_str()) {
            let Some(alias) = self.hosted_models.get(index as usize - 1) else {
                return;
            };
            let prompt=format!("Allow {alias} to process this project’s prompts and selected tool outputs in a separate hosted session?");
            if ask(hwnd, "Confirm hosted AI", &prompt, 0x124) != 6 {
                return;
            }
            model = alias.clone();
        }
        // A hosted selection and its consent apply only to this launch.
        unsafe {
            SendMessageW(ctrl(hwnd, ID_MODEL), 0x014e, 0, 0);
        }
        self.busy = true;
        self.status(
            hwnd,
            "Starting OpenCode in the selected folder. Close it to return to Classroom.",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = device
                .lock()
                .map_err(|_| "The Classroom session is unavailable.".to_string())
                .and_then(|device| {
                    if model == "staff-local" {
                        coding::launch_project(&device, project, folder, path)
                    } else {
                        coding::launch_project_with_model(&device, project, folder, path, &model)
                    }
                });
            let _ = tx.send(Event::Finished(result));
        });
    }
    fn review_stage(&mut self, hwnd: Handle) {
        let (Some(device), Some(project), Some(folder)) = (
            self.device.clone(),
            self.selected_project(hwnd),
            self.folder.clone(),
        ) else {
            return;
        };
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
            let result = device
                .lock()
                .map_err(|_| "The Classroom session is unavailable.".to_string())
                .and_then(|device| coding::plan_stage(&device, &project.id, &folder))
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
            let result = device
                .lock()
                .map_err(|_| "The Classroom session is unavailable.".to_string())
                .and_then(|device| coding::stage_project(&device, &id, &folder, plan));
            let _ = tx.send(Event::Staged(result));
        });
    }
    fn progress(&mut self, hwnd: Handle) {
        while let Ok(event) = self.receiver.try_recv() {
            self.busy = false;
            match event {
                Event::Catalogue(Ok((entries, projects))) => {
                    self.approved = true;
                    self.verified = self.device.is_some();
                    self.entries = entries;
                    self.page = self.page.min(self.entries.len().max(1).div_ceil(6) - 1);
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
                Event::Catalogue(Err(error)) => {
                    self.approved = false;
                    self.verified = false;
                    self.status(
                        hwnd,
                        &format!("{error} App controls stay disabled until Refresh succeeds."),
                    );
                }
                Event::SignedIn(Ok(Some((device, projects)))) => {
                    self.verified = true;
                    self.device = Some(Arc::new(Mutex::new(device)));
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
                    self.verified = false;
                    self.folder = None;
                    label(hwnd, 1003, "No local coding folder selected");
                    self.project_options(hwnd, Vec::new());
                    self.model_project = None;
                    self.set_models(hwnd, Vec::new());
                    unsafe {
                        SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf1, 0, 0);
                    }
                    self.status(
                        hwnd,
                        "Signed out of Classroom. Sign out of Google separately on a shared PC.",
                    );
                }
                Event::SignedOut(Err(error)) => self.status(hwnd, &error),
                Event::AppReady(Ok((app, path, projects, get))) => {
                    self.project_options(hwnd, projects);
                    if get {
                        self.get(hwnd, app)
                    } else {
                        self.open(hwnd, app, path)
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
                Event::AppReady(Err(error)) => {
                    self.verified = false;
                    self.approved = false;
                    self.status(
                        hwnd,
                        &format!("{error} Refresh the catalogue to check access again."),
                    );
                }
                Event::SetupDone(app, Ok(true), _) => self.status(
                    hwnd,
                    &format!("Setup finished. Choose Open to find {}.", app.title),
                ),
                Event::SetupDone(app, result, vendor) => {
                    if let Err(error) = result {
                        self.status(hwnd, &error);
                    }
                    if !vendor && app.id=="opencode" && ask(hwnd,"Official OpenCode installer",
                        "WinGet could not finish. Download the official OpenCode 2.4.6 installer and verify its hash and signature before opening it?",
                        0x124)==6 {
                        self.setup(hwnd,app,true);
                    } else if ask(hwnd,"Publisher setup","Open the publisher’s website for manual setup?",0x124)==6 {
                        if let Err(error)=browser(&app.publisher_url) {self.status(hwnd,&error);}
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
                Event::Finished(Ok(())) => self.status(
                    hwnd,
                    "OpenCode closed. Your local project stays in its chosen folder.",
                ),
                Event::Finished(Err(error)) => self.status(hwnd, &error),
            }
            self.redraw(hwnd);
        }
    }
}

fn account_projects(session: &Session) -> Result<Vec<Project>, String> {
    let device = session
        .lock()
        .map_err(|_| "The Classroom session is unavailable.".to_string())?;
    coding::projects(&device)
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
        &format!("TTA Classroom  /  App library  ·  {}", crate::VERSION),
        1001,
        25,
        22,
        540,
        28,
        0,
    );
    child(hwnd, "STATIC", "Signed out", 1000, 25, 55, 540, 23, 0);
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
    for slot in 0..6u16 {
        let x = 24 + 289 * i32::from(slot % 3);
        let y = 246 + 160 * i32::from(slot / 3);
        child(hwnd, "STATIC", "", 220 + slot, x + 12, y + 15, 177, 20, 0);
        child(hwnd, "STATIC", "", 200 + slot, x + 12, y + 47, 244, 24, 0);
        child(hwnd, "STATIC", "", 210 + slot, x + 12, y + 78, 250, 36, 0);
        child(
            hwnd,
            "BUTTON",
            "Open",
            FIRST_OPEN + slot,
            x + 12,
            y + 111,
            112,
            30,
            WS_TABSTOP,
        );
        child(
            hwnd,
            "BUTTON",
            "Get app",
            FIRST_GET + slot,
            x + 133,
            y + 111,
            112,
            30,
            WS_TABSTOP,
        );
    }
    child(
        hwnd, "BUTTON", "Previous", ID_PREV, 24, 575, 108, 28, WS_TABSTOP,
    );
    child(
        hwnd, "BUTTON", "Next", ID_NEXT, 142, 575, 108, 28, WS_TABSTOP,
    );
    child(hwnd, "STATIC", "", 1006, 272, 581, 180, 24, 0);
    child(
        hwnd,
        "BUTTON",
        "What’s new",
        ID_CHANGELOG,
        748,
        575,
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
        620,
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

fn illustration(dc: Handle, slot: usize, x: i32, y: i32) {
    let gray = 0x00604827;
    let pen = unsafe { CreatePen(0, 2, gray) };
    let prior = unsafe { SelectObject(dc, pen) };
    let strokes: &[&[(i32, i32)]] = match slot {
        0 => &[
            &[(0, 5), (-8, 12), (0, 19)],
            &[(24, 5), (32, 12), (24, 19)],
            &[(17, 2), (11, 22)],
        ],
        1 => &[
            &[(-1, 3), (33, 3), (33, 22), (-1, 22), (-1, 3)],
            &[(-1, 9), (33, 9)],
            &[(5, 14), (24, 14)],
            &[(5, 18), (18, 18)],
        ],
        2 => &[
            &[
                (15, 1),
                (28, 7),
                (28, 20),
                (15, 26),
                (2, 20),
                (2, 7),
                (15, 1),
            ],
            &[(2, 7), (15, 13), (28, 7)],
            &[(15, 13), (15, 26)],
        ],
        3 => &[
            &[(0, 6), (30, 6), (30, 20), (0, 20), (0, 6)],
            &[(10, 9), (20, 9), (20, 17), (10, 17), (10, 9)],
            &[(5, 2), (5, 6)],
            &[(25, 20), (25, 24)],
        ],
        4 => &[
            &[(1, 19), (8, 3), (15, 20), (23, 4), (31, 19)],
            &[(1, 23), (31, 23)],
        ],
        _ => &[
            &[
                (-1, 10),
                (6, 6),
                (24, 6),
                (31, 10),
                (36, 20),
                (30, 23),
                (23, 20),
                (6, 20),
                (0, 23),
                (-5, 20),
                (-1, 10),
            ],
            &[(3, 12), (11, 12)],
            &[(7, 9), (7, 16)],
            &[(22, 12), (24, 12)],
            &[(27, 15), (29, 15)],
        ],
    };
    unsafe {
        for stroke in strokes {
            MoveToEx(dc, x + stroke[0].0, y + stroke[0].1, null_mut());
            for &(a, b) in &stroke[1..] {
                LineTo(dc, x + a, y + b);
            }
        }
        SelectObject(dc, prior);
        DeleteObject(pen);
    }
}
unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
    if msg == 0x138 {
        SetBkMode(w as Handle, 1);
        SetTextColor(w as Handle, 0x00514321);
        return GetStockObject(5) as isize;
    }
    if msg == WM_PAINT {
        let mut paint: Paint = zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut rect: Rect = zeroed();
        GetClientRect(hwnd, &mut rect);
        panel(dc, 0x00f9f4ef, 0, 0, rect.right, rect.bottom);
        panel(dc, 0x00fff5e9, 14, 12, 870, 137);
        for (slot, tint) in [
            0x00fbdce5, 0x00fae9d2, 0x00dbeafb, 0x00e4f7dc, 0x00f5e4ee, 0x00f1ebd6,
        ]
        .into_iter()
        .enumerate()
        {
            let x = 24 + 289 * (slot % 3) as i32;
            let y = 246 + 160 * (slot / 3) as i32;
            panel(dc, tint, x, y, 273, 151);
            illustration(dc, slot, x + 214, y + 15);
        }
        EndPaint(hwnd, &paint);
        return 0;
    }
    if msg == WM_DESTROY {
        KillTimer(hwnd, 1);
        PostQuitMessage(0);
        return 0;
    }
    if matches!(msg, WM_CREATE | WM_COMMAND | WM_TIMER | WM_CLOSE) {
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
                WM_CLOSE=>{
                    if model.busy {
                        model.status(hwnd,"Finish the current operation before closing Classroom.");
                    } else if model.device.as_ref().and_then(|device|device.try_lock().ok()).is_some_and(|device|!device.remembered()) {
                        model.sign_out(hwnd);
                    } else {DestroyWindow(hwnd);}
                }
                WM_COMMAND if !model.busy=>{
                    let id=(w&0xffff) as u16;
                    match id {
                        ID_SIGN_IN=>model.sign_in(hwnd,false),
                        ID_SIGN_OUT=>model.sign_out(hwnd),
                        ID_SHARED=>{
                            model.shared_only=true;
                            model.status(hwnd,"Shared mode is active. This session will not use a saved approval.");
                            model.redraw(hwnd);
                        }
                        ID_REFRESH=>model.load_catalogue(hwnd),
                        ID_CHANGELOG=>{ask(hwnd,&format!("TTA Classroom {}",crate::VERSION),crate::CHANGELOG,0x40);},
                        ID_STAGE=>model.review_stage(hwnd),
                        ID_COMBO if (w>>16)&0xffff==1=>model.load_models(hwnd),
                        ID_WORKSPACE=>model.open_workspace(hwnd),
                        ID_PREV if model.page>0=>{model.page-=1; model.redraw(hwnd);}
                        ID_NEXT if (model.page+1)*6<model.entries.len()=>{model.page+=1; model.redraw(hwnd);}
                        ID_FOLDER=>if let Some(folder)=pick_folder(hwnd) {
                            label(hwnd,1003,&folder.display().to_string());
                            model.status(hwnd,"Local folder selected. Uploads require a separate explicit action.");
                            model.folder=Some(folder);
                            model.redraw(hwnd);
                        },
                        FIRST_OPEN..=105=>if let Some(app)=model.current_app((id-FIRST_OPEN) as usize) {model.start_action(hwnd,app,false);},
                        FIRST_GET..=125=>if let Some(app)=model.current_app((id-FIRST_GET) as usize) {model.start_action(hwnd,app,true);},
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
    for id in [ID_SIGN_IN, ID_FOLDER, ID_REFRESH, ID_CHANGELOG] {
        if !visible(id) {
            return Err(format!("Expected Classroom control {id} is missing."));
        }
    }
    for id in [ID_SIGN_OUT, ID_SHARED, ID_REMEMBER] {
        if ctrl(hwnd, id).is_null() || visible(id) {
            return Err(format!("Signed-out shared Classroom control {id} is incorrect."));
        }
    }
    let placeholders = library::placeholders();
    if placeholders.len() != 6 {
        return Err("Expected six built-in classroom apps.".into());
    }
    for (slot, app) in placeholders.iter().enumerate() {
        let slot = slot as u16;
        let title = ctrl(hwnd, 200 + slot);
        let mut buffer = [0; 128];
        let count = GetWindowTextW(title, buffer.as_mut_ptr(), buffer.len() as i32) as usize;
        if !visible(200 + slot) || String::from_utf16_lossy(&buffer[..count]) != app.title {
            return Err(format!("Missing Classroom tile {}.", app.title));
        }
        for id in [FIRST_OPEN + slot, FIRST_GET + slot] {
            if !visible(id) || IsWindowEnabled(ctrl(hwnd, id)) != 0 {
                return Err(format!("Signed-out Classroom tile action {id} is incorrect."));
            }
        }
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
                716,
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
