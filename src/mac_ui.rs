//! AppKit window implemented in Rust. AppKit objects stay on the main thread.
use crate::{coding, identity, library};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    thread,
};

type Obj = *mut c_void;
type Sel = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Obj;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_allocateClassPair(parent: Obj, name: *const c_char, bytes: usize) -> Obj;
    fn objc_registerClassPair(class: Obj);
    fn class_addMethod(class: Obj, name: Sel, implementation: *const c_void, types: *const c_char) -> bool;
    fn objc_msgSend();
}

extern "C" {
    static _dispatch_main_q: u8;
    fn dispatch_async_f(queue: *const c_void, context: Obj, work: extern "C" fn(Obj));
}

macro_rules! send {
    ($obj:expr, $name:literal => $ret:ty) => {{
        let call: unsafe extern "C" fn(Obj, Sel) -> $ret =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        call($obj, sel(concat!($name, "\0")))
    }};
    ($obj:expr, $name:literal, $(($arg:expr) : $ty:ty),+ => $ret:ty) => {{
        let call: unsafe extern "C" fn(Obj, Sel, $($ty),+) -> $ret =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        call($obj, sel(concat!($name, "\0")), $($arg),+)
    }};
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect { x, y, width, height }
}

unsafe fn class(name: &str) -> Obj {
    objc_getClass(name.as_ptr().cast())
}

unsafe fn sel(name: &str) -> Sel {
    sel_registerName(name.as_ptr().cast())
}

unsafe fn string(value: &str) -> Obj {
    // UI labels are never interpreted as C format strings.
    let escrow = CString::new(value.replace('\0', "")).unwrap_or_default();
    send!(class("NSString\0"), "stringWithUTF8String:", (escrow.as_ptr()): *const c_char => Obj)
}

unsafe fn add(container: Obj, content: Obj) {
    send!(container, "addSubview:", (content): Obj => ());
}

unsafe fn frame(view: Obj, bounds: Rect) {
    send!(view, "setFrame:", (bounds): Rect => ());
}

unsafe fn text(container: Obj, value: &str, bounds: Rect, size: f64, bold: bool) -> Obj {
    let label = send!(class("NSTextField\0"), "labelWithString:", (string(value)): Obj => Obj);
    let font = if bold {
        send!(class("NSFont\0"), "boldSystemFontOfSize:", (size): f64 => Obj)
    } else {
        send!(class("NSFont\0"), "systemFontOfSize:", (size): f64 => Obj)
    };
    send!(label, "setFont:", (font): Obj => ());
    frame(label, bounds);
    add(container, label);
    label
}

unsafe fn button(container: Obj, target: Obj, title: &str, id: isize, bounds: Rect) -> Obj {
    let action = sel("takeAction:\0");
    let button = send!(class("NSButton\0"), "buttonWithTitle:target:action:",
                       (string(title)): Obj, (target): Obj, (action): Sel => Obj);
    send!(button, "setTag:", (id): isize => ());
    frame(button, bounds);
    add(container, button);
    button
}

type Event = Box<dyn FnOnce() + Send>;
static ACCOUNT: Mutex<Option<identity::NativeDevice>> = Mutex::new(None);
static UI: OnceLock<Mutex<Screen>> = OnceLock::new();

struct Screen {
    content: usize,
    target: usize,
    window: usize,
    catalogue: usize,
    account: usize,
    status: usize,
    rows: Vec<library::Listing>,
    busy: bool,
    signed_in: bool,
    selected: Option<SelectedProject>,
}

const SIGN_IN: isize = 1;
const SIGN_IN_PRIVATE: isize = 2;
const SIGN_OUT: isize = 3;
const REFRESH: isize = 4;
const ABOUT: isize = 5;
const STAGE: isize = 6;
const WORKSPACE: isize = 7;

#[derive(Clone)]
struct SelectedProject {
    role: identity::Role,
    seat: String,
    id: String,
    folder: PathBuf,
}
impl SelectedProject {
    fn matches(&self, device: &identity::NativeDevice) -> bool {
        self.role == device.role() && self.seat == device.seat()
    }
}
const FIRST_TILE: isize = 100;

extern "C" fn on_main(context: Obj) {
    let work = unsafe { Box::from_raw(context.cast::<Event>()) };
    work();
}

fn post(work: impl FnOnce() + Send + 'static) {
    let context = Box::into_raw(Box::new(Box::new(work) as Event)).cast();
    unsafe { dispatch_async_f(std::ptr::addr_of!(_dispatch_main_q).cast(), context, on_main) };
}

fn screen<T>(action: impl FnOnce(&mut Screen) -> T) -> Option<T> {
    UI.get().and_then(|screen| screen.lock().ok()).map(|mut view| action(&mut view))
}

fn line(value: &str) {
    screen(|view| unsafe {
        send!(view.status as Obj, "setStringValue:", (string(value)): Obj => ());
    });
}

fn account_changed(value: Option<String>) {
    screen(|view| unsafe {
        view.signed_in = value.is_some();
        if value.is_none() { view.selected = None; }
        let label = value.as_deref().unwrap_or("Signed out");
        send!(view.account as Obj, "setStringValue:", (string(label)): Obj => ());
    });
}

fn labelled(device: &identity::NativeDevice) -> String {
    let role = match device.role() {
        identity::Role::Staff => "Staff",
        identity::Role::Student => "Student",
    };
    format!("{} · {}{}", role, device.seat(), if device.remembered() { " · Private Mac" } else { " · Shared session" })
}

fn begin(status: &str, task: impl FnOnce() + Send + 'static) {
    if screen(|view| {
        if view.busy {
            return false;
        }
        view.busy = true;
        true
    }) != Some(true) {
        return;
    }
    line(status);
    thread::spawn(move || {
        task();
        post(|| { screen(|view| view.busy = false); });
    });
}

fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") || url.bytes().any(|b| b <= b' ') {
        return Err("The destination is unavailable.".into());
    }
    let result = std::process::Command::new("/usr/bin/open")
        .arg(url).status().map_err(|_| "macOS could not open the browser.".to_string())?;
    if result.success() { Ok(()) } else { Err("macOS could not open the browser.".into()) }
}

fn sign_in(remember: bool) {
    if screen(|view| view.signed_in) == Some(true) {
        line("Sign out before switching your Classroom account.");
        return;
    }
    begin("Continue with your enrolled Google account in the browser.", move || {
        match identity::sign_in(remember, open_url) {
            Ok(device) => {
                let label = labelled(&device);
                *ACCOUNT.lock().expect("account lock") = Some(device);
                post(move || { account_changed(Some(label)); line("Choose a classroom app."); });
            }
            Err(error) => post(move || line(&error)),
        }
    });
}

fn restore() {
    begin("Checking your saved Classroom approval…", || {
        match identity::restore() {
            Ok(Some(device)) => {
                let label = labelled(&device);
                *ACCOUNT.lock().expect("account lock") = Some(device);
                post(move || { account_changed(Some(label)); line("Choose a classroom app."); });
            }
            Ok(None) => post(|| line("Continue with Google to use the app library.")),
            Err(_) => post(|| line("Saved access is unavailable. Continue with Google when ready.")),
        }
    });
}

fn sign_out() {
    begin("Signing out…", || {
        let mut slot = ACCOUNT.lock().expect("account lock");
        let result = slot.as_mut().map(identity::sign_out).unwrap_or(Ok(()));
        *slot = None;
        post(move || {
            account_changed(None);
            line(result.as_ref().err().map(String::as_str).unwrap_or("Signed out."));
        });
    });
}

fn refresh() {
    thread::spawn(|| {
        let result = library::entries();
        post(move || match result {
            Ok(rows) => render_rows(rows),
            Err(error) => {
                render_rows(Vec::new());
                line(&error);
            }
        });
    });
}

fn render_rows(rows: Vec<library::Listing>) {
    screen(|view| unsafe {
        let scroll = view.catalogue as Obj;
        let height = (rows.len() as f64 * 65.0 + 6.0).max(380.0);
        let panel = send!(class("NSView\0"), "alloc" => Obj);
        let panel = send!(panel, "initWithFrame:", (rect(0.0, 0.0, 777.0, height)): Rect => Obj);
        for (i, app) in rows.iter().enumerate() {
            let y = height - 65.0 * (i + 1) as f64;
            text(panel, &app.title, rect(18.0, y + 29.0, 426.0, 24.0), 17.0, true);
            text(panel, &app.description, rect(18.0, y + 8.0, 475.0, 21.0), 13.0, false);
            button(panel, view.target as Obj, "Open", FIRST_TILE + 2 * i as isize, rect(493.0, y + 16.0, 116.0, 32.0));
            button(panel, view.target as Obj, "Get app", FIRST_TILE + 2 * i as isize + 1, rect(619.0, y + 16.0, 126.0, 32.0));
        }
        send!(scroll, "setDocumentView:", (panel): Obj => ());
        send!(panel, "release" => ());
        if rows.is_empty() {
            text(panel, "No apps are available in this library.", rect(18.0, height - 46.0, 620.0, 24.0), 15.0, false);
        }
        let clip = send!(scroll, "contentView" => Obj);
        #[repr(C)]
        struct Point { x: f64, y: f64 }
        send!(clip, "scrollToPoint:", (Point { x: 0.0, y: (height - 380.0).max(0.0) }): Point => ());
        send!(scroll, "reflectScrolledClipView:", (clip): Obj => ());
        view.rows = rows;
    });
}

fn choose_location(prompt: &str, project_folder: bool, initial: Option<&Path>) -> Option<PathBuf> {
    unsafe {
        let panel = send!(class("NSOpenPanel\0"), "openPanel" => Obj);
        send!(panel, "setCanChooseDirectories:", (true): bool => ());
        send!(panel, "setCanChooseFiles:", (!project_folder): bool => ());
        send!(panel, "setCanCreateDirectories:", (project_folder): bool => ());
        send!(panel, "setAllowsMultipleSelection:", (false): bool => ());
        send!(panel, "setPrompt:", (string(prompt)): Obj => ());
        if let Some(path) = initial.and_then(Path::to_str) {
            let url = send!(class("NSURL\0"), "fileURLWithPath:isDirectory:", (string(path)): Obj, (true): bool => Obj);
            send!(panel, "setDirectoryURL:", (url): Obj => ());
        }
        if send!(panel, "runModal" => isize) != 1 { return None; }
        let file = send!(panel, "URL" => Obj);
        let path = send!(file, "fileSystemRepresentation" => *const c_char);
        if path.is_null() { return None; }
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(path).to_bytes())))
    }
}

fn verified_listing(item: &library::Listing) -> Result<library::Listing, String> {
    let account = ACCOUNT.lock().map_err(|_| "Sign in again.")?;
    let device = account.as_ref().ok_or("Sign in first.")?;
    coding::projects(device)?;
    library::refresh_listing(item)
}

fn mac_publisher(app: &library::Listing) -> &str {
    match app.id.as_str() {
        "opencode" => "https://github.com/anomalyco/opencode/releases/tag/v2.4.5",
        "vscode" => "https://code.visualstudio.com/Download",
        "blender" => "https://www.blender.org/download/",
        "arduino" => "https://www.arduino.cc/en/software/",
        "processing" => "https://processing.org/download/",
        "godot" => "https://godotengine.org/download/macos/",
        _ => &app.publisher_url,
    }
}

fn open_library_app(item: library::Listing, get: bool) {
    if screen(|view| view.signed_in) != Some(true) {
        line("Continue with Google before opening an app.");
        return;
    }
    if item.id == "opencode" && !get {
        open_coding(item);
        return;
    }
    if get {
        begin("Checking the publisher…", move || {
            let result = verified_listing(&item).and_then(|item| open_url(mac_publisher(&item)));
            post(move || line(result.err().as_deref().unwrap_or("Publisher page opened.")));
        });
        return;
    }
    let Some(path) = library::discover(&item).or_else(|| choose_location("Choose application", false, None)) else {
        line("No application selected. Choose Get app to open its publisher.");
        return;
    };
    begin("Checking and opening the installed application…", move || {
        let result = verified_listing(&item).and_then(|item| library::open_program(&item, &path));
        post(move || line(result.err().as_deref().unwrap_or("Application opened.")));
    });
}

fn open_coding(item: library::Listing) {
    if screen(|view| {
        if view.busy { return false; }
        view.busy = true;
        true
    }) != Some(true) { return; }
    line("Checking your assigned coding workspaces…");
    thread::spawn(move || {
        let account = ACCOUNT.lock().expect("account lock");
        let result = account.as_ref().ok_or("Sign in first.".to_string()).and_then(|device| {
            library::refresh_listing(&item)?;
            let projects = coding::projects(device)?.into_iter().map(|project| {
                let saved = coding::remembered_folder(device, &project.id).ok().flatten();
                (project, saved)
            }).collect::<Vec<_>>();
            let known = library::discover(&item).filter(|bundle| checked_editor(bundle).is_ok());
            Ok((projects, known))
        });
        post(move || {
            screen(|view| view.busy = false);
            match result {
                Ok((projects, editor)) if !projects.is_empty() => {
                    let candidate = editor.or_else(|| choose_location("Choose OpenCode.app", false, None));
                    if let Some(executable) = candidate {
                        choose_coding(projects, executable);
                    } else {
                        line("Choose the approved OpenCode Desktop app to continue.");
                    }
                }
                Ok(_) => line("Open Coding workspace in the pilot to request project access."),
                Err(error) => line(&error),
            }
        });
    });
}

unsafe fn choose_index(names: &[String]) -> Option<usize> {
    let alert = send!(class("NSAlert\0"), "new" => Obj);
    send!(alert, "setMessageText:", (string("Choose a coding workspace")): Obj => ());
    send!(alert, "setInformativeText:", (string("Choose an assigned workspace. Your project files stay in the folder you select.")): Obj => ());
    send!(alert, "addButtonWithTitle:", (string("Choose folder")): Obj => Obj);
    send!(alert, "addButtonWithTitle:", (string("Cancel")): Obj => Obj);
    let menu = send!(class("NSPopUpButton\0"), "alloc" => Obj);
    let menu = send!(menu, "initWithFrame:pullsDown:", (rect(0.0, 0.0, 300.0, 36.0)): Rect, (false): bool => Obj);
    for name in names {
        send!(menu, "addItemWithTitle:", (string(name)): Obj => ());
    }
    send!(alert, "setAccessoryView:", (menu): Obj => ());
    let ok = send!(alert, "runModal" => isize) == 1000;
    let index = send!(menu, "indexOfSelectedItem" => isize);
    send!(menu, "release" => ());
    send!(alert, "release" => ());
    if ok && index >= 0 { Some(index as usize) } else { None }
}

fn choose_coding(mut projects: Vec<(coding::Project, Option<PathBuf>)>, executable: PathBuf) {
    let names: Vec<_> = projects.iter().map(|(p, _)| p.id.clone()).collect();
    let Some(index) = (unsafe { choose_index(&names) }) else { return; };
    if index >= projects.len() { return; }
    let (project, saved) = projects.swap_remove(index);
    let Some(folder) = choose_location("Use this workspace folder", true, saved.as_deref()) else { return; };
    if screen(|view| {
        if view.busy { return false; }
        view.busy = true;
        true
    }) != Some(true) { return; }
    line("Checking the current model choices…");
    thread::spawn(move || {
        let account = ACCOUNT.lock().expect("account lock");
        let routes = account.as_ref().and_then(|device| coding::hosted_models(device, &project.id).ok())
            .unwrap_or_default();
        post(move || {
            screen(|view| view.busy = false);
            if let Some(route) = choose_model(&routes) {
                launch_editor(project, folder, executable, route);
            } else {
                line("Opening the workspace was cancelled.");
            }
        });
    });
}

fn choose_model(routes: &[String]) -> Option<Option<String>> {
    if routes.is_empty() { return Some(None); }
    unsafe {
        let alert = send!(class("NSAlert\0"), "new" => Obj);
        send!(alert, "setMessageText:", (string("Choose a model for this project")): Obj => ());
        send!(alert, "setInformativeText:", (string(
            "Private Local stays in the pilot. A hosted model may receive the prompt and relevant project excerpts under the current approval."
        )): Obj => ());
        send!(alert, "addButtonWithTitle:", (string("Open project")): Obj => Obj);
        send!(alert, "addButtonWithTitle:", (string("Cancel")): Obj => Obj);
        let menu = send!(class("NSPopUpButton\0"), "alloc" => Obj);
        let menu = send!(menu, "initWithFrame:pullsDown:", (rect(0.0, 0.0, 300.0, 36.0)): Rect, (false): bool => Obj);
        send!(menu, "addItemWithTitle:", (string("Private Local")): Obj => ());
        for route in routes {
            send!(menu, "addItemWithTitle:", (string(route)): Obj => ());
        }
        send!(alert, "setAccessoryView:", (menu): Obj => ());
        let approved = send!(alert, "runModal" => isize) == 1000;
        let index = send!(menu, "indexOfSelectedItem" => isize);
        send!(menu, "release" => ());
        send!(alert, "release" => ());
        if !approved || index < 0 { return None; }
        if index == 0 { return Some(None); }
        routes.get(index as usize - 1).cloned().map(Some)
    }
}

fn launch_editor(project: coding::Project, folder: PathBuf, executable: PathBuf, route: Option<String>) {
    begin("Starting OpenCode with your granted project…", move || {
        let account = ACCOUNT.lock().expect("account lock");
        let result = account.as_ref().ok_or("Sign in first.".to_string())
            .and_then(|device| {
                let command = checked_editor(&executable)?;
                let selection = SelectedProject { role: device.role(), seat: device.seat().into(),
                                                  id: project.id.clone(), folder: folder.clone() };
                if let Some(model) = route {
                    coding::launch_project_with_model(device, project, folder, command, &model)?;
                } else {
                    coding::launch_project(device, project, folder, command)?;
                }
                Ok(selection)
            });
        post(move || match result {
            Ok(selection) => {
                screen(|view| view.selected = Some(selection));
                line("OpenCode closed. Your project files are saved locally.");
            }
            Err(error) => line(&error),
        });
    });
}

fn checked_editor(executable: &Path) -> Result<PathBuf, String> {
    let check = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", r#"-R=identifier "ai.opencode.desktop" and anchor apple generic and certificate leaf[subject.OU] = "5NZ4Q7NXJ4""#])
        .arg(executable).output().map_err(|_| "macOS could not verify the OpenCode publisher.")?;
    if !check.status.success() {
        return Err("macOS did not verify this OpenCode installation. Install the approved copy from its publisher.".into());
    }
    let info = executable.join("Contents/Info.plist");
    let version = std::process::Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print CFBundleShortVersionString"]).arg(info).output()
        .map_err(|_| "Could not read the installed OpenCode version.")?;
    if !version.status.success() || !matches!(String::from_utf8_lossy(&version.stdout).trim(), "2.4.5" | "2.4.6") {
        return Err("Choose approved OpenCode Desktop 2.4.5 or 2.4.6 for Mac.".into());
    }
    Ok(executable.join("Contents/MacOS/OpenCode"))
}

fn open_workspace() {
    let session = ACCOUNT.try_lock().ok().and_then(|account| account.as_ref().map(|device| device.role()));
    let Some(role) = session else {
        line("Sign in to Classroom before opening the pilot workspace.");
        return;
    };
    let url = match role {
        identity::Role::Staff => "https://pilot.thetechacademy.net/ct183/workspace",
        identity::Role::Student => "https://pilot.thetechacademy.net/ct183/student/workspace",
    };
    thread::spawn(move || {
        if let Err(error) = open_url(url) { post(move || line(&error)); }
    });
}

fn stage() {
    let Some(selection) = screen(|view| view.selected.clone()).flatten() else {
        line("Open and close a local coding project before reviewing staging.");
        return;
    };
    if screen(|view| {
        if view.busy { return false; }
        view.busy = true;
        true
    }) != Some(true) { return; }
    line("Reviewing local files for VPS staging…");
    thread::spawn(move || {
        let account = ACCOUNT.lock().expect("account lock");
        let result = account.as_ref().filter(|device| selection.matches(device))
            .ok_or("Sign in to this Classroom project again.".to_string())
            .and_then(|device| coding::plan_stage(device, &selection.id, &selection.folder));
        post(move || {
            screen(|view| view.busy = false);
            match result {
                Ok(plan) if plan.files.is_empty() => line("There are no local changes to stage."),
                Ok(plan) if approve_stage(&selection.id, &plan.files) => send_stage(selection, plan),
                Ok(_) => line("Staging cancelled. No source files were sent."),
                Err(error) => line(&error),
            }
        });
    });
}

fn send_stage(selection: SelectedProject, plan: coding::StagePlan) {
    begin("Publishing the reviewed files to private VPS staging…", move || {
        let account = ACCOUNT.lock().expect("account lock");
        let result = account.as_ref().filter(|device| selection.matches(device))
            .ok_or("Sign in to this Classroom project again.".to_string())
            .and_then(|device| coding::stage_project(device, &selection.id, &selection.folder, plan));
        post(move || match result {
            Ok(revision) => line(&format!("Staged privately as revision {revision}.")),
            Err(error) => line(&error),
        });
    });
}

fn approve_stage(project: &str, files: &[String]) -> bool {
    unsafe {
        let alert = send!(class("NSAlert\0"), "new" => Obj);
        send!(alert, "setMessageText:", (string(&format!("Stage to {project}?"))): Obj => ());
        send!(alert, "setInformativeText:", (string("Only the reviewed files below will be sent to private VPS staging.")): Obj => ());
        send!(alert, "addButtonWithTitle:", (string("Cancel")): Obj => Obj);
        send!(alert, "addButtonWithTitle:", (string("Stage files")): Obj => Obj);
        let panel = send!(class("NSScrollView\0"), "alloc" => Obj);
        let panel = send!(panel, "initWithFrame:", (rect(0.0, 0.0, 365.0, 145.0)): Rect => Obj);
        send!(panel, "setHasVerticalScroller:", (true): bool => ());
        let list = send!(class("NSTextView\0"), "alloc" => Obj);
        let list = send!(list, "initWithFrame:", (rect(0.0, 0.0, 365.0, 145.0)): Rect => Obj);
        send!(list, "setEditable:", (false): bool => ());
        send!(list, "setString:", (string(&files.join("\n"))): Obj => ());
        send!(panel, "setDocumentView:", (list): Obj => ());
        send!(alert, "setAccessoryView:", (panel): Obj => ());
        let confirmed = send!(alert, "runModal" => isize) == 1001;
        send!(list, "release" => ());
        send!(panel, "release" => ());
        send!(alert, "release" => ());
        confirmed
    }
}

extern "C" fn action(_: Obj, _: Sel, sender: Obj) {
    let tag = unsafe { send!(sender, "tag" => isize) };
    match tag {
        SIGN_IN => sign_in(false),
        SIGN_IN_PRIVATE => sign_in(true),
        SIGN_OUT => sign_out(),
        REFRESH => refresh(),
        ABOUT => show_changelog(),
        STAGE => stage(),
        WORKSPACE => open_workspace(),
        FIRST_TILE.. => {
            let index = ((tag - FIRST_TILE) / 2) as usize;
            let entry = screen(|view| view.rows.get(index).cloned()).flatten();
            if let Some(entry) = entry { open_library_app(entry, tag % 2 == 1); }
        }
        _ => {}
    }
}

extern "C" fn terminate_after_close(_: Obj, _: Sel, _: Obj) -> bool {
    true
}

extern "C" fn should_terminate(_: Obj, _: Sel, _: Obj) -> usize {
    // Require an explicit sign-out or wait for the bounded server operation on exit.
    let shared = match ACCOUNT.try_lock() {
        Ok(account) => account.as_ref().is_some_and(|device| !device.remembered()),
        Err(_) => {
            line("Finish the current action or close the active OpenCode project before quitting.");
            return 0;
        }
    };
    if shared {
        thread::spawn(|| {
            if let Ok(mut stored) = ACCOUNT.lock() {
                if let Some(device) = stored.as_mut() { let _ = identity::sign_out(device); }
                *stored = None;
            }
            post(|| unsafe {
                let app = send!(class("NSApplication\0"), "sharedApplication" => Obj);
                send!(app, "replyToApplicationShouldTerminate:", (true): bool => ());
            });
        });
        2 // NSTerminateLater
    } else {
        1 // NSTerminateNow
    }
}

fn show_changelog() {
    unsafe {
        let dialog = send!(class("NSAlert\0"), "new" => Obj);
        send!(dialog, "setMessageText:", (string(&format!("TTA Classroom {} · Preview", crate::VERSION))): Obj => ());
        send!(dialog, "setInformativeText:", (string(crate::CHANGELOG)): Obj => ());
        send!(dialog, "addButtonWithTitle:", (string("OK")): Obj => Obj);
        send!(dialog, "runModal" => isize);
        send!(dialog, "release" => ());
    }
}

unsafe fn make_screen(app: Obj) -> Result<Screen, String> {
    let controller = objc_allocateClassPair(class("NSObject\0"), c"TtaLauncherController".as_ptr(), 0);
    if controller.is_null() { return Err("Could not initialize the app window.".into()); }
    if !class_addMethod(controller, sel("takeAction:\0"), action as *const c_void, c"v@:@".as_ptr())
        || !class_addMethod(controller, sel("applicationShouldTerminateAfterLastWindowClosed:\0"),
                           terminate_after_close as *const c_void, c"B@:@".as_ptr())
        || !class_addMethod(controller, sel("applicationShouldTerminate:\0"),
                           should_terminate as *const c_void, c"Q@:@".as_ptr()) {
        return Err("Could not wire native window actions.".into());
    }
    objc_registerClassPair(controller);
    let target = send!(controller, "new" => Obj);
    send!(app, "setDelegate:", (target): Obj => ());
    let window = send!(class("NSWindow\0"), "alloc" => Obj);
    let window = send!(window, "initWithContentRect:styleMask:backing:defer:",
                       (rect(0.0, 0.0, 820.0, 575.0)): Rect, (7): usize, (2): usize, (false): bool => Obj);
    if window.is_null() { return Err("Could not create the native Classroom window.".into()); }
    send!(window, "setTitle:", (string("TTA Classroom")): Obj => ());
    send!(window, "setReleasedWhenClosed:", (false): bool => ());
    let content = send!(window, "contentView" => Obj);
    text(content, "Classroom apps", rect(22.0, 522.0, 410.0, 35.0), 29.0, true);
    text(content, &format!("{} · Native preview", crate::VERSION), rect(536.0, 531.0, 170.0, 23.0), 13.0, false);
    button(content, target, "What’s new", ABOUT, rect(699.0, 521.0, 102.0, 35.0));
    let account = text(content, "Signed out", rect(22.0, 492.0, 770.0, 25.0), 15.0, false);
    button(content, target, "Continue with Google", SIGN_IN, rect(18.0, 447.0, 182.0, 34.0));
    button(content, target, "Remember on this private Mac", SIGN_IN_PRIVATE, rect(204.0, 447.0, 234.0, 34.0));
    button(content, target, "Sign out / switch account", SIGN_OUT, rect(443.0, 447.0, 198.0, 34.0));
    button(content, target, "Refresh library", REFRESH, rect(651.0, 447.0, 148.0, 34.0));
    let catalogue = send!(class("NSScrollView\0"), "alloc" => Obj);
    let catalogue = send!(catalogue, "initWithFrame:", (rect(22.0, 57.0, 777.0, 380.0)): Rect => Obj);
    send!(catalogue, "setHasVerticalScroller:", (true): bool => ());
    send!(catalogue, "setBorderType:", (1): usize => ());
    add(content, catalogue);
    button(content, target, "Open pilot workspace", WORKSPACE, rect(448.0, 12.0, 174.0, 34.0));
    button(content, target, "Review VPS staging", STAGE, rect(628.0, 12.0, 172.0, 34.0));
    let status = text(content, "Loading the school catalogue…", rect(22.0, 18.0, 418.0, 30.0), 13.0, false);
    send!(status, "setMaximumNumberOfLines:", (2): isize => ());
    Ok(Screen {
        content: content as usize, target: target as usize, window: window as usize,
        catalogue: catalogue as usize, account: account as usize, status: status as usize,
        rows: Vec::new(), busy: false, signed_in: false, selected: None,
    })
}

unsafe fn capture_hidden(path: &str) -> Result<(), String> {
    let view = screen(|view| view.content as Obj).ok_or("No AppKit view.")?;
    let bounds = rect(0.0, 0.0, 820.0, 575.0);
    send!(view, "layoutSubtreeIfNeeded" => ());
    let snapshot = send!(view, "bitmapImageRepForCachingDisplayInRect:", (bounds): Rect => Obj);
    if snapshot.is_null() { return Err("AppKit did not return an offscreen bitmap.".into()); }
    send!(view, "cacheDisplayInRect:toBitmapImageRep:", (bounds): Rect, (snapshot): Obj => ());
    let properties = send!(class("NSDictionary\0"), "dictionary" => Obj);
    let png = send!(snapshot, "representationUsingType:properties:", (4): usize, (properties): Obj => Obj);
    if png.is_null() || !send!(png, "writeToFile:atomically:", (string(path)): Obj, (true): bool => bool) {
        return Err("Could not save the offscreen capture.".into());
    }
    Ok(())
}

pub fn run() -> Result<(), String> {
    unsafe {
        let pool = send!(class("NSAutoreleasePool\0"), "new" => Obj);
        let app = send!(class("NSApplication\0"), "sharedApplication" => Obj);
        let hidden = std::env::args().any(|arg| arg == "--smoke-hidden");
        let policy = if hidden { 2 } else { 0 }; // Prohibited / Regular
        send!(app, "setActivationPolicy:", (policy): isize => bool);
        let layout = make_screen(app)?;
        let window = layout.window as Obj;
        UI.set(Mutex::new(layout)).map_err(|_| "App window already created.")?;
        if hidden {
            render_rows(library::placeholders());
            let result = screen(|view| {
                let widgets = send!(view.content as Obj, "subviews" => Obj);
                let count = send!(widgets, "count" => usize);
                let doc = send!(view.catalogue as Obj, "documentView" => Obj);
                let rows = send!(doc, "subviews" => Obj);
                (view.rows.len(), count, send!(rows, "count" => usize))
            });
            if result != Some((6, 12, 24)) {
                return Err(format!("Unexpected hidden native controls: {result:?}"));
            }
            screen(|view| {
                let doc = send!(view.catalogue as Obj, "documentView" => Obj);
                let children = send!(doc, "subviews" => Obj);
                let open = send!(children, "objectAtIndex:", (2): usize => Obj);
                // The real native button invokes the real signed-out handler.
                open as usize
            }).map(|open| {
                send!(open as Obj, "performClick:", (std::ptr::null_mut()): Obj => ());
            });
            let denied = screen(|view| {
                let status = send!(view.status as Obj, "stringValue" => Obj);
                let value = send!(status, "UTF8String" => *const c_char);
                !value.is_null() && CStr::from_ptr(value).to_bytes().starts_with(b"Continue with Google")
            });
            if denied != Some(true) {
                return Err("Native tile handler did not enforce Google sign-in.".into());
            }
            if let Some(path) = std::env::args().skip_while(|arg| arg != "--smoke-hidden").nth(1) { capture_hidden(&path)?; }
            println!("Native AppKit window fixture: six classroom apps, 24 tile controls and twelve top-level controls. No sign-in or network calls.");
            return Ok(());
        }
        send!(window, "center" => ());
        send!(window, "makeKeyAndOrderFront:", (std::ptr::null_mut()): Obj => ());
        send!(app, "activateIgnoringOtherApps:", (true): bool => ());
        refresh();
        if !std::env::args().any(|arg| arg == "--shared") { restore(); }
        send!(app, "run" => ());
        send!(pool, "drain" => ());
        Ok(())
    }
}
