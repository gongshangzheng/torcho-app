//! Single-block lifecycle FSM, bridge v1 validation, and on-demand worktree registry for `task-graph`.
//!
//! Strictly on-demand per owner decision `0a3af266`: no persistent background daemon
//! and no legacy `task_graph.*` command compatibility layer.

use crate::extensions::task_graph_contract::{
    COMPUTE_API_VERSION, ComputeError, ComputeRequestV1, ComputeResponseV1, Platform,
    validate_relative_path, validate_response,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

pub const BRIDGE_PROTOCOL_VERSION: u32 = 1;
pub const TASK_GRAPH_MOD_NAME: &str = "task-graph";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockIdentity {
    pub block_id: String,
    pub incarnation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGraphBlockProps {
    pub root: String,
    pub change: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockPropsError {
    NotAnObject,
    MissingRoot,
    MissingChange,
    InvalidChange(String),
}

impl fmt::Display for BlockPropsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject => write!(f, "task-graph props must be a JSON object"),
            Self::MissingRoot => write!(f, "task-graph props require a non-empty root path"),
            Self::MissingChange => write!(f, "task-graph props require an explicit non-empty change id"),
            Self::InvalidChange(reason) => write!(f, "task-graph change id is invalid: {reason}"),
        }
    }
}

impl std::error::Error for BlockPropsError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    MissingRoot(String),
    RootNotDirectory(PathBuf),
    InvalidChange(String),
    MissingTasks(PathBuf),
    NotRegularFile(PathBuf),
    SymlinkComponent(PathBuf),
    ConcurrentReplacement(PathBuf),
    ReadFailed(PathBuf, String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRoot(root) => write!(f, "task graph root is unavailable: {root}"),
            Self::RootNotDirectory(root) => write!(f, "task graph root is not a directory: {}", root.display()),
            Self::InvalidChange(reason) => write!(f, "task graph change id is invalid: {reason}"),
            Self::MissingTasks(path) => write!(f, "tasks.org is missing: {}", path.display()),
            Self::NotRegularFile(path) => write!(f, "tasks.org is not a regular file: {}", path.display()),
            Self::SymlinkComponent(path) => write!(f, "task graph source contains a symlink component: {}", path.display()),
            Self::ConcurrentReplacement(path) => {
                write!(f, "task graph source changed while reading: {}", path.display())
            }
            Self::ReadFailed(path, reason) => write!(f, "cannot read {}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for SourceError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskGraphSource {
    root: PathBuf,
    change: String,
    tasks: PathBuf,
}

impl TaskGraphSource {
    pub fn resolve(root: &str, change: &str) -> Result<Self, SourceError> {
        let requested = PathBuf::from(root.trim());
        let root = fs::canonicalize(&requested)
            .map_err(|_| SourceError::MissingRoot(requested.display().to_string()))?;
        if !root.is_dir() {
            return Err(SourceError::RootNotDirectory(root));
        }
        if !valid_change_id(change) {
            return Err(SourceError::MissingTasks(root.join(change).join("tasks.org")));
        }
        let tspec = if root.join(".torcho/tspec/changes").is_dir() {
            root.join(".torcho/tspec/changes")
        } else {
            root.join("tspec/changes")
        };
        let tasks = tspec.join(change).join("tasks.org");
        Ok(Self {
            root,
            change: change.to_owned(),
            tasks,
        })
    }

    pub fn tasks_path(&self) -> &Path {
        &self.tasks
    }

    pub fn change(&self) -> &str {
        &self.change
    }

    pub fn read_org_text(&self) -> Result<String, SourceError> {
        let relative = self
            .tasks
            .strip_prefix(&self.root)
            .map_err(|_| SourceError::ReadFailed(self.tasks.clone(), "path escapes the root".to_owned()))?;
        #[cfg(unix)]
        {
            self.read_org_text_nofollow(relative)
        }
        #[cfg(not(unix))]
        {
            self.read_org_text_fallback(relative)
        }
    }

    #[cfg(unix)]
    fn read_org_text_nofollow(&self, relative: &Path) -> Result<String, SourceError> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        use std::os::unix::io::{AsRawFd, FromRawFd};

        let is_symlink_error = |path: &Path, error: &io::Error| {
            error.raw_os_error() == Some(libc::ELOOP)
                // macOS returns ENOTDIR instead of ELOOP for O_DIRECTORY | O_NOFOLLOW on a symlink.
                || (error.raw_os_error() == Some(libc::ENOTDIR)
                    && fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()))
        };

        let mut dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&self.root)
            .map_err(|error| {
                if is_symlink_error(&self.root, &error) {
                    SourceError::SymlinkComponent(self.root.clone())
                } else {
                    SourceError::ReadFailed(self.root.clone(), error.to_string())
                }
            })?;

        let mut names = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(name) => names.push(name),
                _ => {
                    return Err(SourceError::ReadFailed(
                        self.tasks.clone(),
                        "path contains a non-normal component".to_owned(),
                    ));
                }
            }
        }
        if names.is_empty() {
            return Err(SourceError::NotRegularFile(self.tasks.clone()));
        }

        let mut current = self.root.clone();
        let last_index = names.len() - 1;
        let mut leaf = None;
        for (index, name) in names.into_iter().enumerate() {
            current.push(name);
            let c_name = CString::new(name.as_bytes()).map_err(|_| {
                SourceError::ReadFailed(current.clone(), "path contains a NUL byte".to_owned())
            })?;
            let is_last = index == last_index;
            let flags = if is_last {
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK
            } else {
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
            };
            let fd = unsafe { libc::openat(dir.as_raw_fd(), c_name.as_ptr(), flags) };
            if fd < 0 {
                let error = io::Error::last_os_error();
                return Err(if is_symlink_error(&current, &error) {
                    SourceError::SymlinkComponent(current)
                } else if error.raw_os_error() == Some(libc::ENOENT) {
                    SourceError::MissingTasks(self.tasks.clone())
                } else {
                    SourceError::ReadFailed(current, error.to_string())
                });
            }
            let file = unsafe { fs::File::from_raw_fd(fd) };
            if is_last {
                leaf = Some(file);
            } else {
                dir = file;
            }
        }

        let mut file = leaf.ok_or_else(|| SourceError::MissingTasks(self.tasks.clone()))?;
        let before = file
            .metadata()
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        if !before.is_file() {
            return Err(SourceError::NotRegularFile(self.tasks.clone()));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        let after = file
            .metadata()
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        let identity = |meta: &fs::Metadata| {
            (
                meta.dev(),
                meta.ino(),
                meta.len(),
                meta.mtime(),
                meta.mtime_nsec(),
            )
        };
        if identity(&before) != identity(&after) {
            return Err(SourceError::ConcurrentReplacement(self.tasks.clone()));
        }
        let current_meta = fs::symlink_metadata(&self.tasks).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                SourceError::ConcurrentReplacement(self.tasks.clone())
            } else {
                SourceError::ReadFailed(self.tasks.clone(), error.to_string())
            }
        })?;
        if current_meta.file_type().is_symlink() {
            return Err(SourceError::SymlinkComponent(self.tasks.clone()));
        }
        if (current_meta.dev(), current_meta.ino()) != (before.dev(), before.ino()) {
            return Err(SourceError::ConcurrentReplacement(self.tasks.clone()));
        }
        Ok(text)
    }

    #[cfg(not(unix))]
    fn read_org_text_fallback(&self, relative: &Path) -> Result<String, SourceError> {
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(SourceError::ReadFailed(
                    self.tasks.clone(),
                    "path contains a non-normal component".to_owned(),
                ));
            };
            current.push(name);
            let metadata = fs::symlink_metadata(&current).map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    SourceError::MissingTasks(self.tasks.clone())
                } else {
                    SourceError::ReadFailed(current.clone(), error.to_string())
                }
            })?;
            if metadata.file_type().is_symlink() {
                return Err(SourceError::SymlinkComponent(current));
            }
        }
        let mut file = fs::File::open(&self.tasks).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                SourceError::MissingTasks(self.tasks.clone())
            } else {
                SourceError::ReadFailed(self.tasks.clone(), error.to_string())
            }
        })?;
        let before = file
            .metadata()
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        if !before.is_file() {
            return Err(SourceError::NotRegularFile(self.tasks.clone()));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        let after = file
            .metadata()
            .map_err(|error| SourceError::ReadFailed(self.tasks.clone(), error.to_string()))?;
        if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
            return Err(SourceError::ConcurrentReplacement(self.tasks.clone()));
        }
        Ok(text)
    }
}

pub fn parse_block_props(value: &Value) -> Result<TaskGraphBlockProps, BlockPropsError> {
    let Some(map) = value.as_object() else {
        return Err(BlockPropsError::NotAnObject);
    };
    let root = map
        .get("root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(BlockPropsError::MissingRoot)?;
    let change = map
        .get("change")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(BlockPropsError::MissingChange)?;
    if !valid_change_id(change) {
        return Err(BlockPropsError::InvalidChange(change.to_owned()));
    }
    Ok(TaskGraphBlockProps {
        root: root.to_owned(),
        change: change.to_owned(),
    })
}

fn valid_change_id(change: &str) -> bool {
    !change.is_empty()
        && !change.contains('\0')
        && !change.contains('/')
        && !change.contains('\\')
        && change != "."
        && change != ".."
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageMessage {
    Ready { version: u32 },
    #[serde(rename_all = "camelCase")]
    Response {
        version: u32,
        block_id: String,
        incarnation: u64,
        generation: u64,
        response: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    #[serde(rename_all = "camelCase")]
    Compute {
        version: u32,
        block_id: String,
        incarnation: u64,
        generation: u64,
        request: ComputeRequestV1,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgeRejectReason {
    UnsupportedVersion(u32),
    ForeignBlock { expected: String, actual: String },
    StaleIncarnation { expected: u64, actual: u64 },
    StaleGeneration { expected: u64, actual: u64 },
    HandshakeRequired,
    InvalidState(GraphBlockState),
}

impl fmt::Display for BridgeRejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => write!(f, "unsupported bridge version {version}"),
            Self::ForeignBlock { expected, actual } => {
                write!(f, "message for block {actual:?}; expected {expected:?}")
            }
            Self::StaleIncarnation { expected, actual } => {
                write!(f, "stale incarnation {actual}; expected {expected}")
            }
            Self::StaleGeneration { expected, actual } => {
                write!(f, "stale generation {actual}; expected {expected}")
            }
            Self::HandshakeRequired => write!(f, "page ready handshake is required"),
            Self::InvalidState(state) => write!(f, "invalid graph block state {state:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBlockState {
    Opening,
    Ready,
    Refreshing,
    Error,
    Closed,
}

#[derive(Clone, Debug)]
pub struct GraphBlockFsm {
    identity: BlockIdentity,
    generation: u64,
    ready_handshake: bool,
    state: GraphBlockState,
    disposed: bool,
    last_snapshot: Option<ComputeResponseV1>,
    last_error: Option<ComputeError>,
}

impl GraphBlockFsm {
    pub fn open(identity: BlockIdentity) -> Result<Self, &'static str> {
        if identity.block_id.trim().is_empty() {
            return Err("block_id must not be empty");
        }
        Ok(Self {
            identity,
            generation: 1,
            ready_handshake: false,
            state: GraphBlockState::Opening,
            disposed: false,
            last_snapshot: None,
            last_error: None,
        })
    }

    pub fn identity(&self) -> &BlockIdentity {
        &self.identity
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn state(&self) -> GraphBlockState {
        self.state
    }

    pub fn is_ready_handshake(&self) -> bool {
        self.ready_handshake
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed
    }

    pub fn last_snapshot(&self) -> Option<&ComputeResponseV1> {
        self.last_snapshot.as_ref()
    }

    pub fn last_error(&self) -> Option<&ComputeError> {
        self.last_error.as_ref()
    }

    pub fn accept_page_ready(
        &mut self,
        originating_block_id: &str,
        originating_incarnation: u64,
        version: u32,
        pending_request: Option<ComputeRequestV1>,
    ) -> Result<Option<HostMessage>, BridgeRejectReason> {
        self.check_origin(originating_block_id, originating_incarnation, version)?;
        if self.state != GraphBlockState::Opening {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        self.ready_handshake = true;
        Ok(pending_request.map(|request| self.build_compute_message(request)))
    }

    pub fn build_compute_message(&self, request: ComputeRequestV1) -> HostMessage {
        HostMessage::Compute {
            version: BRIDGE_PROTOCOL_VERSION,
            block_id: self.identity.block_id.clone(),
            incarnation: self.identity.incarnation,
            generation: self.generation,
            request,
        }
    }

    pub fn accept_page_response(
        &mut self,
        originating_block_id: &str,
        originating_incarnation: u64,
        msg: &PageMessage,
    ) -> Result<ComputeResponseV1, BridgeRejectReason> {
        let PageMessage::Response {
            version,
            block_id,
            incarnation,
            generation,
            response,
        } = msg
        else {
            return Err(BridgeRejectReason::InvalidState(self.state));
        };
        self.check_origin(originating_block_id, originating_incarnation, *version)?;
        if block_id != &self.identity.block_id {
            return Err(BridgeRejectReason::ForeignBlock {
                expected: self.identity.block_id.clone(),
                actual: block_id.clone(),
            });
        }
        if *incarnation != self.identity.incarnation {
            return Err(BridgeRejectReason::StaleIncarnation {
                expected: self.identity.incarnation,
                actual: *incarnation,
            });
        }
        if *generation != self.generation {
            return Err(BridgeRejectReason::StaleGeneration {
                expected: self.generation,
                actual: *generation,
            });
        }
        if !self.ready_handshake {
            return Err(BridgeRejectReason::HandshakeRequired);
        }
        if !matches!(self.state, GraphBlockState::Opening | GraphBlockState::Refreshing) {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        match validate_response(response) {
            Ok(parsed @ ComputeResponseV1::Ready { .. })
            | Ok(parsed @ ComputeResponseV1::Empty { .. }) => {
                self.last_error = None;
                self.last_snapshot = Some(parsed.clone());
                self.state = GraphBlockState::Ready;
                Ok(parsed)
            }
            Ok(ref parsed @ ComputeResponseV1::Error { ref error, .. }) => {
                self.last_error = Some(error.clone());
                self.state = GraphBlockState::Error;
                Ok(parsed.clone())
            }
            Err(err) => {
                let compute_err = ComputeError {
                    code: err.code().to_owned(),
                    message: err.to_string(),
                };
                self.last_error = Some(compute_err.clone());
                self.state = GraphBlockState::Error;
                Ok(ComputeResponseV1::Error {
                    api_version: COMPUTE_API_VERSION,
                    error: compute_err,
                    diagnostics: Vec::new(),
                })
            }
        }
    }

    pub fn input_changed(&mut self) -> Result<u64, BridgeRejectReason> {
        match self.state {
            GraphBlockState::Opening => {
                self.generation += 1;
                Ok(self.generation)
            }
            GraphBlockState::Ready | GraphBlockState::Refreshing => {
                self.generation += 1;
                self.state = GraphBlockState::Refreshing;
                Ok(self.generation)
            }
            other => Err(BridgeRejectReason::InvalidState(other)),
        }
    }

    pub fn fail_load(&mut self, error: ComputeError) -> Result<(), BridgeRejectReason> {
        if !matches!(self.state, GraphBlockState::Opening | GraphBlockState::Refreshing) {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        self.last_error = Some(error);
        self.state = GraphBlockState::Error;
        Ok(())
    }

    pub fn page_navigated_or_reloaded(&mut self) -> Result<u64, BridgeRejectReason> {
        match self.state {
            GraphBlockState::Ready | GraphBlockState::Refreshing => {
                self.generation += 1;
                self.ready_handshake = false;
                self.state = GraphBlockState::Opening;
                Ok(self.generation)
            }
            other => Err(BridgeRejectReason::InvalidState(other)),
        }
    }

    pub fn reload_requested(&mut self) -> Result<u64, BridgeRejectReason> {
        if self.state != GraphBlockState::Error {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        self.generation += 1;
        self.state = GraphBlockState::Refreshing;
        Ok(self.generation)
    }

    pub fn close(&mut self) -> Result<(), BridgeRejectReason> {
        if self.state == GraphBlockState::Closed {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        self.generation += 1;
        self.ready_handshake = false;
        self.state = GraphBlockState::Closed;
        Ok(())
    }

    pub fn dispose(&mut self) -> Result<(), BridgeRejectReason> {
        if self.state != GraphBlockState::Closed || self.disposed {
            return Err(BridgeRejectReason::InvalidState(self.state));
        }
        self.disposed = true;
        Ok(())
    }

    fn check_origin(
        &self,
        originating_block_id: &str,
        originating_incarnation: u64,
        version: u32,
    ) -> Result<(), BridgeRejectReason> {
        if version != BRIDGE_PROTOCOL_VERSION {
            return Err(BridgeRejectReason::UnsupportedVersion(version));
        }
        if originating_block_id != self.identity.block_id {
            return Err(BridgeRejectReason::ForeignBlock {
                expected: self.identity.block_id.clone(),
                actual: originating_block_id.to_owned(),
            });
        }
        if originating_incarnation != self.identity.incarnation {
            return Err(BridgeRejectReason::StaleIncarnation {
                expected: self.identity.incarnation,
                actual: originating_incarnation,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageEffect {
    Ready { compute: Option<HostMessage> },
    Response(ComputeResponseV1),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockSessionError {
    Source(SourceError),
    Bridge(BridgeRejectReason),
    InvalidBlock(&'static str),
    InvalidPageMessage(String),
}

impl fmt::Display for BlockSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(error) => error.fmt(f),
            Self::Bridge(error) => error.fmt(f),
            Self::InvalidBlock(error) => write!(f, "invalid graph block: {error}"),
            Self::InvalidPageMessage(error) => write!(f, "invalid page message: {error}"),
        }
    }
}

impl std::error::Error for BlockSessionError {}

impl From<SourceError> for BlockSessionError {
    fn from(error: SourceError) -> Self {
        Self::Source(error)
    }
}

impl From<BridgeRejectReason> for BlockSessionError {
    fn from(error: BridgeRejectReason) -> Self {
        Self::Bridge(error)
    }
}

pub struct TaskGraphBlockSession {
    source: TaskGraphSource,
    platform: Platform,
    fsm: GraphBlockFsm,
    pending_request: Option<ComputeRequestV1>,
    stale: bool,
}

impl TaskGraphBlockSession {
    pub fn open(
        props: &TaskGraphBlockProps,
        block_id: &str,
        incarnation: u64,
        platform: Platform,
    ) -> Result<Self, BlockSessionError> {
        if let Err(error) = validate_relative_path(&props.change, platform.path_policy()) {
            return Err(BlockSessionError::Source(SourceError::InvalidChange(
                error.to_string(),
            )));
        }
        let source = TaskGraphSource::resolve(&props.root, &props.change)?;
        let org_text = source.read_org_text()?;
        let fsm = GraphBlockFsm::open(BlockIdentity {
            block_id: block_id.to_owned(),
            incarnation,
        })
        .map_err(BlockSessionError::InvalidBlock)?;
        let pending_request = Some(ComputeRequestV1 {
            api_version: COMPUTE_API_VERSION,
            change_id: source.change().to_owned(),
            org_text,
            platform,
        });
        Ok(Self {
            source,
            platform,
            fsm,
            pending_request,
            stale: false,
        })
    }

    pub fn source(&self) -> &TaskGraphSource {
        &self.source
    }

    pub fn state(&self) -> GraphBlockState {
        self.fsm.state()
    }

    pub fn generation(&self) -> u64 {
        self.fsm.generation()
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn last_snapshot(&self) -> Option<&ComputeResponseV1> {
        self.fsm.last_snapshot()
    }

    pub fn last_error(&self) -> Option<&ComputeError> {
        self.fsm.last_error()
    }

    pub fn pending_request(&self) -> Option<&ComputeRequestV1> {
        self.pending_request.as_ref()
    }

    pub fn page_ready(
        &mut self,
        originating_block_id: &str,
        originating_incarnation: u64,
        version: u32,
    ) -> Result<Option<HostMessage>, BlockSessionError> {
        Ok(self.fsm.accept_page_ready(
            originating_block_id,
            originating_incarnation,
            version,
            self.pending_request.clone(),
        )?)
    }

    pub fn page_response(
        &mut self,
        originating_block_id: &str,
        originating_incarnation: u64,
        message: &PageMessage,
    ) -> Result<ComputeResponseV1, BlockSessionError> {
        let response =
            self.fsm
                .accept_page_response(originating_block_id, originating_incarnation, message)?;
        match response {
            ComputeResponseV1::Ready { .. } | ComputeResponseV1::Empty { .. } => {
                self.stale = false;
            }
            ComputeResponseV1::Error { .. } => {
                self.stale = self.fsm.last_snapshot().is_some();
            }
        }
        Ok(response)
    }

    pub fn accept_page_message(
        &mut self,
        originating_block_id: &str,
        originating_incarnation: u64,
        value: &Value,
    ) -> Result<PageEffect, BlockSessionError> {
        let message: PageMessage = serde_json::from_value(value.clone())
            .map_err(|error| BlockSessionError::InvalidPageMessage(error.to_string()))?;
        match &message {
            PageMessage::Ready { version } => Ok(PageEffect::Ready {
                compute: self.page_ready(originating_block_id, originating_incarnation, *version)?,
            }),
            PageMessage::Response { .. } => Ok(PageEffect::Response(
                self.page_response(originating_block_id, originating_incarnation, &message)?,
            )),
        }
    }

    pub fn source_changed(&mut self) -> Result<Option<HostMessage>, BlockSessionError> {
        if matches!(
            self.fsm.state(),
            GraphBlockState::Error | GraphBlockState::Closed
        ) {
            return Err(BlockSessionError::Bridge(BridgeRejectReason::InvalidState(
                self.fsm.state(),
            )));
        }
        let org_text = match self.source.read_org_text() {
            Ok(text) => text,
            Err(error) => {
                self.pending_request = None;
                self.stale = self.fsm.last_snapshot().is_some();
                let compute_error = ComputeError {
                    code: "read_failed".to_owned(),
                    message: error.to_string(),
                };
                if self.fsm.state() == GraphBlockState::Ready {
                    let _ = self.fsm.input_changed();
                }
                if matches!(
                    self.fsm.state(),
                    GraphBlockState::Opening | GraphBlockState::Refreshing
                ) {
                    let _ = self.fsm.fail_load(compute_error);
                }
                return Err(BlockSessionError::Source(error));
            }
        };
        self.fsm.input_changed()?;
        let request = ComputeRequestV1 {
            api_version: COMPUTE_API_VERSION,
            change_id: self.source.change().to_owned(),
            org_text,
            platform: self.platform,
        };
        self.pending_request = Some(request.clone());
        if self.fsm.is_ready_handshake() {
            Ok(Some(self.fsm.build_compute_message(request)))
        } else {
            Ok(None)
        }
    }

    pub fn reload_source(&mut self) -> Result<Option<HostMessage>, BlockSessionError> {
        if self.fsm.state() != GraphBlockState::Error {
            return Err(BlockSessionError::Bridge(BridgeRejectReason::InvalidState(
                self.fsm.state(),
            )));
        }
        let org_text = match self.source.read_org_text() {
            Ok(text) => text,
            Err(error) => {
                self.pending_request = None;
                self.stale = self.fsm.last_snapshot().is_some();
                return Err(BlockSessionError::Source(error));
            }
        };
        self.fsm.reload_requested()?;
        let request = ComputeRequestV1 {
            api_version: COMPUTE_API_VERSION,
            change_id: self.source.change().to_owned(),
            org_text,
            platform: self.platform,
        };
        self.pending_request = Some(request.clone());
        if self.fsm.is_ready_handshake() {
            Ok(Some(self.fsm.build_compute_message(request)))
        } else {
            Ok(None)
        }
    }

    pub fn page_navigated_or_reloaded(&mut self) -> Result<u64, BlockSessionError> {
        Ok(self.fsm.page_navigated_or_reloaded()?)
    }

    pub fn source_error(&mut self, code: &str, message: String) -> Result<(), BlockSessionError> {
        self.pending_request = None;
        self.stale = self.fsm.last_snapshot().is_some();
        Ok(self.fsm.fail_load(ComputeError {
            code: code.to_owned(),
            message,
        })?)
    }

    pub fn close(&mut self) -> Result<(), BlockSessionError> {
        self.pending_request = None;
        self.stale = false;
        Ok(self.fsm.close()?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeServiceState {
    Idle,
    Opening,
    Serving,
    Releasing,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeServiceEntry {
    pub canonical_root: String,
    pub state: WorktreeServiceState,
    pub open_attempt: u64,
    pub views: BTreeSet<BlockIdentity>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeServiceError {
    EmptyRoot,
    Unauthorized,
    ReleasingInProgress,
    InvalidState(WorktreeServiceState),
    UnknownWorktree,
    UnknownView,
}

#[derive(Default)]
pub struct WorktreeGraphRegistry {
    entries: BTreeMap<String, WorktreeServiceEntry>,
}

impl WorktreeGraphRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entry(&self, canonical_root: &str) -> Option<&WorktreeServiceEntry> {
        self.entries.get(canonical_root)
    }

    pub fn open_view(
        &mut self,
        canonical_root: &str,
        view: BlockIdentity,
        authorized: bool,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        if canonical_root.trim().is_empty() {
            return Err(WorktreeServiceError::EmptyRoot);
        }
        if !authorized {
            return Err(WorktreeServiceError::Unauthorized);
        }
        let entry = self
            .entries
            .entry(canonical_root.to_owned())
            .or_insert_with(|| WorktreeServiceEntry {
                canonical_root: canonical_root.to_owned(),
                state: WorktreeServiceState::Idle,
                open_attempt: 0,
                views: BTreeSet::new(),
                last_error: None,
            });
        match entry.state {
            WorktreeServiceState::Idle => {
                entry.open_attempt += 1;
                entry.views.insert(view);
                entry.state = WorktreeServiceState::Opening;
                Ok(entry.state)
            }
            WorktreeServiceState::Serving => {
                entry.views.insert(view);
                Ok(entry.state)
            }
            WorktreeServiceState::Releasing => Err(WorktreeServiceError::ReleasingInProgress),
            other => Err(WorktreeServiceError::InvalidState(other)),
        }
    }

    pub fn mark_open_ready(
        &mut self,
        canonical_root: &str,
        attempt: u64,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Opening || entry.open_attempt != attempt {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        entry.last_error = None;
        entry.state = WorktreeServiceState::Serving;
        Ok(entry.state)
    }

    pub fn mark_open_failed(
        &mut self,
        canonical_root: &str,
        attempt: u64,
        reason: String,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Opening || entry.open_attempt != attempt {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        entry.last_error = Some(reason);
        entry.state = WorktreeServiceState::Failed;
        Ok(entry.state)
    }

    /// Removes a view from its worktree entry. Non-last close keeps Serving;
    /// last view close enters Releasing.
    pub fn close_view(
        &mut self,
        canonical_root: &str,
        view: &BlockIdentity,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if !entry.views.remove(view) {
            return Err(WorktreeServiceError::UnknownView);
        }
        match entry.state {
            WorktreeServiceState::Serving if !entry.views.is_empty() => Ok(WorktreeServiceState::Serving),
            WorktreeServiceState::Serving
            | WorktreeServiceState::Opening
            | WorktreeServiceState::Failed => {
                entry.state = WorktreeServiceState::Releasing;
                Ok(entry.state)
            }
            other => Err(WorktreeServiceError::InvalidState(other)),
        }
    }

    pub fn mark_runtime_lost(
        &mut self,
        canonical_root: &str,
        reason: String,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Serving {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        entry.last_error = Some(reason);
        entry.state = WorktreeServiceState::Failed;
        Ok(entry.state)
    }

    pub fn mark_release_failed(
        &mut self,
        canonical_root: &str,
        reason: String,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Releasing {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        entry.last_error = Some(reason);
        entry.state = WorktreeServiceState::Failed;
        Ok(entry.state)
    }

    pub fn retry_open(
        &mut self,
        canonical_root: &str,
        authorized: bool,
    ) -> Result<WorktreeServiceState, WorktreeServiceError> {
        if !authorized {
            return Err(WorktreeServiceError::Unauthorized);
        }
        let entry = self
            .entries
            .get_mut(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Failed {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        entry.open_attempt += 1;
        entry.last_error = None;
        entry.state = WorktreeServiceState::Opening;
        Ok(entry.state)
    }

    pub fn finish_release(&mut self, canonical_root: &str) -> Result<(), WorktreeServiceError> {
        let entry = self
            .entries
            .get(canonical_root)
            .ok_or(WorktreeServiceError::UnknownWorktree)?;
        if entry.state != WorktreeServiceState::Releasing {
            return Err(WorktreeServiceError::InvalidState(entry.state));
        }
        self.entries.remove(canonical_root);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SCRATCH: AtomicU64 = AtomicU64::new(0);

    fn scratch_root(test: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "torcho-app-task-graph-{test}-{}-{}",
            std::process::id(),
            SCRATCH.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("tspec/changes/demo")).unwrap();
        root
    }

    fn write_tasks(root: &Path, body: &str) {
        fs::write(root.join("tspec/changes/demo/tasks.org"), body).unwrap();
    }

    fn sample_request() -> ComputeRequestV1 {
        ComputeRequestV1 {
            api_version: COMPUTE_API_VERSION,
            change_id: "demo".to_owned(),
            org_text: "* TODO Task A\n".to_owned(),
            platform: Platform::Darwin,
        }
    }

    fn ready_payload() -> Value {
        json!({
            "status": "ready",
            "apiVersion": 1,
            "snapshot": {
                "change": { "id": "demo", "title": "Task A", "revision": "rev1" },
                "nodes": [{ "id": "a", "title": "Task A", "status": "TODO", "data": {} }],
                "edges": []
            },
            "layout": {},
            "diagnostics": []
        })
    }

    #[test]
    fn parses_explicit_task_graph_block_props_and_rejects_missing_values() {
        assert_eq!(
            parse_block_props(&json!({ "root": "/repo", "change": "demo" })),
            Ok(TaskGraphBlockProps {
                root: "/repo".to_owned(),
                change: "demo".to_owned(),
            })
        );
        assert_eq!(
            parse_block_props(&json!({ "root": "/repo" })),
            Err(BlockPropsError::MissingChange)
        );
        assert_eq!(
            parse_block_props(&json!({ "change": "demo" })),
            Err(BlockPropsError::MissingRoot)
        );
        assert!(matches!(
            parse_block_props(&json!({ "root": "/repo", "change": "../escape" })),
            Err(BlockPropsError::InvalidChange(_))
        ));
    }

    #[test]
    fn reload_bumps_generation_rejects_delayed_reply_and_requires_new_handshake() {
        let id = BlockIdentity {
            block_id: "p1".to_owned(),
            incarnation: 1,
        };
        let mut fsm = GraphBlockFsm::open(id).unwrap();
        assert_eq!(fsm.state(), GraphBlockState::Opening);

        let compute = fsm
            .accept_page_ready("p1", 1, BRIDGE_PROTOCOL_VERSION, Some(sample_request()))
            .unwrap()
            .unwrap();
        let HostMessage::Compute { generation: gen1, .. } = compute else {
            panic!("expected compute message");
        };
        assert_eq!(gen1, 1);

        let ok_reply = PageMessage::Response {
            version: BRIDGE_PROTOCOL_VERSION,
            block_id: "p1".to_owned(),
            incarnation: 1,
            generation: 1,
            response: ready_payload(),
        };
        assert!(matches!(
            fsm.accept_page_response("p1", 1, &ok_reply),
            Ok(ComputeResponseV1::Ready { .. })
        ));
        assert_eq!(fsm.state(), GraphBlockState::Ready);

        let gen2 = fsm.page_navigated_or_reloaded().unwrap();
        assert_eq!(gen2, 2);
        assert_eq!(fsm.state(), GraphBlockState::Opening);
        assert!(!fsm.is_ready_handshake());

        assert_eq!(
            fsm.accept_page_response("p1", 1, &ok_reply),
            Err(BridgeRejectReason::StaleGeneration {
                expected: 2,
                actual: 1,
            })
        );
        let gen2_without_ready = PageMessage::Response {
            version: BRIDGE_PROTOCOL_VERSION,
            block_id: "p1".to_owned(),
            incarnation: 1,
            generation: 2,
            response: ready_payload(),
        };
        assert_eq!(
            fsm.accept_page_response("p1", 1, &gen2_without_ready),
            Err(BridgeRejectReason::HandshakeRequired)
        );

        assert!(
            fsm.accept_page_ready("p1", 1, BRIDGE_PROTOCOL_VERSION, Some(sample_request()))
                .unwrap()
                .is_some()
        );
        assert!(matches!(
            fsm.accept_page_response("p1", 1, &gen2_without_ready),
            Ok(ComputeResponseV1::Ready { .. })
        ));
        assert_eq!(fsm.state(), GraphBlockState::Ready);
    }

    #[test]
    fn rejects_foreign_block_messages_and_stale_incarnations() {
        let mut fsm = GraphBlockFsm::open(BlockIdentity {
            block_id: "p1".to_owned(),
            incarnation: 2,
        })
        .unwrap();
        fsm.accept_page_ready("p1", 2, BRIDGE_PROTOCOL_VERSION, None)
            .unwrap();

        let foreign = PageMessage::Response {
            version: BRIDGE_PROTOCOL_VERSION,
            block_id: "p2".to_owned(),
            incarnation: 2,
            generation: 1,
            response: ready_payload(),
        };
        assert_eq!(
            fsm.accept_page_response("p1", 2, &foreign),
            Err(BridgeRejectReason::ForeignBlock {
                expected: "p1".to_owned(),
                actual: "p2".to_owned(),
            })
        );

        let stale = PageMessage::Response {
            version: BRIDGE_PROTOCOL_VERSION,
            block_id: "p1".to_owned(),
            incarnation: 1,
            generation: 1,
            response: ready_payload(),
        };
        assert_eq!(
            fsm.accept_page_response("p1", 2, &stale),
            Err(BridgeRejectReason::StaleIncarnation {
                expected: 2,
                actual: 1,
            })
        );
        assert_eq!(fsm.state(), GraphBlockState::Opening);
    }

    #[test]
    fn worktree_registry_keeps_serving_until_last_view_closes_and_rejects_unauthorized() {
        let mut reg = WorktreeGraphRegistry::new();
        let v1 = BlockIdentity {
            block_id: "p1".to_owned(),
            incarnation: 1,
        };
        let v2 = BlockIdentity {
            block_id: "p2".to_owned(),
            incarnation: 1,
        };

        assert_eq!(
            reg.open_view("/wt/b", v1.clone(), false),
            Err(WorktreeServiceError::Unauthorized)
        );
        assert!(reg.entry("/wt/b").is_none());

        assert_eq!(
            reg.open_view("/wt/a", v1.clone(), true),
            Ok(WorktreeServiceState::Opening)
        );
        assert_eq!(
            reg.mark_open_ready("/wt/a", 1),
            Ok(WorktreeServiceState::Serving)
        );
        assert_eq!(
            reg.open_view("/wt/a", v2.clone(), true),
            Ok(WorktreeServiceState::Serving)
        );
        assert_eq!(reg.entry("/wt/a").unwrap().views.len(), 2);

        assert_eq!(
            reg.close_view("/wt/a", &v1),
            Ok(WorktreeServiceState::Serving)
        );
        assert_eq!(reg.entry("/wt/a").unwrap().views.len(), 1);

        assert_eq!(
            reg.close_view("/wt/a", &v2),
            Ok(WorktreeServiceState::Releasing)
        );
        assert_eq!(
            reg.open_view("/wt/a", v1, true),
            Err(WorktreeServiceError::ReleasingInProgress)
        );
        assert!(reg.finish_release("/wt/a").is_ok());
        assert!(reg.entry("/wt/a").is_none());
    }

    #[test]
    fn block_session_reads_a_real_file_and_refreshes_after_atomic_replacement() {
        let root = scratch_root("refresh");
        write_tasks(
            &root,
            "* TODO Task A\n:PROPERTIES:\n:ID: a\n:END:\n** Criteria\n- first\n",
        );
        let props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "demo".to_owned(),
        };
        let root_text = root.display().to_string();
        let mut session = TaskGraphBlockSession::open(&props, "p1", 1, Platform::Darwin).unwrap();
        assert_eq!(session.state(), GraphBlockState::Opening);
        assert_eq!(session.generation(), 1);
        let request = session.pending_request().unwrap();
        assert_eq!(request.change_id, "demo");
        assert_eq!(request.platform, Platform::Darwin);
        assert!(request.org_text.contains("Task A"));
        assert!(!request.org_text.contains(&root_text));

        let compute = session.page_ready("p1", 1, BRIDGE_PROTOCOL_VERSION).unwrap().unwrap();
        let HostMessage::Compute {
            generation: 1,
            request,
            ..
        } = compute
        else {
            panic!("expected compute message");
        };
        assert!(request.org_text.contains("Task A"));

        let first = json!({
            "status": "ready",
            "apiVersion": 1,
            "snapshot": {
                "change": { "id": "demo", "title": "Task A", "revision": "rev1" },
                "nodes": [{ "id": "a", "title": "Task A", "status": "TODO", "data": {} }],
                "edges": []
            },
            "layout": {},
            "diagnostics": []
        });
        let effect = session
            .accept_page_message(
                "p1",
                1,
                &json!({
                    "type": "response",
                    "version": 1,
                    "blockId": "p1",
                    "incarnation": 1,
                    "generation": 1,
                    "response": first
                }),
            )
            .unwrap();
        assert!(matches!(
            effect,
            PageEffect::Response(ComputeResponseV1::Ready { .. })
        ));
        assert_eq!(session.state(), GraphBlockState::Ready);

        let replacement = root.join("tspec/changes/demo/tasks.next.org");
        fs::write(
            &replacement,
            "* TODO Task A renamed\n:PROPERTIES:\n:ID: a\n:END:\n** Criteria\n- first\n** TODO Task B\n:PROPERTIES:\n:ID: b\n:DEPENDS_ON: a\n:END:\n",
        )
        .unwrap();
        fs::rename(&replacement, root.join("tspec/changes/demo/tasks.org")).unwrap();

        let compute = session.source_changed().unwrap().unwrap();
        let HostMessage::Compute {
            generation: 2,
            request,
            ..
        } = compute
        else {
            panic!("expected refreshed compute message");
        };
        assert!(request.org_text.contains("Task B"));
        assert_eq!(session.state(), GraphBlockState::Refreshing);

        let second = json!({
            "status": "ready",
            "apiVersion": 1,
            "snapshot": {
                "change": { "id": "demo", "title": "Task A renamed", "revision": "rev2" },
                "nodes": [
                    { "id": "a", "title": "Task A renamed", "status": "TODO", "data": {} },
                    { "id": "b", "title": "Task B", "status": "TODO", "parentId": "a", "data": {} }
                ],
                "edges": [{ "from": "a", "to": "b", "kind": "dependency", "status": "resolved" }]
            },
            "layout": {},
            "diagnostics": []
        });
        let effect = session
            .accept_page_message(
                "p1",
                1,
                &json!({
                    "type": "response",
                    "version": 1,
                    "blockId": "p1",
                    "incarnation": 1,
                    "generation": 2,
                    "response": second
                }),
            )
            .unwrap();
        assert!(matches!(
            effect,
            PageEffect::Response(ComputeResponseV1::Ready { .. })
        ));
        assert_eq!(session.state(), GraphBlockState::Ready);
        let Some(ComputeResponseV1::Ready { snapshot, .. }) = session.last_snapshot() else {
            panic!("expected a ready snapshot");
        };
        assert_eq!(snapshot.nodes.len(), 2);
        assert_eq!(snapshot.edges[0].from, "a");
        assert_eq!(snapshot.edges[0].to, "b");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn block_session_reports_missing_tasks_without_a_ready_snapshot() {
        let root = scratch_root("missing");
        let props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "demo".to_owned(),
        };
        let error = TaskGraphBlockSession::open(&props, "p1", 1, Platform::Linux)
            .err()
            .expect("missing tasks should error");
        assert!(matches!(error, BlockSessionError::Source(SourceError::MissingTasks(_))));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn block_session_rejects_windows_trailing_space_or_dot_change_id() {
        let root = scratch_root("win-change");
        let props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "demo.".to_owned(),
        };
        let error = TaskGraphBlockSession::open(&props, "p1", 1, Platform::Win32)
            .err()
            .expect("windows trailing dot should error");
        assert!(matches!(
            error,
            BlockSessionError::Source(SourceError::InvalidChange(_))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn block_session_rejects_symlink_task_file_and_symlink_directory() {
        let root = scratch_root("symlink");
        let outside = std::env::temp_dir().join(format!(
            "torcho-app-task-graph-outside-{}-{}",
            std::process::id(),
            SCRATCH.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&outside).unwrap();
        let secret = outside.join("secret.org");
        fs::write(&secret, "* TODO Secret\n:PROPERTIES:\n:ID: s\n:END:\n").unwrap();

        std::os::unix::fs::symlink(&secret, root.join("tspec/changes/demo/tasks.org")).unwrap();
        let props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "demo".to_owned(),
        };
        let file_err = TaskGraphBlockSession::open(&props, "p1", 1, Platform::Darwin)
            .err()
            .expect("symlink tasks.org should be rejected");
        assert!(matches!(
            file_err,
            BlockSessionError::Source(SourceError::SymlinkComponent(_))
        ));

        let linked_change = root.join("tspec/changes/linked");
        std::os::unix::fs::symlink(&outside, &linked_change).unwrap();
        let linked_props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "linked".to_owned(),
        };
        let dir_err = TaskGraphBlockSession::open(&linked_props, "p2", 1, Platform::Darwin)
            .err()
            .expect("symlink directory component should be rejected");
        assert!(matches!(
            dir_err,
            BlockSessionError::Source(SourceError::SymlinkComponent(_))
        ));

        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn block_session_marks_snapshot_stale_on_refresh_read_error_and_recovers() {
        let root = scratch_root("stale");
        write_tasks(&root, "* TODO Task A\n:PROPERTIES:\n:ID: a\n:END:\n");
        let props = TaskGraphBlockProps {
            root: root.display().to_string(),
            change: "demo".to_owned(),
        };
        let mut session = TaskGraphBlockSession::open(&props, "p1", 1, Platform::Darwin).unwrap();
        session.page_ready("p1", 1, BRIDGE_PROTOCOL_VERSION).unwrap();
        session
            .accept_page_message(
                "p1",
                1,
                &json!({
                    "type": "response",
                    "version": 1,
                    "blockId": "p1",
                    "incarnation": 1,
                    "generation": 1,
                    "response": ready_payload()
                }),
            )
            .unwrap();
        assert_eq!(session.state(), GraphBlockState::Ready);
        assert!(!session.is_stale());

        fs::remove_file(root.join("tspec/changes/demo/tasks.org")).unwrap();
        let error = session
            .source_changed()
            .err()
            .expect("missing tasks on refresh should error");
        assert!(matches!(error, BlockSessionError::Source(SourceError::MissingTasks(_))));
        assert_eq!(session.state(), GraphBlockState::Error);
        assert!(session.is_stale());
        assert!(session.pending_request().is_none());
        assert!(session.last_snapshot().is_some());
        assert!(session.last_error().is_some());

        write_tasks(&root, "* TODO Task A restored\n:PROPERTIES:\n:ID: a\n:END:\n");
        let reload = session.reload_source().unwrap().unwrap();
        let HostMessage::Compute {
            generation: 3,
            request,
            ..
        } = reload
        else {
            panic!("expected reload compute message");
        };
        assert!(request.org_text.contains("restored"));
        assert_eq!(session.state(), GraphBlockState::Refreshing);

        session
            .accept_page_message(
                "p1",
                1,
                &json!({
                    "type": "response",
                    "version": 1,
                    "blockId": "p1",
                    "incarnation": 1,
                    "generation": 3,
                    "response": ready_payload()
                }),
            )
            .unwrap();
        assert_eq!(session.state(), GraphBlockState::Ready);
        assert!(!session.is_stale());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn worktree_registry_handles_runtime_lost_release_failed_and_retry() {
        let mut reg = WorktreeGraphRegistry::new();
        let v1 = BlockIdentity {
            block_id: "p1".to_owned(),
            incarnation: 1,
        };
        assert_eq!(
            reg.open_view("/wt/a", v1.clone(), true),
            Ok(WorktreeServiceState::Opening)
        );
        assert_eq!(
            reg.mark_open_ready("/wt/a", 1),
            Ok(WorktreeServiceState::Serving)
        );
        assert_eq!(
            reg.mark_runtime_lost("/wt/a", "watcher dropped".to_owned()),
            Ok(WorktreeServiceState::Failed)
        );
        assert_eq!(
            reg.retry_open("/wt/a", false),
            Err(WorktreeServiceError::Unauthorized)
        );
        assert_eq!(
            reg.retry_open("/wt/a", true),
            Ok(WorktreeServiceState::Opening)
        );
        assert_eq!(reg.entry("/wt/a").unwrap().open_attempt, 2);
        assert_eq!(
            reg.mark_open_ready("/wt/a", 2),
            Ok(WorktreeServiceState::Serving)
        );
        assert_eq!(
            reg.close_view("/wt/a", &v1),
            Ok(WorktreeServiceState::Releasing)
        );
        assert_eq!(
            reg.mark_release_failed("/wt/a", "cleanup blocked".to_owned()),
            Ok(WorktreeServiceState::Failed)
        );
        assert_eq!(
            reg.entry("/wt/a").unwrap().last_error.as_deref(),
            Some("cleanup blocked")
        );
    }
}
