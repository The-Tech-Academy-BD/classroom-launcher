//! Explicit launcher action for compiling one reviewed, trusted local Next.js app.
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

pub struct NextBuildPlan {
    pub folder: PathBuf,
}

fn manifest(path: &Path) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    let mut data = String::new();
    file.take(65_537).read_to_string(&mut data).ok()?;
    (data.len() <= 65_536)
        .then(|| serde_json::from_str(&data).ok())
        .flatten()
}

pub(crate) fn next_dependency(value: &Value) -> bool {
    ["/dependencies/next", "/devDependencies/next"]
        .iter()
        .any(|name| value.pointer(name).is_some_and(Value::is_string))
}

pub fn plan_next_build(folder: &Path) -> Result<NextBuildPlan, String> {
    let folder = crate::checkout::selected_root(folder)?;
    let root_entries =
        fs::read_dir(&folder).map_err(|_| "Could not read the selected project folder.")?;
    let mut candidates = vec![folder];
    for result in root_entries {
        let entry = result.map_err(|_| "A local project path became unavailable.")?;
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !crate::checkout::source_path(&format!("{name}/package.json"), false) {
            continue;
        }
        candidates.push(entry.path());
    }
    let mut valid = candidates.into_iter().filter(|candidate| {
        fs::symlink_metadata(candidate.join("package.json"))
            .is_ok_and(|meta| meta.file_type().is_file())
            && manifest(&candidate.join("package.json"))
                .is_some_and(|value| next_dependency(&value))
    });
    let folder = valid
        .next()
        .ok_or("No Next.js app was found in this folder or its immediate subfolders.")?;
    if valid.next().is_some() {
        return Err(
            "More than one Next.js app was found. Select the intended app folder before building."
                .into(),
        );
    }
    crate::checkout::selected_root(&folder)?;
    Ok(NextBuildPlan { folder })
}

fn node() -> Option<PathBuf> {
    let mut directories: Vec<_> = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .collect();
    #[cfg(target_os = "macos")]
    directories.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    #[cfg(windows)]
    directories.extend(
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|base| PathBuf::from(base).join("nodejs")),
    );
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    directories
        .into_iter()
        .filter(|path| path.is_absolute())
        .map(|path| path.join(name))
        .find(|path| path.is_file())
}

fn env_for_node(command: &mut Command, executable: &Path) -> Result<(), String> {
    let keys = ["SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR"];
    command.env_clear().envs(
        keys.iter()
            .filter_map(|key| std::env::var_os(key).map(|value| (key, value))),
    );
    let mut path = vec![executable
        .parent()
        .ok_or("Node.js has no executable folder.")?
        .to_owned()];
    if cfg!(unix) {
        path.extend(["/usr/bin", "/bin"].map(PathBuf::from));
    }
    command
        .env(
            "PATH",
            std::env::join_paths(path).map_err(|_| "Could not prepare the local compiler path.")?,
        )
        .env("NEXT_TELEMETRY_DISABLED", "1")
        .env("CI", "true");
    Ok(())
}

fn stop_compiler(child: &mut Child) {
    #[cfg(unix)]
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SYSTEMROOT")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new(root.join("System32/taskkill.exe"))
            .creation_flags(0x08000000)
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn compiler_result(child: &mut Child, log: &fs::File) -> Result<ExitStatus, String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(_) => {
                stop_compiler(child);
                return Err("Could not check whether the compiler finished.".into());
            }
        }
        let failure = if started.elapsed() >= Duration::from_secs(180) {
            "The Next.js compiler took longer than 3 minutes. It was stopped."
        } else if log
            .metadata()
            .is_ok_and(|meta| meta.len() > 4 * 1024 * 1024)
        {
            "The Next.js compiler exceeded the 4 MB diagnostic limit. It was stopped."
        } else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        stop_compiler(child);
        return Err(failure.into());
    }
}

pub fn run_next_build(plan: NextBuildPlan) -> Result<String, String> {
    let current = plan_next_build(&plan.folder)?;
    if current.folder != plan.folder {
        return Err("The app folder changed. Review it before trying again.".into());
    }
    let Some(executable) = node() else {
        return Err(
            "Install a compatible Node.js from its official publisher, then relaunch Classroom."
                .into(),
        );
    };
    let dependency = plan.folder.join("node_modules/next");
    let cli = dependency.join("dist/bin/next");
    let version = manifest(&dependency.join("package.json")).and_then(|value| {
        if value["name"] != "next" { return None; }
        value["version"].as_str()?.split('.').next()?.parse::<u32>().ok()
    }).filter(|_| cli.is_file()).ok_or_else(|| {
        let setup = if plan.folder.join("package-lock.json").is_file() { "npm ci" } else { "npm install" };
        format!("This app has no usable local Next.js installation. Review package.json with your instructor or project owner, then run {setup} in {} using Node.js and npm. Retry Build Next.js after setup. Classroom did not install dependencies or run a compiler.", plan.folder.display())
    })?;
    // The explicit confirmation allows the trusted app's code to run as the OS user.
    // Call Next directly so npm lifecycle hooks or package.json's build script are not invoked.
    let mut log = tempfile::tempfile().map_err(|_| "Could not prepare a compiler log.")?;
    let mut command = Command::new(&executable);
    command
        .current_dir(&plan.folder)
        .arg(cli)
        .arg("build")
        .stdin(Stdio::null());
    if version >= 16 {
        command.arg("--webpack");
    }
    env_for_node(&mut command, &executable)?;
    for fd in [true, false] {
        let capture = Stdio::from(
            log.try_clone()
                .map_err(|_| "Could not prepare a compiler log.")?,
        );
        if fd {
            command.stdout(capture);
        } else {
            command.stderr(capture);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = plan.folder.join("out/index.html");
    let original_output = fs::metadata(&output).and_then(|meta| meta.modified()).ok();
    let mut child = command
        .spawn()
        .map_err(|_| "Node.js could not start the local Next.js compiler.")?;
    let result = compiler_result(&mut child, &log)?;
    if result.success() {
        let export_written = fs::metadata(&output)
            .ok()
            .filter(|meta| meta.is_file())
            .and_then(|meta| meta.modified().ok())
            .is_some_and(|time| Some(time) != original_output);
        if export_written {
            return Ok(format!(
                "Next.js production build passed. Static export: {}",
                output.display()
            ));
        }
        return Ok(format!("Next.js production build passed in {}. This build did not produce a fresh out/index.html static export. Configure Next.js output: 'export' if this app supports a static export.", plan.folder.display()));
    }
    let len = log.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let mut tail = Vec::new();
    if log.seek(SeekFrom::Start(len.saturating_sub(2400))).is_ok() {
        let _ = log.take(2400).read_to_end(&mut tail);
    }
    let message = String::from_utf8_lossy(&tail);
    let clean: String = message
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect();
    Err(format!(
        "Next.js production build failed ({result}).\n{}",
        clean.trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_one_existing_next_app_without_creating_or_touching_files() {
        let work = tempfile::tempdir().unwrap();
        let folder = work.path().canonicalize().unwrap();
        let app = folder.join("ESPC3_Web");
        fs::create_dir(&app).unwrap();
        let package = r#"{"dependencies":{"next":"16.2.6"}}"#;
        fs::write(app.join("package.json"), package).unwrap();
        assert_eq!(plan_next_build(&folder).unwrap().folder, app);
        assert_eq!(
            fs::read_to_string(app.join("package.json")).unwrap(),
            package
        );
        assert!(!app.join("node_modules").exists());

        fs::write(folder.join("package.json"), package).unwrap();
        assert!(
            matches!(plan_next_build(&folder), Err(message) if message.contains("More than one"))
        );
    }
}
