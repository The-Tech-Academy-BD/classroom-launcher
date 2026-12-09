//! AppKit window implemented in Rust. AppKit objects stay on the main thread.
use crate::{coding, identity, library, personal_library::LibraryState};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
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
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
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

unsafe fn bounds(view: Obj) -> Rect {
    #[cfg(target_arch = "x86_64")]
    {
        let mut result = std::mem::MaybeUninit::<Rect>::uninit();
        let call: unsafe extern "C" fn(*mut Rect, Obj, Sel) =
            std::mem::transmute(objc_msgSend_stret as unsafe extern "C" fn());
        call(result.as_mut_ptr(), view, sel("bounds\0"));
        result.assume_init()
    }
    #[cfg(not(target_arch = "x86_64"))]
    send!(view, "bounds" => Rect)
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
    send!(button, "setBezelStyle:", (1): usize => ());
    frame(button, bounds);
    add(container, button);
    button
}

type Event = Box<dyn FnOnce() + Send>;
static ACCOUNT: Mutex<Option<Arc<identity::NativeDevice>>> = Mutex::new(None);
static UI: OnceLock<Mutex<Screen>> = OnceLock::new();

struct Screen {
    content: usize,
    target: usize,
    window: usize,
    catalogue: usize,
    account: usize,
    account_details: usize,
    section_heading: usize,
    section_description: usize,
    store_tab: usize,
    library_tab: usize,
    section: Section,
    sign_in: usize,
    remember: usize,
    sign_out: usize,
    search: usize,
    detail: usize,
    detail_container: usize,
    result_label: usize,
    refresh_button: usize,
    project_controls: [usize; 3],
    visible: Vec<usize>,
    active_app: Option<usize>,
    query: String,
    catalogue_generation: u64,
    located: std::collections::HashMap<String, PathBuf>,
    installations: std::collections::HashMap<String, library::AppStatus>,
    library_state: Option<Arc<LibraryState>>,
    adopted: std::collections::HashSet<String>,
    icons: std::collections::HashMap<String, usize>,
    bundle_icons: std::collections::HashMap<String, (PathBuf, usize)>,
    status: usize,
    rows: Vec<library::Listing>,
    busy: bool,
    signed_in: bool,
    editor_open: bool,
    selected: Option<SelectedProject>,
}

const SIGN_IN: isize = 1;
const REMEMBER: isize = 2;
const SIGN_OUT: isize = 3;
const REFRESH: isize = 4;
const ABOUT: isize = 5;
const STAGE: isize = 6;
const WORKSPACE: isize = 7;
const STORE_TAB: isize = 14;
const LIBRARY_TAB: isize = 15;
const ADD_LIBRARY: isize = 17;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Store,
    Library,
}

struct AccountLabels {
    name: String,
    details: String,
}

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
const OPEN_APP: isize = 9;
const GET_APP: isize = 10;
const UPDATE_APP: isize = 11;
const HELP: isize = 12;
const CODING: isize = 13;
const FIRST_TILE: isize = 100;

const INK: u32 = 0x231F20;
const MUTED: u32 = 0x5B5551;
const BLUE: u32 = 0x286277;
const SIDEBAR: u32 = 0xFFFFFF;
const CANVAS: u32 = 0xFCFAF6;
const BORDER: u32 = 0xE2DBCD;

unsafe fn color(hex: u32) -> Obj {
    let channel = |shift: u32| f64::from((hex >> shift) & 255) / 255.0;
    send!(class("NSColor\0"), "colorWithSRGBRed:green:blue:alpha:",
          (channel(16)): f64, (channel(8)): f64, (channel(0)): f64, (1.0): f64 => Obj)
}

unsafe fn label(container: Obj, value: &str, bounds: Rect, size: f64, bold: bool, tint: u32) -> Obj {
    let label = text(container, value, bounds, size, bold);
    send!(label, "setTextColor:", (color(tint)): Obj => ());
    label
}

unsafe fn box_view(parent: Obj, bounds: Rect, fill: u32, stroke: u32, radius: f64) -> Obj {
    let surface = send!(class("NSBox\0"), "alloc" => Obj);
    let surface = send!(surface, "initWithFrame:", (bounds): Rect => Obj);
    send!(surface, "setBoxType:", (4): usize => ());
    #[repr(C)]
    struct Size { width: f64, height: f64 }
    send!(surface, "setContentViewMargins:", (Size { width: 0.0, height: 0.0 }): Size => ());
    send!(surface, "setTitlePosition:", (0): usize => ());
    send!(surface, "setBorderType:", (1): usize => ());
    send!(surface, "setBorderColor:", (color(stroke)): Obj => ());
    send!(surface, "setFillColor:", (color(fill)): Obj => ());
    send!(surface, "setCornerRadius:", (radius): f64 => ());
    add(parent, surface);
    send!(surface, "release" => ());
    surface
}

unsafe fn resizing(view: Obj, mask: usize) -> Obj {
    send!(view, "setAutoresizingMask:", (mask): usize => ());
    view
}

unsafe fn primary(parent: Obj, target: Obj, title: &str, id: isize, bounds: Rect) -> Obj {
    let widget = button(parent, target, title, id, bounds);
    style_button(widget, title, true);
    widget
}

unsafe fn style_button(widget: Obj, title: &str, selected: bool) {
    send!(widget, "setBordered:", (!selected): bool => ());
    send!(widget, "setWantsLayer:", (true): bool => ());
    let layer = send!(widget, "layer" => Obj);
    let tint = if selected { send!(color(BLUE), "CGColor" => Obj) } else { std::ptr::null_mut() };
    send!(layer, "setBackgroundColor:", (tint): Obj => ());
    send!(layer, "setCornerRadius:", (8.0): f64 => ());
    let attrs = send!(class("NSMutableDictionary\0"), "dictionary" => Obj);
    let base = send!(class("NSFont\0"), "boldSystemFontOfSize:", (13.0): f64 => Obj);
    send!(attrs, "setObject:forKey:", (color(if selected { 0xFFFFFF } else { INK })): Obj, (string("NSColor")): Obj => ());
    send!(attrs, "setObject:forKey:", (base): Obj, (string("NSFont")): Obj => ());
    let title = send!(send!(class("NSAttributedString\0"), "alloc" => Obj),
        "initWithString:attributes:", (string(title)): Obj, (attrs): Obj => Obj);
    send!(widget, "setAttributedTitle:", (title): Obj => ());
    send!(title, "release" => ());
}

unsafe fn hide(view: usize, hidden: bool) {
    send!(view as Obj, "setHidden:", (hidden): bool => ());
}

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

fn account_changed(value: Option<AccountLabels>) {
    screen(|view| unsafe {
        view.signed_in = value.is_some();
        if value.is_none() {
            view.selected = None;
            view.active_app = None;
            view.section = Section::Store;
            view.rows.clear();
            view.located.clear();
            view.installations.clear();
            clear_bundle_icons(view);
            view.library_state = None;
            view.adopted.clear();
            view.query.clear();
            send!(view.search as Obj, "setStringValue:", (string("")): Obj => ());
            send!(view.remember as Obj, "setState:", (0): isize => ());
        }
        hide(view.sign_in, view.signed_in);
        hide(view.remember, view.signed_in);
        hide(view.sign_out, !view.signed_in);
        hide(view.refresh_button, !view.signed_in);
        hide(view.store_tab, !view.signed_in);
        hide(view.library_tab, !view.signed_in);
        hide(view.search, !view.signed_in);
        hide(view.result_label, !view.signed_in);
        for control in view.project_controls {
            hide(control, !view.signed_in);
        }
        draw_catalogue(view);
        let name = value.as_ref().map_or("Signed out", |labels| labels.name.as_str());
        let details = value.as_ref().map_or("", |labels| labels.details.as_str());
        send!(view.account as Obj, "setStringValue:", (string(name)): Obj => ());
        send!(view.account as Obj, "setToolTip:", (if value.is_some() { string(name) } else { std::ptr::null_mut() }): Obj => ());
        send!(view.account_details as Obj, "setStringValue:", (string(details)): Obj => ());
    });
}

fn labelled(device: &identity::NativeDevice) -> AccountLabels {
    let role = match device.role() {
        identity::Role::Staff => "Staff",
        identity::Role::Student => "Student",
    };
    let profile = device.profile().ok();
    let name = profile.as_ref().and_then(|details| details.display_name.as_deref()).unwrap_or(role);
    let details = match profile.as_ref().and_then(|details| details.student_id.as_deref()) {
        Some(student_id) if device.role() == identity::Role::Student => format!("Student ID {student_id}"),
        _ => format!("{role} · {}", if device.remembered() { "Private Mac" } else { "Shared session" }),
    };
    AccountLabels { name: name.into(), details }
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
    if screen(|view| view.editor_open) == Some(true) {
        line("Close the previous OpenCode window before changing accounts.");
        return;
    }
    if ACCOUNT.try_lock().map_or(true, |account| account.is_some()) {
        line("Complete Sign out before switching your Classroom account.");
        return;
    }
    begin("Continue with your enrolled Google account in the browser.", move || {
        match identity::sign_in(remember, open_url) {
            Ok(device) => {
                let label = labelled(&device);
                *ACCOUNT.lock().expect("account lock") = Some(Arc::new(device));
                post(move || { account_changed(Some(label)); refresh(); });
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
                *ACCOUNT.lock().expect("account lock") = Some(Arc::new(device));
                post(move || { account_changed(Some(label)); refresh(); });
            }
            Ok(None) => post(|| line("Continue with Google to use the app library.")),
            Err(_) => post(|| line("Saved access is unavailable. Continue with Google when ready.")),
        }
    });
}

fn sign_out() {
    begin("Signing out…", || {
        let mut slot = ACCOUNT.lock().expect("account lock");
        let result = slot.as_deref().map(identity::sign_out).unwrap_or(Ok(()));
        if result.is_ok() { *slot = None; }
        post(move || match result {
            Ok(()) => {
                account_changed(None);
                if screen(|view| view.editor_open) == Some(true) {
                    line("Signed out. Close OpenCode before switching accounts.");
                } else { line("Signed out."); }
            }
            Err(error) => {
                account_changed(None);
                line(&format!("{error} Local access is closed. Retry Sign out."));
            }
        });
    });
}

fn refresh() {
    let Some(owner) = screen(|view| {
        view.catalogue_generation += 1;
        view.catalogue_generation
    }) else { return; };
    let account = ACCOUNT.lock().ok().and_then(|slot| slot.clone());
    let (located, existing_library) = screen(|view| (view.located.clone(), view.library_state.clone())).unwrap_or_default();
    thread::spawn(move || {
        let result = load_catalogue(account.as_deref()).map(|rows| {
            let state = existing_library.or_else(|| {
                account.as_deref().and_then(|device| LibraryState::open(device).ok()).map(Arc::new)
            });
            let manifest = state.as_deref();
            let mut adopted = std::collections::HashSet::new();
            let installations = rows.iter().map(|app| {
                let saved = manifest.and_then(|manifest| manifest.path(app));
                if saved.is_some() { adopted.insert(app.id.clone()); }
                let found = saved.or_else(|| {
                    located.get(&app.id).and_then(|path| library::safe_executable(app, path).ok())
                });
                let status = if found.is_some() {
                    library::status_for_path(app, found)
                } else {
                    library::app_status(app)
                };
                (app.id.clone(), status)
            }).collect();
            (rows, installations, state, adopted)
        });
        post(move || {
            if screen(|view| view.catalogue_generation) != Some(owner) { return; }
            let current = ACCOUNT.lock().ok().and_then(|slot| slot.clone());
            if !match (&account, &current) {
                (Some(previous), Some(current)) => Arc::ptr_eq(previous, current),
                (None, None) => true,
                _ => false,
            } {
                return;
            }
            match result {
                Ok((rows, installations, state, adopted)) => {
                    let can_save = state.is_some();
                    screen(|view| {
                        view.library_state = state;
                        view.adopted = adopted;
                    });
                    render_rows(rows, installations);
                    line(if current.is_none() { "Sign in to browse the TTA Store." }
                         else if can_save { "Choose a classroom app." }
                         else { "Could not load My Library. Refresh to try again." });
                }
                Err(error) => {
                    render_rows(Vec::new(), Default::default());
                    line(&error);
                }
            }
        });
    });
}

fn load_catalogue(account: Option<&identity::NativeDevice>) -> Result<Vec<library::Listing>, String> {
    account.map_or_else(|| Ok(Vec::new()), library::store_entries)
}

fn render_rows(rows: Vec<library::Listing>, installations: std::collections::HashMap<String, library::AppStatus>) {
    screen(|view| unsafe {
        let previous = view.active_app.and_then(|index| view.rows.get(index)).map(|app| &app.id);
        view.active_app = previous.and_then(|id| rows.iter().position(|app| &app.id == id));
        view.rows = rows;
        view.installations = installations;
        refresh_bundle_icons(view);
        draw_catalogue(view);
    });
}

fn choose_section(section: Section) {
    screen(|view| unsafe {
        if !view.signed_in || view.section == section { return; }
        view.section = section;
        view.query.clear();
        send!(view.search as Obj, "setStringValue:", (string("")): Obj => ());
        draw_catalogue(view);
        scroll_from_top(view.catalogue as Obj, 0.0);
    });
}

fn installed(view: &Screen, id: &str) -> bool {
    view.installations.get(id).is_some_and(|status| status.path.is_some())
}

unsafe fn clear_bundle_icons(view: &mut Screen) {
    for (_, (_, icon)) in view.bundle_icons.drain() {
        send!(icon as Obj, "release" => ());
    }
}

unsafe fn refresh_bundle_icons(view: &mut Screen) {
    let previously = std::mem::take(&mut view.bundle_icons);
    let mut stale = previously;
    for app in &view.rows {
        if view.icons.contains_key(&app.id) { continue; }
        let Some(path) = view.installations.get(&app.id).and_then(|status| status.path.as_ref()) else { continue; };
        let Some(display) = path.to_str() else { continue; };
        let existing = stale.remove(&app.id);
        if let Some((old_path, icon)) = existing {
            if old_path == *path {
                view.bundle_icons.insert(app.id.clone(), (old_path, icon));
                continue;
            }
            send!(icon as Obj, "release" => ());
        }
        let workspace = send!(class("NSWorkspace\0"), "sharedWorkspace" => Obj);
        let icon = send!(workspace, "iconForFile:", (string(display)): Obj => Obj);
        if !icon.is_null() {
            send!(icon, "retain" => Obj);
            view.bundle_icons.insert(app.id.clone(), (path.clone(), icon as usize));
        }
    }
    for (_, (_, icon)) in stale {
        send!(icon as Obj, "release" => ());
    }
}

unsafe fn app_icon(view: &Screen, app: &library::Listing) -> Obj {
    if let Some(icon) = view.icons.get(&app.id) {
        return *icon as Obj;
    }
    if let Some((_, icon)) = view.bundle_icons.get(&app.id) {
        return *icon as Obj;
    }
    send!(class("NSImage\0"), "imageWithSystemSymbolName:accessibilityDescription:",
          (string("app.dashed")): Obj, (string("Application")): Obj => Obj)
}

fn remember_library_app(
    item: library::Listing,
    path: PathBuf,
    installed: library::AppStatus,
    opened: bool,
) {
    let device = ACCOUNT.lock().ok().and_then(|account| account.clone());
    let state = screen(|view| {
        let current = view.rows.iter().any(|entry| entry.id == item.id);
        (view.signed_in && current).then(|| view.library_state.clone()).flatten()
    }).flatten();
    let Some((device, state)) = device.zip(state) else {
        line(if opened { "Application opened. My Library is unavailable." } else { "My Library is unavailable." });
        return;
    };
    std::thread::spawn(move || {
        let saved = if opened {
            state.remember_detected(&device, &item, &path)
        } else {
            verified_listing(&item).and_then(|_| {
                if item.id == "opencode" { verify_editor_publisher(&path)?; }
                state.remember_detected(&device, &item, &path)
            })
        };
        post(move || {
            let same_account = ACCOUNT.lock().ok().and_then(|slot| slot.clone())
                .is_some_and(|current| Arc::ptr_eq(&current, &device) && current.active());
            if !same_account { return; }
            let success = saved.is_ok();
            screen(|view| unsafe {
                if !view.rows.iter().any(|entry| entry.id == item.id) { return; }
                view.located.insert(item.id.clone(), path);
                view.installations.insert(item.id.clone(), installed);
                if success {
                    view.catalogue_generation += 1;
                    view.adopted.insert(item.id);
                }
                refresh_bundle_icons(view);
                draw_catalogue(view);
            });
            match saved {
                Ok(()) => line(if opened { "Application opened. Available in My Library." } else { "Added to My Library." }),
                Err(error) if !opened => line(&error),
                Err(_) => line("Application opened. Could not save it to My Library."),
            }
        });
    });
}

unsafe fn draw_catalogue(view: &mut Screen) {
    let in_library = view.section == Section::Library;
    style_button(view.store_tab as Obj, "TTA Store", !in_library);
    style_button(view.library_tab as Obj, "My Library", in_library);
    let (heading, description, prompt) = if in_library {
        ("My Library", "Open your classroom apps installed on this Mac.", "Search installed apps")
    } else {
        ("TTA Store", "Discover school-approved apps for your Mac.", "Search the TTA Store")
    };
    send!(view.section_heading as Obj, "setStringValue:", (string(heading)): Obj => ());
    send!(view.section_description as Obj, "setStringValue:", (string(description)): Obj => ());
    send!(view.search as Obj, "setPlaceholderString:", (string(prompt)): Obj => ());
    view.visible = view.rows.iter().enumerate().filter_map(|(index, app)| {
        let in_section = !in_library || (view.adopted.contains(&app.id) && installed(view, &app.id));
        (in_section && library::matches_search(app, &view.query)).then_some(index)
    }).collect();
    if !view.active_app.is_some_and(|i| view.visible.contains(&i)) {
        view.active_app = view.visible.first().copied();
    }

    let scroll = view.catalogue as Obj;
    let scroll_bounds = bounds(scroll);
    // Reserve the legacy scrollbar’s gutter even before AppKit lays out the new document.
    let width = scroll_bounds.width - 19.0;
    let height = (view.visible.len() as f64 * 59.0 + 6.0).max(scroll_bounds.height);
    let panel = send!(send!(class("NSView\0"), "alloc" => Obj), "initWithFrame:",
                      (rect(0.0, 0.0, width, height)): Rect => Obj);
    for (slot, index) in view.visible.iter().copied().enumerate() {
        let app = &view.rows[index];
        let y = height - 59.0 * (slot + 1) as f64;
        let selected = view.active_app == Some(index);
        let surface = box_view(panel, rect(2.0, y, width - 5.0, 53.0),
                               if selected { 0xFFF6CF } else { 0xFFFFFF },
                               if selected { 0xD4B74A } else { BORDER }, 10.0);
        let content = send!(surface, "contentView" => Obj);
        let badge = box_view(content, rect(12.0, 9.0, 37.0, 36.0), 0xE5F2F1, 0xE5F2F1, 8.0);
        let badge = send!(badge, "contentView" => Obj);
        let icon = app_icon(view, app);
        let image = send!(send!(class("NSImageView\0"), "alloc" => Obj),
            "initWithFrame:", (rect(4.0, 4.0, 29.0, 28.0)): Rect => Obj);
        send!(image, "setImage:", (icon): Obj => ());
        send!(image, "setImageScaling:", (3): usize => ());
        add(badge, image);
        send!(image, "release" => ());
        let installed = view.installations.get(&app.id).is_some_and(|status| status.path.is_some());
        let title_width = width - if installed { 204.0 } else { 143.0 };
        let title = label(content, &app.title, rect(59.0, 27.0, title_width, 20.0), 15.0, true, INK);
        send!(title, "setLineBreakMode:", (4): isize => ());
        send!(title, "setToolTip:", (string(&app.title)): Obj => ());
        let caption = label(content, &app.description, rect(59.0, 6.0, title_width, 18.0), 12.0, false, MUTED);
        send!(caption, "setLineBreakMode:", (4): isize => ());
        let tag = FIRST_TILE + 2 * index as isize;
        button(content, view.target as Obj, "Details", tag,
               rect(width - 83.0, 13.0, 69.0, 28.0));
        if installed {
            primary(content, view.target as Obj, "Open", tag + 1,
                    rect(width - 139.0, 13.0, 53.0, 28.0));
        }
    }
    if view.visible.is_empty() {
        let (headline, help) = if !view.signed_in {
            ("Sign in to Classroom", "Use your enrolled Google account to see your classroom apps.")
        } else if !view.query.trim().is_empty() {
            ("No matching apps", "Try a different app name or keyword.")
        } else if in_library {
            ("No apps in My Library", "Open an installed app from the TTA Store to add it here.")
        } else {
            ("No apps available", "Refresh the TTA Store or check your connection.")
        };
        label(panel, headline, rect(14.0, height - 46.0, width - 28.0, 23.0), 17.0, true, INK);
        let text = label(panel, help, rect(14.0, height - 91.0, width - 28.0, 39.0), 13.0, false, MUTED);
        let cell = send!(text, "cell" => Obj);
        send!(cell, "setWraps:", (true): bool => ());
        send!(text, "setMaximumNumberOfLines:", (2): isize => ());
        if in_library && view.signed_in && view.query.trim().is_empty() {
            primary(panel, view.target as Obj, "Browse TTA Store", STORE_TAB,
                rect(14.0, height - 133.0, 152.0, 32.0));
        }
    }
    let clip = send!(scroll, "contentView" => Obj);
    let was_panel = send!(scroll, "documentView" => Obj);
    let previous_scroll = if was_panel.is_null() { 0.0 } else {
        let position = bounds(clip);
        let previous = bounds(was_panel);
        (previous.height - position.height - position.y).max(0.0)
    };
    send!(scroll, "setDocumentView:", (panel): Obj => ());
    send!(panel, "release" => ());
    scroll_from_top(scroll, previous_scroll);
    let total = format!("{} {}", view.visible.len(), if view.visible.len() == 1 { "app" } else { "apps" });
    send!(view.result_label as Obj, "setStringValue:", (string(&total)): Obj => ());
    hide(view.detail_container, !view.signed_in || view.active_app.is_none());
    draw_detail(view);
}

unsafe fn scroll_from_top(scroll: Obj, offset: f64) {
    #[repr(C)]
    struct Point { x: f64, y: f64 }
    let document = send!(scroll, "documentView" => Obj);
    if document.is_null() { return; }
    let clip = send!(scroll, "contentView" => Obj);
    let y = (bounds(document).height - bounds(clip).height - offset).max(0.0);
    send!(clip, "scrollToPoint:", (Point { x: 0.0, y }): Point => ());
    send!(scroll, "reflectScrolledClipView:", (clip): Obj => ());
}

unsafe fn draw_detail(view: &Screen) {
    let body = view.detail as Obj;
    let children = send!(body, "subviews" => Obj);
    let children = send!(children, "copy" => Obj);
    for index in 0..send!(children, "count" => usize) {
        let child = send!(children, "objectAtIndex:", (index): usize => Obj);
        send!(child, "removeFromSuperview" => ());
    }
    send!(children, "release" => ());
    let height = bounds(body).height;
    let full = bounds(body).width;
    let top = height - 30.0;
    label(body, "APP DETAILS", rect(19.0, top, full - 39.0, 16.0), 11.0, true, BLUE);
    let Some(app) = view.active_app.and_then(|index| view.rows.get(index)) else {
        label(body, "Select an app", rect(19.0, top - 44.0, full - 39.0, 34.0), 25.0, true, INK);
        label(body, "See versions and publisher downloads.", rect(19.0, top - 76.0, full - 38.0, 24.0), 13.0, false, MUTED);
        return;
    };
    label(body, &app.title, rect(19.0, top - 44.0, full - 39.0, 33.0), 24.0, true, INK);
    let description = label(body, &app.description, rect(19.0, top - 91.0, full - 39.0, 37.0), 14.0, false, MUTED);
    let cell = send!(description, "cell" => Obj);
    send!(cell, "setWraps:", (true): bool => ());
    send!(description, "setMaximumNumberOfLines:", (2): isize => ());
    let Some(install) = view.installations.get(&app.id) else { return; };
    let state = match (&install.path, &install.installed_version) {
        (None, _) => "App not found on this Mac".into(),
        (Some(_), Some(version)) => format!("Installed · {version}"),
        (Some(_), None) => "Installed · Version unavailable".into(),
    };
    label(body, &state, rect(19.0, top - 136.0, full - 39.0, 24.0), 13.0, true, INK);
    if install.update_available {
        if let Some(latest) = &install.latest_version {
            label(body, &format!("Version {latest} is available"), rect(19.0, top - 158.0, full - 39.0, 21.0), 12.0, false, BLUE);
        }
    }
    if install.path.is_some() {
        primary(body, view.target as Obj, "Open", OPEN_APP, rect(14.0, top - 197.0, 114.0, 35.0));
        if install.update_available {
            button(body, view.target as Obj, "Update", UPDATE_APP, rect(133.0, top - 197.0, 115.0, 35.0));
        }
    } else {
        primary(body, view.target as Obj, "Get app", GET_APP, rect(14.0, top - 197.0, 114.0, 35.0));
        button(body, view.target as Obj, "Locate app…", OPEN_APP, rect(133.0, top - 197.0, 115.0, 35.0));
    }
    if app.id == "opencode" {
        let divider = box_view(body, rect(19.0, top - 215.0, full - 39.0, 1.0), BORDER, BORDER, 0.0);
        send!(divider, "setBorderWidth:", (0.0): f64 => ());
        button(body, view.target as Obj, "Coding workspace…", CODING, rect(14.0, top - 261.0, 202.0, 35.0));
        label(body, "Edit and test in a local folder.", rect(19.0, top - 285.0, full - 39.0, 21.0), 13.0, false, MUTED);
        label(body, "Choose when to stage a VPS preview.", rect(19.0, top - 308.0, full - 39.0, 21.0), 13.0, false, MUTED);
    }
    if view.section == Section::Store && install.path.is_some() && !view.adopted.contains(&app.id) {
        let y = top - if app.id == "opencode" { 344.0 } else { 243.0 };
        button(body, view.target as Obj, "Add to My Library", ADD_LIBRARY, rect(14.0, y.max(8.0), 172.0, 32.0));
    }
}

extern "C" fn search_changed(_: Obj, _: Sel, notification: Obj) {
    let field = unsafe { send!(notification, "object" => Obj) };
    change_search(field);
}

extern "C" fn submit_search(_: Obj, _: Sel, field: Obj) {
    change_search(field);
}

fn change_search(field: Obj) {
    screen(|view| unsafe {
        if view.search != field as usize { return; }
        let value = send!(field, "stringValue" => Obj);
        let bytes = send!(value, "UTF8String" => *const c_char);
        if bytes.is_null() { return; }
        view.query = CStr::from_ptr(bytes).to_string_lossy().to_lowercase();
        draw_catalogue(view);
    });
}

extern "C" fn resized(_: Obj, _: Sel, _: Obj) {
    screen(|view| unsafe {
        draw_catalogue(view);
        scroll_from_top(view.catalogue as Obj, 0.0);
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
    library::refresh_store_listing(device, item)
}

fn mac_publisher(app: &library::Listing) -> &str {
    match app.id.as_str() {
        "opencode" => "https://github.com/anomalyco/opencode/releases/tag/v2.4.6",
        "vscode" => "https://code.visualstudio.com/Download",
        "blender" => "https://www.blender.org/download/",
        "arduino" => "https://www.arduino.cc/en/software/",
        "processing" => "https://processing.org/download/",
        "godot" => "https://godotengine.org/download/macos/",
        _ => &app.publisher_url,
    }
}

fn installed_location(view: &Screen, item: &library::Listing) -> Option<PathBuf> {
    view.located.get(&item.id).and_then(|path| library::safe_executable(item, path).ok())
        .or_else(|| library::discover(item))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryAction { Open, Get, Update }

fn open_library_app(item: library::Listing, action: LibraryAction) {
    if screen(|view| view.signed_in) != Some(true) {
        line("Continue with Google before opening an app.");
        return;
    }
    if action != LibraryAction::Open {
        let installed = screen(|view| installed_location(view, &item)).flatten();
        begin("Checking the publisher…", move || {
            let result = verified_listing(&item).and_then(|item| {
                if action == LibraryAction::Update {
                    if !library::status_for_path(&item, installed).update_available {
                        return Err("No newer version is confirmed. Refresh the library.".into());
                    }
                    open_url(library::update_publisher(&item))
                } else {
                    open_url(mac_publisher(&item))
                }
            });
            post(move || line(result.err().as_deref().unwrap_or("Publisher page opened.")));
        });
        return;
    }
    let found = screen(|view| installed_location(view, &item)).flatten();
    let discovered = found.as_ref().is_some_and(|path| library::discover(&item).as_ref() == Some(path));
    let Some(path) = found.or_else(|| choose_location("Choose application", false, None)) else {
        line("No application selected. Choose Get app for the publisher download.");
        return;
    };
    begin("Checking the installed application…", move || {
        let verified = verified_listing(&item).and_then(|item| {
            let path = library::safe_executable(&item, &path)?;
            let direct = if item.id == "opencode" {
                open_official_editor(&path)?;
                true
            } else {
                discovered && library::verified_direct_open(&item, &path)
            };
            if direct && item.id != "opencode" {
                library::open_program(&item, &path)?;
            }
            let installed = library::status_for_path(&item, Some(path.clone()));
            Ok((item, path, installed, direct))
        });
        post(move || match verified {
            Ok((item, path, installed, direct)) => {
                let result = if direct {
                    Ok(())
                } else if confirm("Open installed application?",
                    &format!("Open {} from this location?\n\n{}", item.title, path.display()), "Open") {
                    library::open_program(&item, &path)
                } else {
                    return;
                };
                if result.is_ok() {
                    remember_library_app(item, path, installed, true);
                } else {
                    line(result.err().as_deref().unwrap_or("Could not open the application."));
                }
            }
            Err(error) => line(&error),
        });
    });
}

fn open_coding(item: library::Listing) {
    if screen(|view| view.editor_open) == Some(true) {
        line("Return to the current OpenCode window, or close it to open another.");
        return;
    }
    if screen(|view| {
        if view.busy { return false; }
        view.busy = true;
        true
    }) != Some(true) { return; }
    line("Checking your assigned coding workspaces…");
    thread::spawn(move || {
        let account = ACCOUNT.lock().expect("account lock");
        let result = account.as_ref().ok_or("Sign in first.".to_string()).and_then(|device| {
            library::refresh_store_listing(device, &item)?;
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
    if screen(|view| {
        if view.busy || view.editor_open { return false; }
        view.busy = true;
        true
    }) != Some(true) { return; }
    line("Starting OpenCode with your granted project…");
    thread::spawn(move || {
        let device = ACCOUNT.lock().ok().and_then(|account| account.clone());
        let mut started = false;
        let result = device.ok_or("Sign in first.".to_owned()).and_then(|device| {
            let command = checked_editor(&executable)?;
            let selection = SelectedProject { role: device.role(), seat: device.seat().into(),
                                              id: project.id.clone(), folder: folder.clone() };
            coding::launch_project(&device, project, folder, command, route.as_deref(), || {
                started = true;
                post(move || {
                    screen(|view| {
                        view.busy = false;
                        view.editor_open = true;
                        view.selected = Some(selection);
                    });
                    line("OpenCode is open. You can still use the Classroom library.");
                });
            })
        });
        post(move || {
            let idle = screen(|view| {
                view.editor_open = false;
                if !started { view.busy = false; }
                !view.busy
            }) == Some(true);
            if idle {
                match result {
                    Ok(()) => line("OpenCode closed. Your project files are saved locally."),
                    Err(error) => line(&error),
                }
            }
        });
    });
}

fn verify_editor_publisher(executable: &Path) -> Result<(), String> {
    let check = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", r#"-R=identifier "ai.opencode.desktop" and anchor apple generic and certificate leaf[subject.OU] = "5NZ4Q7NXJ4""#])
        .arg(executable).output().map_err(|_| "macOS could not verify the OpenCode publisher.")?;
    if !check.status.success() {
        return Err("macOS did not verify this OpenCode installation. Install the approved copy from its publisher.".into());
    }
    Ok(())
}

fn open_official_editor(executable: &Path) -> Result<(), String> {
    verify_editor_publisher(executable)?;
    let opened = std::process::Command::new("/usr/bin/open").arg(executable).status()
        .map_err(|_| "macOS could not open the verified OpenCode installation.")?;
    if opened.success() { Ok(()) } else { Err("macOS could not open the verified OpenCode installation.".into()) }
}

fn checked_editor(executable: &Path) -> Result<PathBuf, String> {
    verify_editor_publisher(executable)?;
    let info = executable.join("Contents/Info.plist");
    let version = std::process::Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print CFBundleShortVersionString"]).arg(info).output()
        .map_err(|_| "Could not read the installed OpenCode version.")?;
    if !version.status.success() || !matches!(String::from_utf8_lossy(&version.stdout).trim(), "2.4.5" | "2.4.6") {
        return Err("The Classroom coding workspace supports OpenCode Desktop 2.4.5 or 2.4.6. Use Open to start a different verified release.".into());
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
        line("Open a local coding project before reviewing staging.");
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
    if tag != ABOUT && screen(|view| view.busy) == Some(true) { return; }
    match tag {
        SIGN_IN => {
            let remember = screen(|view| unsafe { send!(view.remember as Obj, "state" => isize) == 1 }).unwrap_or(false);
            sign_in(remember);
        }
        SIGN_OUT => sign_out(),
        REFRESH => refresh(),
        ABOUT => show_changelog(),
        HELP => {
            if let Err(error) = open_url("https://pilot.thetechacademy.net/ct183/desktop/") {
                line(&error);
            }
        }
        STAGE => stage(),
        WORKSPACE => open_workspace(),
        STORE_TAB => choose_section(Section::Store),
        LIBRARY_TAB => choose_section(Section::Library),
        ADD_LIBRARY => {
            let choice = screen(|view| {
                let app = view.rows.get(view.active_app?)?;
                let install = view.installations.get(&app.id)?;
                Some((app.clone(), install.path.as_ref()?.clone(), install.clone()))
            }).flatten();
            if let Some((app, path, install)) = choice {
                line("Checking this installed application…");
                remember_library_app(app, path, install, false);
            }
        }
        CODING => {
            let entry = screen(|view| view.active_app.and_then(|index| view.rows.get(index)).cloned()).flatten();
            if let Some(entry) = entry.filter(|item| item.id == "opencode") {
                open_coding(entry);
            }
        }
        OPEN_APP | GET_APP | UPDATE_APP => {
            let entry = screen(|view| view.active_app.and_then(|index| view.rows.get(index)).cloned()).flatten();
            if let Some(entry) = entry {
                let action = match tag {
                    OPEN_APP => LibraryAction::Open,
                    GET_APP => LibraryAction::Get,
                    _ => LibraryAction::Update,
                };
                open_library_app(entry, action);
            }
        }
        FIRST_TILE.. => {
            let index = ((tag - FIRST_TILE) / 2) as usize;
            if (tag - FIRST_TILE) % 2 == 0 {
                screen(|view| unsafe {
                    if view.visible.contains(&index) {
                        view.active_app = Some(index);
                        draw_catalogue(view);
                    }
                });
            } else {
                let entry = screen(|view| {
                    if !view.visible.contains(&index) { return None; }
                    view.rows.get(index).cloned()
                }).flatten();
                if let Some(entry) = entry {
                    open_library_app(entry, LibraryAction::Open);
                }
            }
        }
        _ => {}
    }
}

extern "C" fn terminate_after_close(_: Obj, _: Sel, _: Obj) -> bool {
    true
}

extern "C" fn should_terminate(_: Obj, _: Sel, _: Obj) -> usize {
    if screen(|view| view.busy || view.editor_open) == Some(true) {
        line("Finish the current operation or close OpenCode before quitting Classroom.");
        return 0;
    }
    // Protect the bridge and revoke any shared approval before terminating.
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
                if let Some(device) = stored.as_deref() { let _ = identity::sign_out(device); }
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

fn confirm(title: &str, detail: &str, action: &str) -> bool {
    unsafe {
        let dialog = send!(class("NSAlert\0"), "new" => Obj);
        send!(dialog, "setMessageText:", (string(title)): Obj => ());
        send!(dialog, "setInformativeText:", (string(detail)): Obj => ());
        send!(dialog, "addButtonWithTitle:", (string(action)): Obj => ());
        send!(dialog, "addButtonWithTitle:", (string("Cancel")): Obj => ());
        let approved = send!(dialog, "runModal" => isize) == 1000;
        send!(dialog, "release" => ());
        approved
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
        || !class_addMethod(controller, sel("controlTextDidChange:\0"), search_changed as *const c_void, c"v@:@".as_ptr())
        || !class_addMethod(controller, sel("submitSearch:\0"), submit_search as *const c_void, c"v@:@".as_ptr())
        || !class_addMethod(controller, sel("windowDidResize:\0"), resized as *const c_void, c"v@:@".as_ptr())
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
                       (rect(0.0, 0.0, 1016.0, 665.0)): Rect, (15): usize, (2): usize, (false): bool => Obj);
    if window.is_null() { return Err("Could not create the native Classroom window.".into()); }
    send!(window, "setTitle:", (string("TTA Classroom")): Obj => ());
    send!(window, "setReleasedWhenClosed:", (false): bool => ());
    #[repr(C)]
    struct Size { width: f64, height: f64 }
    send!(window, "setContentMinSize:", (Size { width: 900.0, height: 580.0 }): Size => ());
    send!(window, "setDelegate:", (target): Obj => ());
    send!(window, "setBackgroundColor:", (color(CANVAS)): Obj => ());
    let content = send!(window, "contentView" => Obj);
    let mut icons = std::collections::HashMap::new();
    for id in ["opencode", "vscode", "blender", "arduino", "processing", "godot"] {
        if let Some(png) = crate::app_icons::png(id) {
            let data = send!(class("NSData\0"), "dataWithBytes:length:",
                            (png.as_ptr()): *const u8, (png.len()): usize => Obj);
            let icon = send!(send!(class("NSImage\0"), "alloc" => Obj), "initWithData:", (data): Obj => Obj);
            if !icon.is_null() { icons.insert(id.to_owned(), icon as usize); }
        }
    }
    send!(content, "setWantsLayer:", (true): bool => ());
    let layer = send!(content, "layer" => Obj);
    let canvas_color = send!(color(CANVAS), "CGColor" => Obj);
    send!(layer, "setBackgroundColor:", (canvas_color): Obj => ());
    let appearance = send!(class("NSAppearance\0"), "appearanceNamed:", (string("NSAppearanceNameAqua")): Obj => Obj);
    send!(window, "setAppearance:", (appearance): Obj => ());
    let sidebar = resizing(box_view(content, rect(0.0, 0.0, 230.0, 665.0), SIDEBAR, SIDEBAR, 0.0), 16);
    let side = send!(sidebar, "contentView" => Obj);
    let logo = include_bytes!("../assets/tta-logo.png");
    let data = send!(class("NSData\0"), "dataWithBytes:length:",
                    (logo.as_ptr()): *const u8, (logo.len()): usize => Obj);
    let image = send!(send!(class("NSImage\0"), "alloc" => Obj), "initWithData:", (data): Obj => Obj);
    let image_view = send!(send!(class("NSImageView\0"), "alloc" => Obj),
        "initWithFrame:", (rect(20.0, 562.0, 183.0, 77.0)): Rect => Obj);
    send!(image_view, "setImage:", (image): Obj => ());
    send!(image_view, "setImageScaling:", (3): usize => ());
    send!(image_view, "setAccessibilityLabel:", (string("The Tech Academy")): Obj => ());
    resizing(image_view, 8);
    add(side, image_view);
    send!(image_view, "release" => ());
    send!(image, "release" => ());
    resizing(label(side, "ACCOUNT", rect(20.0, 524.0, 183.0, 17.0), 11.0, true, BLUE), 8);
    let account = resizing(label(side, "Signed out", rect(20.0, 491.0, 188.0, 25.0), 15.0, true, INK), 8);
    send!(account, "setLineBreakMode:", (4): isize => ());
    let account_details = resizing(label(side, "", rect(20.0, 467.0, 188.0, 22.0), 12.0, false, MUTED), 8);
    send!(account_details, "setLineBreakMode:", (4): isize => ());
    let sign_in = resizing(primary(side, target, "Continue with Google", SIGN_IN, rect(15.0, 445.0, 199.0, 36.0)), 8);
    let remember = resizing(button(side, target, "Remember this private Mac", REMEMBER,
                                  rect(18.0, 414.0, 200.0, 27.0)), 8);
    send!(remember, "setButtonType:", (3): usize => ());
    let sign_out = resizing(button(side, target, "Sign out / switch account", SIGN_OUT,
                                  rect(15.0, 428.0, 199.0, 36.0)), 8);
    hide(sign_out as usize, true);
    let project_label = resizing(label(side, "PROJECTS", rect(20.0, 365.0, 183.0, 17.0), 11.0, true, BLUE), 8);
    let project_button = resizing(button(side, target, "Open pilot workspace", WORKSPACE, rect(16.0, 319.0, 195.0, 34.0)), 8);
    let stage_button = resizing(button(side, target, "Review VPS staging", STAGE, rect(16.0, 280.0, 195.0, 34.0)), 8);
    label(side, &format!("Classroom {}", crate::VERSION), rect(20.0, 56.0, 180.0, 19.0), 12.0, false, MUTED);
    button(side, target, "Setup help", HELP, rect(16.0, 18.0, 95.0, 31.0));
    button(side, target, "What’s new", ABOUT, rect(115.0, 18.0, 96.0, 31.0));
    let section_heading = resizing(label(content, "TTA Store", rect(255.0, 593.0, 430.0, 53.0), 36.0, true, INK), 8);
    let section_description = resizing(label(content, "", rect(257.0, 563.0, 493.0, 24.0), 14.0, false, MUTED), 8);
    let store_tab = resizing(primary(content, target, "TTA Store", STORE_TAB, rect(257.0, 521.0, 113.0, 32.0)), 8);
    let library_tab = resizing(button(content, target, "My Library", LIBRARY_TAB, rect(375.0, 521.0, 113.0, 32.0)), 8);
    let refresh_button = resizing(button(content, target, "Refresh apps", REFRESH, rect(850.0, 605.0, 142.0, 33.0)), 9);
    let search = send!(class("NSSearchField\0"), "alloc" => Obj);
    let search = send!(search, "initWithFrame:", (rect(257.0, 479.0, 442.0, 31.0)): Rect => Obj);
    send!(search, "setPlaceholderString:", (string("Search apps")): Obj => ());
    send!(search, "setDelegate:", (target): Obj => ());
    send!(search, "setTarget:", (target): Obj => ());
    send!(search, "setAction:", (sel("submitSearch:\0")): Sel => ());
    add(content, search);
    resizing(search, 10);
    send!(search, "release" => ());
    let result_label = resizing(label(content, "", rect(257.0, 447.0, 170.0, 23.0), 12.0, true, MUTED), 8);
    let catalogue = send!(class("NSScrollView\0"), "alloc" => Obj);
    let catalogue = send!(catalogue, "initWithFrame:", (rect(255.0, 54.0, 443.0, 386.0)): Rect => Obj);
    send!(catalogue, "setHasVerticalScroller:", (true): bool => ());
    send!(catalogue, "setDrawsBackground:", (false): bool => ());
    send!(catalogue, "setScrollerStyle:", (0): isize => ());
    send!(catalogue, "setAutohidesScrollers:", (false): bool => ());
    add(content, catalogue);
    resizing(catalogue, 18);
    send!(catalogue, "release" => ());
    let detail_container = resizing(box_view(content, rect(709.0, 55.0, 284.0, 493.0), 0xFFFFFF, BORDER, 14.0), 17);
    let detail = send!(detail_container, "contentView" => Obj);
    let status = resizing(label(content, "Checking Classroom access…", rect(257.0, 12.0, 730.0, 37.0), 13.0, false, MUTED), 2);
    send!(status, "setMaximumNumberOfLines:", (2): isize => ());
    send!(window, "setContentSize:", (Size { width: 1016.0, height: 705.0 }): Size => ());
    Ok(Screen {
        content: content as usize, target: target as usize, window: window as usize,
        catalogue: catalogue as usize, account: account as usize, status: status as usize,
        account_details: account_details as usize, section_heading: section_heading as usize,
        section_description: section_description as usize, store_tab: store_tab as usize,
        library_tab: library_tab as usize, section: Section::Store,
        sign_in: sign_in as usize, remember: remember as usize, sign_out: sign_out as usize,
        search: search as usize, detail: detail as usize, detail_container: detail_container as usize,
        result_label: result_label as usize,
        refresh_button: refresh_button as usize,
        project_controls: [project_label as usize, project_button as usize, stage_button as usize],
        rows: Vec::new(), visible: Vec::new(), active_app: None, query: String::new(), catalogue_generation: 0, located: Default::default(), installations: Default::default(),
        library_state: None, adopted: Default::default(), icons, bundle_icons: Default::default(),
        busy: false, signed_in: false, editor_open: false, selected: None,
    })
}

unsafe fn capture_hidden(path: &str) -> Result<(), String> {
    let view = screen(|view| view.content as Obj).ok_or("No AppKit view.")?;
    let bounds = bounds(view);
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
            smoke_hidden()?;
            return Ok(());
        }
        send!(window, "center" => ());
        send!(window, "makeKeyAndOrderFront:", (std::ptr::null_mut()): Obj => ());
        send!(app, "activateIgnoringOtherApps:", (true): bool => ());
        account_changed(None);
        if !std::env::args().any(|arg| arg == "--shared") { restore(); }
        else { line("Sign in to browse the TTA Store."); }
        send!(app, "run" => ());
        send!(pool, "drain" => ());
        Ok(())
    }
}


unsafe fn smoke_hidden() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let output = args.iter().skip_while(|arg| arg.as_str() != "--smoke-hidden").nth(1);
    let has_flag = |flag: &str| args.iter().any(|arg| arg == flag);
    let signed_out_preview = has_flag("--signed-out-preview");
    let blank_preview = has_flag("--blank-library-preview");
    let library_preview = has_flag("--library-preview");
    let staff_preview = has_flag("--staff-preview");
    let unadopted_preview = has_flag("--unadopted-store-preview");

    account_changed(None);
    line("Sign in to browse the TTA Store.");
    if let Some(output) = output.filter(|_| signed_out_preview) {
        capture_hidden(output)?;
    }

    let mut apps = library::preview_entries();
    // This synthetic bundle only supplies version metadata to the UI. It is never launched.
    let root = std::env::temp_dir().join(format!("tta-classroom-preview-{}", identity::random()?));
    let bundle = root.join("OpenCode.app");
    std::fs::create_dir(&root).map_err(|error| error.to_string())?;
    let cleanup = TemporaryBundle(root);
    std::fs::create_dir_all(bundle.join("Contents")).map_err(|error| error.to_string())?;
    std::fs::write(bundle.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>2.4.5</string></dict></plist>"#)
        .map_err(|error| error.to_string())?;
    let bundle = bundle.canonicalize().map_err(|error| error.to_string())?;
    apps[0].macos_version = Some("2.4.6".into());
    account_changed(Some(if staff_preview {
        AccountLabels { name: "Robin Learning".into(), details: "Staff · Private Mac".into() }
    } else {
        AccountLabels { name: "Alex Learning".into(), details: "Student ID S17".into() }
    }));
    let snapshot = |fixture: Option<PathBuf>| apps.iter().map(|app| {
        let path = fixture.clone().filter(|_| app.id == "opencode");
        (app.id.clone(), library::status_for_path(app, path))
    }).collect();
    render_rows(apps.clone(), snapshot(None));
    let widgets = screen(|view| (view.search, view.store_tab, view.library_tab))
        .ok_or("Native AppKit controls missing.")?;
    send!(widgets.2 as Obj, "performClick:", (std::ptr::null_mut()): Obj => ());
    if screen(|view| view.section == Section::Library && view.visible.is_empty()) != Some(true) {
        return Err("A fresh account unexpectedly has installed library entries.".into());
    }
    if let Some(output) = output.filter(|_| blank_preview) {
        line("New apps appear here after you open them from the Store.");
        capture_hidden(output)?;
    }

    send!(widgets.1 as Obj, "performClick:", (std::ptr::null_mut()): Obj => ());
    render_rows(apps.clone(), snapshot(Some(bundle.clone())));
    if screen(|view| !send!(view.detail as Obj, "viewWithTag:", (ADD_LIBRARY): isize => Obj).is_null()) != Some(true) {
        return Err("An installed Store app did not offer Add to My Library.".into());
    }
    if let Some(output) = output.filter(|_| unadopted_preview) {
        line("Browse your classroom apps.");
        capture_hidden(output)?;
    }
    send!(widgets.2 as Obj, "performClick:", (std::ptr::null_mut()): Obj => ());
    if screen(|view| view.visible.is_empty()) != Some(true) {
        return Err("An unadopted installation leaked into the account library.".into());
    }
    screen(|view| {
        view.located.insert("opencode".into(), bundle);
        view.adopted.insert("opencode".into());
        draw_catalogue(view);
    });
    if screen(|view| view.visible.len()) != Some(1) {
        return Err("An adopted installed app disappeared from My Library.".into());
    }
    if let Some(output) = output.filter(|_| library_preview) {
        line("Open your installed classroom apps.");
        capture_hidden(output)?;
    }

    send!(widgets.1 as Obj, "performClick:", (std::ptr::null_mut()): Obj => ());
    let ready = screen(|view| {
        let doc = send!(view.catalogue as Obj, "documentView" => Obj);
        let row_button = |tag| !send!(doc, "viewWithTag:", (tag): isize => Obj).is_null();
        let details_button = |tag| !send!(view.detail as Obj, "viewWithTag:", (tag): isize => Obj).is_null();
        let sign_in_hidden = send!(view.sign_in as Obj, "isHidden" => bool);
        let next_build_omitted = send!(view.content as Obj, "viewWithTag:", (8): isize => Obj).is_null();
        view.visible.len() == 7 && row_button(FIRST_TILE) && row_button(FIRST_TILE + 1)
            && !row_button(FIRST_TILE + 3) && details_button(OPEN_APP) && details_button(UPDATE_APP)
            && sign_in_hidden && next_build_omitted && view.icons.len() == 6
    });
    if ready != Some(true) {
        return Err("Store app icons, installation actions, sign-in, or control visibility failed.".into());
    }

    send!(widgets.0 as Obj, "setStringValue:", (string("krita")): Obj => ());
    change_search(widgets.0 as Obj);
    let filtered = screen(|view| (view.visible.len(),
        view.active_app.and_then(|i| view.rows.get(i)).is_some_and(|app| app.title == "Krita"),
        send!(view.detail as Obj, "viewWithTag:", (UPDATE_APP): isize => Obj).is_null()));
    if filtered != Some((1, true, true)) { return Err("Store search or unknown version handling failed.".into()); }

    send!(widgets.0 as Obj, "setStringValue:", (string("")): Obj => ());
    change_search(widgets.0 as Obj);
    screen(|view| {
        view.active_app = Some(0);
        draw_catalogue(view);
    });
    line("Browse your classroom apps.");
    if has_flag("--compact-preview") {
        #[repr(C)]
        struct Size { width: f64, height: f64 }
        let window = screen(|view| view.window as Obj).ok_or("Native window unavailable.")?;
        send!(window, "setContentSize:", (Size { width: 900.0, height: 580.0 }): Size => ());
        screen(|view| {
            draw_catalogue(view);
            scroll_from_top(view.catalogue as Obj, 0.0);
        });
    }
    if let Some(output) = output.filter(|_| !signed_out_preview && !blank_preview && !library_preview && !unadopted_preview) {
        capture_hidden(output)?;
    }

    let entry = screen(|view| view.rows.first().cloned()).flatten().ok_or("Preview catalogue missing.")?;
    account_changed(None);
    open_library_app(entry, LibraryAction::Open);
    let signed_out = screen(|view| {
        let value = send!(view.status as Obj, "stringValue" => Obj);
        let raw = send!(value, "UTF8String" => *const c_char);
        let account_details = send!(view.account_details as Obj, "stringValue" => Obj);
        send!(view.store_tab as Obj, "isHidden" => bool)
            && send!(view.library_tab as Obj, "isHidden" => bool)
            && send!(account_details, "length" => usize) == 0
            && view.rows.is_empty() && view.adopted.is_empty()
            && !raw.is_null() && CStr::from_ptr(raw).to_bytes().starts_with(b"Continue with Google")
    });
    if signed_out != Some(true) { return Err("Native launch or account visibility did not enforce sign-in.".into()); }
    // The workspace action must still require an authenticated session.
    let target = screen(|view| send!(view.content as Obj, "viewWithTag:", (WORKSPACE): isize => Obj))
        .filter(|button| !button.is_null()).ok_or("Native pilot workspace action missing.")?;
    action(std::ptr::null_mut(), std::ptr::null_mut(), target);
    let denied = screen(|view| {
        let value = send!(view.status as Obj, "stringValue" => Obj);
        send!(value, "isEqualToString:", (string("Sign in to Classroom before opening the pilot workspace.")): Obj => bool)
    });
    if denied != Some(true) { return Err("Workspace action did not enforce sign-in.".into()); }

    drop(cleanup);
    println!("Native AppKit Store and My Library passed: seven apps, six vendor icons, search, shared inventory, fresh and adopted state, Open/Update, private sign-out, and no Next.js button. No network calls.");
    Ok(())
}

struct TemporaryBundle(PathBuf);

impl Drop for TemporaryBundle {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
