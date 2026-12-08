//! Run browser fixtures with disposable Chrome/Edge state and scoped loopback files.
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use serde_json::{json, Value};
use tiny_http::{Header, Method, Response, Server, StatusCode};
use crate::checkout::{source_path, Files};

const RUNNER: &str = r#"<!doctype html><meta charset=utf-8><body><pre id=results></pre>
<script type=module>
const tests = [];
globalThis.test = (name, body) => {
    if (typeof name !== 'string' || typeof body !== 'function' || tests.length >= 40)
        throw new Error('Use at most 40 named tests');
    tests.push([name.slice(0,120),body]);
};
let lines = [];
let passed = true;
try {
    await import('./project.test.js');
    if (!tests.length) throw new Error('No tests registered');
    for (const [name, body] of tests) {
        try {
            if (await body() !== true) throw new Error('Assertion did not return true');
            lines.push('PASS ' + name);
        } catch (error) {
            passed = false;
            lines.push('FAIL ' + name + ': ' + String(error).slice(0,160));
        }
    }
} catch (error) {
    passed = false;
    lines.push('FAIL ' + String(error).slice(0,160));
}
document.getElementById('results').textContent = lines.join('\n');
document.body.dataset.status = passed ? 'pass' : 'fail';
</script>"#;

fn browser() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(target_os = "macos") {
        paths.extend(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                      "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"].map(PathBuf::from));
    }
    if cfg!(windows) {
        for root in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(path) = std::env::var_os(root).map(PathBuf::from).filter(|path| path.is_absolute()) {
                paths.push(path.join("Google/Chrome/Application/chrome.exe"));
                paths.push(path.join("Microsoft/Edge/Application/msedge.exe"));
            }
        }
    }
    paths.into_iter().find(|path| fs::symlink_metadata(path).is_ok_and(|info| info.is_file() && !info.file_type().is_symlink()))
}

fn media(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        _ => "text/plain; charset=utf-8",
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("fixed browser header")
}

fn check_packet(version: u64, ran: bool, passed: bool, message: &str) -> Value {
    json!({"version":version,"passed":passed,"exit_code":if passed {0} else {1},
           "ran":ran,"runner":"isolated local Chromium","output":message})
}

pub(crate) fn check(action: &str, version: u64, files: &Files) -> Value {
    let test = action == "test";
    if !test {
        if let Some(check) = next_structure(version,files) { return check; }
    }
    let mut assets = files.clone();
    let entry = if test && files.contains_key("checks.html") {
        "checks.html"
    } else if test && files.contains_key("project.test.js") {
        let entry = "tta-local-test-runner.html";
        if assets.insert(entry.into(), RUNNER.into()).is_some() {
            return check_packet(version,false,false,"Rename the project file that conflicts with the generated test runner.");
        }
        entry
    } else if !test && files.contains_key("index.html") {
        "index.html"
    } else {
        return check_packet(version, false, false, if test {
            "Create checks.html, or add project.test.js using test(name, assertion). No test ran."
        } else {
            "This runner builds the browser-ready root index.html project. Framework compilation did not run."
        });
    };
    let Some(browser) = browser() else {
        return check_packet(version, false, false, "Install Chrome or Edge in the normal OS application location to run browser checks.");
    };
    match exercise(&browser, &assets, entry) {
        Ok(dom) if test => {
            let Some((passed, text)) = report(&dom) else {
                return check_packet(version, true, false, "The test page did not report <pre id=results> and a body pass/fail status.");
            };
            check_packet(version, true, passed, &text)
        }
        Ok(dom) if dom.contains("<body") && !dom.contains("chrome-error://") =>
            check_packet(version, true, true, "Chrome/Edge loaded the static local app in a disposable profile."),
        Ok(_) => check_packet(version, true, false, "The static app did not load a browser document."),
        Err(message) => check_packet(version, false, false, &message),
    }
}

fn next_structure(version: u64, files: &Files) -> Option<Value> {
    let mut candidates = files.iter().filter_map(|(path,source)| {
        if path.rsplit('/').next() != Some("package.json") { return None; }
        let definition = serde_json::from_str::<Value>(source).ok()?;
        (definition.pointer("/dependencies/next").is_some_and(Value::is_string)
            || definition.pointer("/devDependencies/next").is_some_and(Value::is_string))
            .then(|| path.trim_end_matches("package.json"))
    });
    let app = candidates.next()?;
    if candidates.next().is_some() {
        return Some(json!({"version":version,"passed":false,"ran":false,"exit_code":1,"runner":"Next.js scaffold",
            "output":"Multiple Next.js apps were found. Choose the specific workspace to inspect its scaffold."}));
    }
    let has = |path:&str| ["js","jsx","tsx","ts"].iter().any(|ext| {
        files.get(&format!("{app}{path}.{ext}")).is_some_and(|text|!text.trim().is_empty())
    });
    let valid = (has("app/page") && has("app/layout")) || (has("src/app/page") && has("src/app/layout"))
        || has("pages/index") || has("src/pages/index");
    Some(json!({"version":version,"passed":valid,"ran":true,"exit_code":if valid{0}else{1},"runner":"Next.js scaffold",
        "output":if valid {"Next.js source layout is present. The production compiler did not run. Review the manifest and dependencies, then run the reviewed npm run build in the app folder."}
            else {"Next.js source is incomplete. Provide an App Router homepage and root layout or a Pages Router index."}}))
}

fn report(dom: &str) -> Option<(bool, String)> {
    let start = dom.find("<body")?;
    let body = &dom[start..(start+dom[start..].find('>')?)];
    let passed = if body.contains(r#"data-status="pass""#) { true }
        else if body.contains(r#"data-status="fail""#) { false } else { return None; };
    let (_, tail) = dom.split_once(r#"<pre id="results">"#)?;
    let (text, _) = tail.split_once("</pre>")?;
    if text.trim().is_empty() { return None; }
    let output = text.chars().take(3000).collect();
    Some((passed, output))
}

fn exercise(browser: &Path, assets: &Files, entry: &str) -> Result<String, String> {
    let server = Server::http("127.0.0.1:0").map_err(|_| "Could not allocate a private browser check port.")?;
    let addr = server.server_addr().to_ip().ok_or("The browser check has no local address.")?;
    let origin = format!("http://{addr}");
    let workspace = tempfile::tempdir().map_err(|_| "Could not prepare disposable browser storage.")?;
    let output = workspace.path().join("output");
    let stdout = File::create(&output).map_err(|_| "Could not prepare browser test output.")?;
    let stderr_path = workspace.path().join("errors");
    let stderr = File::create(&stderr_path).map_err(|_| "Could not prepare browser diagnostics.")?;
    let mut command = Command::new(browser);
    command.env_clear();
    for key in ["SYSTEMROOT", "WINDIR", "LANG", "LC_ALL", "PATH"] {
        if let Some(value) = std::env::var_os(key) { command.env(key, value); }
    }
    for key in ["HOME","USERPROFILE","CFFIXED_USER_HOME","TMP","TEMP","TMPDIR","XDG_CONFIG_HOME","XDG_CACHE_HOME"] {
        command.env(key, workspace.path());
    }
    command.args(["--headless","--disable-gpu","--no-first-run","--disable-extensions","--disable-background-networking",
                  "--disable-component-update","--disable-sync","--disable-default-apps",
                  "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
                  "--use-mock-keychain", "--password-store=basic", "--dump-dom","--virtual-time-budget=4000"])
        .arg(format!("--proxy-server={origin}"))
        .arg(format!("--proxy-bypass-list=<-loopback>;{addr}"))
        .arg(format!("--user-data-dir={}", workspace.path().join("browser").display()))
        .arg(format!("{origin}/{entry}")).stdin(Stdio::null()).stderr(stderr).stdout(stdout);
    let mut child = command.spawn().map_err(|_| "Chrome/Edge could not start in its disposable profile.")?;
    let stopped = AtomicBool::new(false);
    let loaded = thread::scope(|scope| {
        scope.spawn(|| {
            let policy = format!("sandbox allow-scripts allow-same-origin; default-src 'none'; script-src 'unsafe-inline' {origin}; style-src 'unsafe-inline' {origin}; img-src {origin} data:; connect-src 'none'; form-action 'none'; base-uri 'none'; worker-src 'none'");
            while !stopped.load(Ordering::Relaxed) {
                let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(50)) else { continue; };
                let host = request.headers().iter().filter(|header| header.field.equiv("Host"))
                    .map(|header| header.value.as_str()).collect::<Vec<_>>();
                let check = request.url().split('?').next().unwrap_or("");
                let name = check.strip_prefix('/').unwrap_or("");
                if request.method() != &Method::Get || host != [addr.to_string()] || !source_path(name,false) {
                    let _ = request.respond(Response::empty(StatusCode(404)));
                    continue;
                }
                let Some(payload) = assets.get(name) else {
                    let _ = request.respond(Response::empty(StatusCode(404)));
                    continue;
                };
                let response = Response::from_string(payload).with_header(header("Content-Type",media(name)))
                    .with_header(header("X-Content-Type-Options","nosniff"))
                    .with_header(header("Cache-Control","no-store"))
                    .with_header(header("Content-Security-Policy",&policy));
                let _ = request.respond(response);
            }
        });
        let cutoff = Instant::now() + Duration::from_secs(22);
        let result = loop {
            match child.try_wait() {
                Ok(Some(code)) => break code.success(),
                Ok(None) if Instant::now() < cutoff => thread::sleep(Duration::from_millis(60)),
                _ => { let _ = child.kill(); let _ = child.wait(); break false; }
            }
        };
        stopped.store(true, Ordering::Relaxed);
        result
    });
    if !loaded {
        #[cfg(test)]
        if std::env::var_os("TTA_NATIVE_BROWSER_QA").is_some() {
            let mut diagnostics = String::new();
            if let Ok(file) = File::open(stderr_path) { let _ = file.take(4096).read_to_string(&mut diagnostics); }
            eprintln!("Chrome fixture diagnostics: {diagnostics}");
        }
        return Err("Chrome/Edge could not complete the isolated check.".into());
    }
    let mut dom = String::new();
    File::open(output).map_err(|_| "Could not read browser output.")?.take(1_048_577)
        .read_to_string(&mut dom).map_err(|_| "Could not read browser output.")?;
    if dom.len() > 1_048_576 { return Err("Browser output exceeded the check limit.".into()); }
    Ok(dom)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires installed Chrome or Edge and loopback"]
    fn actual_browser_failing_then_passing_test() {
        let files = |expected| [("index.html".into(), "<!doctype html><body><h1>Bird count</h1></body>".into()),
            ("app.js".into(), "export const total = items => items.length;".into()),
            ("project.test.js".into(), format!("import {{total}} from './app.js'; test('count two entries', () => total(['a','b']) === {expected});"))]
            .into_iter().collect::<Files>();
        let fail = check("test", 1, &files(3));
        assert_eq!(fail["passed"],false,"{fail}");
        assert!(fail["output"].as_str().unwrap().contains("FAIL count two entries"),"{fail}");
        let pass = check("test", 2, &files(2));
        assert_eq!(pass["passed"],true,"{pass}");
        assert!(pass["output"].as_str().unwrap().contains("PASS count two entries"),"{pass}");
        assert_eq!(check("build",2,&files(2))["passed"],true);
    }
}
