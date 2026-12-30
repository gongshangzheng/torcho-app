//! Finding herdr-core (`hc`) on this machine. The app doesn't carry one: it
//! uses the core people installed, or installs the core's own release.
//!
//! Where it looks, in order: `core` in settings.json; this process's PATH;
//! the person's login shell's PATH (an app opened from the Dock or a
//! launcher doesn't get it); then the usual install places. A candidate
//! counts only if `--version` says `hc …`: some window managers ship an
//! unrelated `hc`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

#[cfg(any(target_os = "macos", all(test, unix)))]
mod cli_link;

static BIN: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(target_os = "macos")]
pub fn install_cli_link() {
    if let Err(e) = std::thread::Builder::new().name("cli-link".into()).spawn(|| {
        let result = std::env::current_exe().and_then(|exe| cli_link::ensure(&crate::mods::home(), &exe));
        if let Err(e) = result {
            tracing::warn!("cannot install torcho-app CLI link: {e}");
        }
    }) {
        tracing::warn!("cannot start torcho-app CLI setup: {e}");
    }
}

/// The core the app runs (`hc` until one is found).
pub fn path() -> PathBuf {
    BIN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_else(|| PathBuf::from("hc"))
}

/// A command that runs the active `herdr-core` (on the host or inside WSL).
pub fn command() -> Command {
    let bin = path();
    if crate::wsl::active().is_some() {
        crate::wsl::command(bin, None)
    } else {
        crate::spawn::command(bin)
    }
}

/// Uses this core from now on, and puts its folder on PATH ahead of any
/// other `hc`, so mods' `hc()` and anything the app runs find the same one.
pub fn use_core(bin: PathBuf) {
    if crate::wsl::active().is_some() {
        if let Some(dir) = bin.parent() {
            crate::wsl::prepend_path(dir);
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(joined) = path_for_core(&path, &bin, &hc_names()) {
            // SAFETY: set once at start, before other threads read the environment.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
    *BIN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(bin);
}

/// PATH where `hc` finds `bin`, or None if it already does. The folder goes
/// just before the first entry that may hold another `hc`, so NixOS keeps
/// /run/wrappers/bin ahead of it.
fn path_for_core(path: &std::ffi::OsStr, bin: &Path, hc_names: &[String]) -> Option<std::ffi::OsString> {
    let dir = bin.parent()?;
    let dirs: Vec<PathBuf> = if path.is_empty() { Vec::new() } else { std::env::split_paths(path).collect() };
    // Relative entries (``, `.`) are another folder in each pane: assume an `hc` there.
    // Shells pick different names, so another folder is ours only if every `hc` in it is the core.
    let hcs_in = |d: &Path| hc_names.iter().map(|name| d.join(name)).filter(|hc| hc.is_file()).collect::<Vec<_>>();
    let stop = dirs.iter().position(|d| d.is_relative() || !hcs_in(d).is_empty());
    if let Some(d) = stop.map(|i| &dirs[i])
        && d.is_absolute()
        && (d == dir || bin.canonicalize().is_ok_and(|core| hcs_in(d).iter().all(|hc| hc.canonicalize().is_ok_and(|hc| hc == core))))
    {
        return None;
    }
    let (before, after) = dirs.split_at(stop.unwrap_or(0));
    let others = |d: &&PathBuf| *d != dir;
    let dirs = before.iter().filter(others).map(PathBuf::as_path).chain([dir]).chain(after.iter().filter(others).map(PathBuf::as_path));
    std::env::join_paths(dirs).ok()
}

/// The file names a shell runs for `hc`.
fn hc_names() -> Vec<String> {
    if cfg!(windows) { pathext_names(&std::env::var("PATHEXT").unwrap_or_default()) } else { vec!["hc".into()] }
}

/// Windows shells try each PATHEXT extension, and PowerShell also runs
/// `.ps1` scripts, so an earlier `hc.cmd` or `hc.ps1` wins over our `hc.exe`.
fn pathext_names(pathext: &str) -> Vec<String> {
    let pathext = if pathext.trim().is_empty() { ".COM;.EXE;.BAT;.CMD" } else { pathext };
    let exts = pathext.split(';').map(str::trim).filter(|ext| !ext.is_empty());
    exts.chain([".ps1"]).map(|ext| format!("hc{}", ext.to_ascii_lowercase())).collect()
}

/// Finder and Dock launches don't inherit the person's shell PATH.
#[cfg(target_os = "macos")]
pub fn fill_path() {
    if std::os::unix::process::parent_id() != 1 {
        return;
    }
    let home = crate::mods::home();
    let current = std::env::var_os("PATH").unwrap_or_default();
    if let Some(path) = merged_path(login_shell_path().as_deref(), &usual_dirs(&home)[..3], &current) {
        // SAFETY: called at startup, before other threads read the environment.
        unsafe { std::env::set_var("PATH", path) };
    }
}

#[cfg(any(target_os = "macos", test))]
fn merged_path(login: Option<&std::ffi::OsStr>, usual: &[PathBuf], current: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = login.map(|path| dirs_on(path).collect()).unwrap_or_default();
    dirs.extend_from_slice(usual);
    dirs.extend(dirs_on(current));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    std::env::join_paths(dirs).ok()
}

/// `hc X.Y.Z` if this binary is herdr-core and runs.
pub fn version(bin: &Path) -> Option<String> {
    if crate::wsl::active().is_some() {
        return crate::wsl::version(bin).ok().flatten();
    }
    let out = crate::spawn::command(bin).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && text.starts_with("hc ")).then_some(text)
}

/// The first herdr-core found, or None; WSL reachability failures remain errors.
pub fn find(configured: Option<&str>) -> Result<Option<PathBuf>, String> {
    if crate::wsl::active().is_some() {
        return crate::wsl::find_core(configured);
    }
    Ok(find_host(configured))
}

fn find_host(configured: Option<&str>) -> Option<PathBuf> {
    let home = crate::mods::home();
    let startup_cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let usual = usual_dirs(&home);
    let path = std::env::var_os("PATH");
    let core_dirs = std::env::var_os("HERDR_CORE_DIRS");
    find_host_in(
        configured,
        &startup_cwd,
        &TaskGraphCoreSearch {
            home: &home,
            path: path.as_deref(),
            core_dirs: core_dirs.as_deref(),
            usual: &usual,
            wsl: false,
        },
        login_shell_path,
    )
}

fn find_host_in<F>(
    configured: Option<&str>,
    startup_cwd: &Path,
    search: &TaskGraphCoreSearch<'_>,
    login_path: F,
) -> Option<PathBuf>
where
    F: FnOnce() -> Option<std::ffi::OsString>,
{
    // A normal connection keeps the old fallback behavior: an unusable configured
    // path falls through to discovery. The Wiki pin instead rejects the first
    // candidate and stays unavailable when it fails.
    if let Some(candidate) = configured_core_candidate(configured, search.home, startup_cwd)
        && let Ok(found) = probe_host_core(&candidate, startup_cwd, false)
    {
        return Some(found);
    }
    if let Some(core_dirs) = search.core_dirs {
        return core_dir_core_candidates(core_dirs, startup_cwd)
            .into_iter()
            .find_map(|candidate| probe_host_core(&candidate, startup_cwd, false).ok());
    }
    if let Some(found) = quick_core_candidates(search.path, search.usual, startup_cwd)
        .into_iter()
        .find_map(|candidate| probe_host_core(&candidate, startup_cwd, false).ok())
    {
        return Some(found);
    }
    login_path().and_then(|login| {
        login_core_candidates(&login, startup_cwd)
            .into_iter()
            .find_map(|candidate| probe_host_core(&candidate, startup_cwd, false).ok())
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskGraphCore {
    Ready(PathBuf),
    Unavailable(TaskGraphCoreFailure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskGraphCoreFailure {
    Unavailable,
    NotExecutable,
    OutsideRepository,
    WslGuestPath,
    FixedFailed,
}

impl TaskGraphCoreFailure {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "active_core_unavailable",
            Self::NotExecutable => "active_core_not_executable",
            Self::OutsideRepository => "active_core_outside_repository",
            Self::WslGuestPath => "wsl_guest_path_unsupported",
            Self::FixedFailed => "active_core_fixed_failed",
        }
    }
}

static TASK_GRAPH_CORE: Mutex<Option<TaskGraphCore>> = Mutex::new(None);

pub fn pinned_task_graph_core() -> TaskGraphCore {
    TASK_GRAPH_CORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or(TaskGraphCore::Unavailable(TaskGraphCoreFailure::FixedFailed))
}

pub fn pin_task_graph_core(configured: Option<&str>, startup_cwd: &Path) {
    if TASK_GRAPH_CORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some() {
        return;
    }
    let selection = if crate::wsl::active().is_some() {
        TaskGraphCore::Unavailable(TaskGraphCoreFailure::WslGuestPath)
    } else {
        let home = crate::mods::home();
        let usual = usual_dirs(&home);
        let path = std::env::var_os("PATH");
        let core_dirs = std::env::var_os("HERDR_CORE_DIRS");
        select_task_graph_core(
            configured,
            startup_cwd,
            &TaskGraphCoreSearch {
                home: &home,
                path: path.as_deref(),
                core_dirs: core_dirs.as_deref(),
                usual: &usual,
                wsl: false,
            },
            login_shell_path,
        )
    };
    let mut pinned = TASK_GRAPH_CORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if pinned.is_none() {
        *pinned = Some(selection);
    }
}

struct TaskGraphCoreSearch<'a> {
    home: &'a Path,
    path: Option<&'a std::ffi::OsStr>,
    core_dirs: Option<&'a std::ffi::OsStr>,
    usual: &'a [PathBuf],
    wsl: bool,
}

fn select_task_graph_core<F>(
    configured: Option<&str>,
    startup_cwd: &Path,
    search: &TaskGraphCoreSearch<'_>,
    login_path: F,
) -> TaskGraphCore
where
    F: FnOnce() -> Option<std::ffi::OsString>,
{
    if search.wsl {
        return TaskGraphCore::Unavailable(TaskGraphCoreFailure::WslGuestPath);
    }
    if let Some(candidate) = configured_core_candidate(configured, search.home, startup_cwd) {
        return validate_task_graph_core(&candidate, startup_cwd);
    }
    if let Some(core_dirs) = search.core_dirs {
        return match first_existing(core_dir_core_candidates(core_dirs, startup_cwd).into_iter()) {
            Some(candidate) => validate_task_graph_core(&candidate, startup_cwd),
            None => TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable),
        };
    }
    let mut candidate =
        first_existing(quick_core_candidates(search.path, search.usual, startup_cwd).into_iter());
    if candidate.is_none()
        && let Some(login) = login_path()
    {
        candidate = first_existing(login_core_candidates(&login, startup_cwd).into_iter());
    }
    match candidate {
        Some(candidate) => validate_task_graph_core(&candidate, startup_cwd),
        None => TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable),
    }
}

fn configured_core_candidate(configured: Option<&str>, home: &Path, startup_cwd: &Path) -> Option<PathBuf> {
    configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|configured| resolve_dir(&expand(configured, home), startup_cwd))
}

fn core_dir_core_candidates(core_dirs: &std::ffi::OsStr, startup_cwd: &Path) -> Vec<PathBuf> {
    std::env::split_paths(core_dirs)
        .map(|dir| resolve_dir(&dir, startup_cwd))
        .flat_map(|dir| names(&dir))
        .collect()
}

fn quick_core_candidates(
    path: Option<&std::ffi::OsStr>,
    usual: &[PathBuf],
    startup_cwd: &Path,
) -> Vec<PathBuf> {
    path.map(|path| dirs_on(path).collect::<Vec<PathBuf>>()).unwrap_or_default()
        .into_iter()
        .chain(usual.iter().cloned())
        .map(|dir| resolve_dir(&dir, startup_cwd))
        .flat_map(|dir| names(&dir))
        .collect()
}

fn login_core_candidates(login: &std::ffi::OsStr, startup_cwd: &Path) -> Vec<PathBuf> {
    dirs_on(login)
        .map(|dir| resolve_dir(&dir, startup_cwd))
        .flat_map(|dir| names(&dir))
        .collect()
}

fn first_existing(mut candidates: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.find(|candidate| candidate.symlink_metadata().is_ok())
}

fn resolve_dir(dir: &Path, startup_cwd: &Path) -> PathBuf {
    if dir.is_absolute() || is_wsl_guest_path(dir) {
        dir.to_path_buf()
    } else {
        startup_cwd.join(dir)
    }
}

fn is_wsl_guest_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    normalized.starts_with("\\\\wsl$\\") || normalized.starts_with("\\\\wsl.localhost\\")
}

fn validate_task_graph_core(candidate: &Path, startup_cwd: &Path) -> TaskGraphCore {
    match probe_host_core(candidate, startup_cwd, true) {
        Ok(real) => TaskGraphCore::Ready(real),
        Err(failure) => TaskGraphCore::Unavailable(failure),
    }
}

fn probe_host_core(candidate: &Path, startup_cwd: &Path, reject_repository: bool) -> Result<PathBuf, TaskGraphCoreFailure> {
    if is_wsl_guest_path(candidate) {
        return Err(TaskGraphCoreFailure::WslGuestPath);
    }
    if !candidate.is_absolute() {
        return Err(TaskGraphCoreFailure::Unavailable);
    }
    let Ok(real) = std::fs::canonicalize(candidate) else {
        return Err(TaskGraphCoreFailure::Unavailable);
    };
    if is_wsl_guest_path(&real) {
        return Err(TaskGraphCoreFailure::WslGuestPath);
    }
    if is_legacy_core_bundle(&real) {
        return Err(TaskGraphCoreFailure::Unavailable);
    }
    let Ok(metadata) = std::fs::metadata(&real) else {
        return Err(TaskGraphCoreFailure::Unavailable);
    };
    if !is_executable(&metadata) {
        return Err(TaskGraphCoreFailure::NotExecutable);
    }
    if reject_repository
        && let Some(top) = git_worktree_top(startup_cwd)
        && real.starts_with(&top)
    {
        return Err(TaskGraphCoreFailure::OutsideRepository);
    }
    match version(&real) {
        Some(_) => Ok(real),
        None => Err(TaskGraphCoreFailure::FixedFailed),
    }
}

fn is_legacy_core_bundle(path: &Path) -> bool {
    path.ancestors().any(|ancestor| {
        ancestor.file_name().is_some_and(|name| name == "herdr-core")
            && ancestor.parent().and_then(Path::file_name).is_some_and(|name| name == "share")
            && ancestor
                .parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .is_some_and(|name| name == ".local")
    })
}

fn is_executable(metadata: &std::fs::Metadata) -> bool {
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn git_worktree_top(cwd: &Path) -> Option<PathBuf> {
    let output = crate::spawn::command("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let top = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if top.is_empty() {
        return None;
    }
    let top = PathBuf::from(top);
    Some(std::fs::canonicalize(&top).unwrap_or(top))
}

fn expand(p: &str, home: &Path) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(p),
    }
}

fn names(dir: &Path) -> [PathBuf; 2] {
    let exe = std::env::consts::EXE_SUFFIX;
    [dir.join(format!("herdr-core{exe}")), dir.join(format!("hc{exe}"))]
}

fn dirs_on(path: &std::ffi::OsStr) -> impl Iterator<Item = PathBuf> + '_ {
    std::env::split_paths(path)
}

/// Where herdr-core gets installed: its own installer and Torcho 1.x's
/// (~/.local/bin), Homebrew, mise, Nix, cargo.
fn usual_dirs(home: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Local"));
        return vec![local.join("Programs/herdr-core"), home.join(".cargo/bin")];
    }
    let mut dirs = vec![
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".local/share/mise/shims"),
        home.join(".nix-profile/bin"),
        PathBuf::from("/run/current-system/sw/bin"),
        home.join(".cargo/bin"),
    ];
    if cfg!(target_os = "macos") {
        dirs.push(home.join(".local/share/torcho-core/current/Contents/MacOS"));
    }
    dirs
}

/// The PATH the person's login shell sets up, or None if it doesn't answer quickly.
pub(crate) fn login_shell_path() -> Option<std::ffi::OsString> {
    if cfg!(windows) {
        return None;
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mut child = crate::spawn::detached_command(shell)
        .args(["-lc", "printf 'herdr-path[%s]herdr-path' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A slow or interactive shell profile must not hold up the app.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().ok()?.is_some() {
            break;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    login_path_answer(&out)
}

/// The PATH inside the probe's frame: a chatty profile prints around it, and a shell that
/// doesn't speak sh (nushell) answers an error, nothing, or `$PATH` literally.
fn login_path_answer(out: &str) -> Option<std::ffi::OsString> {
    let (_, rest) = out.split_once("herdr-path[")?;
    let (path, _) = rest.rsplit_once("]herdr-path")?;
    (!path.is_empty() && path != "$PATH").then(|| path.into())
}

/// Torcho Core's releases; the installer always takes the latest published
/// release rather than a pinned tag.
fn core_releases() -> String {
    std::env::var("TORCHO_RELEASES_URL")
        .unwrap_or_else(|_| "https://github.com/gongshangzheng/torcho-core/releases".into())
        .trim_end_matches('/')
        .to_owned()
}

fn core_installer_url(releases: &str, script: &str) -> String {
    format!("{}/latest/download/{script}", releases.trim_end_matches('/'))
}

/// Installs the core's latest release with its own installer (into
/// ~/.local/bin, or HC_INSTALL_DIR), then finds it. Err: what went wrong.
pub fn install() -> Result<PathBuf, String> {
    let releases = core_releases();
    if crate::wsl::active().is_some() {
        return crate::wsl::install_core(&releases);
    }
    let installer = core_installer_url(&releases, if cfg!(windows) { "install.ps1" } else { "install.sh" });
    let mut cmd = if cfg!(windows) {
        let mut c = crate::spawn::command("powershell");
        c.args(["-NoProfile", "-Command", &format!("irm {installer} | iex")]);
        c
    } else {
        let mut c = crate::spawn::command("sh");
        c.args(["-c", &format!("curl -fsSL {installer} | sh")]);
        c
    };
    cmd.env("TORCHO_RELEASES_URL", &releases);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("cannot run the installer: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if err.is_empty() { "the installer failed".into() } else { err });
    }
    let home = crate::mods::home();
    let dir = std::env::var_os("HC_INSTALL_DIR").map(PathBuf::from).unwrap_or_else(|| {
        if cfg!(windows) {
            usual_dirs(&home).remove(0)
        } else {
            home.join(".local/bin")
        }
    });
    let bin = dir.join(format!("herdr-core{}", std::env::consts::EXE_SUFFIX));
    if version(&bin).is_some() {
        return Ok(bin);
    }
    // Torcho Core's macOS installer keeps the executable in its app bundle.
    if cfg!(target_os = "macos") {
        let bundled = home.join(".local/share/torcho-core/current/Contents/MacOS/herdr-core");
        if version(&bundled).is_some() {
            return Ok(bundled);
        }
    }
    Err("installed, but herdr-core doesn't run".into())
}

/// Updates the core to its latest release (`hc update`: same generation only,
/// terminals kept). Ok: the version it runs now. Err: what it said, e.g.
/// "belongs to Homebrew: brew upgrade herdr-core".
pub fn update() -> Result<String, String> {
    update_to(None)
}

/// `hc update --version X`: at least X (a newer core stays). Cores before 0.1.5 lack it.
pub fn update_to(at_least: Option<&str>) -> Result<String, String> {
    let mut cmd = command();
    cmd.args(["update", "--json"]);
    if let Some(v) = at_least {
        cmd.args(["--version", v]);
    }
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("cannot run hc update: {e}"))?;
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    if out.status.success() {
        let now = reply.get("now").and_then(|v| v.as_str()).unwrap_or("the latest").to_owned();
        #[cfg(target_os = "macos")]
        ensure_core_bundle(&now)?;
        return Ok(now);
    }
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap_or_default();
    let message = err.pointer("/error/message").and_then(|v| v.as_str()).map(str::to_owned);
    let hint = err.pointer("/error/hint").and_then(|v| v.as_str()).map(|h| format!(" ({h})")).unwrap_or_default();
    Err(message.map(|m| m + &hint).unwrap_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_owned()))
}

#[cfg(any(target_os = "macos", all(test, unix)))]
const BUNDLE_INSTALL_SCRIPT: &str = "installer=$(curl -fsSL \"$1/latest/download/install.sh\") && case \"$installer\" in *HC_BUNDLE_ONLY*) printf '%s\\n' \"$installer\" | sh ;; *) exit 0 ;; esac";

#[cfg(any(target_os = "macos", all(test, unix)))]
fn bundle_completion_path(bin: &Path, home: &Path) -> bool {
    bin.starts_with(home)
        && !bin.ends_with("Contents/MacOS/herdr-core")
        && !["/Cellar/", "/nix/store/", "/mise/installs/"]
            .iter().any(|marker| bin.to_string_lossy().contains(marker))
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn bundle_completion_writable(bin: &Path) -> bool {
    bin.parent().is_some_and(|dir| {
        Command::new("/bin/sh").args(["-c", "test -w \"$1\"", "sh"]).arg(dir).status().is_ok_and(|status| status.success())
    })
}

/// Old core updaters copied only the bare executable. Finish that upgrade
/// with the current installer, which retains the complete signed app bundle.
#[cfg(target_os = "macos")]
fn ensure_core_bundle(version: &str) -> Result<(), String> {
    let bin = path();
    let resolved = bin.canonicalize().unwrap_or_else(|_| bin.clone());
    if !bundle_completion_path(&resolved, &crate::mods::home()) || !bundle_completion_writable(&resolved) {
        return Ok(());
    }
    // Never replace a contributor's build, package-manager core, or a host app.
    let official = crate::spawn::command("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R", "=identifier \"dev.herdr.core\" and anchor apple generic and certificate leaf[subject.OU] = \"2W9652Q7QR\""])
        .arg(&bin).output().is_ok_and(|out| out.status.success());
    if !official {
        return Ok(());
    }
    let releases = core_releases();
    let mut cmd = crate::spawn::command("sh");
    cmd.args([
        "-c",
        BUNDLE_INSTALL_SCRIPT,
        "sh",
        &releases,
    ]);
    cmd.env("TORCHO_RELEASES_URL", &releases);
    cmd.env("HC_BUNDLE_ONLY", "1");
    if let Some(v) = version.strip_prefix("hc ") {
        cmd.env("HC_VERSION", v);
    }
    if resolved.is_absolute()
        && let Some(dir) = resolved.parent()
    {
        cmd.env("HC_INSTALL_DIR", dir);
    }
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot finish core bundle installation: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_shell_answer_is_the_path_inside_the_frame() {
        for path in ["/opt/homebrew/bin:/usr/bin::/bin", ".:/custom/agents/bin:/usr/bin", "~/bin:/opt/$x/bin:bin", ":/usr/bin:", ":"] {
            let framed = format!("Welcome!\nherdr-path[{path}]herdr-path\nbye\n");
            assert_eq!(login_path_answer(&framed).as_deref(), Some(std::ffi::OsStr::new(path)), "{path:?}");
        }
        // What nushell answers, a shell that printed nothing, and an unexpanded PATH.
        for garbage in ["Error: nu::parser::missing_flag_param", "", "/usr/bin:/bin", "herdr-path[]herdr-path", "herdr-path[$PATH]herdr-path"] {
            assert_eq!(login_path_answer(garbage), None, "{garbage:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_independent_core_bundle_is_a_discovery_fallback() {
        let home = Path::new("/Users/test");
        let dir = home.join(".local/share/torcho-core/current/Contents/MacOS");
        let legacy = home.join(".local/share/herdr-core/current/Contents/MacOS");
        let dirs = usual_dirs(home);
        assert_eq!(dirs.last(), Some(&dir));
        assert!(!dirs.contains(&legacy));
        assert_eq!(names(&dir)[0], dir.join("herdr-core"));
    }

    #[test]
    fn core_installer_links_to_the_latest_torcho_core_release() {
        let releases = "https://github.com/gongshangzheng/torcho-core/releases";
        assert_eq!(core_installer_url(releases, "install.sh"), format!("{releases}/latest/download/install.sh"));
        assert_eq!(core_installer_url(&format!("{releases}/"), "install.ps1"), format!("{releases}/latest/download/install.ps1"));
    }

    #[cfg(unix)]
    #[test]
    fn setup_can_replace_an_unusable_core_before_reconnecting() {
        const CHILD: &str = "HERDR_TEST_RESELECT_CORE";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "core_bin::tests::setup_can_replace_an_unusable_core_before_reconnecting", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("herdr-core-reselect-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let bad = root.join("bad-hc");
        std::fs::write(&bad, "#!/bin/sh\nif [ \"$1\" = --version ]; then echo hc 0.1.18; exit; fi\nread hello\necho unusable >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o755)).unwrap();
        for replacement in ["chosen", "installed"] {
            use_core(find(Some(bad.to_str().unwrap())).unwrap().unwrap());
            assert!(crate::hc::Core::connect().is_err());
            let good = root.join(replacement);
            let hello = serde_json::json!({"result": {"selected": replacement}});
            std::fs::write(&good, format!("#!/bin/sh\nread hello\necho '{hello}'\n")).unwrap();
            std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o755)).unwrap();
            use_core(good.clone());
            let core = crate::hc::Core::connect().unwrap_or_else(|e| panic!("{replacement}: {e:#}"));
            assert_eq!(path(), good);
            assert_eq!(core.hello["selected"], replacement);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn startup_path_keeps_shell_order_and_falls_back_to_usual_dirs() {
        let usual = [PathBuf::from("/home/test/.local/bin"), PathBuf::from("/opt/homebrew/bin")];
        let current = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let login = std::env::join_paths(["/custom/bin", "/opt/homebrew/bin", "/usr/bin"]).unwrap();
        let merged = merged_path(Some(&login), &usual, &current).unwrap();
        assert_eq!(std::env::split_paths(&merged).collect::<Vec<_>>(), ["/custom/bin", "/opt/homebrew/bin", "/usr/bin", "/home/test/.local/bin", "/bin"].map(PathBuf::from));
        let fallback = merged_path(None, &usual, &current).unwrap();
        assert_eq!(std::env::split_paths(&fallback).collect::<Vec<_>>(), ["/home/test/.local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    }

    #[cfg(unix)]
    #[test]
    fn bundle_completion_skips_managed_and_system_paths() {
        let home = Path::new("/Users/test");
        assert!(bundle_completion_path(&home.join(".local/bin/herdr-core"), home));
        for bin in [
            "/usr/local/bin/herdr-core",
            "/opt/homebrew/Cellar/herdr-core/1/bin/herdr-core",
            "/nix/store/abc/bin/herdr-core",
            "/Users/test/.local/share/mise/installs/herdr-core/1/herdr-core",
            "/Users/test/.local/share/torcho-core/current/Contents/MacOS/herdr-core",
            "/Users/test/.local/share/herdr-core/current/Contents/MacOS/herdr-core",
        ] {
            assert!(!bundle_completion_path(Path::new(bin), home), "{bin}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn bundle_completion_skips_unwritable_directories() {
        assert!(bundle_completion_writable(&std::env::temp_dir().join("herdr-core")));
        assert!(!bundle_completion_writable(Path::new("/nonexistent/herdr-core")));
        let root = Command::new("id").arg("-u").output().unwrap().stdout == b"0\n";
        if !root {
            assert!(!bundle_completion_writable(Path::new("/usr/bin/herdr-core")));
        }
    }

    #[cfg(unix)]
    #[test]
    fn bundle_completion_does_not_run_a_legacy_installer() {
        for (installer, expected) in [("echo restarted", ""), ("# HC_BUNDLE_ONLY\necho bundled", "bundled\n")] {
            let out = Command::new("sh")
                .args(["-c", &format!("curl() {{ printf '%s\\n' \"$INSTALLER\"; }}; {BUNDLE_INSTALL_SCRIPT}")])
                .env("INSTALLER", installer)
                .output().unwrap();
            assert!(out.status.success());
            assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
        }
    }

    // Fakes the binary with a shell script.
    #[cfg(unix)]
    #[test]
    fn only_a_binary_that_says_hc_counts() {
        // Runtime writes can leave a writer fd in a parallel fork, causing ETXTBSY.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/core-bin");
        assert_eq!(version(&dir.join("hc")), None);
        let real = dir.join("herdr-core");
        assert_eq!(version(&real).as_deref(), Some("hc 0.1.1"));
        assert_eq!(find(Some(real.to_str().unwrap())), Ok(Some(real)));
    }

    /// Folders under a fresh temp root, each holding the named (empty) programs.
    fn bin_dirs(test: &str, dirs: &[(&str, &[&str])]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("torcho-app-core-path-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, programs) in dirs {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            for program in *programs {
                std::fs::write(root.join(dir).join(format!("{program}{}", std::env::consts::EXE_SUFFIX)), "").unwrap();
            }
        }
        root
    }

    fn path_of(root: &Path, dirs: &[&str]) -> std::ffi::OsString {
        std::env::join_paths(dirs.iter().map(|d| if d.is_empty() { PathBuf::new() } else { root.join(d) })).unwrap()
    }

    fn core_in(root: &Path, dir: &str) -> PathBuf {
        root.join(dir).join(format!("herdr-core{}", std::env::consts::EXE_SUFFIX))
    }

    #[test]
    fn path_stays_when_the_core_is_already_first() {
        let root = bin_dirs("first", &[("core", &["herdr-core", "hc"]), ("wrappers", &["sudo"])]);
        assert_eq!(path_for_core(&path_of(&root, &["core", "wrappers"]), &core_in(&root, "core"), &hc_names()), None);
    }

    #[test]
    fn path_keeps_nixos_wrappers_ahead_of_the_core() {
        let root = bin_dirs("nixos", &[("wrappers", &["sudo"]), ("sw", &["herdr-core", "hc", "sudo"])]);
        assert_eq!(path_for_core(&path_of(&root, &["wrappers", "sw"]), &core_in(&root, "sw"), &hc_names()), None);
    }

    #[test]
    fn path_moves_the_core_just_ahead_of_another_hc() {
        let root = bin_dirs("shadow", &[("wrappers", &["sudo"]), ("wm", &["hc"]), ("core", &["herdr-core", "hc"])]);
        let path = path_for_core(&path_of(&root, &["wrappers", "wm", "core"]), &core_in(&root, "core"), &hc_names());
        assert_eq!(path, Some(path_of(&root, &["wrappers", "core", "wm"])));
    }

    #[test]
    fn windows_counts_every_pathext_hc_and_powershell_scripts() {
        assert_eq!(pathext_names(".COM;.EXE;.BAT;.CMD;.PY"), ["hc.com", "hc.exe", "hc.bat", "hc.cmd", "hc.py", "hc.ps1"]);
        assert_eq!(pathext_names(""), ["hc.com", "hc.exe", "hc.bat", "hc.cmd", "hc.ps1"]);
    }

    #[test]
    fn path_moves_the_core_ahead_of_an_earlier_powershell_script() {
        let root = bin_dirs("ps1", &[("tools", &[]), ("core", &["herdr-core"])]);
        std::fs::write(root.join("tools/hc.ps1"), "").unwrap();
        std::fs::write(root.join("core/hc.exe"), "").unwrap();
        let path = path_for_core(&path_of(&root, &["tools", "core"]), &core_in(&root, "core"), &pathext_names(""));
        assert_eq!(path, Some(path_of(&root, &["core", "tools"])));
    }

    #[cfg(unix)]
    #[test]
    fn path_stays_when_an_earlier_hc_is_the_same_core() {
        let root = bin_dirs("link", &[("core", &["herdr-core"]), ("links", &[])]);
        std::os::unix::fs::symlink(core_in(&root, "core"), root.join("links/hc")).unwrap();
        assert_eq!(path_for_core(&path_of(&root, &["links", "core"]), &core_in(&root, "core"), &hc_names()), None);
    }

    /// cmd may run the linked `hc.exe` while PowerShell runs the other `hc.ps1`.
    #[cfg(unix)]
    #[test]
    fn path_moves_the_core_ahead_of_a_link_folder_with_another_hc() {
        let root = bin_dirs("mixed", &[("core", &["herdr-core"]), ("links", &[])]);
        std::os::unix::fs::symlink(core_in(&root, "core"), root.join("links/hc.exe")).unwrap();
        let path = path_of(&root, &["links", "core"]);
        assert_eq!(path_for_core(&path, &core_in(&root, "core"), &pathext_names("")), None);
        std::fs::write(root.join("links/hc.ps1"), "").unwrap();
        assert_eq!(path_for_core(&path, &core_in(&root, "core"), &pathext_names("")), Some(path_of(&root, &["core", "links"])));
    }

    /// `""` and `tools` are a different folder in each pane, so either may hold another `hc`.
    #[test]
    fn path_moves_the_core_ahead_of_relative_entries_and_keeps_them() {
        let root = bin_dirs("relative", &[("wrappers", &["sudo"]), ("core", &["herdr-core", "hc"])]);
        let path_with = |dirs: [&Path; 4]| std::env::join_paths(dirs).unwrap();
        let (wrappers, core) = (root.join("wrappers"), root.join("core"));
        let path = path_for_core(&path_with([&wrappers, "".as_ref(), "tools".as_ref(), &core]), &core_in(&root, "core"), &hc_names());
        assert_eq!(path, Some(path_with([&wrappers, &core, "".as_ref(), "tools".as_ref()])));
    }

    #[test]
    fn path_gets_a_missing_core_first() {
        let root = bin_dirs("missing", &[("wrappers", &["sudo"]), ("other", &[]), ("core", &["herdr-core", "hc"])]);
        let path = path_for_core(&path_of(&root, &["wrappers", "other"]), &core_in(&root, "core"), &hc_names());
        assert_eq!(path, Some(path_of(&root, &["core", "wrappers", "other"])));
    }

    #[test]
    fn path_is_just_the_core_when_empty() {
        let root = bin_dirs("empty", &[("core", &["herdr-core", "hc"])]);
        let path = path_for_core(std::ffi::OsStr::new(""), &core_in(&root, "core"), &hc_names());
        assert_eq!(path, Some(root.join("core").into_os_string()));
    }

    #[cfg(unix)]
    fn temp_root(test: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("torcho-app-task-graph-core-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(unix)]
    fn fake_core(path: &Path, version: &str, sentinel: Option<&Path>) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let touch = sentinel.map_or_else(String::new, |sentinel| {
            format!("printf ran > '{}'\n", sentinel.to_string_lossy().replace('\'', "'\\''"))
        });
        std::fs::write(path, format!("#!/bin/sh\n{touch}if [ \"$1\" = --version ]; then echo 'hc {version}'; exit 0; fi\nexit 1\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }

    #[cfg(unix)]
    fn select_with(
        configured: Option<&str>,
        startup_cwd: &Path,
        home: &Path,
        path: Option<&std::ffi::OsStr>,
        core_dirs: Option<&std::ffi::OsStr>,
        usual: &[PathBuf],
        login_path: Option<&Path>,
    ) -> TaskGraphCore {
        select_task_graph_core(
            configured,
            startup_cwd,
            &TaskGraphCoreSearch { home, path, core_dirs, usual, wsl: false },
            || login_path.map(|path| path.as_os_str().to_os_string()),
        )
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_expands_home_and_resolves_relative_configured_paths() {
        let root = temp_root("configured");
        let home = root.join("home");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let from_home = fake_core(&home.join("bin/herdr-core"), "0.1.2", None);
        let from_cwd = fake_core(&cwd.join("bin/herdr-core"), "0.1.1", None);
        assert_eq!(
            select_with(Some("~/bin/herdr-core"), &cwd, &home, None, None, &[], None),
            TaskGraphCore::Ready(from_home.canonicalize().unwrap())
        );
        assert_eq!(
            select_with(Some("bin/herdr-core"), &cwd, &home, None, None, &[], None),
            TaskGraphCore::Ready(from_cwd.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_herdr_core_dirs_is_the_only_source() {
        let root = temp_root("core-dirs");
        let cwd = root.join("work");
        let path_dir = root.join("path");
        let core_dirs = root.join("dirs");
        std::fs::create_dir_all(&cwd).unwrap();
        fake_core(&path_dir.join("herdr-core"), "0.1.1", None);
        std::fs::create_dir_all(&core_dirs).unwrap();
        let path = path_dir.as_os_str();
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path), Some(core_dirs.as_os_str()), &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable),
            "HERDR_CORE_DIRS replaces PATH even when it finds nothing"
        );
        let chosen = fake_core(&core_dirs.join("herdr-core"), "0.1.3", None);
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path), Some(core_dirs.as_os_str()), &[], None),
            TaskGraphCore::Ready(chosen.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_resolves_relative_path_and_uses_login_path_last() {
        let root = temp_root("relative-path");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let relative = fake_core(&cwd.join("relbin/herdr-core"), "0.1.1", None);
        let relative_path = std::ffi::OsString::from("relbin");
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(relative_path.as_os_str()), None, &[], None),
            TaskGraphCore::Ready(relative.canonicalize().unwrap())
        );
        let login_dir = root.join("login");
        let login_core = fake_core(&login_dir.join("hc"), "0.1.2", None);
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(std::ffi::OsStr::new("missing")), None, &[], Some(login_dir.as_path())),
            TaskGraphCore::Ready(login_core.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_stops_at_the_first_existing_candidate() {
        let root = temp_root("no-fallback");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(first.join("herdr-core")).unwrap();
        let sentinel = root.join("second-ran");
        let valid = fake_core(&second.join("herdr-core"), "0.1.1", Some(&sentinel));
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path.as_os_str()), None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::NotExecutable),
            "the first existing candidate is validated without trying later ones"
        );
        assert!(!sentinel.exists(), "a rejected candidate must not fall back to a later core");
        let login_dir = root.join("login");
        fake_core(&login_dir.join("herdr-core"), "0.1.2", None);
        let mut login_called = false;
        let result = select_task_graph_core(
            None,
            &cwd,
            &TaskGraphCoreSearch { home: &root.join("home"), path: Some(path.as_os_str()), core_dirs: None, usual: &[], wsl: false },
            || {
                login_called = true;
                Some(login_dir.as_os_str().to_os_string())
            },
        );
        assert_eq!(result, TaskGraphCore::Unavailable(TaskGraphCoreFailure::NotExecutable));
        assert!(!login_called, "the login shell is not consulted after a candidate exists");
        assert_eq!(valid, second.join("herdr-core"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_tries_herdr_core_before_hc_in_each_directory() {
        let root = temp_root("names");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let dir = root.join("bin");
        let preferred = fake_core(&dir.join("herdr-core"), "0.1.2", None);
        let hc = fake_core(&dir.join("hc"), "0.1.1", None);
        let path = dir.as_os_str().to_os_string();
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path.as_os_str()), None, &[], None),
            TaskGraphCore::Ready(preferred.canonicalize().unwrap())
        );
        std::fs::remove_file(&preferred).unwrap();
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path.as_os_str()), None, &[], None),
            TaskGraphCore::Ready(hc.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_reports_missing_directory_and_non_executable_candidates() {
        let root = temp_root("bad-candidates");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let home = root.join("home");
        let missing = root.join("missing/herdr-core");
        assert_eq!(
            select_with(Some(missing.to_str().unwrap()), &cwd, &home, None, None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable)
        );
        let directory = root.join("directory/herdr-core");
        std::fs::create_dir_all(&directory).unwrap();
        assert_eq!(
            select_with(Some(directory.to_str().unwrap()), &cwd, &home, None, None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::NotExecutable)
        );
        let not_executable = root.join("plain/herdr-core");
        std::fs::create_dir_all(not_executable.parent().unwrap()).unwrap();
        std::fs::write(&not_executable, "#!/bin/sh\necho 'hc 0.1.1'\n").unwrap();
        assert_eq!(
            select_with(Some(not_executable.to_str().unwrap()), &cwd, &home, None, None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::NotExecutable)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_rejects_git_worktree_candidates_before_version() {
        let root = temp_root("worktree");
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        assert!(Command::new("git").arg("init").arg("-q").arg(&repo).status().unwrap().success());
        let inside = repo.join("tools/herdr-core");
        let direct_sentinel = root.join("direct-ran");
        fake_core(&inside, "0.1.1", Some(&direct_sentinel));
        assert_eq!(
            select_with(Some(inside.to_str().unwrap()), &repo.join("sub"), &root.join("home"), None, None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::OutsideRepository)
        );
        assert!(!direct_sentinel.exists(), "a worktree candidate must be rejected before --version");
        let link = root.join("links/herdr-core");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&inside, &link).unwrap();
        assert_eq!(
            select_with(Some(link.to_str().unwrap()), &repo.join("sub"), &root.join("home"), None, None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::OutsideRepository)
        );
        assert!(!direct_sentinel.exists(), "a symlink into the worktree must be rejected before --version");

        let outside = root.join("outside/herdr-core");
        let outside_sentinel = root.join("outside-ran");
        fake_core(&outside, "0.1.2", Some(&outside_sentinel));
        let inside_link = repo.join("tools/link-hc");
        std::os::unix::fs::symlink(&outside, &inside_link).unwrap();
        assert_eq!(
            select_with(Some(inside_link.to_str().unwrap()), &repo, &root.join("home"), None, None, &[], None),
            TaskGraphCore::Ready(outside.canonicalize().unwrap())
        );
        assert!(outside_sentinel.exists(), "a symlink inside the worktree pointing outside is accepted");

        let sibling = root.join("bin/herdr-core");
        fake_core(&sibling, "0.1.3", None);
        assert_eq!(
            select_with(Some(sibling.to_str().unwrap()), &repo, &root.join("home"), None, None, &[], None),
            TaskGraphCore::Ready(sibling.canonicalize().unwrap())
        );
        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let plain_core = fake_core(&plain.join("bin/herdr-core"), "0.1.4", None);
        assert_eq!(
            select_with(Some(plain_core.to_str().unwrap()), &plain, &root.join("home"), None, None, &[], None),
            TaskGraphCore::Ready(plain_core.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn task_graph_core_version_failure_does_not_fall_back() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("version-failure");
        let cwd = root.join("work");
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&first).unwrap();
        let bad_sentinel = root.join("bad-ran");
        let good_sentinel = root.join("good-ran");
        let bad = first.join("herdr-core");
        std::fs::write(
            &bad,
            format!(
                "#!/bin/sh\nprintf ran > '{}'\necho 'unrelated 1.0'\nexit 0\n",
                bad_sentinel.to_string_lossy().replace('\'', "'\\''")
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o755)).unwrap();
        fake_core(&second.join("herdr-core"), "0.1.1", Some(&good_sentinel));
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            select_with(None, &cwd, &root.join("home"), Some(path.as_os_str()), None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::FixedFailed)
        );
        assert!(bad_sentinel.exists());
        assert!(!good_sentinel.exists(), "a failed --version must not fall back to another candidate");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn task_graph_core_rejects_wsl_guest_paths() {
        for path in [
            r"\\wsl$\Ubuntu\bin\herdr-core",
            r"\\WSL.LOCALHOST\Ubuntu\bin\herdr-core",
            "//wsl$/Ubuntu/bin/herdr-core",
            r"\\wsl$/Ubuntu\bin\herdr-core",
        ] {
            assert!(is_wsl_guest_path(Path::new(path)), "{path}");
            assert_eq!(
                validate_task_graph_core(Path::new(path), Path::new("/")),
                TaskGraphCore::Unavailable(TaskGraphCoreFailure::WslGuestPath),
                "{path}"
            );
        }
        assert!(!is_wsl_guest_path(Path::new("/usr/local/bin/herdr-core")));
        let search = TaskGraphCoreSearch { home: Path::new("/home/test"), path: None, core_dirs: None, usual: &[], wsl: true };
        assert_eq!(
            select_task_graph_core(Some("/usr/local/bin/herdr-core"), Path::new("/"), &search, || None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::WslGuestPath)
        );
    }

    #[cfg(unix)]
    #[test]
    fn normal_core_search_falls_back_after_an_unusable_configured_path() {
        let root = temp_root("normal-fallback");
        let cwd = root.join("work");
        let home = root.join("home");
        let path_dir = root.join("path");
        std::fs::create_dir_all(&cwd).unwrap();
        let valid = fake_core(&path_dir.join("herdr-core"), "0.1.1", None);
        let missing = root.join("missing/herdr-core");
        let search = TaskGraphCoreSearch {
            home: &home,
            path: Some(path_dir.as_os_str()),
            core_dirs: None,
            usual: &[],
            wsl: false,
        };
        assert_eq!(
            find_host_in(Some(missing.to_str().unwrap()), &cwd, &search, || None),
            Some(valid.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn both_selectors_reject_the_legacy_bundle_and_its_links() {
        let root = temp_root("legacy-bundle");
        let cwd = root.join("work");
        let home = root.join("home");
        std::fs::create_dir_all(&cwd).unwrap();
        let legacy = fake_core(
            &home.join(".local/share/herdr-core/current/Contents/MacOS/herdr-core"),
            "0.1.1",
            None,
        );
        let legacy_dir = legacy.parent().unwrap();

        let search = TaskGraphCoreSearch {
            home: &home,
            path: Some(legacy_dir.as_os_str()),
            core_dirs: None,
            usual: &[],
            wsl: false,
        };
        assert_eq!(find_host_in(None, &cwd, &search, || None), None);
        assert_eq!(
            select_with(None, &cwd, &home, Some(legacy_dir.as_os_str()), None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable)
        );

        let linked_dir = home.join(".local/bin");
        std::fs::create_dir_all(&linked_dir).unwrap();
        std::os::unix::fs::symlink(&legacy, linked_dir.join("herdr-core")).unwrap();
        let linked_search = TaskGraphCoreSearch {
            home: &home,
            path: Some(linked_dir.as_os_str()),
            core_dirs: None,
            usual: &[],
            wsl: false,
        };
        assert_eq!(find_host_in(None, &cwd, &linked_search, || None), None);
        assert_eq!(
            select_with(None, &cwd, &home, Some(linked_dir.as_os_str()), None, &[], None),
            TaskGraphCore::Unavailable(TaskGraphCoreFailure::Unavailable)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn normal_core_search_uses_the_real_path_after_an_unusable_configured_path() {
        let root = temp_root("normal-real-path");
        let cwd = root.join("work");
        let home = root.join("home");
        std::fs::create_dir_all(&cwd).unwrap();
        let valid = fake_core(&root.join("bin/herdr-core"), "0.1.2", None);
        let link = root.join("links/herdr-core");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&valid, &link).unwrap();
        let search = TaskGraphCoreSearch {
            home: &home,
            path: Some(link.parent().unwrap().as_os_str()),
            core_dirs: None,
            usual: &[],
            wsl: false,
        };
        assert_eq!(
            find_host_in(Some(root.join("missing/herdr-core").to_str().unwrap()), &cwd, &search, || None),
            Some(valid.canonicalize().unwrap())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn pinned_task_graph_core_keeps_the_first_selection() {
        const CHILD: &str = "HERDR_TEST_PIN_TASK_GRAPH_CORE";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "core_bin::tests::pinned_task_graph_core_keeps_the_first_selection", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let root = temp_root("pin-once");
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let first = fake_core(&root.join("first/herdr-core"), "0.1.1", None);
        let second = fake_core(&root.join("second/herdr-core"), "0.1.2", None);
        assert_eq!(pinned_task_graph_core(), TaskGraphCore::Unavailable(TaskGraphCoreFailure::FixedFailed));
        pin_task_graph_core(Some(first.to_str().unwrap()), &cwd);
        let expected = TaskGraphCore::Ready(first.canonicalize().unwrap());
        assert_eq!(pinned_task_graph_core(), expected);
        pin_task_graph_core(Some(second.to_str().unwrap()), &cwd);
        assert_eq!(pinned_task_graph_core(), expected);
        std::fs::remove_dir_all(root).unwrap();
    }
}
