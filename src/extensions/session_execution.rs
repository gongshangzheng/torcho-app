use super::session_graph::{
    EdgeDirection, EdgeKind, NodeGraphCommandView, NodeGraphEventAction, NodeGraphExpectation,
    NodeGraphNodeView, NodeGraphRequest, NodeGraphResult, NodeKind, NodeState, ValidatedNodeGraph,
    validate_snapshot,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const EXP_RUNTIME_RELATION: &str = "EXP-runtime";
pub const CONC_ACCEPTANCE_RELATION: &str = "CONC-acceptance";
pub const RUNTIME_QUESTION_RELATION: &str = "runtime-QUESTION";
pub const RUNTIME_KNOWLEDGE_RELATION: &str = "runtime-KNOWLEDGE";
pub const TORCHO_VIEWER_OPEN_COMMAND: &str = "torcho_viewer.open";
pub const TORCHO_VIEWER_RETURN_COMMAND: &str = "torcho_viewer.return";
pub const LEGACY_TASK_GRAPH_COMMANDS: [&str; 3] =
    ["task_graph.open", "task_graph.close", "task_graph.status"];
pub const AUTHORIZATION_MISSING_HINT: &str =
    "Request runtime graph access to this worktree from an authorized coordinator, then retry.";
pub const CONNECTION_LOST_MESSAGE: &str = "Core node.graph connection or subscription was lost";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionExecutionError {
    EmptyField(&'static str),
    DuplicatePageId {
        page_id: String,
    },
    MissingPage {
        page_id: String,
    },
    MissingSessionRoot {
        node_uuid: String,
    },
    MissingViewRoot {
        node_uuid: String,
    },
    ViewRootOutsideSessionRoot {
        node_uuid: String,
        session_root_node_uuid: String,
    },
    MissingSpawnedAncestor {
        node_uuid: String,
        parent_node_uuid: String,
    },
    MissingFocus {
        node_uuid: String,
    },
    FocusOutsideViewRoot {
        focus_node_uuid: String,
        view_root_node_uuid: String,
    },
    WorktreeScopeMismatch {
        node_uuid: String,
        expected: String,
        actual: String,
    },
    BreadcrumbTargetNotAncestor {
        node_uuid: String,
    },
    MissingSelectedNode {
        node_uuid: String,
    },
    InvalidZoom,
    InvalidTransition {
        state: SessionPageState,
        event: &'static str,
    },
    StaleGeneration {
        generation: u64,
        current_generation: u64,
    },
    AlreadyDisposed,
    InvalidNavigationRequest {
        field: &'static str,
    },
    AuthorizationMissing {
        target_worktree: String,
    },
    TargetProjectionRejected {
        reason: String,
    },
    ResearchMissingField {
        field: &'static str,
    },
    ResearchUnknownRelationKind {
        kind: String,
    },
    ResearchUnauthorized {
        scope: String,
    },
    ResearchVersionMismatch {
        expected: String,
        actual: String,
    },
    ResearchScopeMismatch {
        expected: String,
        actual: String,
    },
    ResearchProjectionUnavailable,
    LegacyOverlayForbidden {
        command: String,
    },
    UnsupportedViewerTarget {
        view: String,
    },
    FrozenWikiOverwriteForbidden,
    ViewerTargetMismatch,
    ConnectionLost,
}

impl SessionExecutionError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptyField(_) | Self::InvalidNavigationRequest { .. } => "invalid_request",
            Self::DuplicatePageId { .. } => "duplicate_page_id",
            Self::MissingPage { .. } => "missing_page",
            Self::MissingSessionRoot { .. } => "missing_session_root",
            Self::MissingViewRoot { .. } => "missing_view_root",
            Self::ViewRootOutsideSessionRoot { .. } => "view_root_outside_session_root",
            Self::MissingSpawnedAncestor { .. } => "missing_spawned_ancestor",
            Self::MissingFocus { .. } => "missing_focus",
            Self::FocusOutsideViewRoot { .. } => "focus_outside_view_root",
            Self::WorktreeScopeMismatch { .. } => "worktree_scope_mismatch",
            Self::BreadcrumbTargetNotAncestor { .. } => "breadcrumb_target_not_ancestor",
            Self::MissingSelectedNode { .. } => "missing_selected_node",
            Self::InvalidZoom => "invalid_zoom",
            Self::InvalidTransition { .. } => "invalid_transition",
            Self::StaleGeneration { .. } => "stale_generation",
            Self::AlreadyDisposed => "already_disposed",
            Self::AuthorizationMissing { .. } | Self::ResearchUnauthorized { .. } => {
                "authorization_missing"
            }
            Self::TargetProjectionRejected { .. } => "target_projection_rejected",
            Self::ResearchMissingField { .. } => "research_reference_incomplete",
            Self::ResearchUnknownRelationKind { .. } => "unsupported_relation_kind",
            Self::ResearchVersionMismatch { .. } => "version_mismatch",
            Self::ResearchScopeMismatch { .. } => "scope_mismatch",
            Self::ResearchProjectionUnavailable => "projection_unavailable",
            Self::LegacyOverlayForbidden { .. } => "legacy_overlay_forbidden",
            Self::UnsupportedViewerTarget { .. } => "invalid_request",
            Self::FrozenWikiOverwriteForbidden => "frozen_wiki_overwrite_forbidden",
            Self::ViewerTargetMismatch => "viewer_target_mismatch",
            Self::ConnectionLost => "connection_lost",
        }
    }

    pub const fn hint(&self) -> &'static str {
        match self {
            Self::AuthorizationMissing { .. } | Self::ResearchUnauthorized { .. } => {
                AUTHORIZATION_MISSING_HINT
            }
            Self::ResearchProjectionUnavailable => {
                "Wait for the Core runtime graph or Research projection to become available, then retry."
            }
            Self::ConnectionLost => {
                "Reconnect to the Core session and load a full node.graph snapshot."
            }
            _ => "",
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "ok": false,
            "code": self.code(),
            "message": self.to_string(),
            "hint": self.hint(),
        });
        if let Self::AuthorizationMissing { target_worktree } = self {
            value["targetWorktree"] = serde_json::Value::String(target_worktree.clone());
        }
        value
    }
}

impl fmt::Display for SessionExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyField(field) => write!(f, "{field} must not be empty"),
            Self::DuplicatePageId { page_id } => {
                write!(f, "session page {page_id} is already registered")
            }
            Self::MissingPage { page_id } => write!(f, "session page {page_id} is not registered"),
            Self::MissingSessionRoot { node_uuid } => {
                write!(f, "node.graph response is missing Session root {node_uuid}")
            }
            Self::MissingViewRoot { node_uuid } => {
                write!(f, "node.graph response is missing view root {node_uuid}")
            }
            Self::ViewRootOutsideSessionRoot {
                node_uuid,
                session_root_node_uuid,
            } => write!(
                f,
                "view root {node_uuid} does not descend from Session root {session_root_node_uuid}"
            ),
            Self::MissingSpawnedAncestor {
                node_uuid,
                parent_node_uuid,
            } => write!(
                f,
                "node {node_uuid} references spawned parent {parent_node_uuid}, which is absent from the snapshot"
            ),
            Self::MissingFocus { node_uuid } => {
                write!(f, "node.graph response is missing focus node {node_uuid}")
            }
            Self::FocusOutsideViewRoot {
                focus_node_uuid,
                view_root_node_uuid,
            } => write!(
                f,
                "focus node {focus_node_uuid} does not descend from view root {view_root_node_uuid}"
            ),
            Self::WorktreeScopeMismatch {
                node_uuid,
                expected,
                actual,
            } => write!(
                f,
                "node {node_uuid} reports worktree {actual}, outside authorized scope {expected}"
            ),
            Self::BreadcrumbTargetNotAncestor { node_uuid } => {
                write!(
                    f,
                    "breadcrumb target {node_uuid} is not on the current root path"
                )
            }
            Self::MissingSelectedNode { node_uuid } => {
                write!(
                    f,
                    "selected node {node_uuid} is absent from the current snapshot"
                )
            }
            Self::InvalidZoom => write!(f, "zoom must be a positive finite number"),
            Self::InvalidTransition { state, event } => {
                write!(f, "event {event} is not valid in state {}", state.as_str())
            }
            Self::StaleGeneration {
                generation,
                current_generation,
            } => write!(
                f,
                "response generation {generation} is superseded by {current_generation}"
            ),
            Self::AlreadyDisposed => write!(f, "session page is already disposed"),
            Self::InvalidNavigationRequest { field } => {
                write!(f, "navigation request field {field} must not be empty")
            }
            Self::AuthorizationMissing { target_worktree } => write!(
                f,
                "authorization_missing: runtime graph access to worktree {target_worktree} is not granted"
            ),
            Self::TargetProjectionRejected { reason } => {
                write!(f, "target worktree projection was rejected: {reason}")
            }
            Self::ResearchMissingField { field } => {
                write!(
                    f,
                    "Research cross-graph reference field {field} must not be empty"
                )
            }
            Self::ResearchUnknownRelationKind { kind } => {
                write!(f, "unsupported Research relation kind {kind}")
            }
            Self::ResearchUnauthorized { scope } => write!(
                f,
                "authorization_missing: Research reference scope {scope} is not authorized"
            ),
            Self::ResearchVersionMismatch { expected, actual } => write!(
                f,
                "Research projection version {actual} does not match required version {expected}"
            ),
            Self::ResearchScopeMismatch { expected, actual } => write!(
                f,
                "Research reference scope {actual} does not match active scope {expected}"
            ),
            Self::ResearchProjectionUnavailable => {
                write!(
                    f,
                    "the target Research or runtime projection is unavailable"
                )
            }
            Self::LegacyOverlayForbidden { command } => write!(
                f,
                "legacy task graph overlay command {command} is not a Session execution page entry"
            ),
            Self::UnsupportedViewerTarget { view } => {
                write!(f, "unknown torcho-viewer target view {view}")
            }
            Self::FrozenWikiOverwriteForbidden => {
                write!(
                    f,
                    "the frozen Wiki view must not be overwritten by a runtime graph page"
                )
            }
            Self::ViewerTargetMismatch => {
                write!(f, "the requested torcho-viewer return target is invalid")
            }
            Self::ConnectionLost => write!(f, "{CONNECTION_LOST_MESSAGE}"),
        }
    }
}

impl std::error::Error for SessionExecutionError {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPageIdentity {
    pub page_id: String,
    pub session_id: String,
    pub root_node_uuid: String,
    pub worktree_scope: String,
    #[serde(default)]
    pub focus_node_uuid: Option<String>,
}

impl SessionPageIdentity {
    pub fn validate(&self) -> Result<(), SessionExecutionError> {
        if self.page_id.trim().is_empty() {
            return Err(SessionExecutionError::EmptyField("pageId"));
        }
        if self.session_id.trim().is_empty() {
            return Err(SessionExecutionError::EmptyField("sessionId"));
        }
        if self.root_node_uuid.trim().is_empty() {
            return Err(SessionExecutionError::EmptyField("rootNodeUuid"));
        }
        if self.worktree_scope.trim().is_empty() {
            return Err(SessionExecutionError::EmptyField("worktreeScope"));
        }
        if let Some(focus) = &self.focus_node_uuid
            && focus.trim().is_empty()
        {
            return Err(SessionExecutionError::EmptyField("focusNodeUuid"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeWorktreeScope {
    Explicit(String),
    CoreAuthorizedScope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreadcrumbEntry {
    pub node_uuid: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPageView {
    pub page_id: String,
    pub session_id: String,
    pub session_root_node_uuid: String,
    pub worktree_scope: String,
    pub view_root_node_uuid: String,
    pub focus_node_uuid: Option<String>,
}

impl SessionPageView {
    pub fn open(identity: SessionPageIdentity) -> Result<Self, SessionExecutionError> {
        identity.validate()?;
        Ok(Self {
            page_id: identity.page_id,
            session_id: identity.session_id,
            session_root_node_uuid: identity.root_node_uuid.clone(),
            worktree_scope: identity.worktree_scope,
            view_root_node_uuid: identity.root_node_uuid,
            focus_node_uuid: identity.focus_node_uuid,
        })
    }

    pub fn build_snapshot(
        &self,
        graph: ValidatedNodeGraph,
    ) -> Result<SessionPageSnapshot, SessionExecutionError> {
        let mut node_worktree_scopes = BTreeMap::new();
        for node in &graph.nodes {
            let scope = match &node.worktree_uuid {
                Some(actual) if actual != &self.worktree_scope => {
                    return Err(SessionExecutionError::WorktreeScopeMismatch {
                        node_uuid: node.node_uuid.clone(),
                        expected: self.worktree_scope.clone(),
                        actual: actual.clone(),
                    });
                }
                Some(actual) => NodeWorktreeScope::Explicit(actual.clone()),
                None => NodeWorktreeScope::CoreAuthorizedScope,
            };
            node_worktree_scopes.insert(node.node_uuid.clone(), scope);
        }

        if node_by_uuid(&graph, &self.session_root_node_uuid).is_none() {
            return Err(SessionExecutionError::MissingSessionRoot {
                node_uuid: self.session_root_node_uuid.clone(),
            });
        }
        if node_by_uuid(&graph, &self.view_root_node_uuid).is_none() {
            return Err(SessionExecutionError::MissingViewRoot {
                node_uuid: self.view_root_node_uuid.clone(),
            });
        }
        if let Some(focus) = &self.focus_node_uuid {
            if node_by_uuid(&graph, focus).is_none() {
                return Err(SessionExecutionError::MissingFocus {
                    node_uuid: focus.clone(),
                });
            }
            if !descends_from(&graph, &self.view_root_node_uuid, focus) {
                return Err(SessionExecutionError::FocusOutsideViewRoot {
                    focus_node_uuid: focus.clone(),
                    view_root_node_uuid: self.view_root_node_uuid.clone(),
                });
            }
        }

        let path = path_from_root(
            &graph,
            &self.session_root_node_uuid,
            &self.view_root_node_uuid,
        )?;
        let breadcrumb = path
            .into_iter()
            .map(|node_uuid| {
                let title = node_by_uuid(&graph, &node_uuid)
                    .map(|node| node.title.clone())
                    .unwrap_or_default();
                BreadcrumbEntry { node_uuid, title }
            })
            .collect();

        Ok(SessionPageSnapshot {
            graph,
            view: self.clone(),
            breadcrumb,
            node_worktree_scopes,
        })
    }

    pub fn with_view_root(
        &self,
        graph: &ValidatedNodeGraph,
        target_node_uuid: &str,
    ) -> Result<Self, SessionExecutionError> {
        if node_by_uuid(graph, target_node_uuid).is_none() {
            return Err(SessionExecutionError::MissingViewRoot {
                node_uuid: target_node_uuid.to_owned(),
            });
        }
        path_from_root(graph, &self.session_root_node_uuid, target_node_uuid)?;
        let mut next = self.clone();
        next.view_root_node_uuid = target_node_uuid.to_owned();
        next.focus_node_uuid = if target_node_uuid == self.session_root_node_uuid {
            None
        } else {
            Some(target_node_uuid.to_owned())
        };
        Ok(next)
    }

    pub fn with_breadcrumb_target(
        &self,
        graph: &ValidatedNodeGraph,
        target_node_uuid: &str,
    ) -> Result<Self, SessionExecutionError> {
        let path = path_from_root(
            graph,
            &self.session_root_node_uuid,
            &self.view_root_node_uuid,
        )?;
        if !path
            .iter()
            .any(|node_uuid| node_uuid.as_str() == target_node_uuid)
        {
            return Err(SessionExecutionError::BreadcrumbTargetNotAncestor {
                node_uuid: target_node_uuid.to_owned(),
            });
        }
        self.with_view_root(graph, target_node_uuid)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPageSnapshot {
    pub graph: ValidatedNodeGraph,
    pub view: SessionPageView,
    pub breadcrumb: Vec<BreadcrumbEntry>,
    pub node_worktree_scopes: BTreeMap<String, NodeWorktreeScope>,
}

impl SessionPageSnapshot {
    pub fn node_worktree_scope(&self, node_uuid: &str) -> Option<&NodeWorktreeScope> {
        self.node_worktree_scopes.get(node_uuid)
    }

    pub fn model(&self) -> SessionGraphModel {
        let nodes = self
            .graph
            .nodes
            .iter()
            .map(|node| SessionGraphNode {
                node_uuid: node.node_uuid.clone(),
                handle: node.handle.clone(),
                node_kind: node.node_kind,
                title: node.title.clone(),
                summary: node.summary.clone(),
                state: node.state,
                attempt: node.attempt,
                revision: node.revision,
                worktree_scope: self
                    .node_worktree_scopes
                    .get(&node.node_uuid)
                    .cloned()
                    .unwrap_or(NodeWorktreeScope::CoreAuthorizedScope),
                command_result: node.command_result().cloned(),
            })
            .collect();
        let edges = self
            .graph
            .visible_edges()
            .map(|edge| SessionGraphEdge {
                edge_uuid: edge.edge_uuid.clone(),
                kind: edge.kind,
                from_node_uuid: edge.from_node_uuid.clone(),
                to_node_uuid: edge.to_node_uuid.clone(),
                direction: edge.kind.direction(),
                main_tree: edge.kind.is_main_tree(),
            })
            .collect();
        SessionGraphModel {
            page_id: self.view.page_id.clone(),
            session_id: self.view.session_id.clone(),
            session_root_node_uuid: self.view.session_root_node_uuid.clone(),
            view_root_node_uuid: self.view.view_root_node_uuid.clone(),
            focus_node_uuid: self.view.focus_node_uuid.clone(),
            worktree_scope: self.view.worktree_scope.clone(),
            breadcrumb: self.breadcrumb.clone(),
            nodes,
            edges,
            hidden_cross_edge_count: self.graph.hidden_cross_edge_count,
            core_omitted_edge_count: self.graph.core_omitted_edge_count,
            total_hidden_edge_count: self.graph.hidden_edge_count(),
        }
    }

    pub fn node_graph_result(&self) -> NodeGraphResult {
        NodeGraphResult {
            root_node_uuids: self.graph.root_node_uuids.clone(),
            selected_node_uuid: self.graph.selected_node_uuid.clone(),
            nodes: self.graph.nodes.clone(),
            edges: self.graph.visible_edges().cloned().collect(),
            omitted_edge_count: self
                .graph
                .core_omitted_edge_count
                .saturating_add(self.graph.hidden_cross_edge_count),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGraphModel {
    pub page_id: String,
    pub session_id: String,
    pub session_root_node_uuid: String,
    pub view_root_node_uuid: String,
    pub focus_node_uuid: Option<String>,
    pub worktree_scope: String,
    pub breadcrumb: Vec<BreadcrumbEntry>,
    pub nodes: Vec<SessionGraphNode>,
    pub edges: Vec<SessionGraphEdge>,
    pub hidden_cross_edge_count: usize,
    pub core_omitted_edge_count: usize,
    pub total_hidden_edge_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGraphNode {
    pub node_uuid: String,
    pub handle: String,
    pub node_kind: NodeKind,
    pub title: String,
    pub summary: String,
    pub state: NodeState,
    pub attempt: u32,
    pub revision: u64,
    pub worktree_scope: NodeWorktreeScope,
    pub command_result: Option<NodeGraphCommandView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGraphEdge {
    pub edge_uuid: String,
    pub kind: EdgeKind,
    pub from_node_uuid: String,
    pub to_node_uuid: String,
    pub direction: EdgeDirection,
    pub main_tree: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPageState {
    Loading,
    Ready,
    Refreshing,
    Stale,
    Error,
    Closed,
}

impl SessionPageState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Ready => "ready",
            Self::Refreshing => "refreshing",
            Self::Stale => "stale",
            Self::Error => "error",
            Self::Closed => "closed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPageEvent {
    SnapshotOk {
        generation: u64,
        snapshot: SessionPageSnapshot,
    },
    LoadFailed {
        generation: u64,
        error: SessionExecutionError,
    },
    ClosePage,
    ScopeOrGraphChanged,
    ConnectionLost,
    ReloadOrReconnect,
    RetryRequested,
    Dispose,
}

impl SessionPageEvent {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::SnapshotOk { .. } => "snapshot_ok",
            Self::LoadFailed { .. } => "load_failed",
            Self::ClosePage => "close_page",
            Self::ScopeOrGraphChanged => "scope_or_graph_changed",
            Self::ConnectionLost => "connection_lost",
            Self::ReloadOrReconnect => "reload_or_reconnect",
            Self::RetryRequested => "retry_requested",
            Self::Dispose => "dispose",
        }
    }
}

pub fn session_event_for_node_graph_action(
    state: SessionPageState,
    action: NodeGraphEventAction,
) -> Option<SessionPageEvent> {
    match action {
        NodeGraphEventAction::Ignore => None,
        NodeGraphEventAction::Refresh | NodeGraphEventAction::Reload => match state {
            SessionPageState::Ready | SessionPageState::Refreshing => {
                Some(SessionPageEvent::ScopeOrGraphChanged)
            }
            SessionPageState::Stale => Some(SessionPageEvent::ReloadOrReconnect),
            SessionPageState::Loading | SessionPageState::Error | SessionPageState::Closed => None,
        },
        NodeGraphEventAction::Disconnected { .. } => match state {
            SessionPageState::Ready => Some(SessionPageEvent::ConnectionLost),
            SessionPageState::Loading
            | SessionPageState::Refreshing
            | SessionPageState::Stale
            | SessionPageState::Error
            | SessionPageState::Closed => None,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPageEffect {
    BeginFullLoad { generation: u64 },
    RenderCoreSnapshot { generation: u64 },
    ShowProjectionError { generation: u64 },
    CancelAndDispose,
    StartNewGeneration { generation: u64 },
    MarkStaleAndKeepSnapshot,
    ClearAndReportConnectionError,
    DisposeSubscriptions,
    ReplaceSnapshot { generation: u64 },
    MarkStaleAndReport,
    ClearAndReport,
    SupersedeGeneration { generation: u64 },
    Finish,
}

impl SessionPageEffect {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::BeginFullLoad { .. } => "begin_full_load",
            Self::RenderCoreSnapshot { .. } => "render_core_snapshot",
            Self::ShowProjectionError { .. } => "show_projection_error",
            Self::CancelAndDispose => "cancel_and_dispose",
            Self::StartNewGeneration { .. } => "start_new_generation",
            Self::MarkStaleAndKeepSnapshot => "mark_stale_and_keep_snapshot",
            Self::ClearAndReportConnectionError => "clear_and_report_connection_error",
            Self::DisposeSubscriptions => "dispose_subscriptions",
            Self::ReplaceSnapshot { .. } => "replace_snapshot",
            Self::MarkStaleAndReport => "mark_stale_and_report",
            Self::ClearAndReport => "clear_and_report",
            Self::SupersedeGeneration { .. } => "supersede_generation",
            Self::Finish => "finish",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPageFsm {
    identity: SessionPageIdentity,
    state: SessionPageState,
    generation: u64,
    snapshot: Option<SessionPageSnapshot>,
    error: Option<SessionExecutionError>,
    disposed: bool,
}

impl SessionPageFsm {
    pub fn open(identity: SessionPageIdentity) -> Result<Self, SessionExecutionError> {
        identity.validate()?;
        Ok(Self {
            identity,
            state: SessionPageState::Loading,
            generation: 1,
            snapshot: None,
            error: None,
            disposed: false,
        })
    }

    pub fn identity(&self) -> &SessionPageIdentity {
        &self.identity
    }

    pub fn state(&self) -> SessionPageState {
        self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn snapshot(&self) -> Option<&SessionPageSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn error(&self) -> Option<&SessionExecutionError> {
        self.error.as_ref()
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed
    }

    pub fn is_stale(&self) -> bool {
        self.state == SessionPageState::Stale
    }

    pub fn initial_effect(&self) -> SessionPageEffect {
        SessionPageEffect::BeginFullLoad {
            generation: self.generation,
        }
    }

    pub fn ensure_current_generation(&self, generation: u64) -> Result<(), SessionExecutionError> {
        if generation != self.generation {
            return Err(SessionExecutionError::StaleGeneration {
                generation,
                current_generation: self.generation,
            });
        }
        Ok(())
    }

    pub fn invalidate_snapshot(&mut self) {
        self.snapshot = None;
    }

    pub fn handle(
        &mut self,
        event: SessionPageEvent,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        let event_name = event.name();
        match (self.state, event) {
            (
                SessionPageState::Loading,
                SessionPageEvent::SnapshotOk {
                    generation,
                    snapshot,
                },
            ) => {
                self.ensure_current_generation(generation)?;
                self.state = SessionPageState::Ready;
                self.snapshot = Some(snapshot);
                self.error = None;
                Ok(SessionPageEffect::RenderCoreSnapshot { generation })
            }
            (SessionPageState::Loading, SessionPageEvent::LoadFailed { generation, error }) => {
                self.ensure_current_generation(generation)?;
                self.state = SessionPageState::Error;
                self.error = Some(error);
                Ok(SessionPageEffect::ShowProjectionError { generation })
            }
            (SessionPageState::Loading, SessionPageEvent::ClosePage) => {
                self.state = SessionPageState::Closed;
                Ok(SessionPageEffect::CancelAndDispose)
            }
            (SessionPageState::Ready, SessionPageEvent::ScopeOrGraphChanged) => {
                self.generation = self.generation.saturating_add(1);
                self.state = SessionPageState::Refreshing;
                Ok(SessionPageEffect::StartNewGeneration {
                    generation: self.generation,
                })
            }
            (SessionPageState::Ready, SessionPageEvent::ConnectionLost) => {
                if self.snapshot.is_some() {
                    self.state = SessionPageState::Stale;
                    Ok(SessionPageEffect::MarkStaleAndKeepSnapshot)
                } else {
                    self.state = SessionPageState::Error;
                    self.error = Some(SessionExecutionError::ConnectionLost);
                    Ok(SessionPageEffect::ClearAndReportConnectionError)
                }
            }
            (SessionPageState::Ready, SessionPageEvent::ClosePage) => {
                self.state = SessionPageState::Closed;
                Ok(SessionPageEffect::DisposeSubscriptions)
            }
            (
                SessionPageState::Refreshing,
                SessionPageEvent::SnapshotOk {
                    generation,
                    snapshot,
                },
            ) => {
                self.ensure_current_generation(generation)?;
                self.state = SessionPageState::Ready;
                self.snapshot = Some(snapshot);
                self.error = None;
                Ok(SessionPageEffect::ReplaceSnapshot { generation })
            }
            (SessionPageState::Refreshing, SessionPageEvent::LoadFailed { generation, error }) => {
                self.ensure_current_generation(generation)?;
                self.error = Some(error);
                if self.snapshot.is_some() {
                    self.state = SessionPageState::Stale;
                    Ok(SessionPageEffect::MarkStaleAndReport)
                } else {
                    self.state = SessionPageState::Error;
                    Ok(SessionPageEffect::ClearAndReport)
                }
            }
            (SessionPageState::Refreshing, SessionPageEvent::ScopeOrGraphChanged) => {
                self.generation = self.generation.saturating_add(1);
                Ok(SessionPageEffect::SupersedeGeneration {
                    generation: self.generation,
                })
            }
            (SessionPageState::Refreshing, SessionPageEvent::ClosePage) => {
                self.state = SessionPageState::Closed;
                Ok(SessionPageEffect::CancelAndDispose)
            }
            (SessionPageState::Stale, SessionPageEvent::ReloadOrReconnect) => {
                self.generation = self.generation.saturating_add(1);
                self.state = SessionPageState::Refreshing;
                Ok(SessionPageEffect::StartNewGeneration {
                    generation: self.generation,
                })
            }
            (SessionPageState::Stale, SessionPageEvent::ClosePage) => {
                self.state = SessionPageState::Closed;
                Ok(SessionPageEffect::DisposeSubscriptions)
            }
            (SessionPageState::Error, SessionPageEvent::RetryRequested) => {
                self.generation = self.generation.saturating_add(1);
                self.state = SessionPageState::Refreshing;
                Ok(SessionPageEffect::StartNewGeneration {
                    generation: self.generation,
                })
            }
            (SessionPageState::Error, SessionPageEvent::ClosePage) => {
                self.state = SessionPageState::Closed;
                Ok(SessionPageEffect::DisposeSubscriptions)
            }
            (SessionPageState::Closed, SessionPageEvent::Dispose) => {
                if self.disposed {
                    return Err(SessionExecutionError::AlreadyDisposed);
                }
                self.disposed = true;
                Ok(SessionPageEffect::Finish)
            }
            (state, _) => Err(SessionExecutionError::InvalidTransition {
                state,
                event: event_name,
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionPageViewState {
    pub collapsed_node_uuids: BTreeSet<String>,
    pub zoom: f32,
    pub selected_node_uuid: Option<String>,
}

impl Default for SessionPageViewState {
    fn default() -> Self {
        Self {
            collapsed_node_uuids: BTreeSet::new(),
            zoom: 1.0,
            selected_node_uuid: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionPage {
    pub fsm: SessionPageFsm,
    pub view: SessionPageView,
    pub view_state: SessionPageViewState,
}

impl SessionPage {
    pub fn open(identity: SessionPageIdentity) -> Result<Self, SessionExecutionError> {
        let fsm = SessionPageFsm::open(identity.clone())?;
        let view = SessionPageView::open(identity)?;
        Ok(Self {
            fsm,
            view,
            view_state: SessionPageViewState::default(),
        })
    }

    pub fn handle(
        &mut self,
        event: SessionPageEvent,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        self.fsm.handle(event)
    }

    pub fn apply_graph(
        &mut self,
        generation: u64,
        graph: ValidatedNodeGraph,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        self.fsm.ensure_current_generation(generation)?;
        match self.view.build_snapshot(graph) {
            Ok(snapshot) => self.fsm.handle(SessionPageEvent::SnapshotOk {
                generation,
                snapshot,
            }),
            Err(error) => self
                .fsm
                .handle(SessionPageEvent::LoadFailed { generation, error }),
        }
    }

    pub fn fail_graph(
        &mut self,
        generation: u64,
        error: SessionExecutionError,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        self.fsm
            .handle(SessionPageEvent::LoadFailed { generation, error })
    }

    pub fn handle_node_graph_action(
        &mut self,
        action: NodeGraphEventAction,
    ) -> Option<Result<SessionPageEffect, SessionExecutionError>> {
        let event = session_event_for_node_graph_action(self.fsm.state(), action)?;
        Some(self.fsm.handle(event))
    }

    pub fn switch_view_root(
        &mut self,
        target_node_uuid: &str,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        let snapshot =
            self.fsm
                .snapshot()
                .ok_or_else(|| SessionExecutionError::MissingViewRoot {
                    node_uuid: target_node_uuid.to_owned(),
                })?;
        let next_view = self
            .view
            .with_view_root(&snapshot.graph, target_node_uuid)?;
        let effect = self.fsm.handle(SessionPageEvent::ScopeOrGraphChanged)?;
        self.view = next_view;
        Ok(effect)
    }

    pub fn select_breadcrumb(
        &mut self,
        target_node_uuid: &str,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        let snapshot =
            self.fsm
                .snapshot()
                .ok_or_else(|| SessionExecutionError::MissingViewRoot {
                    node_uuid: target_node_uuid.to_owned(),
                })?;
        let next_view = self
            .view
            .with_breadcrumb_target(&snapshot.graph, target_node_uuid)?;
        let effect = self.fsm.handle(SessionPageEvent::ScopeOrGraphChanged)?;
        self.view = next_view;
        Ok(effect)
    }

    pub fn return_to_session_root(&mut self) -> Result<SessionPageEffect, SessionExecutionError> {
        let root = self.view.session_root_node_uuid.clone();
        self.select_breadcrumb(&root)
    }

    pub fn toggle_collapsed(&mut self, node_uuid: &str) -> Result<(), SessionExecutionError> {
        let snapshot =
            self.fsm
                .snapshot()
                .ok_or_else(|| SessionExecutionError::MissingSelectedNode {
                    node_uuid: node_uuid.to_owned(),
                })?;
        if node_by_uuid(&snapshot.graph, node_uuid).is_none() {
            return Err(SessionExecutionError::MissingSelectedNode {
                node_uuid: node_uuid.to_owned(),
            });
        }
        if !self.view_state.collapsed_node_uuids.remove(node_uuid) {
            self.view_state
                .collapsed_node_uuids
                .insert(node_uuid.to_owned());
        }
        Ok(())
    }

    pub fn set_zoom(&mut self, zoom: f32) -> Result<(), SessionExecutionError> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return Err(SessionExecutionError::InvalidZoom);
        }
        self.view_state.zoom = zoom;
        Ok(())
    }

    pub fn select_node(&mut self, node_uuid: Option<&str>) -> Result<(), SessionExecutionError> {
        let Some(node_uuid) = node_uuid else {
            self.view_state.selected_node_uuid = None;
            return Ok(());
        };
        let snapshot =
            self.fsm
                .snapshot()
                .ok_or_else(|| SessionExecutionError::MissingSelectedNode {
                    node_uuid: node_uuid.to_owned(),
                })?;
        if node_by_uuid(&snapshot.graph, node_uuid).is_none() {
            return Err(SessionExecutionError::MissingSelectedNode {
                node_uuid: node_uuid.to_owned(),
            });
        }
        self.view_state.selected_node_uuid = Some(node_uuid.to_owned());
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct SessionPageRegistry {
    pages: BTreeMap<String, SessionPage>,
    next_page_number: u64,
}

impl SessionPageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allocate_page_id(&mut self) -> String {
        self.next_page_number = self.next_page_number.saturating_add(1);
        format!("session-page-{}", self.next_page_number)
    }

    pub fn open_page(
        &mut self,
        identity: SessionPageIdentity,
    ) -> Result<String, SessionExecutionError> {
        identity.validate()?;
        let page_id = identity.page_id.clone();
        if self.pages.contains_key(&page_id) {
            return Err(SessionExecutionError::DuplicatePageId { page_id });
        }
        let page = SessionPage::open(identity)?;
        self.pages.insert(page_id.clone(), page);
        Ok(page_id)
    }

    pub fn page(&self, page_id: &str) -> Option<&SessionPage> {
        self.pages.get(page_id)
    }

    pub fn page_mut(&mut self, page_id: &str) -> Option<&mut SessionPage> {
        self.pages.get_mut(page_id)
    }

    pub fn close_page(
        &mut self,
        page_id: &str,
    ) -> Result<SessionPageEffect, SessionExecutionError> {
        let page =
            self.pages
                .get_mut(page_id)
                .ok_or_else(|| SessionExecutionError::MissingPage {
                    page_id: page_id.to_owned(),
                })?;
        page.handle(SessionPageEvent::ClosePage)?;
        page.handle(SessionPageEvent::Dispose)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page_ids(&self) -> impl Iterator<Item = &String> + '_ {
        self.pages.keys()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossWorktreeNavigationRequest {
    pub target_worktree: String,
    pub target_node_uuid: String,
    pub relation_kind: EdgeKind,
    pub correlation_id: String,
}

impl CrossWorktreeNavigationRequest {
    pub fn validate(&self) -> Result<(), SessionExecutionError> {
        if self.target_worktree.trim().is_empty() {
            return Err(SessionExecutionError::InvalidNavigationRequest {
                field: "targetWorktree",
            });
        }
        if self.target_node_uuid.trim().is_empty() {
            return Err(SessionExecutionError::InvalidNavigationRequest {
                field: "targetNodeUuid",
            });
        }
        if self.correlation_id.trim().is_empty() {
            return Err(SessionExecutionError::InvalidNavigationRequest {
                field: "correlationId",
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeAccessSet {
    authorized_worktrees: BTreeSet<String>,
}

impl WorktreeAccessSet {
    pub fn from_uuids<I>(uuids: I) -> Self
    where
        I: IntoIterator<Item = String>,
    {
        let mut access = Self::default();
        for uuid in uuids {
            access.insert(uuid);
        }
        access
    }

    pub fn insert(&mut self, worktree_uuid: impl Into<String>) {
        let worktree_uuid = worktree_uuid.into();
        if !worktree_uuid.trim().is_empty() {
            self.authorized_worktrees.insert(worktree_uuid);
        }
    }

    pub fn allows(&self, worktree_uuid: &str) -> bool {
        self.authorized_worktrees.contains(worktree_uuid)
    }

    pub fn is_empty(&self) -> bool {
        self.authorized_worktrees.is_empty()
    }

    pub fn uuids(&self) -> impl Iterator<Item = &String> + '_ {
        self.authorized_worktrees.iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetScopeQuery {
    pub source_page_id: String,
    pub target_session_id: String,
    pub target_worktree: String,
    pub target_node_uuid: String,
    pub relation_kind: EdgeKind,
    pub correlation_id: String,
}

impl TargetScopeQuery {
    pub fn node_graph_request(&self) -> NodeGraphRequest {
        NodeGraphRequest {
            node_id: Some(self.target_node_uuid.clone()),
            session_uuid: Some(self.target_session_id.clone()),
            worktree_uuid: Some(self.target_worktree.clone()),
            ..NodeGraphRequest::default()
        }
    }

    pub fn expectation(&self) -> NodeGraphExpectation {
        NodeGraphExpectation {
            root_node_uuids: Vec::new(),
            focus_node_uuid: Some(self.target_node_uuid.clone()),
            worktree_uuid: Some(self.target_worktree.clone()),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "sourcePageId": self.source_page_id,
            "targetSessionId": self.target_session_id,
            "targetWorktree": self.target_worktree,
            "targetNodeUuid": self.target_node_uuid,
            "relationKind": self.relation_kind,
            "correlationId": self.correlation_id,
        })
    }
}

pub fn authorize_cross_worktree(
    source_page_id: &str,
    target_session_id: &str,
    request: &CrossWorktreeNavigationRequest,
    access: &WorktreeAccessSet,
) -> Result<TargetScopeQuery, SessionExecutionError> {
    if source_page_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest {
            field: "sourcePageId",
        });
    }
    if target_session_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest {
            field: "targetSessionId",
        });
    }
    request.validate()?;
    if !access.allows(&request.target_worktree) {
        return Err(SessionExecutionError::AuthorizationMissing {
            target_worktree: request.target_worktree.clone(),
        });
    }
    Ok(TargetScopeQuery {
        source_page_id: source_page_id.to_owned(),
        target_session_id: target_session_id.to_owned(),
        target_worktree: request.target_worktree.clone(),
        target_node_uuid: request.target_node_uuid.clone(),
        relation_kind: request.relation_kind,
        correlation_id: request.correlation_id.clone(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetPageOpen {
    pub page_id: String,
    pub session_id: String,
    pub worktree_scope: String,
    pub root_node_uuid: String,
    pub focus_node_uuid: String,
    pub source_page_id: String,
    pub correlation_id: String,
    pub snapshot: SessionPageSnapshot,
}

pub fn open_target_scope_page(
    registry: &mut SessionPageRegistry,
    query: &TargetScopeQuery,
    raw: NodeGraphResult,
) -> Result<TargetPageOpen, SessionExecutionError> {
    let graph = validate_snapshot(raw, &query.expectation()).map_err(|error| {
        SessionExecutionError::TargetProjectionRejected {
            reason: error.to_string(),
        }
    })?;
    let root_node_uuid = root_for_node(&graph, &query.target_node_uuid)?;
    let page_id = registry.allocate_page_id();
    let identity = SessionPageIdentity {
        page_id: page_id.clone(),
        session_id: query.target_session_id.clone(),
        root_node_uuid: root_node_uuid.clone(),
        worktree_scope: query.target_worktree.clone(),
        focus_node_uuid: Some(query.target_node_uuid.clone()),
    };
    let mut page = SessionPage::open(identity)?;
    let snapshot = page.view.build_snapshot(graph)?;
    page.fsm.handle(SessionPageEvent::SnapshotOk {
        generation: 1,
        snapshot: snapshot.clone(),
    })?;
    registry.pages.insert(page_id.clone(), page);
    Ok(TargetPageOpen {
        page_id,
        session_id: query.target_session_id.clone(),
        worktree_scope: query.target_worktree.clone(),
        root_node_uuid,
        focus_node_uuid: query.target_node_uuid.clone(),
        source_page_id: query.source_page_id.clone(),
        correlation_id: query.correlation_id.clone(),
        snapshot,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ResearchRelationKind {
    #[serde(rename = "EXP-runtime")]
    ExpRuntime,
    #[serde(rename = "CONC-acceptance")]
    ConcAcceptance,
    #[serde(rename = "runtime-QUESTION")]
    RuntimeQuestion,
    #[serde(rename = "runtime-KNOWLEDGE")]
    RuntimeKnowledge,
}

impl ResearchRelationKind {
    pub const ALL: [Self; 4] = [
        Self::ExpRuntime,
        Self::ConcAcceptance,
        Self::RuntimeQuestion,
        Self::RuntimeKnowledge,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExpRuntime => EXP_RUNTIME_RELATION,
            Self::ConcAcceptance => CONC_ACCEPTANCE_RELATION,
            Self::RuntimeQuestion => RUNTIME_QUESTION_RELATION,
            Self::RuntimeKnowledge => RUNTIME_KNOWLEDGE_RELATION,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, SessionExecutionError> {
        match raw {
            EXP_RUNTIME_RELATION => Ok(Self::ExpRuntime),
            CONC_ACCEPTANCE_RELATION => Ok(Self::ConcAcceptance),
            RUNTIME_QUESTION_RELATION => Ok(Self::RuntimeQuestion),
            RUNTIME_KNOWLEDGE_RELATION => Ok(Self::RuntimeKnowledge),
            other => Err(SessionExecutionError::ResearchUnknownRelationKind {
                kind: other.to_owned(),
            }),
        }
    }

    pub const fn source_graph(self) -> ResearchGraphKind {
        match self {
            Self::ExpRuntime | Self::ConcAcceptance => ResearchGraphKind::Knowledge,
            Self::RuntimeQuestion => ResearchGraphKind::Execution,
            Self::RuntimeKnowledge => ResearchGraphKind::Execution,
        }
    }

    pub const fn target_graph(self) -> ResearchGraphKind {
        match self {
            Self::ExpRuntime | Self::ConcAcceptance => ResearchGraphKind::Execution,
            Self::RuntimeQuestion => ResearchGraphKind::Question,
            Self::RuntimeKnowledge => ResearchGraphKind::Knowledge,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchGraphKind {
    Question,
    Knowledge,
    Execution,
}

impl ResearchGraphKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Knowledge => "knowledge",
            Self::Execution => "execution",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchReference {
    pub source_uuid: String,
    pub target_uuid: String,
    pub relation_kind: ResearchRelationKind,
    pub scope: String,
    pub version: String,
    pub authorization_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResearchProjectionContext {
    pub scope: String,
    pub version: String,
    pub authorized_scopes: BTreeSet<String>,
    pub authorized_refs: BTreeSet<String>,
    pub runtime_projection_available: bool,
    pub research_projection_available: bool,
}

impl ResearchProjectionContext {
    pub fn new(scope: &str, version: &str) -> Self {
        Self {
            scope: scope.to_owned(),
            version: version.to_owned(),
            authorized_scopes: BTreeSet::new(),
            authorized_refs: BTreeSet::new(),
            runtime_projection_available: true,
            research_projection_available: true,
        }
    }

    pub fn authorize_scope(mut self, scope: &str) -> Self {
        self.authorized_scopes.insert(scope.to_owned());
        self
    }

    pub fn authorize_ref(mut self, authorization_ref: &str) -> Self {
        self.authorized_refs.insert(authorization_ref.to_owned());
        self
    }

    pub fn with_runtime_projection(mut self, available: bool) -> Self {
        self.runtime_projection_available = available;
        self
    }

    pub fn with_research_projection(mut self, available: bool) -> Self {
        self.research_projection_available = available;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResearchJumpPlan {
    pub source_uuid: String,
    pub target_uuid: String,
    pub relation_kind: ResearchRelationKind,
    pub source_graph: ResearchGraphKind,
    pub target_graph: ResearchGraphKind,
    pub scope: String,
    pub version: String,
    pub authorization_ref: String,
}

impl ResearchJumpPlan {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "readOnly": true,
            "sourceUuid": self.source_uuid,
            "targetUuid": self.target_uuid,
            "relationKind": self.relation_kind.as_str(),
            "sourceGraph": self.source_graph.as_str(),
            "targetGraph": self.target_graph.as_str(),
            "scope": self.scope,
            "version": self.version,
            "authorizationRef": self.authorization_ref,
        })
    }
}

impl ResearchReference {
    pub fn validate(
        &self,
        context: &ResearchProjectionContext,
    ) -> Result<ResearchJumpPlan, SessionExecutionError> {
        for (value, field) in [
            (&self.source_uuid, "sourceUuid"),
            (&self.target_uuid, "targetUuid"),
            (&self.scope, "scope"),
            (&self.version, "version"),
            (&self.authorization_ref, "authorizationRef"),
        ] {
            if value.trim().is_empty() {
                return Err(SessionExecutionError::ResearchMissingField { field });
            }
        }
        if self.scope != context.scope {
            return Err(SessionExecutionError::ResearchScopeMismatch {
                expected: context.scope.clone(),
                actual: self.scope.clone(),
            });
        }
        if !context.authorized_scopes.contains(&self.scope) {
            return Err(SessionExecutionError::ResearchUnauthorized {
                scope: self.scope.clone(),
            });
        }
        if self.version != context.version {
            return Err(SessionExecutionError::ResearchVersionMismatch {
                expected: context.version.clone(),
                actual: self.version.clone(),
            });
        }
        if !context.authorized_refs.contains(&self.authorization_ref) {
            return Err(SessionExecutionError::ResearchUnauthorized {
                scope: self.scope.clone(),
            });
        }
        let target_graph = self.relation_kind.target_graph();
        let available = match target_graph {
            ResearchGraphKind::Execution => context.runtime_projection_available,
            ResearchGraphKind::Question | ResearchGraphKind::Knowledge => {
                context.research_projection_available
            }
        };
        if !available {
            return Err(SessionExecutionError::ResearchProjectionUnavailable);
        }
        Ok(ResearchJumpPlan {
            source_uuid: self.source_uuid.clone(),
            target_uuid: self.target_uuid.clone(),
            relation_kind: self.relation_kind,
            source_graph: self.relation_kind.source_graph(),
            target_graph,
            scope: self.scope.clone(),
            version: self.version.clone(),
            authorization_ref: self.authorization_ref.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewDomain {
    TaskGraph,
    FrozenWiki,
    SessionExecution,
    ResearchQuestion,
    ResearchKnowledge,
    ResearchExecution,
}

impl ViewDomain {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TaskGraph => "task_graph",
            Self::FrozenWiki => "frozen_wiki",
            Self::SessionExecution => "session_execution",
            Self::ResearchQuestion => "research_question",
            Self::ResearchKnowledge => "research_knowledge",
            Self::ResearchExecution => "research_execution",
        }
    }

    pub const fn is_frozen_wiki(self) -> bool {
        matches!(self, Self::FrozenWiki)
    }

    pub const fn is_research(self) -> bool {
        matches!(
            self,
            Self::ResearchQuestion | Self::ResearchKnowledge | Self::ResearchExecution
        )
    }

    pub const fn consumes_runtime_node_graph(self) -> bool {
        matches!(self, Self::SessionExecution | Self::ResearchExecution)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TorchoViewerTarget {
    Change {
        change_id: String,
    },
    FrozenWiki {
        change_id: String,
    },
    SessionExecution {
        page_id: String,
    },
    SessionExecutionFocus {
        session_id: String,
        root_node_uuid: String,
        worktree_scope: String,
        focus_node_uuid: String,
    },
    ResearchQuestion {
        scope: String,
        version: String,
        focus_uuid: Option<String>,
    },
    ResearchKnowledge {
        scope: String,
        version: String,
        focus_uuid: Option<String>,
    },
    ResearchExecution {
        page_id: String,
    },
}

impl TorchoViewerTarget {
    pub fn from_json(value: &serde_json::Value) -> Result<Self, SessionExecutionError> {
        let Some(view) = value.get("view").and_then(serde_json::Value::as_str) else {
            return Err(SessionExecutionError::InvalidNavigationRequest { field: "view" });
        };
        let required = |field: &'static str| {
            value
                .get(field)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or(SessionExecutionError::InvalidNavigationRequest { field })
        };
        let optional = |field: &'static str| match value.get(field) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(value)) if !value.trim().is_empty() => {
                Ok(Some(value.trim().to_owned()))
            }
            Some(_) => Err(SessionExecutionError::InvalidNavigationRequest { field }),
        };
        match view {
            "change" => Ok(Self::Change {
                change_id: required("changeId")?,
            }),
            "frozen_wiki" => Ok(Self::FrozenWiki {
                change_id: required("changeId")?,
            }),
            "session_execution" => {
                if value
                    .get("pageId")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|page_id| !page_id.trim().is_empty())
                {
                    return Ok(Self::SessionExecution {
                        page_id: required("pageId")?,
                    });
                }
                Ok(Self::SessionExecutionFocus {
                    session_id: required("sessionId")?,
                    root_node_uuid: required("rootNodeUuid")?,
                    worktree_scope: required("worktreeScope")?,
                    focus_node_uuid: required("focusNodeUuid")?,
                })
            }
            "research_question" => Ok(Self::ResearchQuestion {
                scope: required("scope")?,
                version: required("version")?,
                focus_uuid: optional("focusUuid")?,
            }),
            "research_knowledge" => Ok(Self::ResearchKnowledge {
                scope: required("scope")?,
                version: required("version")?,
                focus_uuid: optional("focusUuid")?,
            }),
            "research_execution" => Ok(Self::ResearchExecution {
                page_id: required("pageId")?,
            }),
            other => Err(SessionExecutionError::UnsupportedViewerTarget {
                view: other.to_owned(),
            }),
        }
    }

    pub fn domain(&self) -> ViewDomain {
        match self {
            Self::Change { .. } => ViewDomain::TaskGraph,
            Self::FrozenWiki { .. } => ViewDomain::FrozenWiki,
            Self::SessionExecution { .. } | Self::SessionExecutionFocus { .. } => {
                ViewDomain::SessionExecution
            }
            Self::ResearchQuestion { .. } => ViewDomain::ResearchQuestion,
            Self::ResearchKnowledge { .. } => ViewDomain::ResearchKnowledge,
            Self::ResearchExecution { .. } => ViewDomain::ResearchExecution,
        }
    }

    pub fn validate(&self) -> Result<(), SessionExecutionError> {
        let non_empty = |value: &str, field: &'static str| -> Result<(), SessionExecutionError> {
            if value.trim().is_empty() {
                Err(SessionExecutionError::InvalidNavigationRequest { field })
            } else {
                Ok(())
            }
        };
        match self {
            Self::Change { change_id } | Self::FrozenWiki { change_id } => {
                non_empty(change_id, "changeId")
            }
            Self::SessionExecution { page_id } | Self::ResearchExecution { page_id } => {
                non_empty(page_id, "pageId")
            }
            Self::SessionExecutionFocus {
                session_id,
                root_node_uuid,
                worktree_scope,
                focus_node_uuid,
            } => {
                non_empty(session_id, "sessionId")?;
                non_empty(root_node_uuid, "rootNodeUuid")?;
                non_empty(worktree_scope, "worktreeScope")?;
                non_empty(focus_node_uuid, "focusNodeUuid")?;
                Ok(())
            }
            Self::ResearchQuestion {
                scope,
                version,
                focus_uuid,
            }
            | Self::ResearchKnowledge {
                scope,
                version,
                focus_uuid,
            } => {
                non_empty(scope, "scope")?;
                non_empty(version, "version")?;
                if let Some(focus_uuid) = focus_uuid {
                    non_empty(focus_uuid, "focusUuid")?;
                }
                Ok(())
            }
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Change { change_id } => serde_json::json!({
                "view": "change",
                "changeId": change_id,
            }),
            Self::FrozenWiki { change_id } => serde_json::json!({
                "view": "frozen_wiki",
                "changeId": change_id,
            }),
            Self::SessionExecution { page_id } => serde_json::json!({
                "view": "session_execution",
                "pageId": page_id,
            }),
            Self::SessionExecutionFocus {
                session_id,
                root_node_uuid,
                worktree_scope,
                focus_node_uuid,
            } => serde_json::json!({
                "view": "session_execution",
                "sessionId": session_id,
                "rootNodeUuid": root_node_uuid,
                "worktreeScope": worktree_scope,
                "focusNodeUuid": focus_node_uuid,
            }),
            Self::ResearchQuestion {
                scope,
                version,
                focus_uuid,
            } => serde_json::json!({
                "view": "research_question",
                "scope": scope,
                "version": version,
                "focusUuid": focus_uuid,
            }),
            Self::ResearchKnowledge {
                scope,
                version,
                focus_uuid,
            } => serde_json::json!({
                "view": "research_knowledge",
                "scope": scope,
                "version": version,
                "focusUuid": focus_uuid,
            }),
            Self::ResearchExecution { page_id } => serde_json::json!({
                "view": "research_execution",
                "pageId": page_id,
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorchoViewerNavigation {
    pub command: &'static str,
    pub target: TorchoViewerTarget,
    pub correlation_id: String,
}

impl TorchoViewerNavigation {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "command": self.command,
            "args": {
                "target": self.target.to_json(),
                "correlationId": self.correlation_id,
            },
        })
    }
}

pub fn open_session_page_from_viewer(
    page_id: &str,
    correlation_id: &str,
) -> Result<TorchoViewerNavigation, SessionExecutionError> {
    if page_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest { field: "pageId" });
    }
    if correlation_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest {
            field: "correlationId",
        });
    }
    Ok(TorchoViewerNavigation {
        command: TORCHO_VIEWER_OPEN_COMMAND,
        target: TorchoViewerTarget::SessionExecution {
            page_id: page_id.to_owned(),
        },
        correlation_id: correlation_id.to_owned(),
    })
}

pub fn return_to_viewer(
    from_page_id: &str,
    target: TorchoViewerTarget,
    correlation_id: &str,
) -> Result<TorchoViewerNavigation, SessionExecutionError> {
    if from_page_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest { field: "pageId" });
    }
    if correlation_id.trim().is_empty() {
        return Err(SessionExecutionError::InvalidNavigationRequest {
            field: "correlationId",
        });
    }
    target.validate()?;
    if target.domain() == ViewDomain::SessionExecution {
        return Err(SessionExecutionError::ViewerTargetMismatch);
    }
    Ok(TorchoViewerNavigation {
        command: TORCHO_VIEWER_RETURN_COMMAND,
        target,
        correlation_id: correlation_id.to_owned(),
    })
}

pub fn reject_legacy_overlay_command(command: &str) -> Result<(), SessionExecutionError> {
    if LEGACY_TASK_GRAPH_COMMANDS.contains(&command) {
        return Err(SessionExecutionError::LegacyOverlayForbidden {
            command: command.to_owned(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerSlot {
    domain: ViewDomain,
}

impl ViewerSlot {
    pub fn new(domain: ViewDomain) -> Self {
        Self { domain }
    }

    pub fn domain(&self) -> ViewDomain {
        self.domain
    }

    pub fn open(
        &mut self,
        target: &TorchoViewerTarget,
    ) -> Result<ViewDomain, SessionExecutionError> {
        target.validate()?;
        if self.domain == ViewDomain::FrozenWiki
            && matches!(
                target.domain(),
                ViewDomain::SessionExecution | ViewDomain::ResearchExecution
            )
        {
            return Err(SessionExecutionError::FrozenWikiOverwriteForbidden);
        }
        self.domain = target.domain();
        Ok(self.domain)
    }
}

fn node_by_uuid<'a>(
    graph: &'a ValidatedNodeGraph,
    node_uuid: &str,
) -> Option<&'a NodeGraphNodeView> {
    graph.nodes.iter().find(|node| node.node_uuid == node_uuid)
}

fn spawned_parent<'a>(graph: &'a ValidatedNodeGraph, node_uuid: &str) -> Option<&'a str> {
    graph
        .spawned_edges
        .iter()
        .find(|edge| edge.to_node_uuid == node_uuid)
        .map(|edge| edge.from_node_uuid.as_str())
}

fn path_from_root(
    graph: &ValidatedNodeGraph,
    session_root_node_uuid: &str,
    target_node_uuid: &str,
) -> Result<Vec<String>, SessionExecutionError> {
    let mut chain = Vec::new();
    let mut cursor = target_node_uuid.to_owned();
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(cursor.clone()) {
            return Err(SessionExecutionError::ViewRootOutsideSessionRoot {
                node_uuid: target_node_uuid.to_owned(),
                session_root_node_uuid: session_root_node_uuid.to_owned(),
            });
        }
        chain.push(cursor.clone());
        if cursor.as_str() == session_root_node_uuid {
            break;
        }
        let Some(parent_node_uuid) = spawned_parent(graph, &cursor) else {
            return Err(SessionExecutionError::ViewRootOutsideSessionRoot {
                node_uuid: target_node_uuid.to_owned(),
                session_root_node_uuid: session_root_node_uuid.to_owned(),
            });
        };
        if node_by_uuid(graph, parent_node_uuid).is_none() {
            return Err(SessionExecutionError::MissingSpawnedAncestor {
                node_uuid: cursor,
                parent_node_uuid: parent_node_uuid.to_owned(),
            });
        }
        cursor = parent_node_uuid.to_owned();
    }
    chain.reverse();
    Ok(chain)
}

fn descends_from(graph: &ValidatedNodeGraph, ancestor_node_uuid: &str, node_uuid: &str) -> bool {
    let mut cursor = node_uuid.to_owned();
    let mut visited = BTreeSet::new();
    loop {
        if cursor.as_str() == ancestor_node_uuid {
            return true;
        }
        if !visited.insert(cursor.clone()) {
            return false;
        }
        match spawned_parent(graph, &cursor) {
            Some(parent_node_uuid) => cursor = parent_node_uuid.to_owned(),
            None => return false,
        }
    }
}

fn root_for_node(
    graph: &ValidatedNodeGraph,
    node_uuid: &str,
) -> Result<String, SessionExecutionError> {
    if node_by_uuid(graph, node_uuid).is_none() {
        return Err(SessionExecutionError::MissingFocus {
            node_uuid: node_uuid.to_owned(),
        });
    }
    let mut cursor = node_uuid.to_owned();
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(cursor.clone()) {
            return Err(SessionExecutionError::ViewRootOutsideSessionRoot {
                node_uuid: node_uuid.to_owned(),
                session_root_node_uuid: String::new(),
            });
        }
        match spawned_parent(graph, &cursor) {
            Some(parent_node_uuid) => {
                if node_by_uuid(graph, parent_node_uuid).is_none() {
                    return Err(SessionExecutionError::MissingSpawnedAncestor {
                        node_uuid: cursor,
                        parent_node_uuid: parent_node_uuid.to_owned(),
                    });
                }
                cursor = parent_node_uuid.to_owned();
            }
            None => return Ok(cursor),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::session_graph::{NodeGraphError, RuntimeEdge};
    use serde_json::json;

    fn command_result() -> NodeGraphCommandView {
        NodeGraphCommandView {
            ended: true,
            termination_reason: Some("failed".to_owned()),
            exit_code: Some(7),
            duration_ms: Some(12),
            output_summary: Some("failed command".to_owned()),
            failure_reason: None,
            stdout_summary: None,
            stderr_summary: None,
            stdout_truncated: None,
            stderr_truncated: None,
            env_keys: Vec::new(),
        }
    }

    fn node_view(
        node_uuid: &str,
        handle: &str,
        node_kind: NodeKind,
        title: &str,
        state: NodeState,
        parent: Option<&str>,
        worktree_uuid: Option<&str>,
        command: Option<NodeGraphCommandView>,
    ) -> NodeGraphNodeView {
        NodeGraphNodeView {
            node_uuid: node_uuid.to_owned(),
            handle: handle.to_owned(),
            node_kind,
            title: title.to_owned(),
            summary: format!("{title} summary"),
            state,
            attempt: 1,
            revision: 1,
            worktree_uuid: worktree_uuid.map(str::to_owned),
            parent_node_uuids: parent.map(|uuid| vec![uuid.to_owned()]).unwrap_or_default(),
            agent_uuid: None,
            agent_parent_uuid: None,
            command,
        }
    }

    fn edge(edge_uuid: &str, kind: EdgeKind, from: &str, to: &str) -> RuntimeEdge {
        RuntimeEdge {
            edge_uuid: edge_uuid.to_owned(),
            kind,
            from_node_uuid: from.to_owned(),
            to_node_uuid: to.to_owned(),
            created_ms: 1,
            origin: "core".to_owned(),
        }
    }

    fn validate(
        roots: &[&str],
        selected: Option<&str>,
        nodes: Vec<NodeGraphNodeView>,
        edges: Vec<RuntimeEdge>,
        omitted_edge_count: usize,
        expectation: NodeGraphExpectation,
    ) -> ValidatedNodeGraph {
        validate_snapshot(
            NodeGraphResult {
                root_node_uuids: roots.iter().map(|root| (*root).to_owned()).collect(),
                selected_node_uuid: selected.map(str::to_owned),
                nodes,
                edges,
                omitted_edge_count,
            },
            &expectation,
        )
        .unwrap()
    }

    fn identity(page_id: &str, root: &str, worktree: &str) -> SessionPageIdentity {
        SessionPageIdentity {
            page_id: page_id.to_owned(),
            session_id: "session-1".to_owned(),
            root_node_uuid: root.to_owned(),
            worktree_scope: worktree.to_owned(),
            focus_node_uuid: None,
        }
    }

    fn sample_graph() -> ValidatedNodeGraph {
        validate(
            &["r"],
            None,
            vec![
                node_view(
                    "r",
                    "root",
                    NodeKind::Prompt,
                    "Session root",
                    NodeState::Ready,
                    None,
                    Some("wt-a"),
                    None,
                ),
                node_view(
                    "c0",
                    "failed-command",
                    NodeKind::Command,
                    "Original command",
                    NodeState::Failed,
                    Some("r"),
                    Some("wt-a"),
                    Some(command_result()),
                ),
                node_view(
                    "c1",
                    "retry-command",
                    NodeKind::Command,
                    "Retry command",
                    NodeState::Active,
                    Some("r"),
                    Some("wt-a"),
                    None,
                ),
                node_view(
                    "c2",
                    "task-node",
                    NodeKind::Task,
                    "Task node",
                    NodeState::Waiting,
                    Some("r"),
                    None,
                    None,
                ),
            ],
            vec![
                edge("e-spawn-c0", EdgeKind::Spawned, "r", "c0"),
                edge("e-spawn-c1", EdgeKind::Spawned, "r", "c1"),
                edge("e-spawn-c2", EdgeKind::Spawned, "r", "c2"),
                edge("e-retry", EdgeKind::RetryOf, "c1", "c0"),
                edge("e-handoff", EdgeKind::HandedOffTo, "c0", "c1"),
                edge("e-depends", EdgeKind::DependsOn, "c2", "c0"),
                edge("e-hidden", EdgeKind::Verifies, "c2", "ghost"),
            ],
            2,
            NodeGraphExpectation {
                root_node_uuids: vec!["r".to_owned()],
                focus_node_uuid: None,
                worktree_uuid: Some("wt-a".to_owned()),
            },
        )
    }

    #[test]
    fn opens_page_at_session_root_and_maps_core_fields_and_edge_directions() {
        let mut page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        assert_eq!(page.fsm.state(), SessionPageState::Loading);
        assert_eq!(page.fsm.generation(), 1);
        assert_eq!(
            page.fsm.initial_effect(),
            SessionPageEffect::BeginFullLoad { generation: 1 }
        );

        let effect = page.apply_graph(1, sample_graph()).unwrap();
        assert_eq!(
            effect,
            SessionPageEffect::RenderCoreSnapshot { generation: 1 }
        );
        assert_eq!(page.fsm.state(), SessionPageState::Ready);

        let snapshot = page.fsm.snapshot().unwrap();
        let model = snapshot.model();
        assert_eq!(model.session_root_node_uuid, "r");
        assert_eq!(model.view_root_node_uuid, "r");
        assert_eq!(model.worktree_scope, "wt-a");
        assert_eq!(
            model.breadcrumb,
            vec![BreadcrumbEntry {
                node_uuid: "r".to_owned(),
                title: "Session root".to_owned(),
            }]
        );
        assert_eq!(model.hidden_cross_edge_count, 1);
        assert_eq!(model.core_omitted_edge_count, 2);
        assert_eq!(model.total_hidden_edge_count, 3);
        assert!(model.nodes.iter().all(|node| node.node_uuid != "ghost"));

        let command = model
            .nodes
            .iter()
            .find(|node| node.node_uuid == "c0")
            .unwrap();
        assert_eq!(
            command.worktree_scope,
            NodeWorktreeScope::Explicit("wt-a".to_owned())
        );
        let result = command.command_result.as_ref().unwrap();
        assert_eq!(result.termination_reason.as_deref(), Some("failed"));
        assert_eq!(result.exit_code, Some(7));

        let task = model
            .nodes
            .iter()
            .find(|node| node.node_uuid == "c2")
            .unwrap();
        assert_eq!(task.command_result, None);
        assert_eq!(task.worktree_scope, NodeWorktreeScope::CoreAuthorizedScope);

        let retry = model
            .edges
            .iter()
            .find(|edge| edge.kind == EdgeKind::RetryOf)
            .unwrap();
        assert_eq!(retry.from_node_uuid, "c1");
        assert_eq!(retry.to_node_uuid, "c0");
        assert_eq!(retry.direction, EdgeDirection::RetryToOriginal);
        assert!(!retry.main_tree);

        let handoff = model
            .edges
            .iter()
            .find(|edge| edge.kind == EdgeKind::HandedOffTo)
            .unwrap();
        assert_eq!(handoff.from_node_uuid, "c0");
        assert_eq!(handoff.to_node_uuid, "c1");
        assert_eq!(handoff.direction, EdgeDirection::SourceToSuccessor);

        let depends = model
            .edges
            .iter()
            .find(|edge| edge.kind == EdgeKind::DependsOn)
            .unwrap();
        assert_eq!(depends.from_node_uuid, "c2");
        assert_eq!(depends.to_node_uuid, "c0");
        assert_eq!(depends.direction, EdgeDirection::DependentToPrerequisite);

        let spawned = model
            .edges
            .iter()
            .find(|edge| edge.kind == EdgeKind::Spawned)
            .unwrap();
        assert_eq!(spawned.direction, EdgeDirection::CreatorToCreated);
        assert!(spawned.main_tree);
    }

    #[test]
    fn rejects_result_views_on_non_command_nodes_and_never_infers_worktree_scope() {
        let raw = NodeGraphResult {
            root_node_uuids: vec!["r".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node_view(
                "r",
                "agent",
                NodeKind::Task,
                "Agent task",
                NodeState::Active,
                None,
                None,
                Some(command_result()),
            )],
            edges: Vec::new(),
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate_snapshot(raw, &NodeGraphExpectation::default()),
            Err(NodeGraphError::UnexpectedResultView {
                node_uuid: "r".to_owned(),
                node_kind: NodeKind::Task,
            })
        );

        let graph = validate(
            &["r"],
            None,
            vec![node_view(
                "r",
                "agent",
                NodeKind::Task,
                "Agent task",
                NodeState::Active,
                None,
                None,
                None,
            )],
            Vec::new(),
            0,
            NodeGraphExpectation {
                root_node_uuids: vec!["r".to_owned()],
                focus_node_uuid: None,
                worktree_uuid: Some("wt-a".to_owned()),
            },
        );
        let page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        let snapshot = page.view.build_snapshot(graph).unwrap();
        let node = &snapshot.model().nodes[0];
        assert_eq!(node.command_result, None);
        assert_eq!(node.worktree_scope, NodeWorktreeScope::CoreAuthorizedScope);
    }

    #[test]
    fn worktree_scope_mismatch_rejects_snapshot_without_guessing() {
        let graph = validate(
            &["r"],
            None,
            vec![node_view(
                "r",
                "root",
                NodeKind::Prompt,
                "Root",
                NodeState::Ready,
                None,
                Some("wt-b"),
                None,
            )],
            Vec::new(),
            0,
            NodeGraphExpectation::default(),
        );
        let page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        assert_eq!(
            page.view.build_snapshot(graph),
            Err(SessionExecutionError::WorktreeScopeMismatch {
                node_uuid: "r".to_owned(),
                expected: "wt-a".to_owned(),
                actual: "wt-b".to_owned(),
            })
        );
    }

    #[test]
    fn breadcrumb_switch_preserves_session_root_and_fails_closed_when_target_missing() {
        let graph = validate(
            &["r"],
            None,
            vec![
                node_view(
                    "r",
                    "root",
                    NodeKind::Prompt,
                    "Root",
                    NodeState::Ready,
                    None,
                    Some("wt-a"),
                    None,
                ),
                node_view(
                    "c1",
                    "child",
                    NodeKind::Task,
                    "Child",
                    NodeState::Active,
                    Some("r"),
                    Some("wt-a"),
                    None,
                ),
                node_view(
                    "c2",
                    "grandchild",
                    NodeKind::Task,
                    "Grandchild",
                    NodeState::Waiting,
                    Some("c1"),
                    Some("wt-a"),
                    None,
                ),
            ],
            vec![
                edge("e-1", EdgeKind::Spawned, "r", "c1"),
                edge("e-2", EdgeKind::Spawned, "c1", "c2"),
            ],
            0,
            NodeGraphExpectation {
                root_node_uuids: vec!["r".to_owned()],
                focus_node_uuid: None,
                worktree_uuid: Some("wt-a".to_owned()),
            },
        );
        let mut page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        page.apply_graph(1, graph.clone()).unwrap();

        assert_eq!(
            page.switch_view_root("c2").unwrap(),
            SessionPageEffect::StartNewGeneration { generation: 2 }
        );
        assert_eq!(page.fsm.state(), SessionPageState::Refreshing);
        assert_eq!(page.view.view_root_node_uuid, "c2");
        assert_eq!(page.view.session_root_node_uuid, "r");
        assert_eq!(page.view.focus_node_uuid.as_deref(), Some("c2"));

        page.apply_graph(2, graph.clone()).unwrap();
        let snapshot = page.fsm.snapshot().unwrap();
        assert_eq!(
            snapshot
                .breadcrumb
                .iter()
                .map(|entry| entry.node_uuid.as_str())
                .collect::<Vec<_>>(),
            vec!["r", "c1", "c2"]
        );

        assert_eq!(
            page.select_breadcrumb("c1").unwrap(),
            SessionPageEffect::StartNewGeneration { generation: 3 }
        );
        page.apply_graph(3, graph.clone()).unwrap();
        assert_eq!(page.view.view_root_node_uuid, "c1");
        assert_eq!(page.fsm.snapshot().unwrap().breadcrumb.len(), 2);

        assert_eq!(
            page.return_to_session_root().unwrap(),
            SessionPageEffect::StartNewGeneration { generation: 4 }
        );
        page.apply_graph(4, graph.clone()).unwrap();
        assert_eq!(page.view.view_root_node_uuid, "r");
        assert_eq!(page.view.focus_node_uuid, None);

        let before = page.clone();
        assert_eq!(
            page.switch_view_root("missing"),
            Err(SessionExecutionError::MissingViewRoot {
                node_uuid: "missing".to_owned(),
            })
        );
        assert_eq!(page, before);

        page.switch_view_root("c2").unwrap();
        page.apply_graph(5, graph.clone()).unwrap();
        let graph_without_c2 = validate(
            &["r"],
            None,
            vec![
                node_view(
                    "r",
                    "root",
                    NodeKind::Prompt,
                    "Root",
                    NodeState::Ready,
                    None,
                    Some("wt-a"),
                    None,
                ),
                node_view(
                    "c1",
                    "child",
                    NodeKind::Task,
                    "Child",
                    NodeState::Active,
                    Some("r"),
                    Some("wt-a"),
                    None,
                ),
            ],
            vec![edge("e-1", EdgeKind::Spawned, "r", "c1")],
            0,
            NodeGraphExpectation::default(),
        );
        page.switch_view_root("c2").unwrap();
        let effect = page.apply_graph(6, graph_without_c2).unwrap();
        assert_eq!(effect, SessionPageEffect::MarkStaleAndReport);
        assert_eq!(page.fsm.state(), SessionPageState::Stale);
        assert_eq!(
            page.fsm.error(),
            Some(&SessionExecutionError::MissingViewRoot {
                node_uuid: "c2".to_owned(),
            })
        );
        assert!(page.fsm.snapshot().is_some());
    }

    #[test]
    fn fsm_covers_stale_error_refresh_and_late_replies() {
        let graph = sample_graph();
        let mut page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();

        let snapshot = page.view.build_snapshot(graph.clone()).unwrap();
        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 0,
                snapshot: snapshot.clone(),
            }),
            Err(SessionExecutionError::StaleGeneration {
                generation: 0,
                current_generation: 1,
            })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Loading);
        assert!(!page.fsm.has_snapshot());

        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 1,
                snapshot: snapshot.clone(),
            }),
            Ok(SessionPageEffect::RenderCoreSnapshot { generation: 1 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Ready);

        assert_eq!(
            page.handle(SessionPageEvent::ScopeOrGraphChanged),
            Ok(SessionPageEffect::StartNewGeneration { generation: 2 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Refreshing);
        assert_eq!(
            page.handle(SessionPageEvent::LoadFailed {
                generation: 1,
                error: SessionExecutionError::ConnectionLost,
            }),
            Err(SessionExecutionError::StaleGeneration {
                generation: 1,
                current_generation: 2,
            })
        );
        assert_eq!(
            page.handle(SessionPageEvent::ScopeOrGraphChanged),
            Ok(SessionPageEffect::SupersedeGeneration { generation: 3 })
        );
        assert_eq!(
            page.handle(SessionPageEvent::LoadFailed {
                generation: 3,
                error: SessionExecutionError::ConnectionLost,
            }),
            Ok(SessionPageEffect::MarkStaleAndReport)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Stale);
        assert!(page.fsm.is_stale());
        assert!(page.fsm.has_snapshot());
        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 3,
                snapshot: snapshot.clone(),
            }),
            Err(SessionExecutionError::InvalidTransition {
                state: SessionPageState::Stale,
                event: "snapshot_ok",
            })
        );
        assert_eq!(
            page.handle(SessionPageEvent::ReloadOrReconnect),
            Ok(SessionPageEffect::StartNewGeneration { generation: 4 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Refreshing);
        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 4,
                snapshot: snapshot.clone(),
            }),
            Ok(SessionPageEffect::ReplaceSnapshot { generation: 4 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Ready);

        assert_eq!(
            page.handle(SessionPageEvent::ConnectionLost),
            Ok(SessionPageEffect::MarkStaleAndKeepSnapshot)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Stale);
        assert!(page.fsm.has_snapshot());
        page.handle(SessionPageEvent::ReloadOrReconnect).unwrap();
        page.handle(SessionPageEvent::SnapshotOk {
            generation: 5,
            snapshot: snapshot.clone(),
        })
        .unwrap();
        page.fsm.invalidate_snapshot();
        assert_eq!(
            page.handle(SessionPageEvent::ConnectionLost),
            Ok(SessionPageEffect::ClearAndReportConnectionError)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Error);
        assert_eq!(
            page.fsm.error(),
            Some(&SessionExecutionError::ConnectionLost)
        );
        assert!(!page.fsm.has_snapshot());
        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 5,
                snapshot: snapshot.clone(),
            }),
            Err(SessionExecutionError::InvalidTransition {
                state: SessionPageState::Error,
                event: "snapshot_ok",
            })
        );
        assert_eq!(
            page.handle(SessionPageEvent::RetryRequested),
            Ok(SessionPageEffect::StartNewGeneration { generation: 6 })
        );
        assert_eq!(
            page.handle(SessionPageEvent::SnapshotOk {
                generation: 6,
                snapshot,
            }),
            Ok(SessionPageEffect::ReplaceSnapshot { generation: 6 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Ready);

        assert_eq!(
            page.handle(SessionPageEvent::ClosePage),
            Ok(SessionPageEffect::DisposeSubscriptions)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Closed);
        assert_eq!(
            page.handle(SessionPageEvent::ClosePage),
            Err(SessionExecutionError::InvalidTransition {
                state: SessionPageState::Closed,
                event: "close_page",
            })
        );
        assert_eq!(
            page.handle(SessionPageEvent::Dispose),
            Ok(SessionPageEffect::Finish)
        );
        assert!(page.fsm.is_disposed());
        assert_eq!(
            page.handle(SessionPageEvent::Dispose),
            Err(SessionExecutionError::AlreadyDisposed)
        );
    }

    #[test]
    fn close_page_from_loading_refreshing_stale_and_error_disposes_once() {
        let snapshot = SessionPage::open(identity("snapshot-page", "r", "wt-a"))
            .unwrap()
            .view
            .build_snapshot(sample_graph())
            .unwrap();

        let loading = SessionPage::open(identity("loading", "r", "wt-a")).unwrap();

        let mut refreshing = SessionPage::open(identity("refreshing", "r", "wt-a")).unwrap();
        refreshing
            .handle(SessionPageEvent::SnapshotOk {
                generation: 1,
                snapshot: snapshot.clone(),
            })
            .unwrap();
        refreshing
            .handle(SessionPageEvent::ScopeOrGraphChanged)
            .unwrap();

        let mut stale = SessionPage::open(identity("stale", "r", "wt-a")).unwrap();
        stale
            .handle(SessionPageEvent::SnapshotOk {
                generation: 1,
                snapshot: snapshot.clone(),
            })
            .unwrap();
        stale.handle(SessionPageEvent::ConnectionLost).unwrap();

        let mut error = SessionPage::open(identity("error", "r", "wt-a")).unwrap();
        error
            .handle(SessionPageEvent::LoadFailed {
                generation: 1,
                error: SessionExecutionError::ConnectionLost,
            })
            .unwrap();

        for (mut page, effect) in [
            (loading, SessionPageEffect::CancelAndDispose),
            (refreshing, SessionPageEffect::CancelAndDispose),
            (stale, SessionPageEffect::DisposeSubscriptions),
            (error, SessionPageEffect::DisposeSubscriptions),
        ] {
            assert_eq!(page.handle(SessionPageEvent::ClosePage), Ok(effect));
            assert_eq!(page.fsm.state(), SessionPageState::Closed);
            assert_eq!(
                page.handle(SessionPageEvent::Dispose),
                Ok(SessionPageEffect::Finish)
            );
            assert!(page.fsm.is_disposed());
            assert_eq!(
                page.handle(SessionPageEvent::Dispose),
                Err(SessionExecutionError::AlreadyDisposed)
            );
        }
    }

    #[test]
    fn node_graph_event_actions_map_to_page_fsm_events() {
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Ready,
                NodeGraphEventAction::Ignore,
            ),
            None
        );
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Ready,
                NodeGraphEventAction::Refresh,
            ),
            Some(SessionPageEvent::ScopeOrGraphChanged)
        );
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Refreshing,
                NodeGraphEventAction::Reload,
            ),
            Some(SessionPageEvent::ScopeOrGraphChanged)
        );
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Stale,
                NodeGraphEventAction::Refresh,
            ),
            Some(SessionPageEvent::ReloadOrReconnect)
        );
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Ready,
                NodeGraphEventAction::Disconnected { stale: true },
            ),
            Some(SessionPageEvent::ConnectionLost)
        );
        assert_eq!(
            session_event_for_node_graph_action(
                SessionPageState::Loading,
                NodeGraphEventAction::Disconnected { stale: false },
            ),
            None
        );

        let mut page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        page.apply_graph(1, sample_graph()).unwrap();
        let effect = page
            .handle_node_graph_action(NodeGraphEventAction::Refresh)
            .unwrap()
            .unwrap();
        assert_eq!(
            effect,
            SessionPageEffect::StartNewGeneration { generation: 2 }
        );
        assert_eq!(
            page.handle_node_graph_action(NodeGraphEventAction::Disconnected { stale: true }),
            None
        );
        assert_eq!(
            page.fail_graph(2, SessionExecutionError::ConnectionLost),
            Ok(SessionPageEffect::MarkStaleAndReport)
        );
        assert_eq!(
            page.handle_node_graph_action(NodeGraphEventAction::Refresh),
            Some(Ok(SessionPageEffect::StartNewGeneration { generation: 3 }))
        );
    }

    #[test]
    fn loading_and_refreshing_failures_enter_error_when_no_snapshot_exists() {
        let graph = sample_graph();
        let mut page = SessionPage::open(identity("page-1", "r", "wt-a")).unwrap();
        assert_eq!(
            page.handle(SessionPageEvent::LoadFailed {
                generation: 1,
                error: SessionExecutionError::ResearchProjectionUnavailable,
            }),
            Ok(SessionPageEffect::ShowProjectionError { generation: 1 })
        );
        assert_eq!(page.fsm.state(), SessionPageState::Error);
        assert_eq!(
            page.fsm.error(),
            Some(&SessionExecutionError::ResearchProjectionUnavailable)
        );
        assert!(!page.fsm.has_snapshot());
        assert_eq!(
            page.handle(SessionPageEvent::RetryRequested),
            Ok(SessionPageEffect::StartNewGeneration { generation: 2 })
        );
        assert_eq!(
            page.handle(SessionPageEvent::LoadFailed {
                generation: 2,
                error: SessionExecutionError::ConnectionLost,
            }),
            Ok(SessionPageEffect::ClearAndReport)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Error);

        let snapshot = page.view.build_snapshot(graph).unwrap();
        page.handle(SessionPageEvent::RetryRequested).unwrap();
        page.handle(SessionPageEvent::SnapshotOk {
            generation: 3,
            snapshot,
        })
        .unwrap();
        assert_eq!(page.fsm.state(), SessionPageState::Ready);
        assert_eq!(
            page.handle(SessionPageEvent::ClosePage),
            Ok(SessionPageEffect::DisposeSubscriptions)
        );
        assert_eq!(page.fsm.state(), SessionPageState::Closed);
    }

    #[test]
    fn view_state_is_isolated_between_pages_and_rejects_invalid_controls() {
        let graph = sample_graph();
        let mut registry = SessionPageRegistry::new();
        let page_a = registry.open_page(identity("page-a", "r", "wt-a")).unwrap();
        let page_b = registry.open_page(identity("page-b", "r", "wt-a")).unwrap();
        registry
            .page_mut(&page_a)
            .unwrap()
            .apply_graph(1, graph.clone())
            .unwrap();
        registry
            .page_mut(&page_b)
            .unwrap()
            .apply_graph(1, graph)
            .unwrap();

        let page_a_ref = registry.page_mut(&page_a).unwrap();
        page_a_ref.toggle_collapsed("c1").unwrap();
        page_a_ref.set_zoom(2.5).unwrap();
        page_a_ref.select_node(Some("c2")).unwrap();
        assert_eq!(page_a_ref.view_state.zoom, 2.5);
        assert!(page_a_ref.view_state.collapsed_node_uuids.contains("c1"));
        assert_eq!(
            page_a_ref.view_state.selected_node_uuid.as_deref(),
            Some("c2")
        );

        let page_b_ref = registry.page_mut(&page_b).unwrap();
        assert_eq!(page_b_ref.view_state, SessionPageViewState::default());
        assert_eq!(
            page_b_ref.set_zoom(0.0),
            Err(SessionExecutionError::InvalidZoom)
        );
        assert_eq!(
            page_b_ref.set_zoom(f32::NAN),
            Err(SessionExecutionError::InvalidZoom)
        );
        assert_eq!(
            page_b_ref.select_node(Some("missing")),
            Err(SessionExecutionError::MissingSelectedNode {
                node_uuid: "missing".to_owned(),
            })
        );
        assert_eq!(page_b_ref.view_state, SessionPageViewState::default());

        registry.close_page(&page_a).unwrap();
        assert_eq!(registry.page_count(), 2);
        assert_eq!(
            registry.page(&page_b).unwrap().view_state,
            SessionPageViewState::default()
        );
    }

    #[test]
    fn snapshot_round_trips_to_a_valid_dangling_free_node_graph_result() {
        let snapshot = SessionPage::open(identity("page-1", "r", "wt-a"))
            .unwrap()
            .view
            .build_snapshot(sample_graph())
            .unwrap();
        let raw = snapshot.node_graph_result();
        let value = serde_json::to_value(&raw).unwrap();
        let round_trip: NodeGraphResult = serde_json::from_value(value).unwrap();
        let graph = validate_snapshot(
            round_trip,
            &NodeGraphExpectation {
                root_node_uuids: vec!["r".to_owned()],
                focus_node_uuid: None,
                worktree_uuid: Some("wt-a".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(graph.visible_edges().count(), snapshot.graph.visible_edges().count());
        assert!(graph.visible_edges().all(|edge| {
            graph.node(&edge.from_node_uuid).is_some()
                && graph.node(&edge.to_node_uuid).is_some()
        }));
        assert_eq!(
            graph.hidden_edge_count(),
            snapshot.graph.hidden_edge_count()
        );
    }

    #[test]
    fn cross_worktree_navigation_requires_preflight_and_never_merges_snapshots() {
        let request = CrossWorktreeNavigationRequest {
            target_worktree: "wt-b".to_owned(),
            target_node_uuid: "t".to_owned(),
            relation_kind: EdgeKind::HandedOffTo,
            correlation_id: "corr-1".to_owned(),
        };
        let unauthorized = WorktreeAccessSet::from_uuids(vec!["wt-a".to_owned()]);
        let error =
            authorize_cross_worktree("source-page", "target-session", &request, &unauthorized)
                .unwrap_err();
        assert_eq!(
            error,
            SessionExecutionError::AuthorizationMissing {
                target_worktree: "wt-b".to_owned(),
            }
        );
        assert_eq!(error.code(), "authorization_missing");
        let error_json = error.to_json();
        assert_eq!(error_json["code"], json!("authorization_missing"));
        assert_eq!(error_json["targetWorktree"], json!("wt-b"));
        assert!(error_json.get("query").is_none());

        let authorized = WorktreeAccessSet::from_uuids(vec!["wt-a".to_owned(), "wt-b".to_owned()]);
        let query =
            authorize_cross_worktree("source-page", "target-session", &request, &authorized)
                .unwrap();
        assert_eq!(query.target_worktree, "wt-b");
        assert_eq!(
            query.node_graph_request().worktree_uuid.as_deref(),
            Some("wt-b")
        );
        assert_eq!(
            query.node_graph_request().session_uuid.as_deref(),
            Some("target-session")
        );
        assert_eq!(query.expectation().focus_node_uuid.as_deref(), Some("t"));
        assert_eq!(query.expectation().worktree_uuid.as_deref(), Some("wt-b"));

        let mut registry = SessionPageRegistry::new();
        let source_id = registry
            .open_page(identity("source-page", "s", "wt-a"))
            .unwrap();
        let source_graph = validate(
            &["s"],
            None,
            vec![node_view(
                "s",
                "source",
                NodeKind::Prompt,
                "Source root",
                NodeState::Ready,
                None,
                Some("wt-a"),
                None,
            )],
            Vec::new(),
            0,
            NodeGraphExpectation::default(),
        );
        registry
            .page_mut(&source_id)
            .unwrap()
            .apply_graph(1, source_graph)
            .unwrap();

        let target_raw = NodeGraphResult {
            root_node_uuids: vec!["t".to_owned()],
            selected_node_uuid: Some("t".to_owned()),
            nodes: vec![
                node_view(
                    "t",
                    "target-root",
                    NodeKind::Prompt,
                    "Target root",
                    NodeState::Ready,
                    None,
                    Some("wt-b"),
                    None,
                ),
                node_view(
                    "u",
                    "target-child",
                    NodeKind::Command,
                    "Target child",
                    NodeState::Completed,
                    Some("t"),
                    Some("wt-b"),
                    None,
                ),
            ],
            edges: vec![
                edge("e-target-spawn", EdgeKind::Spawned, "t", "u"),
                edge("e-target-to-source", EdgeKind::RetryOf, "t", "s"),
            ],
            omitted_edge_count: 0,
        };
        let opened = open_target_scope_page(&mut registry, &query, target_raw).unwrap();
        assert_ne!(opened.page_id, source_id);
        assert_eq!(opened.session_id, "target-session");
        assert_eq!(opened.worktree_scope, "wt-b");
        assert_eq!(opened.root_node_uuid, "t");
        assert_eq!(opened.focus_node_uuid, "t");
        assert_eq!(opened.source_page_id, "source-page");
        assert_eq!(opened.correlation_id, "corr-1");
        assert_eq!(opened.snapshot.graph.hidden_cross_edge_count, 1);
        assert!(
            opened
                .snapshot
                .model()
                .nodes
                .iter()
                .all(|node| node.node_uuid != "s")
        );
        assert_eq!(registry.page_count(), 2);
        let target_page = registry.page(&opened.page_id).unwrap();
        assert_eq!(target_page.fsm.state(), SessionPageState::Ready);
        assert_eq!(target_page.view.worktree_scope, "wt-b");
        assert_eq!(
            target_page
                .fsm
                .snapshot()
                .unwrap()
                .graph
                .hidden_cross_edge_count,
            1
        );
        let source_page = registry.page(&source_id).unwrap();
        assert_eq!(source_page.fsm.snapshot().unwrap().graph.nodes.len(), 1);
        assert_eq!(
            source_page.fsm.snapshot().unwrap().graph.nodes[0].node_uuid,
            "s"
        );

        let mismatched_raw = NodeGraphResult {
            root_node_uuids: vec!["t".to_owned()],
            selected_node_uuid: Some("t".to_owned()),
            nodes: vec![node_view(
                "t",
                "target-root",
                NodeKind::Prompt,
                "Target root",
                NodeState::Ready,
                None,
                Some("wt-a"),
                None,
            )],
            edges: Vec::new(),
            omitted_edge_count: 0,
        };
        let rejected = open_target_scope_page(&mut registry, &query, mismatched_raw).unwrap_err();
        assert_eq!(rejected.code(), "target_projection_rejected");
    }

    #[test]
    fn research_references_validate_explicit_fields_and_fail_closed() {
        let context = ResearchProjectionContext::new("research-1", "1")
            .authorize_scope("research-1")
            .authorize_ref("auth-1");
        let exp = ResearchReference {
            source_uuid: "exp-1".to_owned(),
            target_uuid: "runtime-1".to_owned(),
            relation_kind: ResearchRelationKind::ExpRuntime,
            scope: "research-1".to_owned(),
            version: "1".to_owned(),
            authorization_ref: "auth-1".to_owned(),
        };
        let plan = exp.validate(&context).unwrap();
        assert_eq!(plan.source_graph, ResearchGraphKind::Knowledge);
        assert_eq!(plan.target_graph, ResearchGraphKind::Execution);
        assert_eq!(plan.target_uuid, "runtime-1");
        assert_eq!(plan.to_json()["relationKind"], json!("EXP-runtime"));
        assert_eq!(plan.to_json()["readOnly"], json!(true));
        assert!(plan.to_json().get("state").is_none());
        assert!(plan.to_json().get("conclusion").is_none());

        let conc = ResearchReference {
            relation_kind: ResearchRelationKind::ConcAcceptance,
            source_uuid: "conc-1".to_owned(),
            target_uuid: "acceptance-1".to_owned(),
            ..exp.clone()
        };
        let conc_plan = conc.validate(&context).unwrap();
        assert_eq!(conc_plan.target_graph, ResearchGraphKind::Execution);
        assert_eq!(conc_plan.relation_kind.as_str(), "CONC-acceptance");

        let runtime_question = ResearchReference {
            source_uuid: "runtime-1".to_owned(),
            target_uuid: "question-1".to_owned(),
            relation_kind: ResearchRelationKind::RuntimeQuestion,
            ..exp.clone()
        };
        assert_eq!(
            runtime_question.validate(&context).unwrap().target_graph,
            ResearchGraphKind::Question
        );
        assert_eq!(
            ResearchRelationKind::parse("runtime-KNOWLEDGE")
                .unwrap()
                .target_graph(),
            ResearchGraphKind::Knowledge
        );
        assert_eq!(
            ResearchRelationKind::parse("unknown"),
            Err(SessionExecutionError::ResearchUnknownRelationKind {
                kind: "unknown".to_owned(),
            })
        );

        let missing = ResearchReference {
            authorization_ref: " ".to_owned(),
            ..exp.clone()
        };
        assert_eq!(
            missing.validate(&context),
            Err(SessionExecutionError::ResearchMissingField {
                field: "authorizationRef",
            })
        );

        let wrong_scope = ResearchReference {
            scope: "research-2".to_owned(),
            ..exp.clone()
        };
        assert_eq!(
            wrong_scope.validate(&context),
            Err(SessionExecutionError::ResearchScopeMismatch {
                expected: "research-1".to_owned(),
                actual: "research-2".to_owned(),
            })
        );
        let unauthorized_scope_context =
            ResearchProjectionContext::new("research-1", "1").authorize_ref("auth-1");
        assert_eq!(
            exp.validate(&unauthorized_scope_context),
            Err(SessionExecutionError::ResearchUnauthorized {
                scope: "research-1".to_owned(),
            })
        );

        let wrong_version = ResearchReference {
            version: "2".to_owned(),
            ..exp.clone()
        };
        assert_eq!(
            wrong_version.validate(&context),
            Err(SessionExecutionError::ResearchVersionMismatch {
                expected: "1".to_owned(),
                actual: "2".to_owned(),
            })
        );
        let unauthorized_ref = ResearchReference {
            authorization_ref: "auth-2".to_owned(),
            ..exp.clone()
        };
        assert_eq!(
            unauthorized_ref.validate(&context).unwrap_err().code(),
            "authorization_missing"
        );

        let runtime_unavailable = context.clone().with_runtime_projection(false);
        assert_eq!(
            exp.validate(&runtime_unavailable),
            Err(SessionExecutionError::ResearchProjectionUnavailable)
        );
        let research_unavailable = context.clone().with_research_projection(false);
        assert_eq!(
            runtime_question.validate(&research_unavailable),
            Err(SessionExecutionError::ResearchProjectionUnavailable)
        );
    }

    #[test]
    fn torcho_viewer_interop_uses_public_commands_and_respects_frozen_wiki_boundary() {
        let open = open_session_page_from_viewer("session-page-1", "corr-1").unwrap();
        assert_eq!(open.command, TORCHO_VIEWER_OPEN_COMMAND);
        assert_eq!(open.target.domain(), ViewDomain::SessionExecution);
        assert_eq!(open.to_json()["command"], json!("torcho_viewer.open"));
        assert_eq!(
            open.to_json()["args"]["target"]["view"],
            json!("session_execution")
        );

        let back = return_to_viewer(
            "session-page-1",
            TorchoViewerTarget::FrozenWiki {
                change_id: "demo".to_owned(),
            },
            "corr-2",
        )
        .unwrap();
        assert_eq!(back.command, TORCHO_VIEWER_RETURN_COMMAND);
        assert_eq!(back.target.domain(), ViewDomain::FrozenWiki);
        assert_eq!(back.to_json()["command"], json!("torcho_viewer.return"));

        assert_eq!(
            return_to_viewer(
                "session-page-1",
                TorchoViewerTarget::SessionExecution {
                    page_id: "session-page-1".to_owned(),
                },
                "corr-3",
            ),
            Err(SessionExecutionError::ViewerTargetMismatch)
        );
        let focus_target = TorchoViewerTarget::SessionExecutionFocus {
            session_id: "session-1".to_owned(),
            root_node_uuid: "r".to_owned(),
            worktree_scope: "wt-a".to_owned(),
            focus_node_uuid: "runtime-1".to_owned(),
        };
        assert_eq!(focus_target.domain(), ViewDomain::SessionExecution);
        assert_eq!(focus_target.to_json()["focusNodeUuid"], json!("runtime-1"));
        assert_eq!(
            return_to_viewer("session-page-1", focus_target, "corr-4"),
            Err(SessionExecutionError::ViewerTargetMismatch)
        );
        assert_eq!(
            reject_legacy_overlay_command("task_graph.open"),
            Err(SessionExecutionError::LegacyOverlayForbidden {
                command: "task_graph.open".to_owned(),
            })
        );
        assert_eq!(reject_legacy_overlay_command("torcho_viewer.open"), Ok(()));

        let mut wiki_slot = ViewerSlot::new(ViewDomain::FrozenWiki);
        assert_eq!(
            wiki_slot.open(&TorchoViewerTarget::SessionExecution {
                page_id: "session-page-1".to_owned(),
            }),
            Err(SessionExecutionError::FrozenWikiOverwriteForbidden)
        );
        assert_eq!(wiki_slot.domain(), ViewDomain::FrozenWiki);
        assert_eq!(
            wiki_slot.open(&TorchoViewerTarget::FrozenWiki {
                change_id: "demo".to_owned(),
            }),
            Ok(ViewDomain::FrozenWiki)
        );

        let mut change_slot = ViewerSlot::new(ViewDomain::TaskGraph);
        assert_eq!(
            change_slot.open(&TorchoViewerTarget::SessionExecution {
                page_id: "session-page-1".to_owned(),
            }),
            Ok(ViewDomain::SessionExecution)
        );
        assert!(ViewDomain::FrozenWiki.is_frozen_wiki());
        assert!(ViewDomain::SessionExecution.consumes_runtime_node_graph());
        assert!(ViewDomain::ResearchExecution.consumes_runtime_node_graph());
        assert!(!ViewDomain::TaskGraph.consumes_runtime_node_graph());
        assert!(ViewDomain::ResearchQuestion.is_research());
    }

    #[test]
    fn viewer_targets_round_trip_through_json_and_reject_unknown_views() {
        for target in [
            TorchoViewerTarget::Change {
                change_id: "demo".to_owned(),
            },
            TorchoViewerTarget::FrozenWiki {
                change_id: "demo".to_owned(),
            },
            TorchoViewerTarget::SessionExecution {
                page_id: "page-1".to_owned(),
            },
            TorchoViewerTarget::SessionExecutionFocus {
                session_id: "session-1".to_owned(),
                root_node_uuid: "root-1".to_owned(),
                worktree_scope: "wt-a".to_owned(),
                focus_node_uuid: "node-1".to_owned(),
            },
            TorchoViewerTarget::ResearchQuestion {
                scope: "research-1".to_owned(),
                version: "1".to_owned(),
                focus_uuid: Some("question-1".to_owned()),
            },
            TorchoViewerTarget::ResearchKnowledge {
                scope: "research-1".to_owned(),
                version: "1".to_owned(),
                focus_uuid: None,
            },
            TorchoViewerTarget::ResearchExecution {
                page_id: "research-page-1".to_owned(),
            },
        ] {
            assert_eq!(TorchoViewerTarget::from_json(&target.to_json()), Ok(target));
        }
        assert_eq!(
            TorchoViewerTarget::from_json(&json!({"view": "legacy"})),
            Err(SessionExecutionError::UnsupportedViewerTarget {
                view: "legacy".to_owned(),
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn dual_worktree_core_fixture_enforces_host_preflight_and_server_filtering() {
        const CHILD: &str = "TORCHO_APP_SESSION_EXECUTION_FIXTURE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "extensions::session_execution::tests::dual_worktree_core_fixture_enforces_host_preflight_and_server_filtering",
                    "--nocapture",
                ])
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
        fixture::dual_worktree_scenario();
    }

    #[cfg(unix)]
    mod fixture {
        use super::*;
        use crate::extensions::session_graph::NODE_GRAPH_METHOD;
        use crate::hc::Core;
        use serde_json::{Value, json};
        use std::path::{Path, PathBuf};

        const FIXTURE: &str = r#"import json
import struct
import sys

def read_exact(count):
    data = b""
    while len(data) < count:
        chunk = sys.stdin.buffer.read(count - len(data))
        if not chunk:
            return None
        data += chunk
    return data

def read_frame():
    header = read_exact(9)
    if header is None:
        return None
    channel, kind, length = struct.unpack("<IBI", header)
    payload = read_exact(length) if length else b""
    if payload is None:
        return None
    return channel, kind, payload

def write_frame(channel, kind, payload):
    sys.stdout.buffer.write(struct.pack("<IBI", channel, kind, len(payload)) + payload)
    sys.stdout.buffer.flush()

hello = json.loads(sys.stdin.buffer.readline())
sys.stdout.buffer.write((json.dumps({
    "jsonrpc": "2.0",
    "id": hello.get("id", 0),
    "result": {"generation": 1, "version": "fixture", "features": ["framed"]},
}) + "\n").encode())
sys.stdout.buffer.flush()

with open(sys.argv[1], encoding="utf-8") as handle:
    config = json.load(handle)
allowed = set(config["allowed_worktrees"])
nodes = config["nodes"]
edges = config["edges"]
with open(config["log"], "a", encoding="utf-8") as log:
    while True:
        frame = read_frame()
        if frame is None:
            break
        channel, kind, payload = frame
        if channel != 0 or kind != 0:
            continue
        message = json.loads(payload)
        if message.get("method") != "node.graph":
            reply = {
                "jsonrpc": "2.0",
                "id": message.get("id"),
                "error": {"code": -32601, "message": "unknown method"},
            }
            write_frame(0, 0, (json.dumps(reply) + "\n").encode())
            continue
        params = message.get("params", {})
        log.write(json.dumps(params) + "\n")
        log.flush()
        worktree = params.get("worktree_uuid")
        if worktree not in allowed:
            reply = {
                "jsonrpc": "2.0",
                "id": message["id"],
                "error": {
                    "code": -32001,
                    "message": f"authorization_missing: worktree {worktree} is not authorized",
                },
            }
            write_frame(0, 0, (json.dumps(reply) + "\n").encode())
            continue
        visible = [node for node in nodes if node.get("worktree_uuid") == worktree]
        visible_ids = {node["node_uuid"] for node in visible}
        visible_edges = [
            edge
            for edge in edges
            if edge["from_node_uuid"] in visible_ids and edge["to_node_uuid"] in visible_ids
        ]
        roots = [
            node["node_uuid"]
            for node in visible
            if not node.get("parent_node_uuids")
        ]
        selected = params.get("node_id")
        if selected not in visible_ids:
            selected = None
        result = {
            "root_node_uuids": roots,
            "selected_node_uuid": selected,
            "nodes": visible,
            "edges": visible_edges,
            "omitted_edge_count": 0,
        }
        reply = {"jsonrpc": "2.0", "id": message["id"], "result": result}
        write_frame(0, 0, (json.dumps(reply) + "\n").encode())
"#;

        fn fixture_dir(label: &str) -> PathBuf {
            let root = std::env::temp_dir().join(format!(
                "torcho-app-session-execution-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            root
        }

        fn sh_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
        }

        fn connect_fixture(
            root: &Path,
            allowed_worktrees: &[&str],
        ) -> (std::sync::Arc<Core>, PathBuf) {
            let script = root.join("fixture.py");
            std::fs::write(&script, FIXTURE).unwrap();
            let log = root.join("requests.log");
            let config = json!({
                "allowed_worktrees": allowed_worktrees,
                "nodes": [
                    fixture_node("ra", "root", &[], "wt-a"),
                    fixture_node("a1", "task", &["ra"], "wt-a"),
                    fixture_node("rb", "root", &[], "wt-b"),
                    fixture_node("b1", "task", &["rb"], "wt-b"),
                ],
                "edges": [
                    fixture_edge("ea", "spawned", "ra", "a1"),
                    fixture_edge("eb", "spawned", "rb", "b1"),
                    fixture_edge("cross", "handed_off_to", "a1", "b1"),
                ],
                "log": log.to_string_lossy().into_owned(),
            });
            let config_path = root.join("scenario.json");
            std::fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
            let launcher = root.join("hc");
            let launch = format!(
                "#!/bin/sh\nexec python3 {} {}\n",
                sh_quote(&script),
                sh_quote(&config_path)
            );
            std::fs::write(&launcher, launch).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
            crate::core_bin::use_core(launcher);
            (Core::connect().unwrap(), log)
        }

        fn fixture_node(
            uuid: &str,
            kind: &str,
            parents: &[&str],
            worktree: &str,
        ) -> Value {
            json!({
                "node_uuid": uuid,
                "handle": format!("h-{uuid}"),
                "node_kind": kind,
                "title": format!("title {uuid}"),
                "summary": "",
                "state": "active",
                "attempt": 1,
                "revision": 1,
                "worktree_uuid": worktree,
                "parent_node_uuids": parents,
            })
        }

        fn fixture_edge(uuid: &str, kind: &str, from: &str, to: &str) -> Value {
            json!({
                "edge_uuid": uuid,
                "kind": kind,
                "from_node_uuid": from,
                "to_node_uuid": to,
                "created_ms": 1,
                "origin": "core",
            })
        }

        fn fetch_raw(core: &Core, request: &NodeGraphRequest) -> anyhow::Result<NodeGraphResult> {
            let response = core.call(NODE_GRAPH_METHOD, serde_json::to_value(request)?)?;
            Ok(serde_json::from_value(response)?)
        }

        fn request_log(path: &Path) -> Vec<Value> {
            std::fs::read_to_string(path)
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }

        fn request(node_id: &str, session_id: &str, worktree: &str) -> NodeGraphRequest {
            NodeGraphRequest {
                node_id: Some(node_id.to_owned()),
                session_uuid: Some(session_id.to_owned()),
                worktree_uuid: Some(worktree.to_owned()),
                ..NodeGraphRequest::default()
            }
        }

        fn expectation(root: &str, focus: Option<&str>, worktree: &str) -> NodeGraphExpectation {
            NodeGraphExpectation {
                root_node_uuids: vec![root.to_owned()],
                focus_node_uuid: focus.map(str::to_owned),
                worktree_uuid: Some(worktree.to_owned()),
            }
        }

        pub(super) fn dual_worktree_scenario() {
            let root = fixture_dir("allowed");
            let (core, log) = connect_fixture(&root, &["wt-a", "wt-b"]);
            let mut registry = SessionPageRegistry::new();
            registry
                .open_page(identity("source-page", "ra", "wt-a"))
                .unwrap();
            let source_request = request("ra", "session-1", "wt-a");
            let source_raw = fetch_raw(&core, &source_request).unwrap();
            let source_graph =
                validate_snapshot(source_raw, &expectation("ra", None, "wt-a")).unwrap();
            registry
                .page_mut("source-page")
                .unwrap()
                .apply_graph(1, source_graph)
                .unwrap();

            let mut access = WorktreeAccessSet::from_uuids(vec!["wt-a".to_owned()]);
            let navigation = CrossWorktreeNavigationRequest {
                target_worktree: "wt-b".to_owned(),
                target_node_uuid: "b1".to_owned(),
                relation_kind: EdgeKind::HandedOffTo,
                correlation_id: "corr-1".to_owned(),
            };
            let before_blocked = request_log(&log).len();
            assert_eq!(
                authorize_cross_worktree(
                    "source-page",
                    "session-2",
                    &navigation,
                    &access
                ),
                Err(SessionExecutionError::AuthorizationMissing {
                    target_worktree: "wt-b".to_owned(),
                })
            );
            assert_eq!(
                request_log(&log).len(),
                before_blocked,
                "host preflight must reject before issuing a Core RPC"
            );

            access.insert("wt-b");
            let query =
                authorize_cross_worktree("source-page", "session-2", &navigation, &access)
                    .unwrap();
            let target_raw = fetch_raw(&core, &query.node_graph_request()).unwrap();
            assert!(
                target_raw
                    .nodes
                    .iter()
                    .all(|node| node.worktree_uuid.as_deref() == Some("wt-b"))
            );
            assert_eq!(
                target_raw
                    .nodes
                    .iter()
                    .map(|node| node.node_uuid.as_str())
                    .collect::<Vec<_>>(),
                ["rb", "b1"]
            );
            let opened = open_target_scope_page(&mut registry, &query, target_raw).unwrap();
            assert_ne!(opened.page_id, "source-page");
            assert_eq!(opened.worktree_scope, "wt-b");
            assert_eq!(opened.root_node_uuid, "rb");
            assert_eq!(opened.focus_node_uuid, "b1");
            assert!(
                opened
                    .snapshot
                    .graph
                    .nodes
                    .iter()
                    .all(|node| node.worktree_uuid.as_deref() == Some("wt-b"))
            );
            assert_eq!(
                registry
                    .page("source-page")
                    .unwrap()
                    .fsm
                    .snapshot()
                    .unwrap()
                    .graph
                    .nodes
                    .iter()
                    .map(|node| node.node_uuid.as_str())
                    .collect::<Vec<_>>(),
                ["ra", "a1"],
                "the target page must not merge into or replace the source snapshot"
            );
            assert_eq!(registry.page_count(), 2);
            let requests = request_log(&log);
            assert_eq!(
                requests.last().unwrap(),
                &json!({
                    "node_id": "b1",
                    "session_uuid": "session-2",
                    "worktree_uuid": "wt-b",
                })
            );
            drop(core);
            let _ = std::fs::remove_dir_all(&root);

            let root = fixture_dir("core-denied");
            let (core, _) = connect_fixture(&root, &["wt-a"]);
            let access =
                WorktreeAccessSet::from_uuids(vec!["wt-a".to_owned(), "wt-b".to_owned()]);
            let query =
                authorize_cross_worktree("source-page", "session-2", &navigation, &access)
                    .unwrap();
            let error = fetch_raw(&core, &query.node_graph_request()).unwrap_err();
            assert!(
                format!("{error:#}").contains("authorization_missing"),
                "{error:#}"
            );
            let mut registry = SessionPageRegistry::new();
            registry
                .open_page(identity("source-page", "ra", "wt-a"))
                .unwrap();
            assert_eq!(registry.page_count(), 1);
            drop(core);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
