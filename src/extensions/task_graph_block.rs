//! Single-block lifecycle FSM, bridge v1 validation, and on-demand worktree registry for `task-graph`.
//!
//! Strictly on-demand per owner decision `0a3af266`: no persistent background daemon
//! and no legacy `task_graph.*` command compatibility layer.

use crate::extensions::task_graph_contract::{
    COMPUTE_API_VERSION, ComputeError, ComputeRequestV1, ComputeResponseV1, validate_response,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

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
    if change.contains('/') || change.contains('\\') || change == ".." || change == "." {
        return Err(BlockPropsError::InvalidChange(change.to_owned()));
    }
    Ok(TaskGraphBlockProps {
        root: root.to_owned(),
        change: change.to_owned(),
    })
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
    use crate::extensions::task_graph_contract::Platform;
    use serde_json::json;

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
}
