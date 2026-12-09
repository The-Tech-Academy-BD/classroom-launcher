//! First-party Classroom device sign-in. Provider and device keys never reach the child process.
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine as _};
use fs2::FileExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::device;

pub const ORIGIN: &str = "https://pilot.thetechacademy.net";
const CALLBACK: &str = "/ct183/native/callback";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role { Staff, Student }

impl Role {
    pub fn name(self) -> &'static str {
        match self { Self::Staff => "staff", Self::Student => "student" }
    }
    pub fn purpose(self) -> &'static str {
        match self { Self::Staff => "opencode", Self::Student => "workbench" }
    }
    pub(crate) fn prefix(self) -> &'static str {
        match self { Self::Staff => "/ct183/", Self::Student => "/ct183/student/" }
    }
    fn from_name(name: &str) -> Option<Self> {
        match name { "staff" => Some(Self::Staff), "student" => Some(Self::Student), _ => None }
    }
}

struct Authorization {
    refresh: String,
    api: String,
    device: String,
    deadline: Instant,
}

pub struct NativeDevice {
    role: Role,
    seat: String,
    remember: bool,
    authorization: Mutex<Option<Authorization>>,
    signed_out: Arc<AtomicBool>,
    #[cfg(test)]
    requests: Option<Box<dyn Fn(&str, Option<Value>) -> Result<Value, ApiError> + Send + Sync>>,
}

impl NativeDevice {
    pub fn role(&self) -> Role { self.role }
    pub fn seat(&self) -> &str { &self.seat }
    pub fn remembered(&self) -> bool { self.remember }
    pub(crate) fn session_end_marker(&self) -> Arc<AtomicBool> { Arc::clone(&self.signed_out) }
    pub(crate) fn active(&self) -> bool { !self.signed_out.load(Ordering::Acquire) }

    pub(crate) fn request(
        &self,
        operation: &str,
        data: Option<Value>,
        idempotency: Option<&str>,
    ) -> Result<Value, ApiError> {
        if !self.active() { return Err(ApiError::local("Sign in again.")); }
        #[cfg(test)]
        if let Some(requests) = &self.requests {
            return self.finish_request(requests(operation, data));
        }
        self.finish_request(self.request_inner(operation, data, idempotency))
    }

    fn request_inner(
        &self,
        operation: &str,
        data: Option<Value>,
        idempotency: Option<&str>,
    ) -> Result<Value, ApiError> {
        let token = {
            let mut active = self.authorization.lock().map_err(|_| ApiError::local("Sign in again."))?;
            if !self.active() { return Err(ApiError::local("Sign in again.")); }
            let auth = active.as_mut().ok_or_else(|| ApiError::local("Sign in again."))?;
            let _reservation = if self.remember { Some(reservation()?) } else { None };
            let refresh = if self.remember {
                device::read(self.role).map_err(ApiError::local)?.ok_or_else(|| ApiError::local("This remembered approval was removed."))?
            } else {
                auth.refresh.clone()
            };
            if refresh != auth.refresh || Instant::now() + Duration::from_secs(60) >= auth.deadline {
                let updated = rotate(self.role, &refresh)?;
                checked_rotation(&self.seat, &auth.device, &updated, |refresh| {
                    if self.remember { remember_or_revoke(self.role, refresh)?; }
                    Ok(())
                })?;
                *auth = updated.auth;
            }
            if !self.active() { return Err(ApiError::local("Sign in again.")); }
            auth.api.clone()
        };

        if !matches!(operation, "projects" | "inference" | "action" | "usage" | "profile") {
            return Err(ApiError::local("This Classroom request is unsupported."));
        }
        portal(
            &format!("{}project-api/{operation}", self.role.prefix()),
            data, Some(&token), idempotency, if operation == "profile" { 32_768 } else { 1_048_576 },
        )
    }

    fn finish_request(&self, response: Result<Value, ApiError>) -> Result<Value, ApiError> {
        if response.as_ref().err().is_some_and(|error| matches!(error.status, Some(401 | 410))) {
            self.signed_out.store(true, Ordering::Release);
        }
        if response.is_ok() && !self.active() { return Err(ApiError::local("Sign in again.")); }
        response
    }

    pub fn profile(&self) -> Result<AccountProfile, String> {
        let data = self.request("profile", None, None).map_err(|err| err.message)?;
        let packet: ProfilePacket = serde_json::from_value(data)
            .map_err(|_| "The portal returned an invalid account profile.")?;
        if packet.version != 1 || packet.role != self.role.name() || packet.seat != self.seat ||
            packet.display_name.as_deref().is_some_and(|s| s.is_empty() || s.chars().count() > 100 ||
                s.chars().any(char::is_control) || s.trim() != s) ||
            packet.student_id.as_deref().is_some_and(|id| self.role != Role::Student ||
                !id.strip_prefix('S').is_some_and(|raw| (1..=5).contains(&raw.len()) &&
                    raw.bytes().all(|b| b.is_ascii_digit()))) {
            return Err("The portal returned an invalid account profile.".into());
        }
        Ok(AccountProfile { display_name: packet.display_name, student_id: packet.student_id })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct AccountProfile {
    pub display_name: Option<String>,
    pub student_id: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfilePacket {
    version: u8,
    role: String,
    seat: String,
    display_name: Option<String>,
    student_id: Option<String>,
}

fn checked_rotation(seat: &str, previous_device: &str, new: &Packet,
                    persist: impl FnOnce(&str) -> Result<(), ApiError>) -> Result<(), ApiError> {
    // A successful rotation consumes the original refresh. Preserve the
    // new value even if the old caller is forbidden to use the new approval.
    persist(&new.auth.refresh)?;
    if seat != new.seat || previous_device != new.auth.device {
        return Err(ApiError::local("The saved approval changed. Reopen the Classroom library."));
    }
    Ok(())
}

struct Packet {
    seat: String,
    auth: Authorization,
}

pub(crate) struct ApiError {
    pub status: Option<u16>,
    pub message: String,
    pub retry_after: Option<u16>,
}

impl ApiError {
    fn local(message: impl Into<String>) -> Self {
        Self { status: None, message: message.into(), retry_after: None }
    }
}

pub(crate) fn random() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "Secure random data is unavailable.".to_owned())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn portal(path: &str, data: Option<Value>, token: Option<&str>, idempotency: Option<&str>, limit: u64)
    -> Result<Value, ApiError> {
    let tls = native_tls::TlsConnector::new().map_err(|_| ApiError::local("The portal trust store is unavailable."))?;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(if path.ends_with("/inference") { 84 } else { 15 }))
        .timeout_write(Duration::from_secs(12))
        .tls_connector(std::sync::Arc::new(tls))
        .build();
    let url = format!("{ORIGIN}{path}");
    let mut request = if data.is_some() { agent.post(&url) } else { agent.get(&url) };
    request = request.set("Accept", "application/json");
    if let Some(value) = token {
        request = request.set("Authorization", &format!("Bearer {value}"));
    }
    if let Some(key) = idempotency {
        request = request.set("Idempotency-Key", key);
    }
    let response = match data {
        Some(body) => request.send_json(body),
        None => request.call(),
    };
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(_) => return Err(ApiError::local("The Classroom service could not confirm this request. No automatic retry was made.")),
    };
    let status = response.status();
    let retry_after = response.header("Retry-After").and_then(|value| value.parse::<u16>().ok()).filter(|value| (1..=300).contains(value));
    let mut bytes = Vec::new();
    response.into_reader().take(limit + 1).read_to_end(&mut bytes)
        .map_err(|_| ApiError::local("The Classroom service returned an unreadable response."))?;
    if bytes.len() as u64 > limit {
        return Err(ApiError::local("The Classroom response exceeded its size limit."));
    }
    if status == 200 {
        return serde_json::from_slice(&bytes).map_err(|_| ApiError::local("The Classroom service returned an unusable response."));
    }
    let detail = if status == 429 {
        serde_json::from_slice::<Value>(&bytes).ok()
            .and_then(|packet| packet.pointer("/error/message").and_then(Value::as_str).map(str::to_owned))
    } else { None };
    let message = match (status, detail.as_deref()) {
        (401 | 404, _) => "The request or device approval is unavailable. Sign in again.",
        (403, _) => "Your verified account does not have access to this Classroom action.",
        (409, _) => "Another request changed this project or approval. Check before continuing.",
        (410, _) => "This Classroom pilot has ended.",
        (429, Some("The local model is at its usage limit.")) => "Private Qwen permits four inference steps in a rolling five-minute window.",
        (429, Some("The local model is busy.")) => "Private Qwen is busy. The request did not start.",
        (429, _) => "The Classroom route declined this request because of a limit.",
        _ => "The Classroom service could not confirm this request. No automatic retry was made.",
    };
    Err(ApiError { status: Some(status), message: message.into(), retry_after })
}

fn valid_seat(value: &str) -> bool {
    (1..=32).contains(&value.len()) && value.bytes().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
}

fn field<'a>(data: &'a Value, key: &str) -> &'a str {
    data.get(key).and_then(Value::as_str).unwrap_or("")
}

fn access(data: Value, role: Role) -> Result<Packet, ApiError> {
    let seat = field(&data, "seat");
    let device_id = field(&data, "device");
    let refresh = field(&data, "refresh");
    let expires = data.get("expires_in").and_then(Value::as_u64).filter(|age| (1..=7200).contains(age));
    let api = match role {
        Role::Staff => field(&data, "api_key"),
        Role::Student => field(&data, "session"),
    };
    let api_valid = match role {
        Role::Staff => api.strip_prefix("ct183_staff_").is_some_and(device::valid_token),
        Role::Student => device::valid_token(api) && device::valid_token(field(&data, "csrf")) && data.get("api_key").is_none(),
    };
    let Some(expires) = expires.filter(|_| {
        field(&data, "role") == role.name() && field(&data, "purpose") == role.purpose()
            && valid_seat(seat) && device::valid_token(device_id) && device::valid_token(refresh) && api_valid
    }) else {
        return Err(ApiError::local("The portal did not return a usable scoped Classroom approval."));
    };
    Ok(Packet { seat: seat.into(), auth: Authorization {
        refresh: refresh.into(), api: api.into(), device: device_id.into(),
        deadline: Instant::now() + Duration::from_secs(expires),
    }})
}

fn exchange(path: &str, open_browser: &impl Fn(&str) -> Result<(), String>) -> Result<Value, ApiError> {
    let (state, verifier) = (random().map_err(ApiError::local)?, random().map_err(ApiError::local)?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let server = TcpListener::bind("127.0.0.1:0").map_err(|_| ApiError::local("The local sign-in callback is unavailable."))?;
    server.set_nonblocking(true).map_err(|_| ApiError::local("The local sign-in callback is unavailable."))?;
    let host = server.local_addr().map_err(|_| ApiError::local("The local sign-in callback is unavailable."))?.to_string();
    let redirect = format!("http://{host}{CALLBACK}");
    let uri = format!("{ORIGIN}{path}/{}?redirect_uri={}&state={state}&code_challenge={challenge}",
        if path.ends_with("/classroom") { "sign-in" } else { "authorize" }, encode_uri(&redirect));
    open_browser(&uri).map_err(ApiError::local)?;
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    let code = loop {
        if Instant::now() > deadline {
            return Err(ApiError::local("Google sign-in timed out."));
        }
        match server.accept() {
            Ok((connection, _)) => match callback(connection, &host, &state) {
                Some(Ok(code)) => break code,
                Some(Err(())) => return Err(ApiError::local("Google sign-in was declined.")),
                None => {}
            },
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(60)),
            Err(_) => return Err(ApiError::local("The local sign-in callback stopped.")),
        }
    };
    // Release the callback first; the state and proof are single-use.
    drop(server);
    portal(&format!("{path}/exchange"), Some(json!({
        "code": code, "state": state, "code_verifier": verifier, "redirect_uri": redirect,
    })), None, None, 4096)
}

fn callback(mut stream: TcpStream, host: &str, state: &str) -> Option<Result<String, ()>> {
    let timeout = Some(Duration::from_secs(2));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    let mut input = BufReader::new((&mut stream).take(2048));
    let mut line = String::new();
    input.read_line(&mut line).ok()?;
    let request_line = line.trim_end_matches("\r\n").to_owned();
    let mut seen_host: Option<String> = None;
    loop {
        line.clear();
        let read = input.read_line(&mut line).ok()?;
        if read == 0 { return None; }
        if line == "\r\n" { break; }
        let (header, value) = line.split_once(':')?;
        if header.eq_ignore_ascii_case("Host") {
            if seen_host.is_some() { return None; }
            seen_host = Some(value.trim().to_owned());
        }
    }
    let result = if seen_host.as_deref() == Some(host) { callback_value(&request_line, state) } else { None };
    const SCRIPT: &str = r#"history.replaceState(null, "", location.pathname)"#;
    let hash = STANDARD.encode(Sha256::digest(SCRIPT.as_bytes()));
    let page = format!("<!doctype html><meta charset=utf-8><title>Classroom sign-in</title><script>{SCRIPT}</script><p>Return to Classroom. You can close this tab.</p>");
    let response = if result.is_some() {
        format!("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'sha256-{hash}'; frame-ancestors 'none'\r\nConnection: close\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{page}", page.len())
    } else { "HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".into() };
    let _ = stream.write_all(response.as_bytes());
    result
}

fn callback_value(line: &str, expected: &str) -> Option<Result<String, ()>> {
    if line.len() > 512 { return None; }
    let target = line.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?;
    let (path, query) = target.split_once('?')?;
    if path != CALLBACK { return None; }
    let (mut state, mut result) = (None, None);
    for item in query.split('&') {
        let (name, value) = item.split_once('=')?;
        match name {
            "state" if state.is_none() && device::valid_token(value) => state = Some(value),
            "code" if result.is_none() && device::valid_token(value) => result = Some(Ok(value.to_owned())),
            "error" if result.is_none() && value == "access_denied" => result = Some(Err(())),
            _ => return None,
        }
    }
    if let Some(actual) = state {
        let same = actual.len() == expected.len()
            && actual.bytes().zip(expected.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0;
        if same { return result; }
    }
    None
}

fn encode_uri(value: &str) -> String {
    value.bytes().map(|ch| {
        if ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'~') {
            char::from(ch).to_string()
        } else { format!("%{ch:02X}") }
    }).collect()
}

pub(crate) fn storage_root() -> Result<PathBuf, String> {
    let path = std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "HOME" })
        .filter(|value| !value.is_empty()).map(PathBuf::from)
        .ok_or_else(|| "The private operating-system user directory is missing.".to_owned())?;
    let root = path.join(".tta-ct183-classroom-build");
    crate::identity::private_dir(&root)?;
    Ok(root)
}

pub(crate) fn private_dir(path: &std::path::Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Choose a private absolute storage path.".into());
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err("Could not prepare private Classroom storage.".into()),
    }
    let info = std::fs::symlink_metadata(path).map_err(|_| "Could not verify private Classroom storage.")?;
    if !info.is_dir() || info.file_type().is_symlink() {
        return Err("Redirected Classroom storage is unavailable.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 { return Err("Redirected Classroom storage is unavailable.".into()); }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o077 != 0 { return Err("Classroom storage must be private.".into()); }
    }
    Ok(())
}

pub(crate) fn exclusive_file(path: &std::path::Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        #[cfg(target_os = "macos")] options.custom_flags(0x100);
        #[cfg(target_os = "linux")] options.custom_flags(0x20000);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let lock = options.open(path).map_err(|_| "Could not open the private Classroom lock.")?;
    let info = lock.metadata().map_err(|_| "Could not verify the private Classroom lock.")?;
    if !info.is_file() || info.file_type().is_symlink() { return Err("A Classroom lock was redirected.".into()); }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 { return Err("A Classroom lock was redirected.".into()); }
    }
    lock.try_lock_exclusive().map_err(|_| "Another Classroom window has this session open.")?;
    Ok(lock)
}

fn reservation() -> Result<(File, File), ApiError> {
    let dir = storage_root().map_err(ApiError::local)?;
    let first = exclusive_file(&dir.join("device-staff.lock")).map_err(ApiError::local)?;
    let second = exclusive_file(&dir.join("device-student.lock")).map_err(ApiError::local)?;
    Ok((first, second))
}

fn rotate(role: Role, refresh: &str) -> Result<Packet, ApiError> {
    let response = portal(&format!("{}access/device/rotate", role.prefix()),
        Some(json!({"purpose": role.purpose(), "refresh": refresh})), None, None, 4096)?;
    access(response, role)
}

fn revoke(role: Role, refresh: &str) -> Result<(), ApiError> {
    let response = portal(&format!("{}access/device/revoke", role.prefix()),
        Some(json!({"purpose": role.purpose(), "refresh": refresh})), None, None, 4096);
    match response {
        Ok(_) => Ok(()),
        Err(error) if matches!(error.status, Some(401 | 404 | 410)) => Ok(()),
        Err(error) => Err(error),
    }
}

fn remember_or_revoke(role: Role, refresh: &str) -> Result<(), ApiError> {
    if let Err(message) = device::write(role, refresh) {
        let _ = revoke(role, refresh);
        return Err(ApiError::local(message));
    }
    Ok(())
}

fn device_from(role: Role, packet: Packet, remember: bool) -> NativeDevice {
    NativeDevice { role, seat: packet.seat, remember, authorization: Mutex::new(Some(packet.auth)), signed_out: Arc::new(AtomicBool::new(false)),
                   #[cfg(test)] requests: None }
}

#[cfg(test)]
pub(crate) fn fixture_portal(role: Role, requests: impl Fn(&str, Option<Value>) -> Result<Value, ApiError> + Send + Sync + 'static) -> NativeDevice {
    let mut instance = fixture(role);
    instance.requests = Some(Box::new(requests));
    instance
}

#[cfg(test)]
pub(crate) fn fixture_seat(role: Role, seat: &str, remember: bool) -> NativeDevice {
    let mut device = fixture_portal(role, |_, _| Ok(json!({"projects":[]})));
    device.seat = seat.into();
    device.remember = remember;
    device
}

#[cfg(test)]
pub(crate) fn fixture(role: Role) -> NativeDevice {
    device_from(role, Packet { seat: format!("fixture-{}",role.name()), auth: Authorization {
        refresh: "a".repeat(43), api: "scoped-fixture".into(), device: "b".repeat(43),
        deadline: Instant::now() + Duration::from_secs(1800),
    }}, false)
}

pub fn sign_in(remember: bool, open_browser: impl Fn(&str) -> Result<(), String>) -> Result<NativeDevice, String> {
    let result = (|| {
        let _reservation = if remember { Some(reservation()?) } else { None };
        if remember && (device::read(Role::Staff).map_err(ApiError::local)?.is_some()
            || device::read(Role::Student).map_err(ApiError::local)?.is_some()) {
            return Err(ApiError::local("Restore or sign out of the saved Classroom account before remembering a different one."));
        }
        let discovered = exchange("/ct183/classroom", &open_browser)?;
        let role = Role::from_name(field(&discovered, "role")).ok_or_else(|| ApiError::local("The portal did not confirm an enrolled Classroom role."))?;
        let packet = if role == Role::Staff { access(discovered, role)? } else {
            let seat = field(&discovered, "seat");
            if discovered.as_object().map(|data| data.len()) != Some(3)
                || discovered.get("native_pair_required").and_then(Value::as_bool) != Some(true) || !valid_seat(seat) {
                return Err(ApiError::local("The portal did not confirm an enrolled student role."));
            }
            let native = access(exchange("/ct183/student/access/native-project", &open_browser)?, role)?;
            if seat != native.seat {
                let _ = revoke(role, &native.auth.refresh);
                return Err(ApiError::local("Two Google accounts were selected. Use the same student account in both steps."));
            }
            native
        };
        if remember { remember_or_revoke(role, &packet.auth.refresh)?; }
        Ok(device_from(role, packet, remember))
    })();
    result.map_err(|error: ApiError| error.message)
}

pub fn restore() -> Result<Option<NativeDevice>, String> {
    if !cfg!(any(windows, target_os = "macos")) { return Ok(None); }
    let result = (|| {
        let _reservation = reservation()?;
        let staff = device::read(Role::Staff).map_err(ApiError::local)?;
        let student = device::read(Role::Student).map_err(ApiError::local)?;
        let (role, refresh) = match (staff, student) {
            (Some(_), Some(_)) => return Err(ApiError::local("Multiple remembered Classroom roles exist. Sign out in the original Classroom launcher.")),
            (None, None) => return Ok(None),
            (Some(refresh), None) => (Role::Staff, refresh),
            (None, Some(refresh)) => (Role::Student, refresh),
        };
        match rotate(role, &refresh) {
            Ok(packet) => {
                remember_or_revoke(role, &packet.auth.refresh)?;
                Ok(Some(device_from(role, packet, true)))
            }
            Err(error) if matches!(error.status, Some(401 | 404 | 410)) => {
                device::delete(role).map_err(ApiError::local)?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    })();
    result.map_err(|error: ApiError| error.message)
}

pub fn sign_out(identity: &NativeDevice) -> Result<(), String> {
    identity.signed_out.store(true, Ordering::Release);
    let mut active = identity.authorization.lock().map_err(|_| "Sign in again.".to_owned())?;
    #[cfg(test)]
    if identity.requests.is_some() { *active = None; return Ok(()); }
    if let Some(auth) = active.as_ref() {
        let _reservation = if identity.remember { Some(reservation().map_err(|error| error.message)?) } else { None };
        // Revoke this device, without deleting an approval which another
        // launcher replaced for a different identity since this session began.
        let saved = if identity.remember { device::read(identity.role)? } else { None };
        let token = saved.as_deref().filter(|value| *value == auth.refresh).unwrap_or(&auth.refresh);
        revoke(identity.role, token).map_err(|error| error.message)?;
        if saved.as_deref() == Some(&auth.refresh) { device::delete(identity.role)?; }
        *active = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn profile_displays_only_returned_authoritative_identity_for_the_same_session() {
        let student = fixture_portal(Role::Student, |operation, _| {
            assert_eq!(operation, "profile");
            Ok(json!({"version":1,"role":"student","seat":"fixture-student",
                      "display_name":"Synthetic Student","student_id":"S123"}))
        });
        assert_eq!(student.profile().unwrap(), AccountProfile {
            display_name: Some("Synthetic Student".into()), student_id: Some("S123".into()),
        });
        let staff = fixture_portal(Role::Staff, |_, _| Ok(json!({
            "version":1,"role":"staff","seat":"fixture-staff","display_name":null,"student_id":null
        })));
        assert_eq!(staff.profile().unwrap(), AccountProfile { display_name:None, student_id:None });
        let wrong = fixture_portal(Role::Student, |_, _| Ok(json!({
            "version":1,"role":"student","seat":"other","display_name":"Private","student_id":"S123"
        })));
        assert!(wrong.profile().is_err());
        sign_out(&student).unwrap();
        assert!(student.profile().is_err());
    }

    use super::*;

    #[test]
    fn accepts_one_verified_callback_and_rejects_cross_run_or_duplicates() {
        let state = "a".repeat(43);
        let code = "b".repeat(43);
        let path = format!("GET {CALLBACK}?code={code}&state={state} HTTP/1.1");
        assert_eq!(callback_value(&path, &state), Some(Ok(code.clone())));
        assert!(callback_value(&path, &code).is_none());
        assert!(callback_value(&path.replace("code=", "error="), &state).is_none());
        assert!(callback_value(&path.replace("&state=", "&state=x&state="), &state).is_none());
        assert!(callback_value(&path.replace(CALLBACK, "/wrong"), &state).is_none());
        assert_eq!(callback_value(&format!("GET {CALLBACK}?state={state}&error=access_denied HTTP/1.1"), &state), Some(Err(())));
    }

    #[test]
    fn role_credentials_cannot_be_swapped() {
        let scoped = json!({"role":"student","purpose":"workbench","seat":"student-test",
                            "session":"a".repeat(43),"csrf":"a".repeat(43),"device":"a".repeat(43),
                            "refresh":"a".repeat(43),"expires_in":900});
        assert!(access(scoped.clone(), Role::Student).is_ok());
        assert!(access(scoped, Role::Staff).is_err());
        assert_eq!(device::target(Role::Student), "net.thetechacademy.ct183.classroom/student/workbench");
    }
    #[test]
    fn switched_device_persists_rotation_before_the_stale_caller_is_denied() {
        let received = Packet { seat: "replacement-seat".into(), auth: Authorization {
            refresh: "r".repeat(43), api: "replacement-api".into(), device: "x".repeat(43),
            deadline: Instant::now() + Duration::from_secs(300),
        }};
        let mut ordered = Vec::new();
        assert!(checked_rotation("first", "original", &received, |new| {
            ordered.push(new.to_owned());
            Ok(())
        }).is_err());
        assert_eq!(ordered, vec!["r".repeat(43)]);
    }

}
