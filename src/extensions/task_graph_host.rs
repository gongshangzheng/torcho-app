//! Starts `tspec graph --no-open` on a free loopback port for the embedded task graph and Wiki view.

use crate::core_bin::TaskGraphCore;
use crate::extensions::webview::{WebView, validate_loopback_url};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::fmt;
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const START_TIMEOUT: Duration = Duration::from_secs(10);
const START_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub const WIKI_TOOLBAR_GUIDANCE: &str =
    "Select \"Design principles\" in the page toolbar to view the read-only Wiki.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WikiEntrySource {
    TaskGraphOverlay,
    MultiView,
    WorkspaceBlock,
    AppMenu,
}

impl WikiEntrySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TaskGraphOverlay => "task_graph_overlay",
            Self::MultiView => "multi_view",
            Self::WorkspaceBlock => "workspace_block",
            Self::AppMenu => "app_menu",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TaskGraphOverlay => "Task graph overlay",
            Self::MultiView => "Multi-view",
            Self::WorkspaceBlock => "Workspace block",
            Self::AppMenu => "App menu",
        }
    }

    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw.trim() {
            "task_graph_overlay" => Ok(Self::TaskGraphOverlay),
            "multi_view" => Ok(Self::MultiView),
            "workspace_block" => Ok(Self::WorkspaceBlock),
            "app_menu" => Ok(Self::AppMenu),
            other => Err(format!(
                "unknown wiki entry source {other:?}; expected task_graph_overlay, multi_view, workspace_block, or app_menu"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiSessionKey {
    pub canonical_cwd: PathBuf,
    pub active_core_fingerprint: String,
    pub app_instance_id: u64,
}

pub fn active_core_fingerprint(core: &TaskGraphCore) -> String {
    match core {
        TaskGraphCore::Ready(path) => format!("ready:{}", path.display()),
        TaskGraphCore::Unavailable(reason) => format!("unavailable:{}", reason.code()),
    }
}

pub fn current_app_instance_id() -> u64 {
    u64::from(std::process::id())
}

impl WikiSessionKey {
    pub fn new(cwd: &Path, core: &TaskGraphCore, app_instance_id: u64) -> Self {
        let canonical_cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        Self {
            canonical_cwd,
            active_core_fingerprint: active_core_fingerprint(core),
            app_instance_id,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "canonicalCwd": self.canonical_cwd.to_string_lossy(),
            "activeCoreResultFingerprint": self.active_core_fingerprint,
            "appInstanceId": self.app_instance_id,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WikiHostFailureKind {
    TspecMissing,
    StartTimeout,
    ChildExitedEarly,
    ProcessDied,
    PortBindFailed,
    WebViewUnsupported,
    WebViewLoadFailed,
    InvalidChange,
    Cancelled,
}

impl WikiHostFailureKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::TspecMissing => "tspec_missing",
            Self::StartTimeout => "start_timeout",
            Self::ChildExitedEarly => "child_exited_early",
            Self::ProcessDied => "session_process_died",
            Self::PortBindFailed => "port_bind_failed",
            Self::WebViewUnsupported => "webview_unsupported",
            Self::WebViewLoadFailed => "webview_load_failed",
            Self::InvalidChange => "invalid_change",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::TspecMissing => {
                "Install tspec on PATH or set TORCHO_TASK_GRAPH_TSPEC, then retry the session."
            }
            Self::StartTimeout => {
                "Verify that tspec graph reports a serving URL on 127.0.0.1 within 10 seconds, then retry the session."
            }
            Self::ChildExitedEarly => {
                "Inspect tspec graph stderr output, fix the reported issue, and retry the session."
            }
            Self::ProcessDied => {
                "The tspec graph process exited unexpectedly. Retry the session to start a fresh instance."
            }
            Self::PortBindFailed => {
                "Ensure loopback port binding on 127.0.0.1 is allowed, then retry the session."
            }
            Self::WebViewUnsupported => {
                "Embedded Wiki WebView requires macOS WKWebView. Run tspec graph in a browser on this platform."
            }
            Self::WebViewLoadFailed => {
                "Verify the loopback session URL is reachable and retry the session."
            }
            Self::InvalidChange => {
                "Open a repository containing a tspec change under .torcho/tspec/changes or tspec/changes."
            }
            Self::Cancelled => {
                "The pending session start was cancelled before completion."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiHostFailure {
    pub kind: WikiHostFailureKind,
    pub message: String,
    pub hint: &'static str,
}

impl WikiHostFailure {
    pub fn new(kind: WikiHostFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            hint: kind.hint(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "code": self.kind.code(),
            "message": self.message,
            "hint": self.hint,
        })
    }
}

impl fmt::Display for WikiHostFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for WikiHostFailure {}

pub fn classify_webview_error(error: &anyhow::Error) -> WikiHostFailure {
    let message = error.to_string();
    let kind = if message.contains("only available on macOS") {
        WikiHostFailureKind::WebViewUnsupported
    } else {
        WikiHostFailureKind::WebViewLoadFailed
    };
    WikiHostFailure::new(kind, message)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WikiHostState {
    Idle,
    Starting,
    PageReady,
    HostError,
    Closing,
    Destroyed,
}

impl WikiHostState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::PageReady => "page_ready",
            Self::HostError => "host_error",
            Self::Closing => "closing",
            Self::Destroyed => "destroyed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WikiTransitionError {
    Rejected {
        state: WikiHostState,
        event: &'static str,
    },
    StaleGeneration {
        expected: u64,
        actual: u64,
    },
    ChildNotReaped,
    KeyMismatch,
    UnauthorizedRoot,
    InvalidUrl(String),
}

impl fmt::Display for WikiTransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected { state, event } => {
                write!(f, "wiki host event {event} is not allowed in state {}", state.as_str())
            }
            Self::StaleGeneration { expected, actual } => {
                write!(f, "stale wiki session generation {actual}; expected {expected}")
            }
            Self::ChildNotReaped => write!(f, "cannot reset wiki host before child process is reaped"),
            Self::KeyMismatch => write!(f, "wiki session key does not match the active session"),
            Self::UnauthorizedRoot => write!(f, "wiki session root is not authorized"),
            Self::InvalidUrl(reason) => write!(f, "invalid wiki session URL: {reason}"),
        }
    }
}

impl std::error::Error for WikiTransitionError {}

/// Pure state machine matching `fsms/wiki-host-session.mmd`.
///
/// Unlisted `(state, event)` pairs are rejected without mutating state.
#[derive(Clone, Debug)]
pub struct WikiHostFsm {
    state: WikiHostState,
    generation: u64,
    active_views: usize,
    pinned_core: TaskGraphCore,
    session_key: Option<WikiSessionKey>,
    change: Option<String>,
    entry_source: Option<WikiEntrySource>,
    url: Option<String>,
    failure: Option<WikiHostFailure>,
}

impl WikiHostFsm {
    pub fn new(pinned_core: TaskGraphCore) -> Self {
        Self {
            state: WikiHostState::Idle,
            generation: 0,
            active_views: 0,
            pinned_core,
            session_key: None,
            change: None,
            entry_source: None,
            url: None,
            failure: None,
        }
    }

    pub fn state(&self) -> WikiHostState {
        self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn active_views(&self) -> usize {
        self.active_views
    }

    pub fn pinned_core(&self) -> &TaskGraphCore {
        &self.pinned_core
    }

    pub fn session_key(&self) -> Option<&WikiSessionKey> {
        self.session_key.as_ref()
    }

    pub fn change(&self) -> Option<&str> {
        self.change.as_deref()
    }

    pub fn entry_source(&self) -> Option<WikiEntrySource> {
        self.entry_source
    }

    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    pub fn failure(&self) -> Option<&WikiHostFailure> {
        self.failure.as_ref()
    }

    pub fn open_wiki_entry(
        &mut self,
        authorized_root: bool,
        key: WikiSessionKey,
        change: String,
        source: WikiEntrySource,
    ) -> std::result::Result<u64, WikiTransitionError> {
        if self.state != WikiHostState::Idle {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "open_wiki_entry",
            });
        }
        if !authorized_root {
            return Err(WikiTransitionError::UnauthorizedRoot);
        }
        self.generation += 1;
        self.state = WikiHostState::Starting;
        self.active_views = 1;
        self.session_key = Some(key);
        self.change = Some(change);
        self.entry_source = Some(source);
        self.url = None;
        self.failure = None;
        Ok(self.generation)
    }

    pub fn server_url_ready(
        &mut self,
        generation: u64,
        url: &str,
        expected_port: Option<u16>,
    ) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::Starting {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "server_url_ready",
            });
        }
        if generation != self.generation {
            return Err(WikiTransitionError::StaleGeneration {
                expected: self.generation,
                actual: generation,
            });
        }
        validate_loopback_url(url, expected_port)
            .map_err(|error| WikiTransitionError::InvalidUrl(error.to_string()))?;
        self.url = Some(url.to_owned());
        self.failure = None;
        self.state = WikiHostState::PageReady;
        Ok(())
    }

    pub fn server_start_failed(
        &mut self,
        generation: u64,
        failure: WikiHostFailure,
    ) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::Starting {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "server_start_failed",
            });
        }
        if generation != self.generation {
            return Err(WikiTransitionError::StaleGeneration {
                expected: self.generation,
                actual: generation,
            });
        }
        self.url = None;
        self.failure = Some(failure);
        self.state = WikiHostState::HostError;
        Ok(())
    }

    pub fn close_or_retry(&mut self) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::Starting {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "close_or_retry",
            });
        }
        self.url = None;
        self.failure = None;
        self.active_views = 0;
        self.state = WikiHostState::Closing;
        Ok(())
    }

    pub fn attach_view(
        &mut self,
        key: &WikiSessionKey,
    ) -> std::result::Result<usize, WikiTransitionError> {
        if self.state != WikiHostState::PageReady {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "attach_view",
            });
        }
        if self.session_key.as_ref() != Some(key) {
            return Err(WikiTransitionError::KeyMismatch);
        }
        self.active_views += 1;
        Ok(self.active_views)
    }

    pub fn navigate_or_refresh(&mut self) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::PageReady {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "navigate_or_refresh",
            });
        }
        Ok(())
    }

    pub fn session_process_died(
        &mut self,
        generation: u64,
        failure: WikiHostFailure,
    ) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::PageReady {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "session_process_died",
            });
        }
        if generation != self.generation {
            return Err(WikiTransitionError::StaleGeneration {
                expected: self.generation,
                actual: generation,
            });
        }
        self.url = None;
        self.failure = Some(failure);
        self.state = WikiHostState::HostError;
        Ok(())
    }

    pub fn last_view_closed(&mut self) -> std::result::Result<WikiHostState, WikiTransitionError> {
        if self.state != WikiHostState::PageReady {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "last_view_closed",
            });
        }
        if self.active_views > 1 {
            self.active_views -= 1;
            return Ok(WikiHostState::PageReady);
        }
        self.active_views = 0;
        self.url = None;
        self.state = WikiHostState::Closing;
        Ok(WikiHostState::Closing)
    }

    pub fn retry_session(&mut self) -> std::result::Result<u64, WikiTransitionError> {
        if self.state != WikiHostState::HostError {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "retry_session",
            });
        }
        self.generation += 1;
        self.active_views = 1;
        self.url = None;
        self.failure = None;
        self.state = WikiHostState::Starting;
        Ok(self.generation)
    }

    pub fn close_entry(&mut self) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::HostError {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "close_entry",
            });
        }
        self.active_views = 0;
        self.url = None;
        self.state = WikiHostState::Closing;
        Ok(())
    }

    pub fn cleanup_done(
        &mut self,
        child_reaped: bool,
    ) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::Closing {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "cleanup_done",
            });
        }
        if !child_reaped {
            return Err(WikiTransitionError::ChildNotReaped);
        }
        self.active_views = 0;
        self.session_key = None;
        self.change = None;
        self.entry_source = None;
        self.url = None;
        self.failure = None;
        self.state = WikiHostState::Idle;
        Ok(())
    }

    pub fn destroy_entry(&mut self) -> std::result::Result<(), WikiTransitionError> {
        if self.state != WikiHostState::Idle {
            return Err(WikiTransitionError::Rejected {
                state: self.state,
                event: "destroy_entry",
            });
        }
        self.state = WikiHostState::Destroyed;
        Ok(())
    }

    pub fn status_json(&self) -> Value {
        json!({
            "open": self.state == WikiHostState::PageReady,
            "state": self.state.as_str(),
            "generation": self.generation,
            "active_views": self.active_views,
            "entry_source": self.entry_source.map(WikiEntrySource::as_str),
            "change": self.change,
            "cwd": self.session_key.as_ref().map(|key| key.canonical_cwd.to_string_lossy().into_owned()),
            "session_key": self.session_key.as_ref().map(WikiSessionKey::to_json),
            "host_url": self.url,
            "guidance": WIKI_TOOLBAR_GUIDANCE,
            "failure": self.failure.as_ref().map(WikiHostFailure::to_json),
        })
    }
}

pub struct TaskGraphHost {
    child: Child,
    pub url: String,
    pub port: u16,
    reaped: bool,
}

pub struct TaskGraphSession {
    pub webview: WebView,
    pub host: TaskGraphHost,
    pub change: String,
    pub cwd: PathBuf,
    pub key: WikiSessionKey,
    pub entry_source: WikiEntrySource,
    pub generation: u64,
}

pub struct TaskGraphPanel {
    pub fsm: WikiHostFsm,
    pub session: Option<TaskGraphSession>,
    cancel: Option<Arc<AtomicBool>>,
    spawn_in_flight: bool,
}

impl TaskGraphPanel {
    pub fn new(pinned_core: TaskGraphCore) -> Self {
        Self {
            fsm: WikiHostFsm::new(pinned_core),
            session: None,
            cancel: None,
            spawn_in_flight: false,
        }
    }

    pub fn is_visible(&self) -> bool {
        matches!(
            self.fsm.state(),
            WikiHostState::Starting
                | WikiHostState::PageReady
                | WikiHostState::HostError
                | WikiHostState::Closing
        )
    }

    pub fn state(&self) -> WikiHostState {
        self.fsm.state()
    }

    pub fn session_key_for(&self, cwd: &Path) -> WikiSessionKey {
        WikiSessionKey::new(cwd, self.fsm.pinned_core(), current_app_instance_id())
    }

    pub fn can_reuse(&self, key: &WikiSessionKey, change: &str) -> bool {
        self.fsm.state() == WikiHostState::PageReady
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.key == *key && session.change == change)
    }

    pub fn begin_open(
        &mut self,
        cwd: &Path,
        change: String,
        source: WikiEntrySource,
    ) -> std::result::Result<(u64, Arc<AtomicBool>), String> {
        let key = self.session_key_for(cwd);
        if self.fsm.state() == WikiHostState::PageReady {
            self.release_active_session();
        } else if self.fsm.state() == WikiHostState::HostError {
            self.fsm
                .close_entry()
                .map_err(|error| error.to_string())?;
            self.fsm
                .cleanup_done(true)
                .map_err(|error| error.to_string())?;
        }
        let generation = self
            .fsm
            .open_wiki_entry(true, key, change, source)
            .map_err(|error| error.to_string())?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.spawn_in_flight = true;
        Ok((generation, cancel))
    }

    pub fn begin_retry(&mut self) -> std::result::Result<(u64, PathBuf, String, WikiEntrySource, Arc<AtomicBool>), String> {
        let cwd = self
            .fsm
            .session_key()
            .map(|key| key.canonical_cwd.clone())
            .ok_or_else(|| "cannot retry without a session repository path".to_owned())?;
        let change = self
            .fsm
            .change()
            .map(str::to_owned)
            .ok_or_else(|| "cannot retry without a change id".to_owned())?;
        let source = self
            .fsm
            .entry_source()
            .unwrap_or(WikiEntrySource::TaskGraphOverlay);
        let generation = self
            .fsm
            .retry_session()
            .map_err(|error| error.to_string())?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.spawn_in_flight = true;
        Ok((generation, cwd, change, source, cancel))
    }

    pub fn finish_spawn_ok(
        &mut self,
        generation: u64,
        mut host: TaskGraphHost,
        cwd: PathBuf,
        change: String,
        entry_source: WikiEntrySource,
        webview_result: anyhow::Result<WebView>,
    ) -> bool {
        if generation != self.fsm.generation() || self.fsm.state() != WikiHostState::Starting {
            host.stop_and_reap();
            return self.finish_cancelled_spawn_if_idle(generation);
        }
        self.spawn_in_flight = false;
        self.cancel = None;
        let webview = match webview_result {
            Ok(webview) => webview,
            Err(error) => {
                host.stop_and_reap();
                let failure = classify_webview_error(&error);
                let _ = self.fsm.server_start_failed(generation, failure);
                return true;
            }
        };
        let port = host.port;
        let url = host.url.clone();
        if let Err(error) = self.fsm.server_url_ready(generation, &url, Some(port)) {
            host.stop_and_reap();
            let _ = self.fsm.server_start_failed(
                generation,
                WikiHostFailure::new(WikiHostFailureKind::WebViewLoadFailed, error.to_string()),
            );
            return true;
        }
        let Some(key) = self.fsm.session_key().cloned() else {
            host.stop_and_reap();
            let _ = self.fsm.server_start_failed(
                generation,
                WikiHostFailure::new(
                    WikiHostFailureKind::WebViewLoadFailed,
                    "missing wiki session key",
                ),
            );
            return true;
        };
        self.session = Some(TaskGraphSession {
            webview,
            host,
            change,
            cwd,
            key,
            entry_source,
            generation,
        });
        true
    }

    pub fn finish_spawn_err(&mut self, generation: u64, failure: WikiHostFailure) -> bool {
        if generation != self.fsm.generation() {
            return false;
        }
        self.spawn_in_flight = false;
        self.cancel = None;
        match self.fsm.state() {
            WikiHostState::Starting => {
                let _ = self.fsm.server_start_failed(generation, failure);
                true
            }
            WikiHostState::Closing => {
                let _ = self.fsm.cleanup_done(true);
                true
            }
            _ => false,
        }
    }

    fn finish_cancelled_spawn_if_idle(&mut self, generation: u64) -> bool {
        if generation == self.fsm.generation() && self.fsm.state() == WikiHostState::Closing {
            self.spawn_in_flight = false;
            self.cancel = None;
            return self.fsm.cleanup_done(true).is_ok();
        }
        false
    }

    pub fn refresh_current(&mut self) -> std::result::Result<String, String> {
        self.fsm
            .navigate_or_refresh()
            .map_err(|error| error.to_string())?;
        let Some(session) = self.session.as_mut() else {
            return Err("no active wiki session to refresh".to_owned());
        };
        if let Err(failure) = session.host.check_alive() {
            let generation = session.generation;
            self.drop_session_reaped();
            let _ = self.fsm.session_process_died(generation, failure.clone());
            return Err(failure.message);
        }
        if let Err(error) = session.webview.reload() {
            let generation = session.generation;
            self.drop_session_reaped();
            let failure = classify_webview_error(&error);
            let _ = self.fsm.session_process_died(generation, failure.clone());
            return Err(failure.message);
        }
        Ok(session.host.url.clone())
    }

    /// Checks whether a live `PageReady` session child exited; drops the stale WebView on exit.
    pub fn poll_liveness(&mut self) -> bool {
        if self.fsm.state() != WikiHostState::PageReady {
            return false;
        }
        let check = self
            .session
            .as_mut()
            .map(|session| (session.generation, session.host.check_alive()));
        let Some((generation, Err(failure))) = check else {
            return false;
        };
        self.drop_session_reaped();
        self.fsm.session_process_died(generation, failure).is_ok()
    }

    /// Closes the current entry or cancels an in-flight start; returns true if anything was open or starting.
    pub fn close(&mut self) -> bool {
        match self.fsm.state() {
            WikiHostState::Idle | WikiHostState::Destroyed => false,
            WikiHostState::Starting => {
                if let Some(cancel) = self.cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                let _ = self.fsm.close_or_retry();
                if !self.spawn_in_flight {
                    let _ = self.fsm.cleanup_done(true);
                }
                true
            }
            WikiHostState::PageReady => {
                self.release_active_session();
                true
            }
            WikiHostState::HostError => {
                self.drop_session_reaped();
                let _ = self.fsm.close_entry();
                let _ = self.fsm.cleanup_done(true);
                true
            }
            WikiHostState::Closing => {
                if let Some(cancel) = self.cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                true
            }
        }
    }

    pub fn close_immediate(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.drop_session_reaped();
        self.spawn_in_flight = false;
        match self.fsm.state() {
            WikiHostState::Starting => {
                let _ = self.fsm.close_or_retry();
                let _ = self.fsm.cleanup_done(true);
            }
            WikiHostState::PageReady => {
                while self.fsm.state() == WikiHostState::PageReady {
                    if self.fsm.last_view_closed().is_err() {
                        break;
                    }
                }
                let _ = self.fsm.cleanup_done(true);
            }
            WikiHostState::HostError => {
                let _ = self.fsm.close_entry();
                let _ = self.fsm.cleanup_done(true);
            }
            WikiHostState::Closing => {
                let _ = self.fsm.cleanup_done(true);
            }
            WikiHostState::Idle | WikiHostState::Destroyed => {}
        }
    }

    pub fn status_json(&mut self) -> Value {
        let _ = self.poll_liveness();
        let mut status = self.fsm.status_json();
        if let Some(session) = self.session.as_ref() {
            session.webview.probe();
            let webview = session.webview.status();
            status["url"] = json!(webview.url);
            status["probe"] = webview.probe.unwrap_or(Value::Null);
            status["probe_error"] = webview.error.map(Value::String).unwrap_or(Value::Null);
            status["probe_sequence"] = json!(webview.sequence);
            status["cwd"] = json!(session.cwd.to_string_lossy());
        }
        status
    }

    fn release_active_session(&mut self) {
        self.drop_session_reaped();
        while self.fsm.state() == WikiHostState::PageReady {
            if self.fsm.last_view_closed().is_err() {
                break;
            }
        }
        if self.fsm.state() == WikiHostState::Closing {
            let _ = self.fsm.cleanup_done(true);
        }
    }

    fn drop_session_reaped(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.host.stop_and_reap();
        }
    }
}

impl Drop for TaskGraphPanel {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.drop_session_reaped();
    }
}

pub fn open(
    cwd: &Path,
    change: &str,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Result<TaskGraphSession> {
    let core = crate::core_bin::pinned_task_graph_core();
    let cancel = AtomicBool::new(false);
    let mut host = TaskGraphHost::start_with_core_options(cwd, change, &core, START_TIMEOUT, &cancel)?;
    let webview = match WebView::new(&host.url, window, cx)
        .with_context(|| format!("cannot open WebView for {}", host.url))
    {
        Ok(webview) => webview,
        Err(error) => {
            host.stop_and_reap();
            return Err(error);
        }
    };
    let key = WikiSessionKey::new(cwd, &core, current_app_instance_id());
    Ok(TaskGraphSession {
        webview,
        host,
        change: change.to_owned(),
        cwd: cwd.to_path_buf(),
        key,
        entry_source: WikiEntrySource::TaskGraphOverlay,
        generation: 1,
    })
}

impl TaskGraphHost {
    pub fn start(cwd: &Path, change: &str) -> Result<Self> {
        let cancel = AtomicBool::new(false);
        Self::start_with_core_options(
            cwd,
            change,
            &crate::core_bin::pinned_task_graph_core(),
            START_TIMEOUT,
            &cancel,
        )
        .map_err(|failure| anyhow!(failure.message))
    }

    pub fn start_checked(
        cwd: &Path,
        change: &str,
        core: &TaskGraphCore,
        cancel: &AtomicBool,
    ) -> std::result::Result<Self, WikiHostFailure> {
        Self::start_with_core_options(cwd, change, core, START_TIMEOUT, cancel)
    }

    pub fn start_with_core_options(
        cwd: &Path,
        change: &str,
        core: &TaskGraphCore,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> std::result::Result<Self, WikiHostFailure> {
        if change.trim().is_empty() {
            return Err(WikiHostFailure::new(
                WikiHostFailureKind::InvalidChange,
                "change id is empty",
            ));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(WikiHostFailure::new(
                WikiHostFailureKind::Cancelled,
                "tspec graph startup was cancelled",
            ));
        }
        let tspec = resolve_tspec()
            .map_err(|error| WikiHostFailure::new(WikiHostFailureKind::TspecMissing, error.to_string()))?;
        let port = free_port()
            .map_err(|error| WikiHostFailure::new(WikiHostFailureKind::PortBindFailed, error.to_string()))?;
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
        apply_task_graph_core_args(&mut command, core);
        let mut child = command.spawn().map_err(|error| {
            let kind = if error.kind() == ErrorKind::NotFound {
                WikiHostFailureKind::TspecMissing
            } else {
                WikiHostFailureKind::ChildExitedEarly
            };
            WikiHostFailure::new(kind, format!("cannot run {} graph: {error}", tspec.display()))
        })?;
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WikiHostFailure::new(
                WikiHostFailureKind::ChildExitedEarly,
                "tspec graph has no stderr pipe",
            ));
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
            return Err(WikiHostFailure::new(
                WikiHostFailureKind::ChildExitedEarly,
                format!("cannot start the task graph reader: {error}"),
            ));
        }
        let started = Instant::now();
        loop {
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WikiHostFailure::new(
                    WikiHostFailureKind::Cancelled,
                    "tspec graph startup was cancelled",
                ));
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WikiHostFailure::new(
                    WikiHostFailureKind::StartTimeout,
                    format!(
                        "tspec graph did not report a serving URL within {} seconds",
                        timeout.as_secs().max(1)
                    ),
                ));
            }
            match rx.recv_timeout(remaining.min(START_POLL_INTERVAL)) {
                Ok(Ok(url)) => {
                    if let Err(error) = validate_loopback_url(&url, Some(port)) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(WikiHostFailure::new(
                            WikiHostFailureKind::ChildExitedEarly,
                            error.to_string(),
                        ));
                    }
                    return Ok(Self {
                        child,
                        url,
                        port,
                        reaped: false,
                    });
                }
                Ok(Err(message)) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WikiHostFailure::new(
                        WikiHostFailureKind::ChildExitedEarly,
                        message,
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WikiHostFailure::new(
                        WikiHostFailureKind::ChildExitedEarly,
                        "tspec graph reader disconnected before serving",
                    ));
                }
            }
        }
    }

    pub fn check_alive(&mut self) -> std::result::Result<(), WikiHostFailure> {
        if self.reaped {
            return Err(WikiHostFailure::new(
                WikiHostFailureKind::ProcessDied,
                "tspec graph process already exited",
            ));
        }
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => {
                self.reaped = true;
                Err(WikiHostFailure::new(
                    WikiHostFailureKind::ProcessDied,
                    format!("tspec graph exited ({status})"),
                ))
            }
            Err(error) => {
                let _ = self.child.kill();
                let _ = self.child.wait();
                self.reaped = true;
                Err(WikiHostFailure::new(
                    WikiHostFailureKind::ProcessDied,
                    format!("cannot check tspec graph process: {error}"),
                ))
            }
        }
    }

    pub fn stop_and_reap(&mut self) -> bool {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
        self.reaped
    }
}

impl Drop for TaskGraphHost {
    fn drop(&mut self) {
        self.stop_and_reap();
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

    #[test]
    fn wiki_entry_source_parses_known_values_and_rejects_unknown() {
        for (raw, expected) in [
            ("task_graph_overlay", WikiEntrySource::TaskGraphOverlay),
            ("multi_view", WikiEntrySource::MultiView),
            ("workspace_block", WikiEntrySource::WorkspaceBlock),
            ("app_menu", WikiEntrySource::AppMenu),
        ] {
            assert_eq!(WikiEntrySource::parse(raw), Ok(expected));
            assert_eq!(expected.as_str(), raw);
        }
        assert!(WikiEntrySource::parse("unknown_entry").is_err());
    }

    #[test]
    fn wiki_host_fsm_enforces_transitions_generations_and_no_direct_retry_from_page_ready() {
        let core = crate::core_bin::TaskGraphCore::Ready(PathBuf::from("/opt/torcho/herdr-core"));
        let key_a = WikiSessionKey::new(Path::new("/tmp/wt-a"), &core, 100);
        let key_b = WikiSessionKey::new(Path::new("/tmp/wt-b"), &core, 100);
        let mut fsm = WikiHostFsm::new(core.clone());

        assert_eq!(fsm.state(), WikiHostState::Idle);
        assert!(matches!(
            fsm.retry_session(),
            Err(WikiTransitionError::Rejected { state: WikiHostState::Idle, event: "retry_session" })
        ));
        assert!(matches!(
            fsm.open_wiki_entry(false, key_a.clone(), "demo".to_owned(), WikiEntrySource::MultiView),
            Err(WikiTransitionError::UnauthorizedRoot)
        ));
        assert_eq!(fsm.state(), WikiHostState::Idle);

        let gen1 = fsm
            .open_wiki_entry(true, key_a.clone(), "demo".to_owned(), WikiEntrySource::MultiView)
            .unwrap();
        assert_eq!(fsm.state(), WikiHostState::Starting);
        assert!(matches!(
            fsm.server_url_ready(gen1 + 9, "http://127.0.0.1:4317/", Some(4317)),
            Err(WikiTransitionError::StaleGeneration { expected: 1, actual: 10 })
        ));
        assert!(matches!(
            fsm.server_url_ready(gen1, "https://example.com/", None),
            Err(WikiTransitionError::InvalidUrl(_))
        ));
        assert_eq!(fsm.state(), WikiHostState::Starting);

        fsm.server_url_ready(gen1, "http://127.0.0.1:4317/?change=demo", Some(4317))
            .unwrap();
        assert_eq!(fsm.state(), WikiHostState::PageReady);
        assert!(matches!(
            fsm.retry_session(),
            Err(WikiTransitionError::Rejected { state: WikiHostState::PageReady, event: "retry_session" })
        ));
        assert!(matches!(
            fsm.open_wiki_entry(true, key_a.clone(), "demo".to_owned(), WikiEntrySource::WorkspaceBlock),
            Err(WikiTransitionError::Rejected { state: WikiHostState::PageReady, event: "open_wiki_entry" })
        ));
        assert_eq!(fsm.attach_view(&key_b), Err(WikiTransitionError::KeyMismatch));
        assert_eq!(fsm.attach_view(&key_a), Ok(2));
        fsm.navigate_or_refresh().unwrap();

        assert!(matches!(
            fsm.session_process_died(
                gen1 + 1,
                WikiHostFailure::new(WikiHostFailureKind::ProcessDied, "stale exit")
            ),
            Err(WikiTransitionError::StaleGeneration { expected: 1, actual: 2 })
        ));
        assert_eq!(fsm.state(), WikiHostState::PageReady);
        assert_eq!(fsm.last_view_closed(), Ok(WikiHostState::PageReady));
        assert_eq!(fsm.active_views(), 1);

        fsm.session_process_died(
            gen1,
            WikiHostFailure::new(WikiHostFailureKind::ProcessDied, "child exited"),
        )
        .unwrap();
        assert_eq!(fsm.state(), WikiHostState::HostError);
        assert!(fsm.url().is_none());

        let gen2 = fsm.retry_session().unwrap();
        assert_eq!(gen2, 2);
        assert_eq!(fsm.state(), WikiHostState::Starting);
        assert_eq!(fsm.pinned_core(), &core);
        assert_eq!(fsm.session_key(), Some(&key_a));
        assert_eq!(fsm.entry_source(), Some(WikiEntrySource::MultiView));

        fsm.close_or_retry().unwrap();
        assert_eq!(fsm.state(), WikiHostState::Closing);
        assert_eq!(fsm.cleanup_done(false), Err(WikiTransitionError::ChildNotReaped));
        assert_eq!(fsm.state(), WikiHostState::Closing);
        fsm.cleanup_done(true).unwrap();
        assert_eq!(fsm.state(), WikiHostState::Idle);
        assert_eq!(fsm.pinned_core(), &core);
        fsm.destroy_entry().unwrap();
        assert_eq!(fsm.state(), WikiHostState::Destroyed);
    }

    #[test]
    fn wiki_session_key_distinguishes_cwd_core_and_app_instance() {
        let core_a = crate::core_bin::TaskGraphCore::Ready(PathBuf::from("/a/herdr-core"));
        let core_b = crate::core_bin::TaskGraphCore::Ready(PathBuf::from("/b/herdr-core"));
        let core_err = crate::core_bin::TaskGraphCore::Unavailable(
            crate::core_bin::TaskGraphCoreFailure::Unavailable,
        );
        let k1 = WikiSessionKey::new(Path::new("/tmp/wt-a"), &core_a, 1);
        let k_cwd = WikiSessionKey::new(Path::new("/tmp/wt-b"), &core_a, 1);
        let k_core = WikiSessionKey::new(Path::new("/tmp/wt-a"), &core_b, 1);
        let k_err = WikiSessionKey::new(Path::new("/tmp/wt-a"), &core_err, 1);
        let k_app = WikiSessionKey::new(Path::new("/tmp/wt-a"), &core_a, 2);
        assert_ne!(k1, k_cwd);
        assert_ne!(k1, k_core);
        assert_ne!(k1, k_err);
        assert_ne!(k1, k_app);
    }

    #[test]
    fn classify_webview_error_distinguishes_unsupported_platform() {
        let unsupported = classify_webview_error(&anyhow!("embedded WebView is only available on macOS"));
        assert_eq!(unsupported.kind, WikiHostFailureKind::WebViewUnsupported);
        assert_eq!(unsupported.to_json()["code"], json!("webview_unsupported"));
        let load_err = classify_webview_error(&anyhow!("invalid WebView URL: bad"));
        assert_eq!(load_err.kind, WikiHostFailureKind::WebViewLoadFailed);
    }

    #[cfg(unix)]
    #[test]
    fn host_reports_missing_tspec_timeout_early_exit_cancel_and_process_death() {
        const MARKER: &str = "TORCHO_TEST_WIKI_HOST_FAILURES";
        if run_in_isolated_process("host_reports_missing_tspec_timeout_early_exit_cancel_and_process_death", MARKER) {
            return;
        }
        let root = std::env::temp_dir().join(format!("torcho-wiki-host-failures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = root.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let core = crate::core_bin::TaskGraphCore::Unavailable(
            crate::core_bin::TaskGraphCoreFailure::Unavailable,
        );
        let cancel = AtomicBool::new(false);

        let missing = root.join("does-not-exist/tspec");
        // SAFETY: isolated child process owns its environment.
        unsafe { std::env::set_var("TORCHO_TASK_GRAPH_TSPEC", &missing) };
        let err = TaskGraphHost::start_with_core_options(&cwd, "demo", &core, Duration::from_secs(1), &cancel)
            .err()
            .expect("missing tspec must fail");
        assert_eq!(err.kind, WikiHostFailureKind::TspecMissing);

        let slow_tspec = root.join("bin/slow-tspec");
        write_executable(&slow_tspec, "#!/bin/sh\nexec sleep 30\n");
        // SAFETY: isolated child process owns its environment.
        unsafe { std::env::set_var("TORCHO_TASK_GRAPH_TSPEC", &slow_tspec) };
        let err = TaskGraphHost::start_with_core_options(&cwd, "demo", &core, Duration::from_millis(250), &cancel)
            .err()
            .expect("silent tspec must time out");
        assert_eq!(err.kind, WikiHostFailureKind::StartTimeout);

        let cancel_flag = AtomicBool::new(true);
        let err = TaskGraphHost::start_with_core_options(&cwd, "demo", &core, Duration::from_secs(5), &cancel_flag)
            .err()
            .expect("cancelled start must abort immediately");
        assert_eq!(err.kind, WikiHostFailureKind::Cancelled);

        let failing_tspec = root.join("bin/fail-tspec");
        write_executable(&failing_tspec, "#!/bin/sh\necho 'boom stderr' >&2\nexit 17\n");
        // SAFETY: isolated child process owns its environment.
        unsafe { std::env::set_var("TORCHO_TASK_GRAPH_TSPEC", &failing_tspec) };
        let err = TaskGraphHost::start_with_core_options(&cwd, "demo", &core, Duration::from_secs(2), &cancel)
            .err()
            .expect("exiting tspec must fail");
        assert_eq!(err.kind, WikiHostFailureKind::ChildExitedEarly);
        assert!(err.message.contains("boom stderr"), "{}", err.message);

        let dying_tspec = root.join("bin/die-tspec");
        write_executable(
            &dying_tspec,
            r#"#!/bin/sh
port=""
previous=""
for arg in "$@"; do
  if [ "$previous" = "--port" ]; then port="$arg"; fi
  previous="$arg"
done
printf 'serving http://127.0.0.1:%s/ - demo - read-only\n' "$port" >&2
sleep 0.15
exit 3
"#,
        );
        // SAFETY: isolated child process owns its environment.
        unsafe { std::env::set_var("TORCHO_TASK_GRAPH_TSPEC", &dying_tspec) };
        let mut host = TaskGraphHost::start_with_core_options(&cwd, "demo", &core, Duration::from_secs(2), &cancel)
            .expect("serving tspec should start");
        let mut died = None;
        for _ in 0..30 {
            if let Err(failure) = host.check_alive() {
                died = Some(failure);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let failure = died.expect("expected child death to be observed and reaped");
        assert_eq!(failure.kind, WikiHostFailureKind::ProcessDied);
        assert!(host.stop_and_reap());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn panel_cancel_and_retry_keep_pinned_core_and_reap_late_host() {
        const MARKER: &str = "TORCHO_TEST_WIKI_PANEL_LIFECYCLE";
        if run_in_isolated_process("panel_cancel_and_retry_keep_pinned_core_and_reap_late_host", MARKER) {
            return;
        }
        let root = std::env::temp_dir().join(format!("torcho-wiki-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = root.join("work");
        let core_dir = root.join("core-a");
        let core_bin = fake_core(&core_dir, "0.1.1", None);
        let path = std::env::join_paths([
            core_dir.clone(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let _ = install_task_graph_env(&root, &cwd, &path);
        let core = crate::core_bin::TaskGraphCore::Ready(core_bin.canonicalize().unwrap());

        let mut panel = TaskGraphPanel::new(core.clone());
        let (gen1, cancel1) = panel
            .begin_open(&cwd, "demo".to_owned(), WikiEntrySource::WorkspaceBlock)
            .unwrap();
        assert_eq!(panel.state(), WikiHostState::Starting);
        assert!(panel.close());
        assert!(cancel1.load(Ordering::Acquire));
        assert_eq!(panel.state(), WikiHostState::Closing);
        assert!(
            panel
                .begin_open(&cwd, "demo".to_owned(), WikiEntrySource::MultiView)
                .is_err()
        );

        let never_cancel = AtomicBool::new(false);
        let late_host = TaskGraphHost::start_with_core_options(
            &cwd,
            "demo",
            &core,
            Duration::from_secs(2),
            &never_cancel,
        )
        .expect("late fake tspec host should start");
        assert!(panel.finish_spawn_ok(
            gen1,
            late_host,
            cwd.clone(),
            "demo".to_owned(),
            WikiEntrySource::WorkspaceBlock,
            Err(anyhow!("wiki session start cancelled")),
        ));
        assert_eq!(panel.state(), WikiHostState::Idle);
        assert!(panel.session.is_none());
        assert_eq!(panel.status_json()["open"], json!(false));

        let (gen2, _cancel2) = panel
            .begin_open(&cwd, "demo".to_owned(), WikiEntrySource::MultiView)
            .unwrap();
        assert_eq!(gen2, gen1 + 1);
        assert!(!panel.finish_spawn_err(
            gen1,
            WikiHostFailure::new(WikiHostFailureKind::StartTimeout, "stale timeout"),
        ));
        assert_eq!(panel.state(), WikiHostState::Starting);
        assert!(panel.finish_spawn_err(
            gen2,
            WikiHostFailure::new(WikiHostFailureKind::StartTimeout, "timed out"),
        ));
        assert_eq!(panel.state(), WikiHostState::HostError);
        assert_eq!(panel.status_json()["failure"]["code"], json!("start_timeout"));

        let (gen3, retry_cwd, retry_change, retry_source, _cancel3) = panel.begin_retry().unwrap();
        assert_eq!(gen3, gen2 + 1);
        assert_eq!(retry_cwd, cwd.canonicalize().unwrap());
        assert_eq!(retry_change, "demo");
        assert_eq!(retry_source, WikiEntrySource::MultiView);
        assert_eq!(panel.fsm.pinned_core(), &core);

        let host_webview_err = TaskGraphHost::start_with_core_options(
            &cwd,
            "demo",
            &core,
            Duration::from_secs(2),
            &never_cancel,
        )
        .expect("fake tspec host should start for webview failure");
        assert!(panel.finish_spawn_ok(
            gen3,
            host_webview_err,
            cwd.clone(),
            "demo".to_owned(),
            WikiEntrySource::MultiView,
            Err(anyhow!("embedded WebView is only available on macOS")),
        ));
        assert_eq!(panel.state(), WikiHostState::HostError);
        assert!(panel.session.is_none());
        assert_eq!(
            panel.status_json()["failure"]["code"],
            json!("webview_unsupported")
        );

        let (gen4, cancel4) = panel
            .begin_open(&cwd, "demo".to_owned(), WikiEntrySource::AppMenu)
            .unwrap();
        assert_eq!(gen4, gen3 + 1);
        assert_eq!(panel.state(), WikiHostState::Starting);
        drop(panel);
        assert!(cancel4.load(Ordering::Acquire));

        std::fs::remove_dir_all(root).unwrap();
    }
}
