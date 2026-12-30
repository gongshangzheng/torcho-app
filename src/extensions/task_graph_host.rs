//! Starts `tspec graph --no-open` on a free loopback port for the embedded task graph view.

use crate::extensions::webview::WebView;
use anyhow::{Context, Result, anyhow};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const START_TIMEOUT: Duration = Duration::from_secs(10);

pub struct TaskGraphHost {
    child: Child,
    pub url: String,
}

pub struct TaskGraphSession {
    pub webview: WebView,
    pub host: TaskGraphHost,
    pub change: String,
    pub cwd: PathBuf,
}

pub fn open(
    cwd: &Path,
    change: &str,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Result<TaskGraphSession> {
    let host = TaskGraphHost::start(cwd, change)?;
    let webview = WebView::new(&host.url, window, cx)
        .with_context(|| format!("cannot open WebView for {}", host.url))?;
    Ok(TaskGraphSession {
        webview,
        host,
        change: change.to_owned(),
        cwd: cwd.to_path_buf(),
    })
}

impl TaskGraphHost {
    pub fn start(cwd: &Path, change: &str) -> Result<Self> {
        if change.trim().is_empty() {
            return Err(anyhow!("change id is empty"));
        }
        let tspec = resolve_tspec()?;
        let port = free_port()?;
        let mut command = crate::spawn::detached_command(tspec.as_os_str());
        command
            .arg("graph")
            .arg("--no-open")
            .arg("--port")
            .arg(port.to_string())
            .arg("--cwd")
            .arg(cwd)
            .arg("--change")
            .arg(change)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if std::env::var_os("TSPEC_DIR").is_none() && cwd.join(".torcho/tspec").is_dir() {
            command.env("TSPEC_DIR", ".torcho/tspec");
        }
        apply_task_graph_core_args(&mut command, &crate::core_bin::pinned_task_graph_core());
        let mut child = command
            .spawn()
            .with_context(|| format!("cannot run {} graph", tspec.display()))?;
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!("tspec graph has no stderr pipe"));
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("task-graph-host".into())
            .spawn(move || {
                let mut sent = false;
                let mut lines = Vec::new();
                for line in BufReader::new(stderr).lines().map_while(std::result::Result::ok) {
                    if !sent && let Some(url) = parse_serving_url(&line, port) {
                        sent = true;
                        let _ = tx.send(Ok(url));
                        continue;
                    }
                    if lines.len() < 24 {
                        lines.push(line);
                    }
                }
                if !sent {
                    let detail = if lines.is_empty() {
                        "tspec graph exited before serving".to_owned()
                    } else {
                        format!("tspec graph exited before serving: {}", lines.join(" | "))
                    };
                    let _ = tx.send(Err(detail));
                }
            });
        if let Err(error) = spawned {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!("cannot start the task graph reader: {error}"));
        }
        match rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(url)) => Ok(Self { child, url }),
            Ok(Err(message)) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(anyhow!(message))
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(anyhow!(
                    "tspec graph did not report a serving URL within {} seconds",
                    START_TIMEOUT.as_secs()
                ))
            }
        }
    }
}

impl Drop for TaskGraphHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn resolve_tspec() -> Result<PathBuf> {
    if let Some(raw) = std::env::var_os("TORCHO_TASK_GRAPH_TSPEC").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(raw));
    }
    if let Some(found) = which_in(std::env::var_os("PATH").as_deref(), "tspec") {
        return Ok(found);
    }
    if let Some(path) = crate::core_bin::login_shell_path()
        && let Some(found) = which_in(Some(path.as_os_str()), "tspec")
    {
        return Ok(found);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin/tspec");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(anyhow!(
        "tspec not found; set TORCHO_TASK_GRAPH_TSPEC or install tspec on PATH"
    ))
}

fn which_in(path: Option<&std::ffi::OsStr>, name: &str) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("cannot bind a loopback port")?;
    let port = listener.local_addr()?.port();
    Ok(port)
}

fn parse_serving_url(line: &str, expected_port: u16) -> Option<String> {
    let prefix = format!("http://127.0.0.1:{expected_port}");
    line.split_whitespace().find_map(|token| {
        let rest = token.strip_prefix(&prefix)?;
        if !(rest.is_empty() || rest.starts_with('/') || rest.starts_with('?')) {
            return None;
        }
        Some(token.trim_end_matches(|c: char| matches!(c, ',' | '.' | ';' | ')')).to_owned())
    })
}

pub fn expand_path(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

pub fn discover_change(cwd: &Path) -> Option<String> {
    for relative in [".torcho/tspec/changes", "tspec/changes"] {
        let Ok(entries) = std::fs::read_dir(cwd.join(relative)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name != "archive")
            .collect();
        names.sort();
        if let Some(name) = names.into_iter().next() {
            return Some(name);
        }
    }
    None
}

fn apply_task_graph_core_args(command: &mut std::process::Command, core: &crate::core_bin::TaskGraphCore) {
    command.env("TORCHO_TASK_GRAPH_CORE_MODE", "app");
    match core {
        crate::core_bin::TaskGraphCore::Ready(path) if path.is_absolute() => {
            command.arg("--torcho-core").arg(path);
            command.env_remove("TORCHO_TASK_GRAPH_CORE_STATUS");
        }
        crate::core_bin::TaskGraphCore::Ready(_) => {
            command.env(
                "TORCHO_TASK_GRAPH_CORE_STATUS",
                crate::core_bin::TaskGraphCoreFailure::FixedFailed.code(),
            );
        }
        crate::core_bin::TaskGraphCore::Unavailable(reason) => {
            command.env("TORCHO_TASK_GRAPH_CORE_STATUS", reason.code());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(command: &std::process::Command) -> std::collections::HashMap<std::ffi::OsString, Option<std::ffi::OsString>> {
        command
            .get_envs()
            .map(|(key, value)| (key.to_owned(), value.map(|value| value.to_owned())))
            .collect()
    }

    #[test]
    fn parses_the_serving_line_from_tspec_graph() {
        assert_eq!(
            parse_serving_url(
                "serving http://127.0.0.1:4317/?change=demo - demo - read-only",
                4317
            )
            .as_deref(),
            Some("http://127.0.0.1:4317/?change=demo")
        );
        assert_eq!(parse_serving_url("starting", 4317), None);
        assert_eq!(
            parse_serving_url("serving http://127.0.0.1:4318/?change=demo", 4317),
            None
        );
    }

    #[test]
    fn passes_an_absolute_pinned_core_without_a_status() {
        let path = std::env::temp_dir().join("torcho-core");
        let mut command = std::process::Command::new("tspec");
        command.env("TORCHO_TASK_GRAPH_CORE_STATUS", "stale");
        apply_task_graph_core_args(&mut command, &crate::core_bin::TaskGraphCore::Ready(path.clone()));
        let expected: [&std::ffi::OsStr; 2] = [std::ffi::OsStr::new("--torcho-core"), path.as_os_str()];
        let args: Vec<&std::ffi::OsStr> = command.get_args().collect();
        assert_eq!(args, expected);
        let envs = environment(&command);
        assert_eq!(
            envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_MODE")).and_then(|value| value.as_deref()),
            Some(std::ffi::OsStr::new("app"))
        );
        assert_eq!(
            envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_STATUS")),
            Some(&None),
            "a successful pin must clear an inherited status"
        );
    }

    #[test]
    fn failure_reasons_become_status_codes_without_a_core_argument() {
        for (reason, code) in [
            (crate::core_bin::TaskGraphCoreFailure::Unavailable, "active_core_unavailable"),
            (crate::core_bin::TaskGraphCoreFailure::NotExecutable, "active_core_not_executable"),
            (crate::core_bin::TaskGraphCoreFailure::OutsideRepository, "active_core_outside_repository"),
            (crate::core_bin::TaskGraphCoreFailure::WslGuestPath, "wsl_guest_path_unsupported"),
            (crate::core_bin::TaskGraphCoreFailure::FixedFailed, "active_core_fixed_failed"),
        ] {
            let mut command = std::process::Command::new("tspec");
            apply_task_graph_core_args(&mut command, &crate::core_bin::TaskGraphCore::Unavailable(reason));
            assert!(command.get_args().next().is_none(), "{code}: must not pass an executable path");
            let envs = environment(&command);
            assert_eq!(
                envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_MODE")).and_then(|value| value.as_deref()),
                Some(std::ffi::OsStr::new("app"))
            );
            assert_eq!(
                envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_STATUS")).and_then(|value| value.as_deref()),
                Some(std::ffi::OsStr::new(code))
            );
        }
    }

    #[test]
    fn relative_or_bare_hc_paths_are_not_passed_to_the_page() {
        for path in ["hc", "bin/herdr-core"] {
            let mut command = std::process::Command::new("tspec");
            apply_task_graph_core_args(
                &mut command,
                &crate::core_bin::TaskGraphCore::Ready(std::path::PathBuf::from(path)),
            );
            assert!(command.get_args().next().is_none(), "{path}: must not be passed as --torcho-core");
            let envs = environment(&command);
            assert_eq!(
                envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_MODE")).and_then(|value| value.as_deref()),
                Some(std::ffi::OsStr::new("app"))
            );
            assert_eq!(
                envs.get(std::ffi::OsStr::new("TORCHO_TASK_GRAPH_CORE_STATUS")).and_then(|value| value.as_deref()),
                Some(std::ffi::OsStr::new("active_core_fixed_failed"))
            );
        }
    }

    #[cfg(unix)]
    fn write_executable(path: &Path, contents: &str) {
        use std::os::unix::fs::PermissionsExt;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn fake_core(dir: &Path, version: &str, sentinel: Option<&Path>) -> PathBuf {
        let path = dir.join("herdr-core");
        let touch = sentinel.map_or_else(String::new, |sentinel| {
            format!(
                "printf ran > '{}'\n",
                sentinel.to_string_lossy().replace('\'', "'\\''")
            )
        });
        write_executable(
            &path,
            &format!(
                "#!/bin/sh\n{touch}if [ \"$1\" = \"--version\" ]; then echo 'hc {version}'; exit 0; fi\nexit 1\n"
            ),
        );
        path
    }

    #[cfg(unix)]
    fn fake_tspec(root: &Path) -> PathBuf {
        let path = root.join("bin/tspec");
        write_executable(
            &path,
            r#"#!/bin/sh
printf '%s\n' "$@" > "$TORCHO_TEST_ARGS"
printf '%s' "${TORCHO_TASK_GRAPH_CORE_MODE-__unset__}" > "$TORCHO_TEST_MODE"
printf '%s' "${TORCHO_TASK_GRAPH_CORE_STATUS-__unset__}" > "$TORCHO_TEST_STATUS"
port=""
previous=""
for arg in "$@"; do
  if [ "$previous" = "--port" ]; then port="$arg"; fi
  previous="$arg"
done
printf 'serving http://127.0.0.1:%s/ - demo - read-only\n' "$port" >&2
exec sleep 30
"#,
        );
        path
    }

    #[cfg(unix)]
    fn run_in_isolated_process(test: &str, marker: &str) -> bool {
        if std::env::var_os(marker).is_some() {
            return false;
        }
        let filter = format!("extensions::task_graph_host::tests::{test}");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", filter.as_str(), "--nocapture"])
            .env(marker, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        true
    }

    #[cfg(unix)]
    fn install_task_graph_env(root: &Path, cwd: &Path, path: &std::ffi::OsStr) -> (PathBuf, PathBuf, PathBuf) {
        let tspec = fake_tspec(root);
        let args = root.join("args");
        let mode = root.join("mode");
        let status = root.join("status");
        // SAFETY: the test runs in an isolated child process that owns its environment.
        unsafe {
            std::env::set_var("PATH", path);
            std::env::set_var("TORCHO_TASK_GRAPH_TSPEC", &tspec);
            std::env::set_var("TORCHO_TEST_ARGS", &args);
            std::env::set_var("TORCHO_TEST_MODE", &mode);
            std::env::set_var("TORCHO_TEST_STATUS", &status);
        }
        std::fs::create_dir_all(cwd).unwrap();
        (args, mode, status)
    }

    #[cfg(unix)]
    fn core_args(args: &Path) -> Vec<String> {
        std::fs::read_to_string(args)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn reopening_task_graph_reuses_the_pinned_core_without_rediscovery() {
        const MARKER: &str = "TORCHO_TEST_TASK_GRAPH_REOPEN";
        if run_in_isolated_process("reopening_task_graph_reuses_the_pinned_core_without_rediscovery", MARKER) {
            return;
        }
        let root = std::env::temp_dir().join(format!("torcho-task-graph-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let core_a = fake_core(&root.join("core-a"), "0.1.1", None);
        let core_b_sentinel = root.join("core-b-ran");
        let core_b = fake_core(&root.join("core-b"), "0.1.2", Some(&core_b_sentinel));
        crate::core_bin::pin_task_graph_core(Some(core_a.to_str().unwrap()), &cwd);
        let expected = core_a.canonicalize().unwrap();
        assert_eq!(
            crate::core_bin::pinned_task_graph_core(),
            crate::core_bin::TaskGraphCore::Ready(expected.clone())
        );
        let path = std::env::join_paths([
            core_b.parent().unwrap().to_path_buf(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let (args_path, mode_path, status_path) = install_task_graph_env(&root, &cwd, &path);
        let expected = expected.to_string_lossy().into_owned();
        for attempt in 0..2 {
            let host = TaskGraphHost::start(&cwd, "demo").unwrap();
            assert!(host.url.starts_with("http://127.0.0.1:"));
            let args = core_args(&args_path);
            let core_positions: Vec<usize> = args
                .iter()
                .enumerate()
                .filter_map(|(index, arg)| (arg == "--torcho-core").then_some(index))
                .collect();
            assert_eq!(core_positions.len(), 1, "attempt {attempt}: {args:?}");
            assert_eq!(
                args.get(core_positions[0] + 1).map(String::as_str),
                Some(expected.as_str()),
                "attempt {attempt}: {args:?}"
            );
            assert_eq!(std::fs::read_to_string(&mode_path).unwrap(), "app");
            assert_eq!(std::fs::read_to_string(&status_path).unwrap(), "__unset__");
            drop(host);
        }
        assert!(
            !core_b_sentinel.exists(),
            "reopening must not execute another core from PATH"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reopening_task_graph_keeps_the_pinned_failure_without_rediscovery() {
        const MARKER: &str = "TORCHO_TEST_TASK_GRAPH_FAILURE";
        if run_in_isolated_process("reopening_task_graph_keeps_the_pinned_failure_without_rediscovery", MARKER) {
            return;
        }
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("torcho-task-graph-failure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let invalid_core = root.join("core-invalid/herdr-core");
        std::fs::create_dir_all(invalid_core.parent().unwrap()).unwrap();
        std::fs::write(&invalid_core, "#!/bin/sh\necho 'hc 0.1.1'\n").unwrap();
        std::fs::set_permissions(&invalid_core, std::fs::Permissions::from_mode(0o644)).unwrap();
        let core_b_sentinel = root.join("core-b-ran");
        let core_b = fake_core(&root.join("core-b"), "0.1.2", Some(&core_b_sentinel));
        crate::core_bin::pin_task_graph_core(Some(invalid_core.to_str().unwrap()), &cwd);
        let failure = crate::core_bin::TaskGraphCore::Unavailable(
            crate::core_bin::TaskGraphCoreFailure::NotExecutable,
        );
        assert_eq!(crate::core_bin::pinned_task_graph_core(), failure);
        crate::core_bin::pin_task_graph_core(Some(core_b.to_str().unwrap()), &cwd);
        assert_eq!(crate::core_bin::pinned_task_graph_core(), failure);
        let path = std::env::join_paths([
            core_b.parent().unwrap().to_path_buf(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let (args_path, mode_path, status_path) = install_task_graph_env(&root, &cwd, &path);

        let host = TaskGraphHost::start(&cwd, "demo").unwrap();
        assert!(host.url.starts_with("http://127.0.0.1:"));
        let args = core_args(&args_path);
        assert!(
            !args.iter().any(|arg| arg == "--torcho-core"),
            "failure must not pass a core path: {args:?}"
        );
        assert_eq!(std::fs::read_to_string(&mode_path).unwrap(), "app");
        assert_eq!(
            std::fs::read_to_string(&status_path).unwrap(),
            "active_core_not_executable"
        );
        drop(host);

        fake_core(invalid_core.parent().unwrap(), "0.1.1", None);
        let host = TaskGraphHost::start(&cwd, "demo").unwrap();
        assert!(host.url.starts_with("http://127.0.0.1:"));
        let args = core_args(&args_path);
        assert!(
            !args.iter().any(|arg| arg == "--torcho-core"),
            "the pinned failure must stay failed after the candidate is replaced: {args:?}"
        );
        assert_eq!(std::fs::read_to_string(&mode_path).unwrap(), "app");
        assert_eq!(
            std::fs::read_to_string(&status_path).unwrap(),
            "active_core_not_executable"
        );
        drop(host);
        assert!(
            !core_b_sentinel.exists(),
            "a pinned failure must not execute another core from PATH"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
